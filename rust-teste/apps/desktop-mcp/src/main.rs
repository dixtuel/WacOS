//! Provider-neutral, on-demand WacOS desktop tools exposed through local stdio MCP.
//! The selected local agent starts this process for an Agent Mode turn; it exits with stdin.
//! It never polls the screen and never keeps a capture session or D3D device alive.

use base64::Engine;
use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct3D::*;
use comum::windows::Win32::Graphics::Direct3D11::*;
use comum::windows::Win32::Graphics::Dxgi::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::Graphics::Imaging::*;
use comum::windows::Win32::System::Com::StructuredStorage::{CreateStreamOnHGlobal, GetHGlobalFromStream};
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::Memory::*;
use comum::windows::Win32::System::Registry::*;
use comum::windows::Media::Control::*;
use comum::windows::Win32::UI::Accessibility::*;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::Shell::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::sync::Mutex;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone)]
struct Ticket {
    id: String,
    foreground: isize,
    area: RECT,
    last_input: u32,
    captured_at: Instant,
}

static TICKET: Mutex<Option<Ticket>> = Mutex::new(None);
static LEGACY_PROTOCOL_VERSION: Mutex<Option<String>> = Mutex::new(None);

const CURRENT_PROTOCOL_VERSION: &str = "2026-07-28";
const HANDSHAKE_PROTOCOL_VERSIONS: &[&str] = &[
    "2024-11-05",
    "2025-03-26",
    "2025-06-18",
    "2025-11-25",
];

fn supported_protocol_versions() -> Value {
    json!([CURRENT_PROTOCOL_VERSION, "2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"])
}

fn negotiate_handshake_version(requested: &str) -> &'static str {
    HANDSHAKE_PROTOCOL_VERSIONS
        .iter()
        .copied()
        .find(|version| *version == requested)
        .unwrap_or("2025-11-25")
}

fn unsupported_protocol_version_error(id: Value, requested: &str) -> Value {
    json!({
        "jsonrpc":"2.0",
        "id":id,
        "error":{
            "code":-32022,
            "message":"Unsupported protocol version",
            "data":{"requested":requested,"supported":supported_protocol_versions()}
        }
    })
}

struct ComGuard(bool);
impl ComGuard {
    fn init(model: COINIT) -> Option<Self> {
        unsafe { CoInitializeEx(None, model).is_ok().then_some(Self(true)) }
    }
}
impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

unsafe fn uia_timeouts(uia: &IUIAutomation) {
    if let Ok(uia2) = uia.cast::<IUIAutomation2>() {
        let _ = uia2.SetConnectionTimeout(3000);
        let _ = uia2.SetTransactionTimeout(5000);
    }
}
pub fn run() {
    diagnostic("started");
    // MCP stdio reserves stdout for JSON-RPC. Diagnostics belong on stderr only.
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    for line in BufReader::new(stdin.lock()).lines() {
        let Ok(line) = line else { break };
        let Ok(req) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let method = req.get("method").and_then(Value::as_str).unwrap_or("");
        if method.starts_with("notifications/") {
            continue;
        }
        let Some(id) = req.get("id").cloned() else { continue };
        let tools_list = method == "tools/list";
        let version = request_protocol_version(&req);
        let modern = version.as_deref() == Some(CURRENT_PROTOCOL_VERSION);
        if method != "server/discover" && method != "initialize" {
            let Some(version) = version.as_deref() else {
                let error = json!({"jsonrpc":"2.0","id":id,"error":{"code":-32602,"message":"A protocol version is required"}});
                if write_json(&mut stdout, error).is_err() { break; }
                continue;
            };
            if version != CURRENT_PROTOCOL_VERSION && !HANDSHAKE_PROTOCOL_VERSIONS.contains(&version) {
                let error = unsupported_protocol_version_error(id, version);
                if write_json(&mut stdout, error).is_err() { break; }
                continue;
            }
        }
        let response = match method {
            "server/discover" => Some(json!({
                "jsonrpc":"2.0", "id":id.clone(),
                "result": {
                    "resultType":"complete",
                    "supportedVersions":supported_protocol_versions(),
                    "capabilities":{"tools":{}},
                    "_meta":{"io.modelcontextprotocol/serverInfo":server_info()},
                    "instructions":"Provides on-demand Windows desktop inspection, input, and allowlisted WacOS actions for the active local Agent Mode turn. Use wacos_command for a self-contained app/URL/search action that should happen now; use desktop inspection and input tools for state-dependent workflows. Capture a fresh frame before UI actions; actions over full-screen apps are refused."
                }
            })),
            "initialize" => {
                let Some(requested) = req.pointer("/params/protocolVersion").and_then(Value::as_str) else {
                    let _ = write_json(&mut stdout, json!({"jsonrpc":"2.0","id":id.clone(),"error":{"code":-32602,"message":"initialize requires params.protocolVersion"}}));
                    continue;
                };
                let selected = negotiate_handshake_version(requested);
                *LEGACY_PROTOCOL_VERSION.lock().unwrap() = Some(selected.to_owned());
                Some(json!({"jsonrpc":"2.0","id":id.clone(),"result":{"protocolVersion":selected,"capabilities":{"tools":{}},"serverInfo":server_info()}}))
            }
            "ping" => Some(json!({"jsonrpc":"2.0","id":id.clone(),"result":complete_result(json!({}), modern)})),
            "tools/list" => {
                diagnostic(&format!("tools/list count={}", tool_defs().len()));
                Some(json!({"jsonrpc":"2.0","id":id.clone(),"result":complete_result(json!({"tools":tool_defs()}), modern)}))
            }
            "tools/call" => {
                let name = req.pointer("/params/name").and_then(Value::as_str).unwrap_or("");
                let result = call_tool(name, req.pointer("/params/arguments").unwrap_or(&Value::Null));
                let status = if result.get("isError").and_then(Value::as_bool).unwrap_or(false) { "error" } else { "ok" };
                diagnostic(&format!("tool={name} status={status}"));
                Some(json!({"jsonrpc":"2.0", "id":id.clone(), "result":complete_result(result, modern)}))
            }
            _ => Some(json!({"jsonrpc":"2.0","id":id.clone(),"error":{"code":-32601,"message":"Method not found"}})),
        };
        if let Some(response) = response {
            if write_json(&mut stdout, response).is_err() {
                break;
            }
            if tools_list {
                if let Some(path) = std::env::var_os("WACOS_DESKTOP_MCP_READY_FILE") {
                    let path = std::path::PathBuf::from(path);
                    if let Some(parent) = path.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    diagnostic("initialized and ready");
                    let _ = std::fs::write(path, b"ready");
                }
            }
        }
    }
}

