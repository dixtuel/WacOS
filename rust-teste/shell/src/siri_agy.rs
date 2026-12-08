// ---- Google Antigravity via its official ACP client protocol.
// The CLI owns authentication, model execution, tools, and permission policy.
use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::util::MatchDispatch;
use agent_client_protocol::v1::schema::{
    CancelNotification, ContentBlock, InitializeRequest, McpServer, NewSessionRequest,
    NewSessionResponse, PermissionOptionKind, RequestPermissionOutcome, RequestPermissionRequest,
    RequestPermissionResponse, ResumeSessionRequest, SelectedPermissionOutcome, SessionConfigKind,
    SessionConfigOption, SessionConfigOptionCategory, SessionConfigOptionValue,
    SessionConfigSelectOption, SessionConfigSelectOptions, SessionModeState, SessionNotification,
    SessionUpdate, SetSessionConfigOptionRequest, SetSessionModeRequest,
};
use agent_client_protocol::v1::{ActiveSession, ConnectionTo, SessionMessage, SessionSetup};
use agent_client_protocol::{AcpAgent, AcpAgentConfig, Agent, Client};
use comum::idioma::tr;
use futures::FutureExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::time::Duration;

static AGY_SESSION: Mutex<Vec<(String, String, String, bool)>> = Mutex::new(Vec::new());
static AGY_MODELOS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
static AGY_THINKING: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
static AGY_MODES: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
static AGY_MODELOS_BUSCANDO: AtomicBool = AtomicBool::new(false);

fn modo_seguro(id: &str, agent_mode: bool) -> bool {
    !agent_mode || !id.eq_ignore_ascii_case("auto")
}

pub fn antigravity_modelos() -> Vec<(String, String)> {
    AGY_MODELOS.lock().unwrap().clone()
}

pub fn antigravity_thinking() -> Vec<(String, String)> {
    let levels = AGY_THINKING.lock().unwrap().clone();
    levels
}

pub fn antigravity_modes() -> Vec<(String, String)> {
    let modes = AGY_MODES.lock().unwrap().clone();
    if shell::setting("ilha_ia_agente", "0") == "1" {
        modes
            .into_iter()
            .filter(|(id, _)| modo_seguro(id, true))
            .collect()
    } else {
        modes
    }
}

fn localiza_modo(id: &str, nome: &str) -> String {
    match id.to_ascii_lowercase().as_str() {
        "auto" => tr("Automático"),
        "default" => tr("Padrão"),
        "accept-edits" => tr("Aceitar edições"),
        "plan" => tr("Planejar"),
        _ => nome.to_string(),
    }
}

/// Loads the account-specific CLI model list in the background so the picker
/// is useful before the first prompt. ACP remains authoritative for runtime options.
pub fn atualiza_modelos_antigravity() {
    if AGY_MODELOS_BUSCANDO.swap(true, AtomicOrdering::SeqCst) {
        return;
    }
    if shell::setting("siri_agy_picker_migrated", "") != "1" {
        if shell::setting("siri_agy_modelos", "") == "gemini-4-hydrogen|gemini-4-hydrogen-medium" {
            shell::set_setting("siri_agy_modelos", "");
            shell::set_setting("siri_agy_model_names", "");
            if shell::setting("siri_agy_modelo", "") == "gemini-4-hydrogen-medium" {
                shell::set_setting("siri_agy_modelo", "");
            }
        }
        shell::set_setting("siri_agy_picker_migrated", "1");
    }
    let Some(exe) = acha_antigravity() else {
        AGY_MODELOS_BUSCANDO.store(false, AtomicOrdering::SeqCst);
        return;
    };
    std::thread::spawn(move || {
        let cwd = workspace();
        let agent = AcpAgent::new(AcpAgentConfig::new(exe).arg("acp"));
        let atualizado = async_io::block_on(
            Client
                .v1()
                .on_receive_request(
                    async |_request: RequestPermissionRequest, responder, _cx| {
                        responder.respond(RequestPermissionResponse::new(
                            RequestPermissionOutcome::Cancelled,
                        ))
                    },
                    agent_client_protocol::on_receive_request!(),
                )
                .connect_with(agent, async move |connection: ConnectionTo<Agent>| {
                    connection
                        .send_request(InitializeRequest::new(ProtocolVersion::V1))
                        .block_task()
                        .await?;
                    let setup = connection
                        .build_session(&cwd)
                        .block_task()
                        .start_session()
                        .await?;
                    let options = setup.response.config_options.unwrap_or_default();
                    let modelos = model_values(&options);
                    let thinking = values_for(&options, SessionConfigOptionCategory::ThoughtLevel);
                    guarda_opcoes(&options, &modelos, &thinking);
                    let modes = setup
                        .response
                        .modes
                        .map(|m| {
                            m.available_modes
                                .into_iter()
                                .map(|v| (v.id.0.to_string(), localiza_modo(&v.id.0, &v.name)))
                                .collect()
                        })
                        .unwrap_or_default();
                    if !modelos.is_empty() {
                        shell::set_setting(
                            "siri_agy_modelos",
                            &modelos
                                .iter()
                                .map(|x| x.0.as_str())
                                .collect::<Vec<_>>()
                                .join("|"),
                        );
                        *AGY_MODELOS.lock().unwrap() = modelos;
                    }
                    if !thinking.is_empty() {
                        shell::set_setting(
                            "siri_agy_thinking_levels",
                            &thinking
                                .iter()
                                .map(|x| x.0.as_str())
                                .collect::<Vec<_>>()
                                .join("|"),
                        );
                        *AGY_THINKING.lock().unwrap() = thinking;
                    }
                    *AGY_MODES.lock().unwrap() = modes;
                    Ok::<(), agent_client_protocol::Error>(())
                }),
        );
        if atualizado.is_ok() {
            crate::ilha::antigravity_modelos_atualizados();
        }
        AGY_MODELOS_BUSCANDO.store(false, AtomicOrdering::SeqCst);
    });
}

