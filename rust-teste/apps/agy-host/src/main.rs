use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::util::MatchDispatch;
use agent_client_protocol::v1::schema::{
    ContentBlock, EnvVariable, InitializeRequest, McpServer, McpServerStdio, NewSessionRequest,
    PermissionOptionKind, RequestPermissionOutcome, RequestPermissionRequest,
    RequestPermissionResponse, SelectedPermissionOutcome, SessionConfigKind, SessionConfigOption,
    SessionConfigOptionCategory, SessionConfigOptionValue, SessionConfigSelectOption,
    SessionConfigSelectOptions, SessionMode, SessionModeState, SessionNotification, SessionUpdate,
    SetSessionConfigOptionRequest, SetSessionModeRequest,
};
use agent_client_protocol::v1::{ActiveSession, ConnectionTo, SessionMessage};
use agent_client_protocol::{AcpAgent, AcpAgentConfig, Agent, Client};
use futures::FutureExt;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

#[derive(Deserialize)]
struct Request {
    agy: PathBuf,
    cwd: PathBuf,
    prompt: Option<String>,
    model: Option<String>,
    thinking: Option<String>,
    mode: Option<String>,
    auto_mode: bool,
    session_id: Option<String>,
    agent_mode: bool,
    refresh: bool,
    desktop_mcp_exe: PathBuf,
    #[serde(default)]
    shell_pid: u32,
    approval_file: PathBuf,
    ready_file: PathBuf,
    permission_title: String,
    permission_label: String,
    permission_question: String,
}

type Out = Arc<Mutex<std::io::Stdout>>;
type Pending = Arc<Mutex<HashMap<u64, futures::channel::oneshot::Sender<bool>>>>;
static PERMISSION_ID: AtomicU64 = AtomicU64::new(1);

fn emit(out: &Out, event: Value) {
    if let Ok(mut out) = out.lock() {
        let _ = serde_json::to_writer(&mut *out, &event);
        let _ = out.write_all(b"\n");
        let _ = out.flush();
    }
}