fn diagnostic(message: &str) {
    // Content-free diagnostics: never log arguments, screenshots, UI text, or results.
    eprintln!("wacos-desktop-mcp: {message}");
    let Some(path) = std::env::var_os("WACOS_DESKTOP_MCP_LOG_FILE") else { return };
    let path = std::path::PathBuf::from(path);
    if let Some(parent) = path.parent() { let _ = std::fs::create_dir_all(parent); }
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 64 * 1024) { let _ = std::fs::write(&path, b""); }
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let ts = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or_default();
        let _ = writeln!(file, "{ts} {message}");
    }
}

fn main() {
    run();
}

fn server_info() -> Value {
    json!({"name":"wacos-desktop-mcp","version":env!("CARGO_PKG_VERSION")})
}

fn request_protocol_version(req: &Value) -> Option<String> {
    req.pointer("/params/_meta/io.modelcontextprotocol~1protocolVersion")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| LEGACY_PROTOCOL_VERSION.lock().ok()?.clone())
}

fn complete_result(mut result: Value, modern: bool) -> Value {
    if modern {
        if let Some(object) = result.as_object_mut() {
            object.insert("resultType".into(), json!("complete"));
            object.insert("_meta".into(), json!({"io.modelcontextprotocol/serverInfo":server_info()}));
        }
    }
    result
}

fn write_json(out: &mut impl Write, v: Value) -> std::io::Result<()> {
    serde_json::to_writer(&mut *out, &v)?;
    out.write_all(b"\n")?;
    out.flush()
}

fn tool_defs() -> Vec<Value> {
    vec![
        json!({"name":"wacos_command","description":"Run one allowlisted WacOS @-style desktop command immediately in this Agent Mode turn. Supports open (exact installed app name), web (HTTP/HTTPS URL), search (Google query), and music_search (Spotify search, with YouTube Music fallback when Spotify is unavailable). It returns after Windows accepts the launch request; it does not claim that a page loaded or music started. Use desktop tools for follow-up interaction or verification.","inputSchema":{"type":"object","properties":{"command":{"type":"string","enum":["open","web","search","music_search"]},"argument":{"type":"string","minLength":1,"maxLength":512}},"required":["command","argument"],"additionalProperties":false}}),
        json!({"name":"wacos_media_control","description":"Immediately play, pause, or skip the current Windows media session in this Agent Mode turn. Set target=spotify to require a Spotify session; target=current uses Windows' current media session. Does not search for a track or select a playlist.","inputSchema":{"type":"object","properties":{"action":{"type":"string","enum":["play","pause","next","previous"]},"target":{"type":"string","enum":["current","spotify"]}},"required":["action"],"additionalProperties":false}}),
        json!({"name":"wacos_app_launch","description":"Launch one installed Windows app by its exact AppsFolder display name. Accepts an app name only, never a command or executable path. After launch, list windows and activate the matching app before interacting with it.","inputSchema":{"type":"object","properties":{"name":{"type":"string","minLength":1,"maxLength":128}},"required":["name"],"additionalProperties":false}}),
        json!({"name":"wacos_windows_list","description":"List visible Windows windows, including minimized windows. Read-only; does not focus or activate anything.","inputSchema":{"type":"object","properties":{},"additionalProperties":false}}),
        json!({"name":"wacos_window_activate","description":"Bring one uniquely matched visible application window to the foreground, restoring it if minimized. Call wacos_windows_list first and pass its exact title and pid when available. Refuses to switch away from a full-screen window and reports if Windows blocks foreground activation.","inputSchema":{"type":"object","properties":{"title":{"type":"string"},"pid":{"type":"integer"}},"required":["title"],"additionalProperties":false}}),
        json!({"name":"wacos_screen_capture","description":"Capture one still frame of the current monitor on demand. Does not focus windows or inject input. Returns a one-use snapshot id for a subsequent guarded action.","inputSchema":{"type":"object","properties":{},"additionalProperties":false}}),
        json!({"name":"wacos_ui_inspect","description":"Read the current foreground window's UI Automation controls. Read-only.","inputSchema":{"type":"object","properties":{},"additionalProperties":false}}),
        json!({"name":"wacos_ui_invoke","description":"Invoke one uniquely identified UI Automation control in the same foreground window observed by the latest screenshot. Use automation_id when available; otherwise use the exact accessible name. Refuses fullscreen windows and stale snapshots.","inputSchema":{"type":"object","properties":{"snapshot_id":{"type":"string"},"automation_id":{"type":"string"},"name":{"type":"string"}},"required":["snapshot_id"],"additionalProperties":false}}),
        json!({"name":"wacos_screen_click","description":"Click at screenshot-local pixel coordinates. Use button=right for a context click and click_count=2 for a double-click. Defaults to one left click. Requires a fresh snapshot; refuses fullscreen windows, focus changes, or any intervening user input.","inputSchema":{"type":"object","properties":{"snapshot_id":{"type":"string"},"x":{"type":"integer"},"y":{"type":"integer"},"button":{"type":"string","enum":["left","right"]},"click_count":{"type":"integer","minimum":1,"maximum":2}},"required":["snapshot_id","x","y"],"additionalProperties":false}}),
        json!({"name":"wacos_type_text","description":"Type up to 500 printable characters into the currently focused control. Control characters (including Enter, Tab, and other key commands) are rejected. Requires a fresh snapshot and refuses fullscreen windows, focus changes, or intervening user input.","inputSchema":{"type":"object","properties":{"snapshot_id":{"type":"string"},"text":{"type":"string"}},"required":["snapshot_id","text"],"additionalProperties":false}}),
    ]
}

fn text_result(s: impl Into<String>) -> Value {
    json!({"content":[{"type":"text","text":s.into()}]})
}

