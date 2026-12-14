//! Ponte opcional de Live Activities entre o WacOS e o iSla (protocolo aberto v0.1, licença MIT).
//!
//! Comunica exclusivamente pela interface local loopback (`127.0.0.1:47821/ipc`, além do named pipe
//! `\\.\pipe\isla-live-activity` previsto no protocolo) sem nenhuma dependência externa.
//! Desligada por padrão (`ilha_isla_ponte=0`): só envia timers, downloads, Siri/IA e notificações quando o usuário
//! ativa nas configurações, e opcionalmente cede a barra superior do WacOS (`ilha_isla_ceder=1`) enquanto o iSla
//! estiver respondendo.

#![allow(dead_code)]

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::{log, shell};

const IPC_ADDR: ([u8; 4], u16) = ([127, 0, 0, 1], 47821);
const CONNECT_TIMEOUT: Duration = Duration::from_millis(250);
const IO_TIMEOUT: Duration = Duration::from_millis(500);
const REGISTER_COOLDOWN: Duration = Duration::from_secs(15);

static ISLA_ALIVE: AtomicBool = AtomicBool::new(false);
static TX: OnceLock<Sender<Cmd>> = OnceLock::new();

enum Cmd {
    Probe,
    Push(PushPayload),
    Dismiss(String),
}

struct PushPayload {
    key: String,
    priority: &'static str,
    title: String,
    subtitle: Option<String>,
    leading: String,
    trailing: Option<String>,
    progress: Option<f32>,
    accent: &'static str,
    ttl_secs: u64,
}

struct WorkerState {
    token: String,
    activities: HashMap<String, String>,
    last_register: Option<Instant>,
}

/// Liga a ponte com o iSla (`ilha_isla_ponte=1`, desligada por padrão).
pub fn enabled() -> bool {
    shell::setting("ilha_isla_ponte", "0") == "1"
}

/// Cede o topo quando o iSla estiver ativo (`ilha_isla_ceder=1`, desligado por padrão).
pub fn yield_notch() -> bool {
    enabled() && shell::setting("ilha_isla_ceder", "0") == "1"
}

/// Retorna `true` quando o usuário pediu para ceder o topo e o iSla respondeu ao último ping/envio.
pub fn should_yield_notch() -> bool {
    yield_notch() && ISLA_ALIVE.load(Ordering::Relaxed)
}

/// Verifica em segundo plano se o iSla está ativo e registra o WacOS caso ainda não tenha token.
pub fn probe() {
    if enabled() {
        send_cmd(Cmd::Probe);
    } else {
        ISLA_ALIVE.store(false, Ordering::Relaxed);
    }
}

/// Encaminha avisos rápidos (downloads, notificações, timer concluído) para o iSla.
pub fn push_peek(title: &str, sub: &str, icon: &str, accent: &'static str, ttl_secs: u64) {
    if !enabled() || title.trim().is_empty() {
        return;
    }
    let subtitle = if sub.trim().is_empty() { None } else { Some(trunc(sub.trim(), 120)) };
    send_cmd(Cmd::Push(PushPayload {
        key: "peek".into(),
        priority: "normal",
        title: trunc(title.trim(), 80),
        subtitle,
        leading: icon.into(),
        trailing: None,
        progress: None,
        accent,
        ttl_secs: ttl_secs.clamp(5, 86400),
    }));
}

/// Sincroniza o estado do timer do WacOS como uma Live Activity no iSla.
pub fn push_timer(title: &str, remaining: &str, progress: f32, paused: bool) {
    if !enabled() {
        return;
    }
    send_cmd(Cmd::Push(PushPayload {
        key: "timer".into(),
        priority: "normal",
        title: trunc(title, 80),
        subtitle: Some(if paused { "Pausado".into() } else { "Em andamento".into() }),
        leading: "timer".into(),
        trailing: Some(trunc(remaining, 24)),
        progress: Some(progress.clamp(0.0, 1.0)),
        accent: "#FF9F0A",
        ttl_secs: 300,
    }));
}

/// Remove a Live Activity do timer no iSla.
pub fn dismiss_timer() {
    if enabled() {
        send_cmd(Cmd::Dismiss("timer".into()));
    }
}

/// Sincroniza a fase ativa do assistente de voz/IA do WacOS no iSla.
pub fn push_ia(phase: &str, text: &str) {
    if !enabled() {
        return;
    }
    let subtitle = if text.trim().is_empty() { None } else { Some(trunc(text.trim(), 120)) };
    send_cmd(Cmd::Push(PushPayload {
        key: "ia".into(),
        priority: "high",
        title: trunc(phase, 80),
        subtitle,
        leading: "sparkles".into(),
        trailing: None,
        progress: None,
        accent: "#0A84FF",
        ttl_secs: 60,
    }));
}

/// Remove a Live Activity da IA no iSla ao encerrar a interação.
pub fn dismiss_ia() {
    if enabled() {
        send_cmd(Cmd::Dismiss("ia".into()));
    }
}

fn send_cmd(cmd: Cmd) {
    let tx = TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Cmd>();
        let _ = std::thread::Builder::new().name("isla-bridge".into()).spawn(move || {
            let mut st = WorkerState {
                token: shell::setting("ilha_isla_token", ""),
                activities: HashMap::new(),
                last_register: None,
            };
            while let Ok(cmd) = rx.recv() {
                handle_cmd(cmd, &mut st);
            }
        });
        tx
    });
    let _ = tx.send(cmd);
}