fn workspace() -> PathBuf {
    crate::siri::workspace_for_conversation("antigravity-model-picker")
}

fn model_values(options: &[SessionConfigOption]) -> Vec<(String, String)> {
    values_for(options, SessionConfigOptionCategory::Model)
}

fn guarda_opcoes(
    options: &[SessionConfigOption],
    modelos: &[(String, String)],
    thinking: &[(String, String)],
) {
    shell::set_setting(
        "siri_agy_modelos",
        &modelos
            .iter()
            .map(|x| x.0.as_str())
            .collect::<Vec<_>>()
            .join("|"),
    );
    shell::set_setting(
        "siri_agy_model_names",
        &modelos
            .iter()
            .map(|x| x.1.as_str())
            .collect::<Vec<_>>()
            .join("|"),
    );
    if !modelos
        .iter()
        .any(|x| x.0 == shell::setting("siri_agy_modelo", ""))
    {
        if let Some(current) = options
            .iter()
            .find(|o| o.category == Some(SessionConfigOptionCategory::Model))
            .and_then(|o| match &o.kind {
                SessionConfigKind::Select(s) => Some(s.current_value.0.clone()),
                _ => None,
            })
        {
            shell::set_setting("siri_agy_modelo", &current);
        }
    }
    shell::set_setting(
        "siri_agy_thinking_levels",
        &thinking
            .iter()
            .map(|x| x.0.as_str())
            .collect::<Vec<_>>()
            .join("|"),
    );
    shell::set_setting(
        "siri_agy_thinking_names",
        &thinking
            .iter()
            .map(|x| x.1.as_str())
            .collect::<Vec<_>>()
            .join("|"),
    );
    if !thinking.iter().any(|x| x.0.eq_ignore_ascii_case("low"))
        && shell::setting("siri_agy_thinking", "") == "low"
    {
        if let Some(current) = options
            .iter()
            .find(|o| o.category == Some(SessionConfigOptionCategory::ThoughtLevel))
            .and_then(|o| match &o.kind {
                SessionConfigKind::Select(s) => Some(s.current_value.0.clone()),
                _ => None,
            })
        {
            shell::set_setting("siri_agy_thinking", &current);
        }
    }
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
                    .map(|v| {
                        let name = if category == SessionConfigOptionCategory::ThoughtLevel {
                            match v.value.0.to_ascii_lowercase().as_str() {
                                "low" => tr("Baixo"),
                                "medium" => tr("Médio"),
                                "high" => tr("Alto"),
                                "xhigh" => tr("Muito alto"),
                                _ => v.name,
                            }
                        } else {
                            v.name
                        };
                        (v.value.0.to_string(), name)
                    })
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        })
        .flatten()
        .collect()
}