fn err(s: impl Into<String>) -> Value {
    json!({"content":[{"type":"text","text":s.into()}],"isError":true})
}

fn call_tool(name: &str, a: &Value) -> Value {
    match name {
        "wacos_command" => wacos_command(a),
        "wacos_media_control" => media_control(a),
        "wacos_app_launch" => app_launch(a),
        "wacos_windows_list" => windows_list(),
        "wacos_window_activate" => window_activate(a),
        "wacos_screen_capture" => screen_capture(),
        "wacos_ui_inspect" => ui_inspect(),
        "wacos_ui_invoke" => ui_invoke(a),
        "wacos_screen_click" => screen_click(a),
        "wacos_type_text" => type_text(a),
        _ => err(format!("Unknown WacOS desktop tool: {name}")),
    }
}

fn wacos_command(a: &Value) -> Value {
    let Some(command) = a.get("command").and_then(Value::as_str) else {
        return err("Choose one supported WacOS command.");
    };
    let Some(argument) = a.get("argument").and_then(Value::as_str).map(str::trim) else {
        return err("Provide the command argument.");
    };
    if argument.is_empty() || argument.chars().count() > 512 || argument.chars().any(char::is_control) {
        return err("The argument must contain 1–512 printable characters.");
    }
    match command {
        "open" => app_launch(&json!({"name":argument})),
        "web" => {
            if !valid_web_url(argument) { return err("Only absolute HTTP or HTTPS URLs can be opened."); }
            open_uri(argument, "Windows accepted the URL open request.")
        }
        "search" => {
            let url = format!("https://www.google.com/search?q={}", url_encode(argument));
            open_uri(&url, "Windows accepted the web search request.")
        }
        "music_search" => {
            let uri = format!("spotify:search:{}", url_encode(argument));
            if spotify_protocol_registered() {
                if let Ok(result) = open_uri_value(&uri) {
                    if result.0 as usize > 32 { return text_result("Windows accepted the Spotify search request; this opens results but does not start playback."); }
                }
            }
            let url = format!("https://music.youtube.com/search?q={}", url_encode(argument));
            open_uri(&url, "Spotify was unavailable, so Windows accepted a YouTube Music search request; this does not start playback.")
        }
        _ => err("Unsupported WacOS command."),
    }
}

fn valid_web_url(url: &str) -> bool {
    if url.len() > 2048 || url.chars().any(char::is_control) || url.chars().any(char::is_whitespace) || url.contains(['\\', '"', '<', '>']) {
        return false;
    }
    let Some(rest) = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")) else { return false; };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    !host.is_empty() && !host.starts_with('.') && !host.ends_with('.') && !host.contains('@')
}

fn url_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else if byte == b' ' {
            out.push('+');
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn open_uri_value(uri: &str) -> Result<HINSTANCE> {
    let target = HSTRING::from(uri);
    unsafe { Ok(ShellExecuteW(None, w!("open"), &target, None, None, SW_SHOWNORMAL)) }
}

fn open_uri(uri: &str, accepted: &str) -> Value {
    match open_uri_value(uri) {
        Ok(result) if result.0 as usize > 32 => text_result(accepted),
        _ => err("Windows could not open that target."),
    }
}

fn spotify_protocol_registered() -> bool {
    unsafe {
        let mut key = HKEY::default();
        let result = RegOpenKeyExW(HKEY_CLASSES_ROOT, w!("spotify"), 0, KEY_READ, &mut key);
        if result.is_ok() {
            let _ = RegCloseKey(key);
            true
        } else {
            false
        }
    }
}

fn media_control(a: &Value) -> Value {
    let Some(action) = a.get("action").and_then(Value::as_str) else {
        return err("Choose play, pause, next, or previous.");
    };
    let target = a.get("target").and_then(Value::as_str).unwrap_or("current");
    if !matches!(target, "current" | "spotify") { return err("target must be current or spotify."); }
    let Some(_com) = ComGuard::init(COINIT_MULTITHREADED) else {
        return err("Could not initialize Windows media controls.");
    };
    let manager = match GlobalSystemMediaTransportControlsSessionManager::RequestAsync().and_then(|op| op.get()) {
        Ok(value) => value,
        Err(_) => return err("Windows media controls are unavailable.")
    };
    let session = if target == "spotify" {
        manager.GetSessions().ok().and_then(|sessions| sessions.into_iter().find(|session| {
            session.SourceAppUserModelId().is_ok_and(|id| id.to_string().to_lowercase().contains("spotify"))
        }))
    } else {
        manager.GetCurrentSession().ok()
    };
    let Some(session) = session else {
        return err(if target == "spotify" { "No Spotify media session is available." } else { "No current Windows media session is available." });
    };
    let result = match action {
        "play" => session.TryPlayAsync().and_then(|op| op.get()),
        "pause" => session.TryPauseAsync().and_then(|op| op.get()),
        "next" => session.TrySkipNextAsync().and_then(|op| op.get()),
        "previous" => session.TrySkipPreviousAsync().and_then(|op| op.get()),
        _ => return err("Choose play, pause, next, or previous."),
    };
    match result {
        Ok(true) => text_result(format!("Windows accepted the {action} request for the {target} media session.")),
        Ok(false) => err(format!("The {target} media session declined the {action} request.")),
        Err(_) => err(format!("Windows could not send the {action} request to the {target} media session.")),
    }
}

fn app_launch(a: &Value) -> Value {
    let Some(query) = a.get("name").and_then(Value::as_str).map(str::trim) else {
        return err("Provide the exact installed app display name.");
    };
    if query.is_empty() || query.chars().count() > 128 || query.chars().any(char::is_control) {
        return err("App name must contain 1–128 printable characters.");
    }
    let Some(_com) = ComGuard::init(COINIT_APARTMENTTHREADED) else {
        return err("Could not initialize Windows Shell for app launch.");
    };
    unsafe {
        let folder: IShellItem = match SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None) {
            Ok(v) => v,
            Err(_) => return err("Could not enumerate installed Start menu apps."),
        };
        let en: IEnumShellItems = match folder.BindToHandler(None, &BHID_EnumItems) {
            Ok(v) => v,
            Err(_) => return err("Could not enumerate installed Start menu apps."),
        };
        let mut matches = Vec::new();
        for _ in 0..4096 {
            let mut item = [None];
            let mut count = 0u32;
            if en.Next(&mut item, Some(&mut count)).is_err() || count == 0 { break; }
            let Some(item) = item[0].take() else { continue };
            let (Ok(display), Ok(parsing)) = (
                item.GetDisplayName(SIGDN_NORMALDISPLAY),
                item.GetDisplayName(SIGDN_PARENTRELATIVEPARSING),
            ) else { continue };
            let display_name = display.to_string().unwrap_or_default();
            let parsing_name = parsing.to_string().unwrap_or_default();
            CoTaskMemFree(Some(display.0 as *const _));
            CoTaskMemFree(Some(parsing.0 as *const _));
            if display_name.eq_ignore_ascii_case(query) && !parsing_name.is_empty() {
                matches.push((display_name, parsing_name));
            }
        }
        if matches.is_empty() { return err(format!("No installed app has the exact display name '{query}'.")); }
        if matches.len() != 1 {
            return err(format!("The app name is ambiguous: {query}. Use the exact Start menu name."));
        }
        let (display_name, parsing_name) = matches.pop().unwrap();
        let target = HSTRING::from(format!("shell:AppsFolder\\{parsing_name}"));
        let result = ShellExecuteW(None, w!("open"), &target, None, None, SW_SHOWNORMAL);
        if result.0 as usize <= 32 {
            err(format!("Windows could not launch '{display_name}' (ShellExecute result {}).", result.0 as usize))
        } else {
            text_result(format!("Windows accepted the launch request for '{display_name}'. List windows and continue the task."))
        }
    }
}

