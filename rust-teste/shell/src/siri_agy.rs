// ACP lives in WacOSAgentHost.exe; the shell only exchanges bounded JSONL events.
use comum::windows::Win32::System::JobObjects::*;
use comum::windows::Win32::System::Threading::GetCurrentProcessId;
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::mpsc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

static AGY_SESSION: Mutex<Vec<(String, String, String, bool)>> = Mutex::new(Vec::new());
static AGY_MODELOS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
static AGY_THINKING: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
static AGY_MODES: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
static AGY_MODELOS_BUSCANDO: AtomicBool = AtomicBool::new(false);

struct ProcessJob(HANDLE);
impl ProcessJob {
    fn attach(child: &std::process::Child) -> std::result::Result<Self, String> {
        use std::os::windows::io::AsRawHandle;
        unsafe {
            let job = CreateJobObjectW(None, PCWSTR::null()).map_err(|e| e.to_string())?;
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                &limits as *const _ as *const std::ffi::c_void,
                std::mem::size_of_val(&limits) as u32,
            )
            .is_err()
                || AssignProcessToJobObject(job, HANDLE(child.as_raw_handle())).is_err()
            {
                let _ = CloseHandle(job);
                return Err("Could not supervise the Antigravity process tree.".into());
            }
            Ok(Self(job))
        }
    }
}
impl Drop for ProcessJob {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn antigravity_host() -> Option<PathBuf> {
    let mut p = std::env::current_exe().ok()?;
    p.set_file_name("WacOSAgentHost.exe");
    p.is_file().then_some(p)
}

fn desktop_mcp() -> Option<PathBuf> {
    let p = std::env::current_exe().ok()?.parent()?.join("WacOSDesktopMcp.exe");
    p.is_file().then_some(p)
}

fn parse_options(v: &Value, key: &str) -> Vec<(String, String)> {
    v.get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|x| {
            let a = x.get(0)?.as_str()?;
            let b = x.get(1).and_then(Value::as_str).unwrap_or(a);
            (!is_orchestrator(a, b)).then(|| (a.to_owned(), b.to_owned()))
        })
        .collect()
}

fn is_orchestrator(id: &str, name: &str) -> bool {
    id.eq_ignore_ascii_case("orchestrator") || name.eq_ignore_ascii_case("orchestrator")
}

fn save_options(event: &Value) {
    let models = parse_options(event, "models");
    let thinking = parse_options(event, "thinking");
    let modes: Vec<_> = event.get("modes").and_then(Value::as_array).into_iter().flatten().filter_map(|x| Some((x.get(0)?.as_str()?.to_owned(), x.get(1)?.as_str()?.to_owned()))).collect();
    if !models.is_empty() {
        shell::set_setting("siri_agy_modelos", &models.iter().map(|x| x.0.as_str()).collect::<Vec<_>>().join("|"));
        shell::set_setting("siri_agy_model_names", &models.iter().map(|x| x.1.as_str()).collect::<Vec<_>>().join("|"));
        let current = shell::setting("siri_agy_modelo", "");
        if !models.iter().any(|x| x.0 == current) {
            shell::set_setting("siri_agy_modelo", &models[0].0);
        }
        *AGY_MODELOS.lock().unwrap() = models;
    }
    if !thinking.is_empty() {
        shell::set_setting("siri_agy_thinking_levels", &thinking.iter().map(|x| x.0.as_str()).collect::<Vec<_>>().join("|"));
        shell::set_setting("siri_agy_thinking_names", &thinking.iter().map(|x| x.1.as_str()).collect::<Vec<_>>().join("|"));
        *AGY_THINKING.lock().unwrap() = thinking;
    }
    if !modes.is_empty() {
        shell::set_setting("siri_agy_modes", &modes.iter().map(|x| x.0.as_str()).collect::<Vec<_>>().join("|"));
        shell::set_setting("siri_agy_mode_names", &modes.iter().map(|x| x.1.as_str()).collect::<Vec<_>>().join("|"));
        *AGY_MODES.lock().unwrap() = modes;
    }
}

fn localiza_pensamento(id: &str) -> String {
    match id.to_ascii_lowercase().as_str() {
        "low" => tr("Baixo"),
        "medium" => tr("Médio"),
        "high" => tr("Alto"),
        "xhigh" => tr("Muito alto"),
        _ => id.to_owned(),
    }
}