async fn configure_session(
    session: &ActiveSession<'_, Agent>,
    options: &[SessionConfigOption],
    modes: Option<&SessionModeState>,
) -> std::result::Result<(), agent_client_protocol::Error> {
    let connection = session.connection();
    let session_id = session.session_id().clone();
    if shell::setting("siri_agy_thinking_migrated", "") != "1" {
        if shell::setting("siri_agy_thinking", "") == "medium" {
            shell::set_setting("siri_agy_thinking", "low");
        }
        shell::set_setting("siri_agy_thinking_migrated", "1");
    }
    let wanted_model = shell::setting("siri_agy_modelo", "");
    for o in options {
        if o.category == Some(SessionConfigOptionCategory::Model) {
            let SessionConfigKind::Select(s) = &o.kind else {
                continue;
            };
            let choices = select_values(&s.options);
            let preferred = choices.iter().find(|v| v.value.0.as_ref() == wanted_model);
            if let Some(v) = preferred {
                if v.value != s.current_value {
                    connection
                        .send_request(SetSessionConfigOptionRequest::new(
                            session_id.clone(),
                            o.id.clone(),
                            SessionConfigOptionValue::value_id(v.value.clone()),
                        ))
                        .block_task()
                        .await?;
                }
            } else {
                // The account/runtime no longer advertises the stored choice; use and show its actual default.
                shell::set_setting("siri_agy_modelo", &s.current_value.0);
            }
        } else if o.category == Some(SessionConfigOptionCategory::ThoughtLevel) {
            let SessionConfigKind::Select(s) = &o.kind else {
                continue;
            };
            let wanted = shell::setting("siri_agy_thinking", "low");
            let choices = select_values(&s.options);
            if let Some(v) = choices
                .iter()
                .find(|v| v.value.0.eq_ignore_ascii_case(&wanted))
            {
                if v.value != s.current_value {
                    connection
                        .send_request(SetSessionConfigOptionRequest::new(
                            session_id.clone(),
                            o.id.clone(),
                            SessionConfigOptionValue::value_id(v.value.clone()),
                        ))
                        .block_task()
                        .await?;
                }
            } else {
                shell::set_setting("siri_agy_thinking", &s.current_value.0);
            }
        }
    }
    if let Some(modes) = modes {
        let agent_mode = shell::setting("ilha_ia_agente", "0") == "1";
        // Agent Mode can access desktop input through WacOS MCP. Keep ACP's
        // review mode so every tool request reaches the user's approval dialog.
        let fallback = "default";
        let configured = shell::setting("siri_agy_mode", "");
        let desired = if agent_mode && configured.eq_ignore_ascii_case("auto") {
            "default".to_string()
        } else if configured.is_empty() {
            fallback.to_string()
        } else {
            configured.clone()
        };
        let selected = modes
            .available_modes
            .iter()
            .find(|m| {
                m.id.0.eq_ignore_ascii_case(&desired) && modo_seguro(&m.id.0, agent_mode)
            })
            .or_else(|| {
                modes
                    .available_modes
                    .iter()
                    .find(|m| {
                        m.id.0.eq_ignore_ascii_case("default")
                            && modo_seguro(&m.id.0, agent_mode)
                    })
            })
            .or_else(|| {
                modes
                    .available_modes
                    .iter()
                    .find(|m| {
                        m.id == modes.current_mode_id && modo_seguro(&m.id.0, agent_mode)
                    })
            })
            .or_else(|| {
                agent_mode.then(|| {
                    modes
                        .available_modes
                        .iter()
                        .find(|m| modo_seguro(&m.id.0, true))
                })
                .flatten()
            });
        if agent_mode && selected.is_none() {
            return Err(agent_client_protocol::Error::internal_error()
                .data("Antigravity did not offer a review mode; desktop tools were not run."));
        }
        if let Some(mode) = selected {
            if mode.id != modes.current_mode_id {
                connection
                    .send_request(SetSessionModeRequest::new(session_id, mode.id.clone()))
                    .block_task()
                    .await?;
            }
            if !configured.is_empty() && mode.id.0.as_ref() != configured {
                shell::set_setting("siri_agy_mode", &mode.id.0);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod agent_mode_tests {
    use super::modo_seguro;

    #[test]
    fn agent_mode_never_selects_unattended_auto() {
        assert!(!modo_seguro("auto", true));
        assert!(!modo_seguro("AUTO", true));
        assert!(modo_seguro("default", true));
        assert!(modo_seguro("plan", true));
        assert!(modo_seguro("auto", false));
    }
}

async fn prompt_session(
    mut session: ActiveSession<'_, Agent>,
    options: Vec<SessionConfigOption>,
    modes: Option<SessionModeState>,
    prompt: String,
    num: i32,
    output: &std::sync::Arc<Mutex<String>>,
) -> std::result::Result<String, agent_client_protocol::Error> {
    let id = session.session_id().clone();
    let connection = session.connection().clone();
    configure_session(&session, &options, modes.as_ref()).await?;
    session.send_prompt(prompt)?;
    loop {
        let update = session.read_update().fuse();
        let tick = async_io::Timer::after(Duration::from_millis(60)).fuse();
        futures::pin_mut!(update, tick);
        match futures::future::select(update, tick).await {
            futures::future::Either::Left((item, _)) => match item? {
                SessionMessage::Message(dispatch) => {
                    MatchDispatch::new(dispatch.into_raw())
                        .if_notification(async |notif: SessionNotification| match notif.update {
                            SessionUpdate::AgentMessageChunk(chunk) => {
                                if let ContentBlock::Text(text) = chunk.content {
                                    let partial = {
                                        let mut output = output.lock().unwrap();
                                        output.push_str(&text.text);
                                        output.clone()
                                    };
                                    crate::ilha::antigravity_stream_delta(
                                        num,
                                        partial,
                                        Some(String::new()),
                                    );
                                }
                                Ok(())
                            }
                            SessionUpdate::ToolCall(call) => {
                                let partial = output.lock().unwrap().clone();
                                crate::ilha::antigravity_stream_delta(
                                    num,
                                    partial,
                                    Some(call.title),
                                );
                                Ok(())
                            }
                            SessionUpdate::ToolCallUpdate(call) => {
                                if let Some(title) = call.fields.title {
                                    let partial = output.lock().unwrap().clone();
                                    crate::ilha::antigravity_stream_delta(
                                        num,
                                        partial,
                                        Some(title),
                                    );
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
                if NUM.load(Ordering::SeqCst) != num {
                    let _ = connection.send_notification(CancelNotification::new(id.clone()));
                    break;
                }
            }
        }
    }
    Ok(id.0.to_string())
}

async fn new_turn(
    connection: &ConnectionTo<Agent>,
    cwd: &Path,
    mcp_servers: Vec<McpServer>,
    prompt: String,
    num: i32,
    output: &std::sync::Arc<Mutex<String>>,
) -> std::result::Result<String, agent_client_protocol::Error> {
    connection
        .build_session_from(NewSessionRequest::new(cwd).mcp_servers(mcp_servers))
        .block_task()
        .run_until(
            async |SessionSetup {
                       session, response, ..
                   }: SessionSetup<'_, Agent, NewSessionResponse>| {
                let options = response.config_options.unwrap_or_default();
                let modelos = model_values(&options);
                let thinking = values_for(&options, SessionConfigOptionCategory::ThoughtLevel);
                guarda_opcoes(&options, &modelos, &thinking);
                *AGY_MODELOS.lock().unwrap() = modelos;
                *AGY_THINKING.lock().unwrap() = thinking;
                *AGY_MODES.lock().unwrap() = response
                    .modes
                    .as_ref()
                    .map(|m| {
                        m.available_modes
                            .iter()
                            .map(|v| (v.id.0.to_string(), localiza_modo(&v.id.0, &v.name)))
                            .collect()
                    })
                    .unwrap_or_default();
                prompt_session(session, options, response.modes, prompt, num, output).await
            },
        )
        .await
}

async fn resume_turn(
    connection: &ConnectionTo<Agent>,
    session_id: String,
    cwd: &Path,
    mcp_servers: Vec<McpServer>,
    prompt: String,
    num: i32,
    output: &std::sync::Arc<Mutex<String>>,
) -> std::result::Result<String, agent_client_protocol::Error> {
    let SessionSetup {
        session, response, ..
    } = connection
        .resume_session_from(ResumeSessionRequest::new(session_id, cwd).mcp_servers(mcp_servers))
        .block_task()
        .start_session()
        .await?;
    let options = response.config_options.unwrap_or_default();
    let modelos = model_values(&options);
    let thinking = values_for(&options, SessionConfigOptionCategory::ThoughtLevel);
    guarda_opcoes(&options, &modelos, &thinking);
    *AGY_MODELOS.lock().unwrap() = modelos;
    *AGY_THINKING.lock().unwrap() = thinking;
    *AGY_MODES.lock().unwrap() = response
        .modes
        .as_ref()
        .map(|m| {
            m.available_modes
                .iter()
                .map(|v| (v.id.0.to_string(), localiza_modo(&v.id.0, &v.name)))
                .collect()
        })
        .unwrap_or_default();
    prompt_session(session, options, response.modes, prompt, num, output).await
}

fn pergunta_antigravity(q: &str, num: i32, proprio: Option<&str>) -> (String, bool) {
    let Some(exe) = acha_antigravity() else {
        return (
            tr("Antigravity CLI (agy) não foi encontrado neste PC."),
            true,
        );
    };
    let conversation = if proprio.is_some() {
        crate::ilha::antigravity_conversation_id()
    } else {
        "siri".to_string()
    };
    let agent_mode = shell::setting("ilha_ia_agente", "0") == "1" && proprio.is_some();
    let cwd = crate::siri::workspace_for_conversation(&conversation);
    let approval_file = cwd.join(".agents").join("desktop-approval.json");
    let _ = std::fs::remove_file(&approval_file);
    // Attach the local desktop server to the ACP session only in Agent Mode.
    // ACP does not reliably import workspace mcp_config.json for an external CLI.
    let _ = crate::siri_desktop_mcp::remove_workspace_entry(&cwd);
    let mcp_servers = if agent_mode {
        crate::siri_desktop_mcp::acp_server(&approval_file)
            .into_iter()
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let desktop_ready = agent_mode && !mcp_servers.is_empty();
    let prompt = match proprio {
        Some(s) if agent_mode && desktop_ready => format!(
            "{s}\n\nYou are running on the user's Windows PC in Agent Mode. Use Antigravity's native tools and the eagerly exposed WacOS MCP tools when relevant: `mcp_wacos_agent_desktop_wacos_windows_list`, `mcp_wacos_agent_desktop_wacos_window_activate`, `mcp_wacos_agent_desktop_wacos_screen_capture`, `mcp_wacos_agent_desktop_wacos_ui_inspect`, `mcp_wacos_agent_desktop_wacos_ui_invoke`, `mcp_wacos_agent_desktop_wacos_screen_click`, and `mcp_wacos_agent_desktop_wacos_type_text`. Check available tool declarations and call the matching tool; do not say the tools are disconnected without checking. For a single requested action, perform it now and report only after checking its result. For a request with multiple steps, complete them in order during this same turn: call a tool, wait for its result, then call the next tool. Do not defer remaining steps until after your final reply, and do not claim tools only run after you reply. For app control, first list windows; use window_activate to bring the requested app to the foreground, then inspect its controls or take one screenshot if needed. Read each result before deciding the next action. For pointer/typing actions, capture a fresh screenshot immediately beforehand and pass its snapshot_id; the tool may reject the action if focus changed, the user interacted, or a full-screen app is active. Prefer UI Automation invoke over coordinate clicks. Never repeatedly capture the screen or claim an action succeeded without a successful tool result. Never switch away from or operate over a full-screen game or presentation. Before destructive or hard-to-undo actions, ask the user to confirm. Never enter passwords. Keep the final response brief and in the user's language.\n\n{q}"
        ),
        Some(s) if agent_mode => format!(
            "{s}\n\nYou are running on the user's Windows PC in Agent Mode. Use Antigravity's native tools to complete the request. WacOS desktop tools could not be registered, so do not claim you can inspect/click/type in desktop apps unless another native tool actually provides it. Before destructive or hard-to-undo actions, ask the user to confirm. Never enter passwords. Keep the final response brief and in the user's language.\n\n{q}"
        ),
        Some(s) => {
            format!("{s}\n\nDo not run tools or modify files. Answer the user normally.\n\n{q}")
        }
        None => format!(
            "Answer briefly and clearly in the same language as the question. Do not run tools or modify files.\n\n{q}"
        ),
    };
    let old = AGY_SESSION
        .lock()
        .unwrap()
        .iter()
        .find(|(id, _, _, _)| id == &conversation)
        .map(|(_, session, folder, mode)| (session.clone(), folder.clone(), *mode))
        .filter(|(_, folder, mode)| folder == &cwd.to_string_lossy() && *mode == agent_mode);
    let agent = AcpAgent::new(AcpAgentConfig::new(exe).arg("acp"));
    let output = std::sync::Arc::new(Mutex::new(String::new()));
    let out = output.clone();
    let cwd2 = cwd.clone();
    let approval_file = cwd.join(".agents").join("desktop-approval.json");
    let result = async_io::block_on(
        Client
            .v1()
            .on_receive_request(
                async move |_request: RequestPermissionRequest, responder, _cx| {
                    use comum::windows::Win32::UI::WindowsAndMessaging::{
                        GetForegroundWindow, IDYES, MB_ICONWARNING, MB_SETFOREGROUND, MB_TOPMOST,
                        MB_YESNO, MessageBoxW,
                    };
                    let allow = _request
                        .options
                        .iter()
                        .find(|o| o.kind == PermissionOptionKind::AllowOnce);
                    let reject = _request
                        .options
                        .iter()
                        .find(|o| o.kind == PermissionOptionKind::RejectOnce);
                    let raw = _request
                        .tool_call
                        .fields
                        .raw_input
                        .as_ref()
                        .map(ToString::to_string)
                        .unwrap_or_default();
                    let snapshot_id = serde_json::from_str::<serde_json::Value>(&raw)
                        .ok()
                        .and_then(|v| v.get("snapshot_id").and_then(|s| s.as_str()).map(str::to_owned));
                    let details = if raw.chars().count() > 1800 {
                        format!("{}…", raw.chars().take(1800).collect::<String>())
                    } else {
                        raw
                    };
                    let tool_title = _request
                        .tool_call
                        .fields
                        .title
                        .clone()
                        .unwrap_or_else(|| tr("Araç çağrısı"));
                    if crate::siri_desktop_mcp::fullscreen_permission_deny() {
                        let option = reject;
                        let outcome = option
                            .map(|o| {
                                RequestPermissionOutcome::Selected(SelectedPermissionOutcome::new(
                                    o.option_id.clone(),
                                ))
                            })
                            .unwrap_or(RequestPermissionOutcome::Cancelled);
                        return responder.respond(RequestPermissionResponse::new(outcome));
                    }
                    let message = format!(
                        "{}\n\n{}\n{}\n\n{}",
                        tr("O Antigravity quer executar esta ação:"),
                        tool_title,
                        details,
                        tr("Permitir uma vez?")
                    );
                    let title = tr("Permissão do Antigravity");
                    let foreground_before = unsafe { GetForegroundWindow().0 as isize };
                    let clicked = unsafe {
                        MessageBoxW(
                            HWND::default(),
                            pc(&wz(&message)),
                            pc(&wz(&title)),
                            MB_YESNO | MB_ICONWARNING | MB_TOPMOST | MB_SETFOREGROUND,
                        )
                    };
                    if clicked == IDYES {
                        if let Some(snapshot_id) = snapshot_id {
                            let _ = crate::siri_desktop_mcp::record_user_approval(
                                &approval_file,
                                &snapshot_id,
                                foreground_before,
                            );
                        }
                    }
                    let selected = if clicked == IDYES { allow } else { reject };
                    let outcome = if let Some(option) = selected {
                        RequestPermissionOutcome::Selected(SelectedPermissionOutcome::new(
                            option.option_id.clone(),
                        ))
                    } else {
                        RequestPermissionOutcome::Cancelled
                    };
                    responder.respond(RequestPermissionResponse::new(outcome))
                },
                agent_client_protocol::on_receive_request!(),
            )
            .connect_with(agent, async move |connection: ConnectionTo<Agent>| {
                connection
                    .send_request(InitializeRequest::new(ProtocolVersion::V1))
                    .block_task()
                    .await?;
                let session = if let Some((id, _, _)) = old {
                    match resume_turn(
                        &connection,
                        id,
                        &cwd2,
                        mcp_servers.clone(),
                        prompt.clone(),
                        num,
                        &out,
                    )
                    .await
                    {
                        Ok(id) => Ok(id),
                        Err(_) => {
                            new_turn(&connection, &cwd2, mcp_servers, prompt, num, &out).await
                        }
                    }
                } else {
                    new_turn(&connection, &cwd2, mcp_servers, prompt, num, &out).await
                }?;
                let mut sessions = AGY_SESSION.lock().unwrap();
                sessions.retain(|(id, _, _, _)| id != &conversation);
                sessions.push((
                    conversation,
                    session,
                    cwd2.to_string_lossy().into_owned(),
                    agent_mode,
                ));
                while sessions.len() > 50 {
                    sessions.remove(0);
                }
                Ok::<(), agent_client_protocol::Error>(())
            }),
    );
    if let Err(e) = result {
        return (format!("{}: {e}", tr("O Antigravity não respondeu")), true);
    }
    if NUM.load(Ordering::SeqCst) != num {
        return (String::new(), true);
    }
    let text = output.lock().unwrap().trim().to_string();
    if text.is_empty() {
        return (
            tr("O Antigravity terminou sem uma resposta de texto."),
            true,
        );
    }
    (limpa(&text), false)
}