unsafe fn window_title(h: HWND) -> String {
    let mut b = [0u16; 512];
    let n = GetWindowTextW(h, &mut b);
    String::from_utf16_lossy(&b[..(n.max(0) as usize).min(b.len())])
}

unsafe fn window_class(h: HWND) -> String {
    let mut b = [0u16; 128];
    let n = GetClassNameW(h, &mut b);
    String::from_utf16_lossy(&b[..(n.max(0) as usize).min(b.len())])
}

fn windows_list() -> Value {
    unsafe {
        let mut out = Vec::new();
        let mut h = GetTopWindow(None).unwrap_or_default();
        while !h.0.is_null() && out.len() < 100 {
            let next = GetWindow(h, GW_HWNDNEXT).unwrap_or_default();
            let minimized = IsIconic(h).as_bool();
            if IsWindowVisible(h).as_bool() {
                let title = window_title(h);
                let mut r = RECT::default();
                let _ = GetWindowRect(h, &mut r);
                if !title.trim().is_empty() && (minimized || (r.right > r.left && r.bottom > r.top)) {
                    let mut pid = 0;
                    GetWindowThreadProcessId(h, Some(&mut pid));
                    out.push(json!({"title":title,"class":window_class(h),"pid":pid,"minimized":minimized,"rect":{"left":r.left,"top":r.top,"right":r.right,"bottom":r.bottom},"foreground":h==GetForegroundWindow()}));
                }
            }
            h = next;
        }
        json!({"content":[{"type":"text","text":serde_json::to_string_pretty(&out).unwrap_or_default()}]})
    }
}

fn window_activate(a: &Value) -> Value {
    let Some(query) = a.get("title").and_then(Value::as_str).map(str::trim) else {
        return err("Provide the exact window title from wacos_windows_list.");
    };
    if query.is_empty() || query.chars().count() > 256 {
        return err("Window title must contain between 1 and 256 characters.");
    }
    let pid = match a.get("pid") {
        Some(value) => match value.as_u64().and_then(|v| u32::try_from(v).ok()) {
            Some(pid) => Some(pid),
            None => return err("pid must be a positive Windows process ID."),
        },
        None => None,
    };
    let query = query.to_lowercase();
    unsafe {
        let foreground = GetForegroundWindow();
        let Some(monitor) = monitor_rect(foreground) else {
            return err("Could not determine the current foreground monitor.");
        };
        if fullscreen_foreground(foreground, monitor) {
            return err("Window switching is paused while a full-screen app is active, to avoid interrupting a game or presentation.");
        }

        let mut matches = Vec::new();
        let mut h = GetTopWindow(None).unwrap_or_default();
        while !h.0.is_null() && matches.len() < 100 {
            let next = GetWindow(h, GW_HWNDNEXT).unwrap_or_default();
            if IsWindowVisible(h).as_bool() {
                let title = window_title(h);
                let mut window_pid = 0;
                GetWindowThreadProcessId(h, Some(&mut window_pid));
                if !title.trim().is_empty() && title.eq_ignore_ascii_case(&query) && pid.is_none_or(|wanted| wanted == window_pid) {
                    matches.push((h, title, window_pid));
                }
            }
            h = next;
        }
        if matches.is_empty() {
            return err("No visible window matched that title and pid.");
        }
        if matches.len() > 1 {
            let candidates = matches.iter().map(|(_, title, pid)| json!({"title":title,"pid":pid})).collect::<Vec<_>>();
            return err(format!("More than one window matched. Choose one by its exact title and pid: {}", serde_json::to_string(&candidates).unwrap_or_default()));
        }
        let (target, title, pid) = matches.pop().unwrap();
        if target == foreground {
            return text_result(format!("'{title}' is already in the foreground."));
        }
        if IsIconic(target).as_bool() {
            let _ = ShowWindow(target, SW_RESTORE);
        }
        let _ = BringWindowToTop(target);
        let _ = SetForegroundWindow(target);
        std::thread::sleep(std::time::Duration::from_millis(80));
        if GetForegroundWindow() == target {
            text_result(format!("Brought '{title}' (pid {pid}) to the foreground."))
        } else {
            err(format!("Windows did not allow '{title}' to take focus. The window was not clicked or typed into."))
        }
    }
}

unsafe fn monitor_rect(h: HWND) -> Option<RECT> {
    let mon = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
    if mon.0.is_null() {
        return None;
    }
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    GetMonitorInfoW(mon, &mut mi).as_bool().then_some(mi.rcMonitor)
}

unsafe fn last_input() -> Option<u32> {
    let mut i = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, ..Default::default() };
    GetLastInputInfo(&mut i).as_bool().then_some(i.dwTime)
}