pub fn antigravity_modelos() -> Vec<(String, String)> {
    let cached = AGY_MODELOS.lock().unwrap().clone();
    if !cached.is_empty() {
        return cached;
    }
    load_saved("siri_agy_modelos", "siri_agy_model_names")
}

pub fn antigravity_thinking() -> Vec<(String, String)> {
    let cached = AGY_THINKING.lock().unwrap().clone();
    let options = if cached.is_empty() {
        load_saved("siri_agy_thinking_levels", "siri_agy_thinking_names")
    } else {
        cached
    };
    options
        .into_iter()
        .map(|(id, name)| {
            let label = match id.to_ascii_lowercase().as_str() {
                "low" => tr("Baixo"),
                "medium" => tr("Médio"),
                "high" => tr("Alto"),
                "xhigh" => tr("Muito alto"),
                _ => name,
            };
            (id, label)
        })
        .collect()
}

pub fn antigravity_modes() -> Vec<(String, String)> {
    let cached = AGY_MODES.lock().unwrap().clone();
    let modes = if cached.is_empty() { load_saved("siri_agy_modes", "siri_agy_mode_names") } else { cached };
    modes
        .into_iter()
        .filter(|(id, name)| !is_plan(id, name))
        .map(|(id, name)| {
            let label = match id.to_ascii_lowercase().as_str() {
                "default" | "review" => tr("Revisão"),
                "auto" => tr("Automático"),
                "accept-edits" => tr("Aceitar edições"),
                _ => name,
            };
            (id, label)
        })
        .collect()
}

fn is_plan(id: &str, name: &str) -> bool {
    [id, name].into_iter().any(|s| {
        s.split(|c: char| !c.is_ascii_alphanumeric())
            .any(|token| token.eq_ignore_ascii_case("plan"))
    })
}

fn load_saved(ids_key: &str, names_key: &str) -> Vec<(String, String)> {
    let ids = shell::setting(ids_key, "");
    let names = shell::setting(names_key, "");
    let names: Vec<_> = names.split('|').collect();
    ids.split('|').filter(|id| !id.is_empty()).enumerate().map(|(i, id)| (id.to_owned(), names.get(i).filter(|n| !n.is_empty()).copied().unwrap_or(id).to_owned())).filter(|(id, name)| !is_orchestrator(id, name)).collect()
}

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
    let Some(agy) = crate::siri::acha_antigravity() else {
        AGY_MODELOS_BUSCANDO.store(false, AtomicOrdering::SeqCst);
        return;
    };
    std::thread::spawn(move || {
        let req = request_json(
            agy.into(),
            crate::siri::workspace_for_conversation("antigravity-model-picker"),
            None,
            false,
            true,
            None,
            String::new(),
        );
        if let Ok(events) = host_events(req, 0, 30) {
            if let Some(e) = events.iter().find(|e| e.get("kind").and_then(Value::as_str) == Some("options")) {
                save_options(e);
            }
            crate::ilha::antigravity_modelos_atualizados();
        }
        AGY_MODELOS_BUSCANDO.store(false, AtomicOrdering::SeqCst);
    });
}

fn request_json(agy: PathBuf, cwd: PathBuf, prompt: Option<String>, agent_mode: bool, refresh: bool, session: Option<String>, approval_file: String) -> Value {
    let desktop_mcp_exe = desktop_mcp().unwrap_or_default();
    let ready_file = cwd.join(".agents").join("desktop-mcp-ready");
    json!({
        "kind": if refresh { "refresh" } else { "request" }, "agy": agy, "cwd": cwd,
        "prompt": prompt, "model": shell::setting("siri_agy_modelo", ""),
        "thinking": shell::setting("siri_agy_thinking", ""),
        "mode": if agent_mode { shell::setting("siri_agy_mode", "default") } else { "default".to_owned() },
        "session_id": session, "agent_mode": agent_mode,
        "auto_mode": !refresh && agent_mode && shell::setting("siri_agy_mode", "default").eq_ignore_ascii_case("auto"),
        "refresh": refresh,
        "desktop_mcp_exe": desktop_mcp_exe, "approval_file": approval_file,
        "shell_pid": std::process::id(),
        "ready_file": ready_file,
        "permission_title": tr("Permissão do Antigravity"),
        "permission_label": tr("O Antigravity quer executar esta ação:"),
        "permission_question": tr("Permitir uma vez?"),
    })
}