fn values_for(
    options: &[SessionConfigOption],
    category: SessionConfigOptionCategory,
) -> Vec<(String, String)> {
    options
        .iter()
        .filter(|o| o.category == Some(category.clone()))
        .filter_map(|o| match &o.kind {
            SessionConfigKind::Select(s) => Some(
                select_values(&s.options)
                    .into_iter()
                    .map(|v| (v.value.0.to_string(), v.name))
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        })
        .flatten()
        .collect()
}

fn select_values(options: &SessionConfigSelectOptions) -> Vec<SessionConfigSelectOption> {
    match options {
        SessionConfigSelectOptions::Ungrouped(values) => values.clone(),
        SessionConfigSelectOptions::Grouped(groups) => {
            groups.iter().flat_map(|g| g.options.clone()).collect()
        }
        _ => Vec::new(),
    }
}

fn orchestrator(id: &str, name: &str) -> bool {
    [id, name].into_iter().any(|s| {
        s.split(|c: char| !c.is_ascii_alphanumeric())
            .any(|token| token.eq_ignore_ascii_case("orchestrator"))
    })
}

fn modes_for(modes: Option<&SessionModeState>) -> Vec<(String, String)> {
    modes
        .into_iter()
        .flat_map(|m| m.available_modes.iter())
        .filter(|m| !mode_is_plan(&m.id.0, &m.name))
        .map(|m| (m.id.0.to_string(), m.name.clone()))
        .collect()
}

fn mode_is_plan(id: &str, name: &str) -> bool {
    [id, name].into_iter().any(|s| {
        s.split(|c: char| !c.is_ascii_alphanumeric())
            .any(|token| token.eq_ignore_ascii_case("plan"))
    })
}

fn safe_default_or_review(modes: &SessionModeState) -> Option<&SessionMode> {
    modes
        .available_modes
        .iter()
        .find(|m| !mode_is_plan(&m.id.0, &m.name) && m.id.0.eq_ignore_ascii_case("default"))
        .or_else(|| {
            modes.available_modes.iter().find(|m| {
                !mode_is_plan(&m.id.0, &m.name)
                    && [m.id.0.as_ref(), m.name.as_str()].iter().any(|s| {
                        s.split(|c: char| !c.is_ascii_alphanumeric())
                            .any(|token| token.eq_ignore_ascii_case("review"))
                    })
            })
        })
}

fn send_options(
    out: &Out,
    options: &[SessionConfigOption],
    modes: Option<&SessionModeState>,
) {
    let models: Vec<_> = values_for(options, SessionConfigOptionCategory::Model)
        .into_iter()
        .filter(|(id, name)| !orchestrator(id, name))
        .collect();
    let thinking = values_for(options, SessionConfigOptionCategory::ThoughtLevel);
    let modes = modes_for(modes);
    emit(
        out,
        json!({"kind":"options","models":models,"thinking":thinking,"modes":modes}),
    );
}

fn mcp_servers(request: &Request) -> Vec<McpServer> {
    if !request.agent_mode || request.refresh {
        return Vec::new();
    }
    let _ = std::fs::remove_file(&request.ready_file);
    let log_file = request.cwd.join(".agents").join("desktop-mcp.log");
    vec![McpServer::Stdio(
        McpServerStdio::new("wacos_desktop", &request.desktop_mcp_exe).env(vec![
            EnvVariable::new(
                "WACOS_DESKTOP_MCP_APPROVAL_FILE",
                request.approval_file.to_string_lossy(),
            ),
            EnvVariable::new(
                "WACOS_DESKTOP_MCP_READY_FILE",
                request.ready_file.to_string_lossy(),
            ),
            EnvVariable::new("WACOS_DESKTOP_MCP_LOG_FILE", log_file.to_string_lossy()),
            EnvVariable::new("WACOS_DESKTOP_MCP_SHELL_PID", request.shell_pid.to_string()),
        ]),
    )]
}

fn wait_mcp_ready(path: &Path) -> Result<(), String> {
    let start = std::time::Instant::now();
    while start.elapsed() < Duration::from_secs(8) {
        if std::fs::read(path).is_ok_and(|b| b == b"ready") {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    Err("WacOS desktop tools did not finish MCP initialization.".into())
}

async fn set_options(
    session: &ActiveSession<'_, Agent>,
    options: &[SessionConfigOption],
    modes: Option<&SessionModeState>,
    request: &Request,
    out: &Out,
) -> Result<Vec<SessionConfigOption>, agent_client_protocol::Error> {
    let connection = session.connection();
    let session_id = session.session_id().clone();
    let mut current_options = options.to_vec();
    for category in [
        SessionConfigOptionCategory::Model,
        SessionConfigOptionCategory::ThoughtLevel,
    ] {
        let Some(option) = current_options
            .iter()
            .find(|o| o.category.as_ref() == Some(&category))
        else {
            continue;
        };
        let option_id = option.id.clone();
        let SessionConfigKind::Select(select) = &option.kind else {
            continue;
        };
        let select = select.clone();
        let choices = select_values(&select.options);
        let selected = match category {
            SessionConfigOptionCategory::Model => {
                let desired = request.model.as_deref().unwrap_or_default();
                choices
                    .iter()
                    .filter(|v| !orchestrator(&v.value.0, &v.name))
                    .find(|v| v.value.0.as_ref() == desired)
                    .or_else(|| {
                        choices
                            .iter()
                            .filter(|v| !orchestrator(&v.value.0, &v.name))
                            .find(|v| v.value == select.current_value)
                    })
                    .or_else(|| choices.iter().find(|v| !orchestrator(&v.value.0, &v.name)))
            }
            SessionConfigOptionCategory::ThoughtLevel => {
                let desired = request
                    .thinking
                    .as_deref()
                    .filter(|value| !value.is_empty());
                choices
                    .iter()
                    .find(|v| {
                        desired.is_some_and(|desired| v.value.0.eq_ignore_ascii_case(desired))
                    })
                    .or_else(|| choices.first())
            }
            _ => continue,
        };
        if let Some(value) = selected {
            if value.value != select.current_value {
                let response = connection
                    .send_request(SetSessionConfigOptionRequest::new(
                        session_id.clone(),
                        option_id,
                        SessionConfigOptionValue::value_id(value.value.clone()),
                    ))
                    .block_task()
                    .await?;
                current_options = response.config_options;
                send_options(out, &current_options, modes);
            }
            let key = if category == SessionConfigOptionCategory::Model {
                "model"
            } else {
                "thinking"
            };
            emit(
                out,
                json!({"kind":"selected","key":key,"value":value.value.0}),
            );
        } else if category == SessionConfigOptionCategory::Model && !choices.is_empty() {
            return Err(agent_client_protocol::Error::internal_error()
                .data("No standalone Antigravity model is available; Orchestrator is hidden."));
        }
    }
    if let Some(modes) = modes {
        let auto = if request.auto_mode {
            modes
                .available_modes
                .iter()
                .find(|m| !mode_is_plan(&m.id.0, &m.name) && m.id.0.eq_ignore_ascii_case("auto"))
        } else {
            None
        };
        let wanted = request
            .mode
            .as_deref()
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"))
            .unwrap_or("default");
        let mode = if request.auto_mode {
            auto.or_else(|| safe_default_or_review(modes))
        } else {
            modes
                .available_modes
                .iter()
                .find(|m| !mode_is_plan(&m.id.0, &m.name) && m.id.0.eq_ignore_ascii_case(wanted))
                .or_else(|| safe_default_or_review(modes))
        };
        if request.auto_mode && mode.is_none() {
            return Err(agent_client_protocol::Error::internal_error()
                .data("Antigravity Auto mode is not available for this account or ACP session."));
        }
        if let Some(mode) = mode {
            let auto_fallback = request.auto_mode && !mode.id.0.eq_ignore_ascii_case("auto");
            if mode.id != modes.current_mode_id {
                let result = connection
                    .send_request(SetSessionModeRequest::new(session_id.clone(), mode.id.clone()))
                    .block_task()
                    .await;
                if result.is_err() && request.auto_mode && !auto_fallback {
                    let fallback = safe_default_or_review(modes)
                        .filter(|fallback| fallback.id != mode.id)
                        .or_else(|| safe_default_or_review(modes));
                    let Some(fallback) = fallback else {
                        return Err(result.unwrap_err());
                    };
                    connection
                        .send_request(SetSessionModeRequest::new(session_id.clone(), fallback.id.clone()))
                        .block_task()
                        .await?;
                    emit(out, json!({"kind":"mode_fallback","requested":"auto","selected":fallback.name,"reason":"Antigravity did not accept Auto for this session; continuing with its safe default/review mode."}));
                    emit(out, json!({"kind":"selected","key":"mode","value":fallback.id.0,"persist":false}));
                    return Ok(current_options);
                } else if let Err(error) = result {
                    return Err(error);
                }
            }
            if auto_fallback {
                emit(out, json!({"kind":"mode_fallback","requested":"auto","selected":mode.name,"reason":"Auto is not available for this account or ACP session; continuing with its safe default/review mode."}));
            }
            emit(
                out,
                json!({"kind":"selected","key":"mode","value":mode.id.0,"persist":request.agent_mode && !auto_fallback}),
            );
        }
    } else if request.auto_mode {
        return Err(agent_client_protocol::Error::internal_error()
            .data("Antigravity Auto mode is not available for this account or ACP session."));
    }
    Ok(current_options)
}

async fn prompt_session(
    mut session: ActiveSession<'_, Agent>,
    prompt: Option<String>,
    out: &Out,
    num: u64,
) -> Result<String, agent_client_protocol::Error> {
    let id = session.session_id().clone();
    let connection = session.connection().clone();
    if let Some(prompt) = prompt {
        session.send_prompt(prompt)?;
        loop {
            let update = session.read_update().fuse();
            let tick = async_io::Timer::after(Duration::from_millis(80)).fuse();
            futures::pin_mut!(update, tick);
            match futures::future::select(update, tick).await {
                futures::future::Either::Left((item, _)) => match item? {
                    SessionMessage::Message(dispatch) => {
                        MatchDispatch::new(dispatch.into_raw())
                            .if_notification(async |n: SessionNotification| match n.update {
                                SessionUpdate::AgentMessageChunk(chunk) => {
                                    if let ContentBlock::Text(text) = chunk.content {
                                        emit(out, json!({"kind":"delta","text":text.text,"activity":null}));
                                    }
                                    Ok(())
                                }
                                SessionUpdate::ToolCall(call) => {
                                    emit(out, json!({"kind":"delta","activity":call.title,"text":null}));
                                    Ok(())
                                }
                                SessionUpdate::ToolCallUpdate(call) => {
                                    if let Some(title) = call.fields.title {
                                        emit(out, json!({"kind":"delta","activity":title,"text":null}));
                                    }
                                    Ok(())
                                }
                                _ => Ok(()),
                            })
                            .await
                            .otherwise_ignore()?;
                    }
                    SessionMessage::PromptResponse(response) => {
                        response?;
                        break;
                    }
                    _ => {}
                },
                futures::future::Either::Right((_, _)) => {
                    if current_request_id() != num {
                        let _ = connection.send_notification(
                            agent_client_protocol::v1::schema::CancelNotification::new(id.clone()),
                        );
                        break;
                    }
                }
            }
        }
    }
    Ok(id.0.to_string())
}

static REQUEST_ID: AtomicU64 = AtomicU64::new(0);
fn current_request_id() -> u64 {
    REQUEST_ID.load(Ordering::Relaxed)
}

fn run(
    request: Request,
    out: Out,
    pending: Pending,
    responders: mpsc::Receiver<(u64, bool)>,
) -> Result<(), String> {
    REQUEST_ID.store(1, Ordering::Relaxed);
    let agent = AcpAgent::new(AcpAgentConfig::new(&request.agy).arg("acp"));
    let servers = mcp_servers(&request);
    let old_session = request.session_id.clone();
    let prompt = request.prompt.clone();
    let output = out.clone();
    let request_arc = Arc::new(request);
    let req_cb = request_arc.clone();
    let pending_cb = pending.clone();
    let out_cb = out.clone();
    std::thread::spawn(move || {
        while let Ok((id, allow)) = responders.recv() {
            if let Some(tx) = pending.lock().unwrap().remove(&id) {
                let _ = tx.send(allow);
            }
        }
    });
    let result = async_io::block_on(
        Client.v1()
            .on_receive_request(async move |req: RequestPermissionRequest, responder, _cx| {
                let allow = req.options.iter().find(|o| o.kind == PermissionOptionKind::AllowOnce);
                let reject = req.options.iter().find(|o| o.kind == PermissionOptionKind::RejectOnce);
                let raw = req.tool_call.fields.raw_input.as_ref().map(ToString::to_string).unwrap_or_default();
                let snapshot = serde_json::from_str::<Value>(&raw).ok().and_then(|v| v.get("snapshot_id").and_then(Value::as_str).map(str::to_owned));
                let title = req.tool_call.fields.title.unwrap_or_else(|| "Tool request".into());
                let id = PERMISSION_ID.fetch_add(1, Ordering::Relaxed);
                let (tx, rx) = futures::channel::oneshot::channel();
                pending_cb.lock().unwrap().insert(id, tx);
                emit(&out_cb, json!({"kind":"permission","id":id,"title":title,"details":raw.chars().take(1800).collect::<String>(),"snapshot_id":snapshot,"approval_file":req_cb.approval_file,"allow_label":req_cb.permission_label,"question":req_cb.permission_question,"dialog_title":req_cb.permission_title}));
                let approved = rx.await.unwrap_or(false);
                let selected = if approved { allow } else { reject };
                let outcome = selected.map(|o| RequestPermissionOutcome::Selected(SelectedPermissionOutcome::new(o.option_id.clone()))).unwrap_or(RequestPermissionOutcome::Cancelled);
                responder.respond(RequestPermissionResponse::new(outcome))
            }, agent_client_protocol::on_receive_request!())
            .connect_with(agent, async move |connection: ConnectionTo<Agent>| {
                connection.send_request(InitializeRequest::new(ProtocolVersion::V1)).block_task().await?;
                let (session, config_options, modes) = if let Some(id) = old_session {
                    match connection.resume_session_from(agent_client_protocol::v1::schema::ResumeSessionRequest::new(id, &request_arc.cwd).mcp_servers(servers.clone())).block_task().start_session().await {
                        Ok(setup) => (setup.session, setup.response.config_options, setup.response.modes),
                        Err(_) => {
                            let setup = connection.build_session_from(NewSessionRequest::new(&request_arc.cwd).mcp_servers(servers.clone())).block_task().start_session().await?;
                            (setup.session, setup.response.config_options, setup.response.modes)
                        }
                    }
                } else {
                    let setup = connection.build_session_from(NewSessionRequest::new(&request_arc.cwd).mcp_servers(servers)).block_task().start_session().await?;
                    (setup.session, setup.response.config_options, setup.response.modes)
                };
                let options = config_options.unwrap_or_default();
                send_options(&output, &options, modes.as_ref());
                let options = set_options(&session, &options, modes.as_ref(), &request_arc, &output).await?;
                if request_arc.agent_mode && !request_arc.refresh {
                    if let Err(e) = wait_mcp_ready(&request_arc.ready_file) {
                        emit(&output, json!({"kind":"mcp_error","message":e}));
                        return Err(agent_client_protocol::Error::internal_error().data(e));
                    }
                }
                let thinking = values_for(&options, SessionConfigOptionCategory::ThoughtLevel);
                let session_id = session.session_id().0.to_string();
                emit(&output, json!({"kind":"session","session_id":session_id,"thinking":thinking}));
                prompt_session(session, prompt, &output, 1).await.map(|_| ())
            }),
    );
    if let Err(e) = result {
        emit(&out, json!({"kind":"error","message":e.to_string()}));
    }
    emit(&out, json!({"kind":"done"}));
    Ok(())
}

fn main() {
    let Some(Ok(first)) = std::io::stdin().lock().lines().next() else {
        return;
    };
    let Ok(request) = serde_json::from_str::<Request>(&first) else {
        return;
    };
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().flatten() {
            if let Ok(v) = serde_json::from_str::<Value>(&line) {
                if v.get("kind").and_then(Value::as_str) == Some("permission_result") {
                    if let (Some(id), Some(allow)) = (
                        v.get("id").and_then(Value::as_u64),
                        v.get("allow").and_then(Value::as_bool),
                    ) {
                        let _ = tx.send((id, allow));
                    }
                }
            }
        }
    });
    let out = Arc::new(Mutex::new(std::io::stdout()));
    let pending = Arc::new(Mutex::new(HashMap::new()));
    let _ = run(request, out, pending, rx);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(agent_mode: bool, refresh: bool) -> Request {
        serde_json::from_value(json!({
            "agy":"agy.exe", "cwd":"C:/workspace", "prompt":null,
            "model":null, "thinking":null, "mode":null, "session_id":null,
            "agent_mode":agent_mode, "auto_mode":false, "refresh":refresh, "desktop_mcp_exe":"WacOSDesktopMcp.exe",
            "approval_file":"approval.json", "ready_file":"ready",
            "permission_title":"Allow tool?", "permission_label":"Allow",
            "permission_question":"Allow this action?"
        }))
        .unwrap()
    }

    #[test]
    fn reads_models_and_thinking_levels_from_acp_in_advertised_order() {
        let option = |id: &'static str, category, options: Vec<SessionConfigSelectOption>| {
            SessionConfigOption::select(id, id, "current", options).category(Some(category))
        };
        let options = vec![
            option(
                "model",
                SessionConfigOptionCategory::Model,
                vec![
                    SessionConfigSelectOption::new("model-neon", "Neon"),
                    SessionConfigSelectOption::new("model-carbon", "Carbon"),
                ],
            ),
            option(
                "thinking",
                SessionConfigOptionCategory::ThoughtLevel,
                vec![
                    SessionConfigSelectOption::new("effort-min", "Minimal"),
                    SessionConfigSelectOption::new("effort-max", "Maximum"),
                ],
            ),
        ];

        assert_eq!(
            values_for(&options, SessionConfigOptionCategory::Model),
            vec![
                ("model-neon".to_owned(), "Neon".to_owned()),
                ("model-carbon".to_owned(), "Carbon".to_owned()),
            ]
        );
        assert_eq!(
            values_for(&options, SessionConfigOptionCategory::ThoughtLevel),
            vec![
                ("effort-min".to_owned(), "Minimal".to_owned()),
                ("effort-max".to_owned(), "Maximum".to_owned()),
            ]
        );
    }

    #[test]
    fn hides_only_the_orchestrator_entry() {
        assert!(orchestrator("orchestrator", "Orchestrator"));
        assert!(orchestrator("gemini-pro-orchestrator-neon", "Orchestrator (Neon)"));
        assert!(!orchestrator("gemini-4-neon", "Neon"));
        assert!(!orchestrator("orchestratorish-neon", "Neon"));
    }

    #[test]
    fn auto_fallback_uses_only_default_or_review_and_never_plan() {
        let state = SessionModeState::new("plan", vec![
            SessionMode::new("plan", "Plan"),
            SessionMode::new("review", "Review"),
            SessionMode::new("accept-edits", "Accept edits"),
        ]);
        assert_eq!(safe_default_or_review(&state).map(|mode| mode.id.0.as_ref()), Some("review"));

        let state = SessionModeState::new("plan", vec![
            SessionMode::new("plan", "Plan"),
            SessionMode::new("accept-edits", "Accept edits"),
        ]);
        assert!(safe_default_or_review(&state).is_none());
    }

    #[test]
    fn desktop_mcp_is_absent_outside_agent_turns() {
        assert!(mcp_servers(&request(false, false)).is_empty());
        assert!(mcp_servers(&request(true, true)).is_empty());
        assert_eq!(mcp_servers(&request(true, false)).len(), 1);
    }
}