unsafe fn fullscreen_foreground(h: HWND, monitor: RECT) -> bool {
    // Exclude full-monitor windows owned by WacOSShell's desktop and overlays.
    let mut pid = 0;
    GetWindowThreadProcessId(h, Some(&mut pid));
    let shell_pid = std::env::var("WACOS_DESKTOP_MCP_SHELL_PID")
        .ok()
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or_default();
    if same_process(pid, shell_pid) {
        return false;
    }
    let mut r = RECT::default();
    if GetWindowRect(h, &mut r).is_err() {
        return true;
    }
    r.left <= monitor.left && r.top <= monitor.top && r.right >= monitor.right && r.bottom >= monitor.bottom
}

fn same_process(window_pid: u32, shell_pid: u32) -> bool {
    window_pid != 0 && shell_pid != 0 && window_pid == shell_pid
}

/// Capture one still frame using DXGI Desktop Duplication. Device and frame
/// resources are released on return; this has no polling/background capture.
unsafe fn capture_monitor_dxgi(monitor: HMONITOR, max_edge: u32) -> Option<(u32, u32, Vec<u8>)> {
    let _com = ComGuard::init(COINIT_MULTITHREADED)?;
    let mut device = None;
    let mut context = None;
    D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut context)).ok()?;
    let (device, context) = (device?, context?);
    let dxgi: IDXGIDevice = device.cast().ok()?;
    let adapter = dxgi.GetAdapter().ok()?;
    let mut output1: Option<IDXGIOutput1> = None;
    for n in 0..16 {
        let Ok(output) = adapter.EnumOutputs(n) else {
            break;
        };
        let desc = output.GetDesc().ok()?;
        if desc.Monitor == monitor && desc.AttachedToDesktop.as_bool() {
            output1 = output.cast().ok();
            break;
        }
    }
    let output = output1?;
    let duplication = output.DuplicateOutput(&device).ok()?;
    let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
    let mut resource = None;
    duplication.AcquireNextFrame(1000, &mut info, &mut resource).ok()?;
    let frame = (|| {
        let resource = resource?;
        let source: ID3D11Texture2D = resource.cast().ok()?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        source.GetDesc(&mut desc);
        let (w, h) = (desc.Width, desc.Height);
        if w == 0 || h == 0 || w > 16384 || h > 16384 {
            return None;
        }
        let staging_desc = D3D11_TEXTURE2D_DESC { Usage: D3D11_USAGE_STAGING, BindFlags: 0, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, MiscFlags: 0, MipLevels: 1, ArraySize: 1, ..desc };
        let mut staging = None;
        device.CreateTexture2D(&staging_desc, None, Some(&mut staging)).ok()?;
        let staging = staging?;
        context.CopyResource(&staging, &source);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).ok()?;
        if mapped.pData.is_null() || mapped.RowPitch < w * 4 {
            context.Unmap(&staging, 0);
            return None;
        }
        let scale = (max_edge as f64 / w.max(h) as f64).min(1.0);
        let (ow, oh) = ((w as f64 * scale).round().max(1.0) as u32, (h as f64 * scale).round().max(1.0) as u32);
        let mut pixels = vec![0u8; ow as usize * oh as usize * 4];
        for y in 0..oh as usize {
            let sy = y * h as usize / oh as usize;
            let row = (mapped.pData as *const u8).add(sy * mapped.RowPitch as usize);
            for x in 0..ow as usize {
                let sx = x * w as usize / ow as usize;
                let src = row.add(sx * 4);
                let dst = pixels.as_mut_ptr().add((y * ow as usize + x) * 4);
                std::ptr::copy_nonoverlapping(src, dst, 4);
                *dst.add(3) = 255;
            }
        }
        context.Unmap(&staging, 0);
        Some((ow, oh, pixels))
    })();
    let _ = duplication.ReleaseFrame();
    frame
}

fn screen_capture() -> Value {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return err("No foreground window to capture.");
        }
        let Some(mon) = monitor_rect(fg) else {
            return err("Could not determine the foreground monitor.");
        };
        let mon_handle = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        let Some((ow, oh, pixels)) = capture_monitor_dxgi(mon_handle, 1600) else {
            return err("The Windows GPU screen capture failed. The app was not brought to the foreground and no input was sent.");
        };
        let Some(png) = encode_png(ow, oh, &pixels) else {
            return err("Could not encode the captured frame.");
        };
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
        let id = format!("{stamp:x}-{:x}", fg.0 as usize);
        let Some(last_input) = last_input() else {
            return err("Could not read the input activity guard.");
        };
        *TICKET.lock().unwrap() = Some(Ticket { id: id.clone(), foreground: fg.0 as isize, area: mon, last_input, captured_at: Instant::now() });
        json!({"content":[{"type":"image","data":base64::engine::general_purpose::STANDARD.encode(png),"mimeType":"image/png"},{"type":"text","text":format!("snapshot_id={id}; image coordinates are scaled to {ow}x{oh}. The screen was captured once; no capture loop is running.")} ]})
    }
}

unsafe fn encode_png(w: u32, h: u32, bgra: &[u8]) -> Option<Vec<u8>> {
    let _com = ComGuard::init(COINIT_MULTITHREADED)?;
    let result = (|| -> Result<Vec<u8>> {
        let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = CreateStreamOnHGlobal(HGLOBAL::default(), true)?;
        let encoder = factory.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        let mut bag = None;
        encoder.CreateNewFrame(&mut frame, &mut bag)?;
        let frame = frame.ok_or_else(|| Error::from(E_FAIL))?;
        frame.Initialize(bag.as_ref())?;
        frame.SetSize(w, h)?;
        let mut fmt = GUID_WICPixelFormat32bppBGRA;
        frame.SetPixelFormat(&mut fmt)?;
        frame.WritePixels(h, w * 4, bgra)?;
        frame.Commit()?;
        encoder.Commit()?;
        let mut stat = STATSTG::default();
        stream.Stat(&mut stat, STATFLAG_NONAME)?;
        let global = GetHGlobalFromStream(&stream)?;
        let size = GlobalSize(global);
        let ptr = GlobalLock(global);
        if ptr.is_null() || size == 0 {
            return Err(Error::from(E_FAIL));
        }
        let bytes = std::slice::from_raw_parts(ptr as *const u8, size).to_vec();
        let _ = GlobalUnlock(global);
        Ok(bytes)
    })();
    result.ok()
}