fn host_events(request: Value, num: i32, timeout_minutes: u64) -> std::result::Result<Vec<Value>, String> {
    use std::os::windows::process::CommandExt;
    let host = antigravity_host().ok_or_else(|| tr("O auxiliar ACP do Antigravity não foi encontrado."))?;
    let cwd = request.get("cwd").and_then(Value::as_str).map(PathBuf::from).ok_or("Invalid AGY workspace")?;
    std::fs::create_dir_all(&cwd).map_err(|e| e.to_string())?;
    let mut child = std::process::Command::new(host).current_dir(cwd).creation_flags(0x0800_0000).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().map_err(|e| e.to_string())?;
    let job = match ProcessJob::attach(&child) {
        Ok(j) => j,
        Err(e) => {
            let _ = child.kill();
            return Err(e);
        }
    };
    let mut input = child.stdin.take().ok_or("AGY host input unavailable")?;
    let output = child.stdout.take().ok_or("AGY host output unavailable")?;
    serde_json::to_writer(&mut input, &request).map_err(|e| e.to_string())?;
    input.write_all(b"\n").and_then(|_| input.flush()).map_err(|e| e.to_string())?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::BufReader::new(output).lines().flatten() {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let started = now_ms();
    let mut events = Vec::new();
    let mut done = false;
    while !done {
        if num != 0 && crate::siri::NUM.load(AtomicOrdering::SeqCst) != num {
            break;
        }
        if now_ms().saturating_sub(started) > timeout_minutes * 60_000 {
            break;
        }
        match rx.recv_timeout(Duration::from_millis(60)) {
            Ok(line) => {
                let Ok(event) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                match event.get("kind").and_then(Value::as_str).unwrap_or("") {
                    "delta" => {
                        if let Some(text) = event.get("text").and_then(Value::as_str) {
                            let mut all = events.iter().filter_map(|e: &Value| e.get("_text").and_then(Value::as_str)).collect::<String>();
                            all.push_str(text);
                            crate::ilha::antigravity_stream_delta(num, all, event.get("activity").and_then(Value::as_str).map(str::to_owned));
                            events.push(json!({"_text":text}));
                        } else {
                            let partial = events.iter().filter_map(|e: &Value| e.get("_text").and_then(Value::as_str)).collect::<String>();
                            crate::ilha::antigravity_stream_delta(num, partial, event.get("activity").and_then(Value::as_str).map(str::to_owned));
                        }
                    }
                    "options" => save_options(&event),
                    "mode_fallback" => {
                        let selected = event.get("selected").and_then(Value::as_str).unwrap_or("ACP default");
                        events.push(json!({"_warning":format!("Antigravity Auto was unavailable for this turn; continued with {selected}.")}));
                    }
                    "selected" => {
                        if let (Some(k), Some(v)) = (event.get("key").and_then(Value::as_str), event.get("value").and_then(Value::as_str)) {
                            let key = match k {
                                "model" => "siri_agy_modelo",
                                "thinking" => "siri_agy_thinking",
                                "mode" => "siri_agy_mode",
                                _ => "",
                            };
                            let persist = event.get("persist").and_then(Value::as_bool).unwrap_or(true);
                            if !key.is_empty() && (k != "mode" || persist) {
                                shell::set_setting(key, v);
                            }
                        }
                    }
                    "session" if request.get("refresh").and_then(Value::as_bool) != Some(true) => {
                        if let Some(id) = event.get("session_id").and_then(Value::as_str) {
                            let conv = crate::ilha::antigravity_conversation_id();
                            let folder = request.get("cwd").and_then(Value::as_str).unwrap_or("").to_owned();
                            let agent = request.get("agent_mode").and_then(Value::as_bool).unwrap_or(false);
                            let mut sessions = AGY_SESSION.lock().unwrap();
                            sessions.retain(|(k, _, _, _)| k != &conv);
                            sessions.push((conv, id.to_owned(), folder, agent));
                            if sessions.len() > 50 {
                                sessions.remove(0);
                            }
                        }
                    }
                    "permission" => {
                        let id = event.get("id").and_then(Value::as_u64).unwrap_or(0);
                        let snapshot = event.get("snapshot_id").and_then(Value::as_str).unwrap_or("");
                        let (allow, foreground) = request_approval(&event);
                        if allow && !snapshot.is_empty() {
                            let _ = record_user_approval(Path::new(event.get("approval_file").and_then(Value::as_str).unwrap_or("")), snapshot, foreground);
                        }
                        let reply = json!({"kind":"permission_result","id":id,"allow":allow});
                        serde_json::to_writer(&mut input, &reply).map_err(|e| e.to_string())?;
                        input.write_all(b"\n").and_then(|_| input.flush()).map_err(|e| e.to_string())?;
                    }
                    "error" | "mcp_error" => {
                        let message = event.get("message").and_then(Value::as_str).unwrap_or("AGY error");
                        events.push(json!({"_error":message}));
                    }
                    "done" => done = true,
                    _ => {}
                }
                if event.get("kind").and_then(Value::as_str) == Some("options") {
                    events.push(event);
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                done = true;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if matches!(child.try_wait(), Ok(Some(_))) {
                    done = true;
                }
            }
        }
    }
    drop(job);
    let _ = child.kill();
    let _ = child.wait();
    if let Some(p) = request.get("ready_file").and_then(Value::as_str) {
        let _ = std::fs::remove_file(p);
    }
    Ok(events)
}

fn request_approval(event: &Value) -> (bool, isize) {
    unsafe {
        if fullscreen_permission_deny() {
            return (false, GetForegroundWindow().0 as isize);
        }
        let foreground = GetForegroundWindow().0 as isize;
        let title = event.get("dialog_title").and_then(Value::as_str).unwrap_or("Antigravity permission");
        let label = event.get("allow_label").and_then(Value::as_str).unwrap_or("Antigravity requests permission:");
        let question = event.get("question").and_then(Value::as_str).unwrap_or("Allow once?");
        let tool = event.get("title").and_then(Value::as_str).unwrap_or("Tool request");
        let details = event.get("details").and_then(Value::as_str).unwrap_or("");
        let message = format!("{label}\n\n{tool}\n{details}\n\n{question}");
        let yes = MessageBoxW(
            HWND::default(),
            pc(&wz(&message)),
            pc(&wz(title)),
            MB_YESNO | MB_ICONWARNING | MB_TOPMOST | MB_SETFOREGROUND,
        ) == IDYES;
        (yes, foreground)
    }
}

fn now_ms() -> u64 {
    unsafe { comum::windows::Win32::System::SystemInformation::GetTickCount64() }
}

unsafe fn monitor_rect(h: HWND) -> Option<RECT> {
    let monitor = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
    if monitor.0.is_null() {
        return None;
    }
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    GetMonitorInfoW(monitor, &mut info).as_bool().then_some(info.rcMonitor)
}
unsafe fn last_input() -> Option<u32> {
    let mut info = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, ..Default::default() };
    GetLastInputInfo(&mut info).as_bool().then_some(info.dwTime)
}
fn fullscreen_permission_deny() -> bool {
    unsafe {
        let foreground = GetForegroundWindow();
        if wacos_shell_window(foreground) {
            return false;
        }
        let Some(mon) = monitor_rect(foreground) else {
            return false;
        };
        let mut r = RECT::default();
        GetWindowRect(foreground, &mut r).is_err() || (r.left <= mon.left && r.top <= mon.top && r.right >= mon.right && r.bottom >= mon.bottom)
    }
}
unsafe fn wacos_shell_window(h: HWND) -> bool {
    let mut pid = 0;
    GetWindowThreadProcessId(h, Some(&mut pid));
    pid != 0 && pid == GetCurrentProcessId()
}
fn record_user_approval(path: &Path, snapshot: &str, foreground: isize) -> bool {
    if snapshot.is_empty() || snapshot.len() > 128 {
        return false;
    }
    unsafe {
        if GetForegroundWindow().0 as isize != foreground || fullscreen_permission_deny() {
            return false;
        }
        let Some(tick) = last_input() else {
            return false;
        };
        let value = json!({"snapshot_id":snapshot,"foreground":foreground,"input_tick":tick,"approved_at_ms":SystemTime::now().duration_since(UNIX_EPOCH).map(|d|d.as_millis()).unwrap_or_default()});
        let Some(parent) = path.parent() else {
            return false;
        };
        if std::fs::create_dir_all(parent).is_err() {
            return false;
        }
        let temp = path.with_extension("tmp");
        if std::fs::write(&temp, value.to_string()).is_err() {
            return false;
        }
        if std::fs::rename(&temp, path).is_err() {
            let _ = std::fs::remove_file(path);
            std::fs::rename(temp, path).is_ok()
        } else {
            true
        }
    }
}

fn workspace() -> PathBuf {
    crate::siri::workspace_for_conversation("antigravity-model-picker")
}

fn pergunta_antigravity(q: &str, num: i32, proprio: Option<&str>) -> (String, bool) {
    let Some(agy) = crate::siri::acha_antigravity() else {
        return (tr("Antigravity CLI (agy) não foi encontrado neste PC."), true);
    };
    let conversation = if proprio.is_some() { crate::ilha::antigravity_conversation_id() } else { "siri".to_owned() };
    let agent_mode = shell::setting("ilha_ia_agente", "0") == "1" && proprio.is_some();
    let cwd = crate::siri::workspace_for_conversation(&conversation);
    let approval_file = cwd.join(".agents").join("desktop-approval.json");
    let _ = std::fs::remove_file(&approval_file);
    let old = AGY_SESSION.lock().unwrap().iter().find(|(id, _, _, _)| id == &conversation).map(|(_, s, w, m)| (s.clone(), w.clone(), *m)).filter(|(_, w, m)| w == &cwd.to_string_lossy() && *m == agent_mode).map(|x| x.0);
    let prompt = match proprio {
        Some(s) if agent_mode => {
            format!("{s}\n\nYou are running on the user's Windows PC in Agent Mode. Choose the execution timing and route for each action; do not route everything through MCP. WacOS @ commands run after you finish composing but before the answer is shown or spoken, so use them for a straightforward action whose result does not need inspection. For a command that should execute during your reasoning and return a result before you answer, call wacos_command (open, web, search, music_search) or wacos_media_control (play, pause, next, previous) in this same turn. Use the desktop MCP tools for live UI interaction, clicks or typing, tasks where a result determines the next step, and verification (for example, search for a specific song and start the exact match). For MCP workflows, perform each step in order, wait for its result, and finish before replying. Never duplicate an action through multiple routes or fall back to an @ command after a failed MCP call. Do not claim success without a successful command/tool result. If an app is closed and UI interaction is needed, launch it by its exact installed display name, then list windows and activate the matching window. Prefer UI Automation; take a fresh screenshot before coordinate input. Treat full-screen as active only when a desktop tool explicitly reports the safety refusal; do not infer it from the WacOS desktop/assistant overlay. Ask before destructive or hard-to-undo actions. Never enter passwords. Reply briefly in the user's language.\n\n{q}")
        }
        Some(s) => format!("{s}\n\nDo not run tools or modify files. Answer normally.\n\n{q}"),
        None => format!("Answer briefly and clearly in the same language as the question. Do not run tools or modify files.\n\n{q}"),
    };
    if agent_mode && desktop_mcp().is_none() {
        return (tr("WacOS desktop MCP helper was not found."), true);
    }
    let req = request_json(
        agy.into(),
        cwd.clone(),
        Some(prompt),
        agent_mode,
        false,
        old,
        approval_file.to_string_lossy().to_string(),
    );
    match host_events(req, num, if agent_mode { 10 } else { 3 }) {
        Ok(events) => {
            let error = events.iter().find_map(|e| e.get("_error").and_then(Value::as_str));
            if let Some(e) = error {
                return (format!("{}: {e}", tr("O Antigravity não respondeu")), true);
            }
            if num != NUM.load(Ordering::SeqCst) {
                return (String::new(), true);
            }
            let text = events.iter().filter_map(|e| e.get("_text").and_then(Value::as_str)).collect::<Vec<_>>().concat();
            if text.trim().is_empty() {
                return (tr("O Antigravity terminou sem uma resposta de texto."), true);
            }
            let answer = limpa(&text);
            if let Some(warning) = events.iter().find_map(|e| e.get("_warning").and_then(Value::as_str)) {
                (format!("{warning} {answer}"), false)
            } else {
                (answer, false)
            }
        }
        Err(e) => (format!("{}: {e}", tr("O Antigravity não respondeu")), true),
    }
}