fn handle_cmd(cmd: Cmd, st: &mut WorkerState) {
    match cmd {
        Cmd::Probe => {
            if let Some(resp) = post_ipc(r#"{"op":"ping"}"#) {
                ISLA_ALIVE.store(true, Ordering::Relaxed);
                if st.token.is_empty() {
                    ensure_registered(st);
                } else {
                    let _ = resp;
                }
            } else {
                ISLA_ALIVE.store(false, Ordering::Relaxed);
            }
        }
        Cmd::Push(p) => {
            if !ensure_registered(st) {
                return;
            }
            let body = build_push_json(&st.token, st.activities.get(&p.key).map(String::as_str), &p);
            let Some(resp) = post_ipc(&body) else {
                ISLA_ALIVE.store(false, Ordering::Relaxed);
                return;
            };
            ISLA_ALIVE.store(true, Ordering::Relaxed);
            if let Some(id) = json_str_field(&resp, "activity_id") {
                st.activities.insert(p.key, id);
            } else if resp.contains(r#""status":"error""#) && resp.contains("unauthorized") {
                st.token.clear();
                shell::set_setting("ilha_isla_token", "");
            }
        }
        Cmd::Dismiss(key) => {
            let Some(act_id) = st.activities.remove(&key) else { return };
            if st.token.is_empty() {
                return;
            }
            let body = format!(
                r#"{{"op":"dismiss_activity","token":"{}","activity_id":"{}"}}"#,
                json_esc(&st.token),
                json_esc(&act_id)
            );
            if post_ipc(&body).is_some() {
                ISLA_ALIVE.store(true, Ordering::Relaxed);
            } else {
                ISLA_ALIVE.store(false, Ordering::Relaxed);
            }
        }
    }
}

fn ensure_registered(st: &mut WorkerState) -> bool {
    if !st.token.is_empty() {
        return true;
    }
    if let Some(last) = st.last_register {
        if last.elapsed() < REGISTER_COOLDOWN {
            return false;
        }
    }
    st.last_register = Some(Instant::now());
    let req = r#"{"op":"register","app_id":"com.wacos.shell","display_name":"WacOS","description":"Forwards WacOS timers, downloads, assistant status, and alerts to iSla Notch"}"#;
    let Some(resp) = post_ipc(req) else {
        ISLA_ALIVE.store(false, Ordering::Relaxed);
        return false;
    };
    ISLA_ALIVE.store(true, Ordering::Relaxed);
    if let Some(tok) = json_str_field(&resp, "token") {
        st.token = tok.clone();
        shell::set_setting("ilha_isla_token", &tok);
        log!("isla_bridge: registrado no iSla");
        return true;
    }
    false
}

fn build_push_json(token: &str, activity_id: Option<&str>, p: &PushPayload) -> String {
    let mut out = String::with_capacity(256);
    out.push_str(r#"{"op":"push_activity","token":""#);
    out.push_str(&json_esc(token));
    out.push_str(r#"","payload":{"#);
    if let Some(id) = activity_id {
        out.push_str(r#""activity_id":""#);
        out.push_str(&json_esc(id));
        out.push_str(r#"","#);
    }
    out.push_str(r#""priority":""#);
    out.push_str(p.priority);
    out.push_str(r#"","title":""#);
    out.push_str(&json_esc(&p.title));
    out.push('"');
    if let Some(sub) = &p.subtitle {
        out.push_str(r#","subtitle":""#);
        out.push_str(&json_esc(sub));
        out.push('"');
    }
    out.push_str(r#","compact_leading":""#);
    out.push_str(&json_esc(&p.leading));
    out.push('"');
    if let Some(tr_) = &p.trailing {
        out.push_str(r#","compact_trailing":""#);
        out.push_str(&json_esc(tr_));
        out.push('"');
    }
    if let Some(pr) = p.progress {
        out.push_str(&format!(r#","progress":{pr:.3}"#));
    }
    out.push_str(r#","accent_color":""#);
    out.push_str(p.accent);
    out.push_str(&format!(r#"","ttl_secs":{}}}"#, p.ttl_secs));
    out.push('}');
    out
}

fn post_ipc(json_body: &str) -> Option<String> {
    let addr = SocketAddr::from(IPC_ADDR);
    let mut stream = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT).ok()?;
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    let req = format!(
        "POST /ipc HTTP/1.1\r\nHost: 127.0.0.1:47821\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
        json_body.len(),
        json_body
    );
    stream.write_all(req.as_bytes()).ok()?;
    let mut buf = Vec::with_capacity(512);
    let _ = stream.read_to_end(&mut buf);
    let raw = String::from_utf8_lossy(&buf);
    let (_, body) = raw.split_once("\r\n\r\n").unwrap_or(("", &raw));
    if body.is_empty() { None } else { Some(body.to_string()) }
}

fn trunc(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    s.chars().take(max_chars.saturating_sub(1)).collect::<String>() + "…"
}

fn json_esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str(r#"\""#),
            '\\' => out.push_str(r#"\\"#),
            '\n' => out.push_str(r#"\n"#),
            '\r' => out.push_str(r#"\r"#),
            '\t' => out.push_str(r#"\t"#),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn json_str_field(json: &str, key: &str) -> Option<String> {
    let pat = format!(r#""{key}""#);
    let idx = json.find(&pat)?;
    let rest = json[idx + pat.len()..].trim_start();
    let rest = rest.strip_prefix(':')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    let mut out = String::new();
    let mut esc = false;
    for c in rest.chars() {
        if esc {
            out.push(c);
            esc = false;
        } else if c == '\\' {
            esc = true;
        } else if c == '"' {
            return Some(out);
        } else {
            out.push(c);
        }
    }
    None
}