fn fresh_ticket(a: &Value, action: &str) -> std::result::Result<Ticket, String> {
    let id = a.get("snapshot_id").and_then(Value::as_str).ok_or("Missing snapshot_id")?;
    let mut slot = TICKET.lock().map_err(|_| "Desktop guard unavailable")?;
    let ticket = slot.as_ref().filter(|t| t.id == id).cloned().ok_or("Snapshot is missing, stale, or already used; capture the screen again")?;
    if ticket.captured_at.elapsed() > std::time::Duration::from_secs(45) {
        *slot = None;
        return Err("Screenshot ticket expired; capture the screen again".into());
    }
    unsafe {
        if GetForegroundWindow().0 as isize != ticket.foreground {
            *slot = None;
            return Err("Foreground window changed after the screenshot; capture again".into());
        }
        let current_input = last_input();
        if current_input != Some(ticket.last_input) {
            if !consume_permission_approval(&ticket, current_input) && !inline_permission(&ticket, action) {
                *slot = None;
                return Err("The user moved the mouse or used the keyboard; action cancelled".into());
            }
        }
        if fullscreen_foreground(HWND(ticket.foreground as *mut _), ticket.area) {
            *slot = None;
            return Err("Input is disabled while a window fills its monitor, to avoid interfering with full-screen games or presentations".into());
        }
    }
    *slot = None; // tickets are single-use, including failed actions
    Ok(ticket)
}

fn inline_permission(ticket: &Ticket, action: &str) -> bool {
    if std::env::var("WACOS_DESKTOP_MCP_ALLOW_INLINE_APPROVAL").as_deref() != Ok("1") {
        return false;
    }
    unsafe {
        if fullscreen_foreground(HWND(ticket.foreground as *mut _), ticket.area) {
            return false;
        }
        if GetForegroundWindow().0 as isize != ticket.foreground {
            return false;
        }
        let message = format!("WacOS is asking permission to control the foreground app.\n\n{action}\n\nAllow this action once?");
        if MessageBoxW(HWND::default(), PCWSTR::from_raw(windows_wide(&message).as_ptr()), PCWSTR::from_raw(windows_wide("WacOS desktop permission").as_ptr()), MB_YESNO | MB_ICONWARNING | MB_TOPMOST | MB_SETFOREGROUND) != IDYES {
            return false;
        }
        GetForegroundWindow().0 as isize == ticket.foreground && !fullscreen_foreground(HWND(ticket.foreground as *mut _), ticket.area) && last_input().is_some()
    }
}

fn windows_wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn consume_permission_approval(ticket: &Ticket, current_input: Option<u32>) -> bool {
    let Some(path) = std::env::var_os("WACOS_DESKTOP_MCP_APPROVAL_FILE").map(std::path::PathBuf::from) else {
        return false;
    };
    let Ok(bytes) = std::fs::read(&path) else {
        return false;
    };
    let _ = std::fs::remove_file(&path);
    if bytes.len() > 1024 {
        return false;
    }
    let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
        return false;
    };
    let Some(now_input) = current_input else {
        return false;
    };
    let now_ms = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or_default();
    approval_matches(&value, ticket, now_input, now_ms)
}

fn approval_matches(value: &Value, ticket: &Ticket, current_input: u32, now_ms: u128) -> bool {
    let approved_ms = value.get("approved_at_ms").and_then(Value::as_u64).map(u128::from);
    value.get("snapshot_id").and_then(Value::as_str) == Some(ticket.id.as_str()) && value.get("foreground").and_then(Value::as_i64) == Some(ticket.foreground as i64) && value.get("input_tick").and_then(Value::as_u64) == Some(current_input as u64) && approved_ms.is_some_and(|t| t <= now_ms && now_ms - t <= 10_000)
}

fn screen_click(a: &Value) -> Value {
    let ticket = match fresh_ticket(a, "Click the screen at the selected point.") {
        Ok(t) => t,
        Err(e) => return err(e),
    };
    let right = match a.get("button") {
        None => false,
        Some(Value::String(s)) if s == "left" => false,
        Some(Value::String(s)) if s == "right" => true,
        _ => return err("button must be 'left' or 'right'."),
    };
    let click_count = match a.get("click_count") {
        None => 1,
        Some(v) => match v.as_u64().filter(|n| (1..=2).contains(n)) {
            Some(n) => n as usize,
            None => return err("click_count must be 1 or 2."),
        },
    };
    let (Some(x), Some(y)) = (a.get("x").and_then(Value::as_i64), a.get("y").and_then(Value::as_i64)) else {
        return err("x and y must be integers");
    };
    let (w, h) = (ticket.area.right - ticket.area.left, ticket.area.bottom - ticket.area.top);
    // Coordinates are in the downscaled 1600px screenshot coordinate system.
    let scale = (1600.0f64 / w.max(h) as f64).min(1.0);
    let sx = (x as f64 / scale).round() as i32;
    let sy = (y as f64 / scale).round() as i32;
    if sx < 0 || sy < 0 || sx >= w || sy >= h {
        return err("Click point is outside the captured monitor.");
    }
    unsafe {
        if GetForegroundWindow().0 as isize != ticket.foreground || last_input() != Some(ticket.last_input) || fullscreen_foreground(HWND(ticket.foreground as *mut _), ticket.area) {
            return err("Safety checks changed before the click; action cancelled");
        }
        // Batch move+click in one SendInput call so physical events cannot be
        // interleaved between moving the pointer and pressing/releasing.
        let (vx, vy, vw, vh) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN), GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN));
        if vw <= 1 || vh <= 1 {
            return err("Could not determine the virtual desktop bounds.");
        }
        let px = ticket.area.left + sx;
        let py = ticket.area.top + sy;
        let ax = (((px - vx) as i64 * 65535) / (vw - 1) as i64).clamp(0, 65535) as i32;
        let ay = (((py - vy) as i64 * 65535) / (vh - 1) as i64).clamp(0, 65535) as i32;
        let (down_flag, up_flag) = if right { (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP) } else { (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP) };
        let mut inputs = Vec::with_capacity(1 + click_count * 2);
        inputs.push(INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: ax, dy: ay, dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK, ..Default::default() } } });
        for _ in 0..click_count {
            inputs.push(INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: ax, dy: ay, dwFlags: MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK | down_flag, ..Default::default() } } });
            inputs.push(INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: ax, dy: ay, dwFlags: MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK | up_flag, ..Default::default() } } });
        }
        let n = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
        if n as usize == inputs.len() {
            let button = if right { "right" } else { "left" };
            text_result(format!("Sent {click_count} {button} click(s) to the still-foreground window."))
        } else {
            err("Windows did not accept the full click sequence.")
        }
    }
}

fn type_text(a: &Value) -> Value {
    let ticket = match fresh_ticket(a, "Type the requested text into the selected app.") {
        Ok(t) => t,
        Err(e) => return err(e),
    };
    let Some(s) = a.get("text").and_then(Value::as_str) else {
        return err("text must be a string");
    };
    if !valid_type_text(s) {
        return err("Text must contain 1–500 printable characters and no control characters.");
    }
    unsafe {
        if GetForegroundWindow().0 as isize != ticket.foreground || last_input() != Some(ticket.last_input) || fullscreen_foreground(HWND(ticket.foreground as *mut _), ticket.area) {
            return err("Safety checks changed before typing; action cancelled");
        }
        let mut inputs = Vec::with_capacity(s.encode_utf16().count() * 2);
        for u in s.encode_utf16() {
            inputs.push(INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(0), wScan: u, dwFlags: KEYEVENTF_UNICODE, ..Default::default() } } });
            inputs.push(INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(0), wScan: u, dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP, ..Default::default() } } });
        }
        let n = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
        if n as usize == inputs.len() {
            text_result("Text sent to the still-foreground control.")
        } else {
            err("Windows accepted only part of the text input.")
        }
    }
}

fn valid_type_text(s: &str) -> bool {
    !s.is_empty() && s.chars().count() <= 500 && !s.chars().any(char::is_control)
}

#[cfg(test)]
mod type_text_tests {
    use super::{approval_matches, valid_type_text, Ticket};
    use serde_json::json;
    use std::time::Instant;

    #[test]
    fn accepts_printable_text_and_rejects_control_keys() {
        assert!(valid_type_text("Olá, mundo! 日本語"));
        assert!(!valid_type_text(""));
        assert!(!valid_type_text("linha 1\nlinha 2"));
        assert!(!valid_type_text("tab\ttext"));
        assert!(!valid_type_text("Ctrl\u{1b}"));
        assert!(!valid_type_text(&"x".repeat(501)));
    }

    #[test]
    fn approval_is_bound_to_fresh_snapshot_focus_and_input() {
        let ticket = Ticket { id: "snap-1".into(), foreground: 42, area: Default::default(), last_input: 7, captured_at: Instant::now() };
        let approval = json!({
            "snapshot_id": "snap-1",
            "foreground": 42,
            "input_tick": 9,
            "approved_at_ms": 1000,
        });
        assert!(approval_matches(&approval, &ticket, 9, 1500));
        assert!(!approval_matches(&approval, &ticket, 10, 1500));
        assert!(!approval_matches(
            &json!({
                "snapshot_id": "other",
                "foreground": 42,
                "input_tick": 9,
                "approved_at_ms": 1000,
            }),
            &ticket,
            9,
            1500
        ));
        assert!(!approval_matches(&approval, &ticket, 9, 12000));
    }
}

fn ui_inspect() -> Value {
    let Some(_com) = ComGuard::init(COINIT_MULTITHREADED) else {
        return err("Could not initialize Windows UI Automation.");
    };
    unsafe {
        let h = GetForegroundWindow();
        if h.0.is_null() {
            return err("No foreground window.");
        }
        let uia: IUIAutomation = match CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) {
            Ok(v) => v,
            Err(_) => return err("UI Automation is unavailable for this window."),
        };
        uia_timeouts(&uia);
        let root = match uia.ElementFromHandle(h) {
            Ok(v) => v,
            Err(_) => return err("The foreground app does not expose UI Automation controls."),
        };
        let cond = match uia.CreateTrueCondition() {
            Ok(v) => v,
            Err(_) => return err("Could not create UI Automation query."),
        };
        let cache = match uia.CreateCacheRequest() {
            Ok(v) => v,
            Err(_) => return err("Could not create UI Automation cache"),
        };
        for property in [UIA_NamePropertyId, UIA_AutomationIdPropertyId, UIA_ControlTypePropertyId, UIA_BoundingRectanglePropertyId] {
            let _ = cache.AddProperty(property);
        }
        let arr = match root.FindAllBuildCache(TreeScope_Descendants, &cond, &cache) {
            Ok(v) => v,
            Err(_) => return err("Could not inspect the foreground app controls."),
        };
        let mut controls = Vec::new();
        for i in 0..arr.Length().unwrap_or(0).min(250) {
            let Ok(e) = arr.GetElement(i) else { continue };
            let name = e.CachedName().map(|v| v.to_string()).unwrap_or_default();
            let automation_id = e.CachedAutomationId().map(|v| v.to_string()).unwrap_or_default();
            let control_type = e.CachedControlType().map(|v| v.0).unwrap_or_default();
            let bounds = e.CachedBoundingRectangle().ok().map(|r| json!({"left":r.left,"top":r.top,"right":r.right,"bottom":r.bottom}));
            if name.is_empty() && automation_id.is_empty() {
                continue;
            }
            controls.push(json!({"name":name,"automation_id":automation_id,"control_type":control_type,"bounds":bounds}));
        }
        text_result(serde_json::to_string_pretty(&json!({"window":window_title(h),"controls":controls})).unwrap_or_default())
    }
}

fn ui_invoke(a: &Value) -> Value {
    let ticket = match fresh_ticket(a, "Activate the selected UI control.") {
        Ok(t) => t,
        Err(e) => return err(e),
    };
    let automation_id = a.get("automation_id").and_then(Value::as_str).filter(|s| !s.is_empty());
    let name = a.get("name").and_then(Value::as_str).filter(|s| !s.is_empty());
    let (wanted, property) = if let Some(v) = automation_id {
        (v, UIA_AutomationIdPropertyId)
    } else if let Some(v) = name {
        (v, UIA_NamePropertyId)
    } else {
        return err("Provide an automation_id or exact control name");
    };
    let Some(_com) = ComGuard::init(COINIT_MULTITHREADED) else {
        return err("Could not initialize Windows UI Automation");
    };
    unsafe {
        let uia: IUIAutomation = match CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) {
            Ok(v) => v,
            Err(_) => return err("UI Automation is unavailable"),
        };
        uia_timeouts(&uia);
        let root = match uia.ElementFromHandle(HWND(ticket.foreground as *mut _)) {
            Ok(v) => v,
            Err(_) => return err("Could not access the captured foreground window"),
        };
        let value = VARIANT::from(BSTR::from(wanted));
        let cond = match uia.CreatePropertyCondition(property, &value) {
            Ok(v) => v,
            Err(_) => return err("Could not create UI Automation query"),
        };
        let matches = match root.FindAll(TreeScope_Descendants, &cond) {
            Ok(v) => v,
            Err(_) => return err("Could not search this app's controls"),
        };
        if matches.Length().unwrap_or(0) != 1 {
            return err("Automation ID must match exactly one control in the foreground app");
        }
        let Ok(element) = matches.GetElement(0) else {
            return err("Control is no longer available");
        };
        if GetForegroundWindow().0 as isize != ticket.foreground || last_input() != Some(ticket.last_input) || fullscreen_foreground(HWND(ticket.foreground as *mut _), ticket.area) {
            return err("Foreground or user input changed; action cancelled");
        }
        let Ok(inv) = element.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) else {
            return err("The control does not support the UI Automation Invoke pattern");
        };
        if GetForegroundWindow().0 as isize != ticket.foreground || last_input() != Some(ticket.last_input) || fullscreen_foreground(HWND(ticket.foreground as *mut _), ticket.area) {
            return err("Foreground or user input changed before the action; cancelled");
        }
        match inv.Invoke() {
            Ok(()) => text_result("UI Automation invoked the identified foreground control."),
            Err(_) => err("The app rejected the UI Automation action"),
        }
    }
}

#[cfg(test)]
mod mcp_protocol_tests {
    use super::*;

    #[test]
    fn advertises_current_and_legacy_protocol_versions() {
        let versions = supported_protocol_versions();
        let versions = versions.as_array().unwrap();
        assert_eq!(versions.first().and_then(Value::as_str), Some(CURRENT_PROTOCOL_VERSION));
        assert!(HANDSHAKE_PROTOCOL_VERSIONS.iter().all(|v| versions.iter().any(|x| x.as_str() == Some(v))));
        assert_eq!(negotiate_handshake_version("2025-06-18"), "2025-06-18");
        assert_eq!(negotiate_handshake_version("unknown"), "2025-11-25");
    }

    #[test]
    fn only_modern_results_get_stateless_envelope_fields() {
        let legacy = complete_result(json!({"tools": []}), false);
        assert!(legacy.get("resultType").is_none());
        let modern = complete_result(json!({"tools": []}), true);
        assert_eq!(modern.get("resultType").and_then(Value::as_str), Some("complete"));
        assert_eq!(modern.pointer("/_meta/io.modelcontextprotocol~1serverInfo/name").and_then(Value::as_str), Some("wacos-desktop-mcp"));
    }

    #[test]
    fn reads_protocol_version_from_modern_request_metadata() {
        let request = json!({"params":{"_meta":{"io.modelcontextprotocol/protocolVersion":CURRENT_PROTOCOL_VERSION}}});
        assert_eq!(request_protocol_version(&request).as_deref(), Some(CURRENT_PROTOCOL_VERSION));
    }

    #[test]
    fn unsupported_version_error_uses_protocol_fields() {
        let error = unsupported_protocol_version_error(json!(7), "2099-01-01");
        assert_eq!(error.pointer("/error/code").and_then(Value::as_i64), Some(-32022));
        assert_eq!(error.pointer("/error/data/requested").and_then(Value::as_str), Some("2099-01-01"));
        assert!(error.pointer("/error/data/supported").is_some());
        assert!(error.pointer("/error/data/supportedVersions").is_none());
    }

    #[test]
    fn advertises_safe_exact_name_app_launch_and_desktop_tools() {
        let tools = tool_defs();
        let names = tools.iter().filter_map(|t| t.get("name").and_then(Value::as_str)).collect::<Vec<_>>();
        assert_eq!(names.len(), 10);
        assert!(names.contains(&"wacos_command"));
        assert!(names.contains(&"wacos_media_control"));
        assert!(names.contains(&"wacos_app_launch"));
        let launch = tools.iter().find(|t| t.get("name").and_then(Value::as_str) == Some("wacos_app_launch")).unwrap();
        assert_eq!(launch.pointer("/inputSchema/required/0").and_then(Value::as_str), Some("name"));
        assert_eq!(launch.pointer("/inputSchema/additionalProperties").and_then(Value::as_bool), Some(false));
        assert!(launch.pointer("/inputSchema/properties/command").is_none());
        assert!(launch.pointer("/inputSchema/properties/path").is_none());
    }

    #[test]
    fn instant_commands_are_narrow_and_url_safe() {
        assert!(valid_web_url("https://www.youtube.com/watch?v=abc"));
        assert!(valid_web_url("http://localhost:8080/path?q=ok"));
        assert!(!valid_web_url("file:///C:/Windows/win.ini"));
        assert!(!valid_web_url("javascript:alert(1)"));
        assert!(!valid_web_url("https://example.com/with space"));
        assert!(!valid_web_url("https://user:pass@example.com/"));
        assert_eq!(url_encode("sample query"), "sample+query");
        assert_eq!(url_encode("Türkçe"), "T%C3%BCrk%C3%A7e");
    }

    #[test]
    fn fullscreen_guard_excludes_only_the_known_shell_process() {
        assert!(same_process(42, 42));
        assert!(!same_process(42, 43));
        assert!(!same_process(0, 0));
        assert!(!same_process(42, 0));
    }
}
