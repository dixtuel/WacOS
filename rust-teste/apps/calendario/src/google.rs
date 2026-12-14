//! Desktop OAuth and Google Calendar access. Requests run off the UI thread.

use std::collections::BTreeSet;
use std::ffi::c_void;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::time::{Duration, Instant};

use chrono::{DateTime, Local, NaiveDate, TimeZone, Utc};
use comum::rede::url_encode;
use comum::windows::core::{w, PCWSTR};
use comum::windows::Win32::Foundation::{LocalFree, HLOCAL};
use comum::windows::Win32::Networking::WinHttp::*;
use comum::windows::Win32::Security::Cryptography::*;
use comum::{pc, tr_pick, wz};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const GOOGLE: &str = "www.googleapis.com";
const TOKEN_HOST: &str = "oauth2.googleapis.com";
const SCOPES: &str = "https://www.googleapis.com/auth/calendar.events https://www.googleapis.com/auth/calendar.calendarlist.readonly";
const CALLBACK: &str = "/google-calendar";
const MAX_RESPONSE: usize = 8 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Network,
    Http(u32),
    Protocol,
    Client,
    Storage,
    SignIn,
    Cancelled,
    Timeout,
    Conflict,
    Denied,
    Missing,
    Dates,
}

impl Error {
    pub fn message(self) -> String {
        match self {
            Self::Network => tr_pick("Não foi possível acessar o Google Calendar. Confira a conexão e tente novamente.", "Could not reach Google Calendar. Check your connection and try again."),
            Self::Http(code) => format!("Google Calendar (HTTP {code})"),
            Self::Protocol => tr_pick("O Google Calendar retornou uma resposta inesperada.", "Google Calendar returned an unexpected response."),
            Self::Client => tr_pick("Escolha um JSON de cliente OAuth do tipo Aplicativo para computador.", "Choose an OAuth client JSON for a Desktop app."),
            Self::Storage => tr_pick("Não foi possível guardar os dados de acesso protegidos pelo Windows.", "Could not save the Windows-protected sign-in data."),
            Self::SignIn => tr_pick("Entre no Google Calendar novamente e permita o acesso aos seus calendários e eventos.", "Sign in to Google Calendar again and allow access to your calendars and events."),
            Self::Cancelled => tr_pick("A autorização do Google foi cancelada.", "Google authorization was canceled."),
            Self::Timeout => tr_pick("O tempo para entrar no Google acabou. Tente novamente.", "Google sign-in timed out. Please try again."),
            Self::Conflict => tr_pick("O evento mudou no Google Calendar. Atualize o calendário antes de editar novamente.", "The event changed in Google Calendar. Refresh the calendar before editing again."),
            Self::Denied => tr_pick("A conta não tem permissão para alterar este evento ou calendário.", "Your account cannot change this event or calendar."),
            Self::Missing => tr_pick("O evento foi removido do Google Calendar.", "The event was removed from Google Calendar."),
            Self::Dates => tr_pick("Informe um início e um fim válidos. O fim deve vir depois do início.", "Enter a valid start and end. The end must come after the start."),
        }
    }
}

type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Deserialize, Serialize)]
pub struct DesktopClient {
    client_id: String,
    client_secret: String,
}

impl DesktopClient {
    fn checked(self) -> Result<Self> {
        if self.client_id.len() <= 512
            && self.client_id.ends_with(".apps.googleusercontent.com")
            && self
                .client_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
            && !self.client_secret.is_empty()
            && self.client_secret.len() <= 512
            && self.client_secret.bytes().all(|b| b.is_ascii_graphic())
        {
            Ok(self)
        } else {
            Err(Error::Client)
        }
    }

    pub fn from_file(path: &Path) -> Result<Self> {
        #[derive(Deserialize)]
        struct File {
            installed: DesktopClient,
        }
        let bytes = read_small(path, 64 * 1024).map_err(|_| Error::Client)?;
        serde_json::from_slice::<File>(&bytes)
            .map_err(|_| Error::Client)?
            .installed
            .checked()
    }

    pub fn configured() -> Option<Self> {
        let id = std::env::var("WACOS_GOOGLE_CLIENT_ID")
            .ok()
            .or_else(|| option_env!("WACOS_GOOGLE_CLIENT_ID").map(str::to_owned))?;
        let secret = std::env::var("WACOS_GOOGLE_CLIENT_SECRET")
            .ok()
            .or_else(|| option_env!("WACOS_GOOGLE_CLIENT_SECRET").map(str::to_owned))?;
        Self {
            client_id: id,
            client_secret: secret,
        }
        .checked()
        .ok()
    }
}

#[derive(Clone, Default, Deserialize, Serialize)]
pub struct Settings {
    pub client: Option<DesktopClient>,
    pub refresh_token: Option<String>,
    pub default_calendar: Option<String>,
    pub local_default: bool,
    pub hidden: BTreeSet<String>,
}

impl Settings {
    pub fn read(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let bytes = read_small(path, 128 * 1024)?;
        let mut decoded = protect(&bytes, false)?;
        let result = serde_json::from_slice(&decoded).map_err(|_| Error::Storage);
        decoded.fill(0);
        result
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let mut plain = serde_json::to_vec(self).map_err(|_| Error::Storage)?;
        let encrypted = protect(&plain, true);
        plain.fill(0);
        comum::ajustes::gravar_texto_atomico_sem_trava(path, &encrypted?)
            .map_err(|_| Error::Storage)
    }
}

fn read_small(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let file = std::fs::File::open(path).map_err(|_| Error::Storage)?;
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Error::Storage)?;
    if bytes.len() as u64 > limit {
        return Err(Error::Storage);
    }
    Ok(bytes)
}

fn protect(bytes: &[u8], encrypt: bool) -> Result<Vec<u8>> {
    if bytes.is_empty() {
        return Err(Error::Storage);
    }
    unsafe {
        let input = CRYPT_INTEGER_BLOB {
            cbData: bytes.len().try_into().map_err(|_| Error::Storage)?,
            pbData: bytes.as_ptr() as *mut u8,
        };
        let mut output = CRYPT_INTEGER_BLOB::default();
        if encrypt {
            CryptProtectData(
                &input,
                w!("WacOS Google Calendar"),
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                None,
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
        .map_err(|_| Error::Storage)?;
        let result = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        std::ptr::write_bytes(output.pbData, 0, output.cbData as usize);
        let _ = LocalFree(HLOCAL(output.pbData.cast()));
        Ok(result)
    }
}

struct Handle(*mut c_void);
impl Handle {
    fn new(raw: *mut c_void) -> Result<Self> {
        if raw.is_null() {
            Err(Error::Network)
        } else {
            Ok(Self(raw))
        }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn https(host: &str, verb: &str, path: &str, headers: &str, data: &[u8]) -> Result<(u32, Vec<u8>)> {
    #[cfg(test)]
    if let Some(response) = tests::fake_response(host, verb, path, headers, data) {
        return response;
    }
    unsafe {
        let session = Handle::new(WinHttpOpen(
            w!("WacOS-Calendar/1.0"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))?;
        WinHttpSetTimeouts(session.0, 8000, 8000, 12000, 12000).map_err(|_| Error::Network)?;
        let connection = Handle::new(WinHttpConnect(
            session.0,
            pc(&wz(host)),
            INTERNET_DEFAULT_HTTPS_PORT,
            0,
        ))?;
        let request = Handle::new(WinHttpOpenRequest(
            connection.0,
            pc(&wz(verb)),
            pc(&wz(path)),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        WinHttpSetOption(
            Some(request.0),
            WINHTTP_OPTION_REDIRECT_POLICY,
            Some(&WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_ne_bytes()),
        )
        .map_err(|_| Error::Network)?;
        let head = headers.encode_utf16().collect::<Vec<_>>();
        let len: u32 = data.len().try_into().map_err(|_| Error::Protocol)?;
        WinHttpSendRequest(
            request.0,
            Some(&head),
            (len > 0).then_some(data.as_ptr().cast()),
            len,
            len,
            0,
        )
        .map_err(|_| Error::Network)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(|_| Error::Network)?;
        let mut status = 0u32;
        let mut size = std::mem::size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status as *mut u32).cast()),
            &mut size,
            std::ptr::null_mut(),
        )
        .map_err(|_| Error::Network)?;
        let mut body = Vec::new();
        let mut buf = [0u8; 8192];
        loop {
            let mut received = 0u32;
            WinHttpReadData(
                request.0,
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
                &mut received,
            )
            .map_err(|_| Error::Network)?;
            if received == 0 {
                return Ok((status, body));
            }
            if body.len() + received as usize > MAX_RESPONSE {
                return Err(Error::Protocol);
            }
            body.extend_from_slice(&buf[..received as usize]);
        }
    }
}

fn status_error(status: u32) -> Error {
    match status {
        401 => Error::SignIn,
        403 => Error::Denied,
        404 | 410 => Error::Missing,
        409 | 412 => Error::Conflict,
        _ => Error::Http(status),
    }
}

fn form(params: &[(&str, &str)]) -> String {
    params
        .iter()
        .map(|(name, value)| format!("{name}={}", url_encode(value)))
        .collect::<Vec<_>>()
        .join("&")
}

fn random_hex(bytes: usize) -> Result<String> {
    let mut buffer = vec![0; bytes];
    getrandom::fill(&mut buffer).map_err(|_| Error::Protocol)?;
    Ok(buffer.iter().map(|b| format!("{b:02x}")).collect())
}

fn challenge(verifier: &str) -> String {
    const BASE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let hash = Sha256::digest(verifier.as_bytes());
    let mut result = String::new();
    for chunk in hash.chunks(3) {
        let (a, b, c) = (
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        );
        for index in [
            a >> 2,
            ((a & 3) << 4) | (b >> 4),
            ((b & 15) << 2) | (c >> 6),
            c & 63,
        ]
        .into_iter()
        .take(chunk.len() + 1)
        {
            result.push(BASE[index as usize] as char);
        }
    }
    result
}

fn unquote(value: &str) -> Option<String> {
    let mut input = value.bytes();
    let mut bytes = Vec::new();
    while let Some(byte) = input.next() {
        bytes.push(match byte {
            b'+' => b' ',
            b'%' => {
                (input.next()?.to_ascii_lowercase() as char).to_digit(16)? as u8 * 16
                    + (input.next()?.to_ascii_lowercase() as char).to_digit(16)? as u8
            }
            other => other,
        });
    }
    String::from_utf8(bytes).ok()
}

fn callback(target: &str, expected_state: &str) -> Option<Result<String>> {
    let (path, query) = target.split_once('?')?;
    if path != CALLBACK {
        return None;
    }
    let mut state = None;
    let mut code = None;
    let mut refused = false;
    for (name, value) in query.split('&').filter_map(|p| p.split_once('=')) {
        match name {
            "state" if state.is_none() => state = Some(unquote(value)?),
            "code" if code.is_none() => code = Some(unquote(value)?),
            "error" => refused = true,
            "state" | "code" => return None,
            _ => {}
        }
    }
    if state.as_deref() != Some(expected_state) {
        return None;
    }
    if refused {
        Some(Err(Error::Cancelled))
    } else {
        code.filter(|c| !c.is_empty()).map(Ok)
    }
}

pub struct Login {
    listener: TcpListener,
    client: DesktopClient,
    state: String,
    verifier: String,
    redirect: String,
    pub url: String,
}

impl Login {
    pub fn start(client: DesktopClient) -> Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|_| Error::Network)?;
        listener.set_nonblocking(true).map_err(|_| Error::Network)?;
        let redirect = format!(
            "http://127.0.0.1:{}{CALLBACK}",
            listener.local_addr().map_err(|_| Error::Network)?.port()
        );
        let verifier = random_hex(32)?;
        let state = random_hex(32)?;
        let params = form(&[
            ("client_id", &client.client_id),
            ("redirect_uri", &redirect),
            ("response_type", "code"),
            ("scope", SCOPES),
            ("state", &state),
            ("code_challenge", &challenge(&verifier)),
            ("code_challenge_method", "S256"),
            ("access_type", "offline"),
            ("prompt", "consent select_account"),
        ]);
        let url = format!("https://accounts.google.com/o/oauth2/v2/auth?{params}");
        Ok(Self {
            listener,
            client,
            state,
            verifier,
            redirect,
            url,
        })
    }

    pub fn wait(self) -> Result<Client> {
        let deadline = Instant::now() + Duration::from_secs(180);
        while Instant::now() < deadline {
            let mut stream = match self.listener.accept() {
                Ok((s, _)) => s,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(50));
                    continue;
                }
                Err(_) => return Err(Error::Network),
            };
            let answer = read_callback(&mut stream, &self.state);
            let (status, message) = match &answer {
                Some(Ok(_)) => (
                    "200 OK",
                    "Authorization received. Return to WacOS Calendar to finish connecting.",
                ),
                Some(Err(_)) => (
                    "200 OK",
                    "Google Calendar authorization was canceled. You can close this tab.",
                ),
                None => ("400 Bad Request", "Invalid Calendar sign-in request."),
            };
            let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
            let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{message}", message.len());
            let Some(answer) = answer else { continue };
            let code = answer?;
            let token = request_token(
                &self.client,
                &[
                    ("code", &code),
                    ("code_verifier", &self.verifier),
                    ("redirect_uri", &self.redirect),
                    ("grant_type", "authorization_code"),
                ],
                None,
            )?;
            return Ok(Client {
                desktop: self.client,
                token,
            });
        }
        Err(Error::Timeout)
    }
}

fn read_callback(stream: &mut TcpStream, state: &str) -> Option<Result<String>> {
    stream
        .set_read_timeout(Some(Duration::from_millis(400)))
        .ok()?;
    let mut reader = std::io::BufReader::new(stream.take(8192));
    let mut first_line = String::new();
    std::io::BufRead::read_line(&mut reader, &mut first_line).ok()?;
    let mut words = first_line.split_whitespace();
    if words.next()? != "GET" {
        return None;
    }
    callback(words.next()?, state)
}

#[derive(Clone)]
struct Token {
    access: String,
    refresh: String,
    expires: Instant,
}

fn request_token(
    client: &DesktopClient,
    params: &[(&str, &str)],
    prior: Option<&str>,
) -> Result<Token> {
    let mut pairs = vec![
        ("client_id", client.client_id.as_str()),
        ("client_secret", client.client_secret.as_str()),
    ];
    pairs.extend_from_slice(params);
    let (status, body) = https(
        TOKEN_HOST,
        "POST",
        "/token",
        "Content-Type: application/x-www-form-urlencoded\r\n",
        form(&pairs).as_bytes(),
    )?;
    let json: Value = serde_json::from_slice(&body).map_err(|_| Error::Protocol)?;
    if !(200..300).contains(&status) {
        return Err(match json["error"].as_str() {
            Some("invalid_grant") => Error::SignIn,
            Some("invalid_client" | "unauthorized_client") => Error::Client,
            _ => status_error(status),
        });
    }
    let valid = |key: &str| {
        json[key]
            .as_str()
            .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_graphic()))
    };
    let Some(access) = valid("access_token") else {
        return Err(Error::Protocol);
    };
    let Some(refresh) = valid("refresh_token").or(prior) else {
        return Err(Error::SignIn);
    };
    if let Some(scope) = json["scope"].as_str() {
        if !SCOPES
            .split_whitespace()
            .all(|required| scope.split_whitespace().any(|s| s == required))
        {
            return Err(Error::SignIn);
        }
    }
    let duration = json["expires_in"].as_u64().unwrap_or(3600).clamp(1, 86400);
    Ok(Token {
        access: access.into(),
        refresh: refresh.into(),
        expires: Instant::now() + Duration::from_secs(duration.saturating_sub(45)),
    })
}

#[derive(Clone)]
pub struct Client {
    desktop: DesktopClient,
    token: Token,
}

#[derive(Clone, Debug)]
pub struct Calendar {
    pub id: String,
    pub name: String,
    pub primary: bool,
    pub writable: bool,
}

#[derive(Clone, Debug)]
pub struct Event {
    pub id: String,
    pub calendar_id: String,
    pub etag: String,
    pub draft: Draft,
    pub editable: bool,
    pub guests: bool,
    pub recurring: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Draft {
    pub title: String,
    pub start: i64,
    pub end: i64,
    pub all_day: bool,
    pub notes: String,
}

impl Draft {
    fn patch(&self, previous: Option<&Self>) -> Result<Value> {
        if self.end <= self.start || self.title.trim().is_empty() {
            return Err(Error::Dates);
        }
        let mut fields = serde_json::Map::new();
        if previous.is_none_or(|p| self.title != p.title) {
            fields.insert("summary".into(), json!(self.title));
        }
        if previous.is_none_or(|p| self.notes != p.notes) {
            fields.insert("description".into(), json!(self.notes));
        }
        if previous
            .is_none_or(|p| self.start != p.start || self.end != p.end || self.all_day != p.all_day)
        {
            fields.insert("start".into(), event_date(self.start, self.all_day)?);
            fields.insert("end".into(), event_date(self.end, self.all_day)?);
        }
        Ok(Value::Object(fields))
    }
}

fn event_date(minute: i64, all_day: bool) -> Result<Value> {
    let utc = DateTime::<Utc>::from_timestamp(minute.checked_mul(60).ok_or(Error::Dates)?, 0)
        .ok_or(Error::Dates)?;
    Ok(if all_day {
        json!({"date": utc.with_timezone(&Local).format("%Y-%m-%d").to_string()})
    } else {
        json!({"dateTime": utc.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)})
    })
}

fn event_minute(value: &Value) -> Option<(i64, bool)> {
    if let Some(raw) = value["date"].as_str() {
        let local = NaiveDate::parse_from_str(raw, "%Y-%m-%d")
            .ok()?
            .and_hms_opt(0, 0, 0)?;
        let time = Local.from_local_datetime(&local).earliest()?;
        return Some((time.timestamp().div_euclid(60), true));
    }
    let time = DateTime::parse_from_rfc3339(value["dateTime"].as_str()?).ok()?;
    Some((time.timestamp().div_euclid(60), false))
}

fn event_from_json(v: &Value, cal: &Calendar) -> Option<Event> {
    if v["status"].as_str() == Some("cancelled") {
        return None;
    }
    let (start, all_day) = event_minute(&v["start"])?;
    let (end, end_all_day) = event_minute(&v["end"])?;
    if all_day != end_all_day || end < start {
        return None;
    }
    let organizer = &v["organizer"];
    let editable = cal.writable
        && v["eventType"].as_str().unwrap_or("default") == "default"
        && v["locked"].as_bool() != Some(true)
        && (organizer["self"].as_bool() == Some(true)
            || organizer["email"].as_str() == Some(cal.id.as_str())
            || v["guestsCanModify"].as_bool() == Some(true)
            || organizer.is_null());
    Some(Event {
        id: v["id"].as_str()?.into(),
        calendar_id: cal.id.clone(),
        etag: v["etag"].as_str().unwrap_or("").into(),
        draft: Draft {
            title: v["summary"].as_str().unwrap_or("").to_string(),
            start,
            end: if all_day { end } else { end.max(start + 1) },
            all_day,
            notes: v["description"].as_str().unwrap_or("").into(),
        },
        editable,
        guests: v["attendees"]
            .as_array()
            .is_some_and(|guests| guests.iter().any(|g| g["self"].as_bool() != Some(true))),
        recurring: v["recurringEventId"].is_string(),
    })
}

pub struct Snapshot {
    pub calendars: Vec<Calendar>,
    pub events: Vec<(String, Result<Vec<Event>>)>,
}

impl Client {
    pub fn existing(desktop: DesktopClient, refresh: String) -> Self {
        Self {
            desktop,
            token: Token {
                access: String::new(),
                refresh,
                expires: Instant::now(),
            },
        }
    }

    pub fn refresh_token(&self) -> &str {
        &self.token.refresh
    }

    fn renew(&mut self) -> Result<()> {
        let refresh = &self.token.refresh;
        self.token = request_token(
            &self.desktop,
            &[("refresh_token", refresh), ("grant_type", "refresh_token")],
            Some(refresh),
        )?;
        Ok(())
    }

    fn api(
        &mut self,
        method: &str,
        path: &str,
        body: Option<&Value>,
        etag: Option<&str>,
    ) -> Result<Value> {
        if self.token.expires <= Instant::now() {
            self.renew()?;
        }
        let data = body
            .map(serde_json::to_vec)
            .transpose()
            .map_err(|_| Error::Protocol)?
            .unwrap_or_default();
        let send = |token: &Token| {
            let mut headers = format!(
                "Authorization: Bearer {}\r\nAccept: application/json\r\n",
                token.access
            );
            if !data.is_empty() {
                headers.push_str("Content-Type: application/json; charset=utf-8\r\n");
            }
            if let Some(tag) = etag {
                if tag.is_empty() || tag.bytes().any(|b| !b.is_ascii_graphic()) {
                    return Err(Error::Conflict);
                }
                headers.push_str(&format!("If-Match: {tag}\r\n"));
            }
            https(GOOGLE, method, path, &headers, &data)
        };
        let (mut status, mut data) = send(&self.token)?;
        if status == 401 {
            self.renew()?;
            (status, data) = send(&self.token)?;
        }
        if !(200..300).contains(&status) {
            return Err(status_error(status));
        }
        if data.is_empty() {
            Ok(Value::Null)
        } else {
            serde_json::from_slice(&data).map_err(|_| Error::Protocol)
        }
    }

    fn pages(&mut self, path: &str) -> Result<Vec<Value>> {
        let mut result = Vec::new();
        let mut next: Option<String> = None;
        for _ in 0..64 {
            let url = if let Some(token) = next.as_ref() {
                format!("{path}&pageToken={}", url_encode(token))
            } else {
                path.to_owned()
            };
            let mut response = self.api("GET", &url, None, None)?;
            if let Some(events) = response["items"].as_array_mut() {
                result.append(events);
            }
            next = response["nextPageToken"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            if next.is_none() {
                return Ok(result);
            }
        }
        Err(Error::Protocol)
    }

    pub fn snapshot(
        &mut self,
        start: i64,
        end: i64,
        hidden: &BTreeSet<String>,
    ) -> Result<Snapshot> {
        let calendars: Vec<_> = self
            .pages("/calendar/v3/users/me/calendarList?maxResults=250")?
            .iter()
            .filter_map(|v| {
                let id = v["id"].as_str()?.to_owned();
                let name = v["summaryOverride"]
                    .as_str()
                    .or_else(|| v["summary"].as_str())
                    .unwrap_or(&id)
                    .to_owned();
                Some(Calendar {
                    id,
                    name,
                    primary: v["primary"].as_bool() == Some(true),
                    writable: matches!(v["accessRole"].as_str(), Some("writer" | "owner")),
                })
            })
            .collect();
        let low = event_date(start, false)?;
        let high = event_date(end, false)?;
        let query = form(&[
            ("timeMin", low["dateTime"].as_str().ok_or(Error::Dates)?),
            ("timeMax", high["dateTime"].as_str().ok_or(Error::Dates)?),
            ("singleEvents", "true"),
            ("showDeleted", "false"),
            ("maxResults", "250"),
        ]);
        let mut events = Vec::new();
        for calendar in calendars.iter().filter(|c| !hidden.contains(&c.id)) {
            let path = format!(
                "/calendar/v3/calendars/{}/events?{query}",
                url_encode(&calendar.id)
            );
            let fetched = self.pages(&path).map(|rows| {
                rows.iter()
                    .filter_map(|v| event_from_json(v, calendar))
                    .collect()
            });
            if matches!(fetched, Err(Error::SignIn)) {
                return Err(Error::SignIn);
            }
            events.push((calendar.id.clone(), fetched));
        }
        Ok(Snapshot { calendars, events })
    }

    pub fn create(&mut self, cal: &Calendar, draft: &Draft) -> Result<Event> {
        if !cal.writable {
            return Err(Error::Denied);
        }
        let mut body = draft.patch(None)?;
        body["id"] = json!(random_hex(16)?);
        let path = format!("/calendar/v3/calendars/{}/events", url_encode(&cal.id));
        let result = self.api("POST", &path, Some(&body), None)?;
        event_from_json(&result, cal).ok_or(Error::Protocol)
    }

    pub fn edit(&mut self, cal: &Calendar, event: &Event, draft: &Draft) -> Result<Event> {
        if !cal.writable || !event.editable || cal.id != event.calendar_id {
            return Err(Error::Denied);
        }
        let body = draft.patch(Some(&event.draft))?;
        if body.as_object().is_some_and(|m| m.is_empty()) {
            return Ok(event.clone());
        }
        let path = mutation_path(event);
        let result = self.api("PATCH", &path, Some(&body), Some(&event.etag))?;
        event_from_json(&result, cal).ok_or(Error::Protocol)
    }

    pub fn delete(&mut self, event: &Event) -> Result<()> {
        if !event.editable {
            return Err(Error::Denied);
        }
        self.api("DELETE", &mutation_path(event), None, Some(&event.etag))?;
        Ok(())
    }
}

fn mutation_path(event: &Event) -> String {
    format!(
        "/calendar/v3/calendars/{}/events/{}{}",
        url_encode(&event.calendar_id),
        url_encode(&event.id),
        if event.guests { "?sendUpdates=all" } else { "" }
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::VecDeque;

    struct Exchange {
        host: &'static str,
        verb: &'static str,
        path: &'static str,
        header: &'static str,
        body: &'static str,
        status: u32,
        response: Value,
    }

    thread_local! {
        static HTTP: RefCell<Option<VecDeque<Exchange>>> = const { RefCell::new(None) };
    }

    pub(super) fn fake_response(
        host: &str,
        verb: &str,
        path: &str,
        headers: &str,
        data: &[u8],
    ) -> Option<Result<(u32, Vec<u8>)>> {
        HTTP.with(|mock| {
            let mut mock = mock.borrow_mut();
            let expected = mock
                .as_mut()?
                .pop_front()
                .expect("unexpected Google request");
            assert_eq!(host, expected.host);
            assert_eq!(verb, expected.verb);
            assert!(path.starts_with(expected.path), "{path}");
            assert!(headers.contains(expected.header));
            assert!(std::str::from_utf8(data).unwrap().contains(expected.body));
            let body = if expected.status == 204 {
                Vec::new()
            } else {
                serde_json::to_vec(&expected.response).unwrap()
            };
            Some(Ok((expected.status, body)))
        })
    }

    #[test]
    fn pkce_matches_the_rfc_example_and_requires_the_callback_state() {
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        assert_eq!(
            callback("/google-calendar?code=4%2Fa&state=expected", "expected"),
            Some(Ok("4/a".into()))
        );
        assert_eq!(
            callback("/google-calendar?code=bad&state=wrong", "expected"),
            None
        );
        assert_eq!(
            callback(
                "/google-calendar?code=bad&state=expected&state=wrong",
                "expected"
            ),
            None
        );
        assert_eq!(
            callback(
                "/google-calendar?error=access_denied&state=expected",
                "expected"
            ),
            Some(Err(Error::Cancelled))
        );
    }

    #[test]
    fn loopback_sign_in_exchanges_the_callback_code() {
        let flow = Login::start(DesktopClient {
            client_id: "calendar-demo.apps.googleusercontent.com".into(),
            client_secret: "test".into(),
        })
        .unwrap();
        let address = flow.listener.local_addr().unwrap();
        let state = flow.state.clone();
        let browser = std::thread::spawn(move || {
            for (state, status) in [("wrong", "400 Bad Request"), (&state, "200 OK")] {
                let mut socket =
                    TcpStream::connect_timeout(&address, Duration::from_secs(3)).unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                write!(socket, "GET {CALLBACK}?code=browser-code&state={state} HTTP/1.1\r\nHost: {address}\r\n\r\n").unwrap();
                let mut response = String::new();
                socket.read_to_string(&mut response).unwrap();
                assert!(response.starts_with(&format!("HTTP/1.1 {status}")));
            }
        });
        HTTP.with(|mock| {
            *mock.borrow_mut() = Some(VecDeque::from([Exchange {
                host: TOKEN_HOST,
                verb: "POST",
                path: "/token",
                header: "Content-Type: application/x-www-form-urlencoded",
                body: "code=browser-code&code_verifier=",
                status: 200,
                response: json!({"access_token": "access-demo", "refresh_token": "refresh-demo", "expires_in": 3600}),
            }]));
        });
        let result = flow.wait().unwrap();
        browser.join().unwrap();
        assert_eq!(result.refresh_token(), "refresh-demo");
        HTTP.with(|mock| assert!(mock.borrow_mut().take().unwrap().is_empty()));
    }

    #[test]
    fn patch_only_replaces_edited_fields_and_preserves_the_timezone_for_unchanged_dates() {
        let before = Draft {
            title: "Team meeting".into(),
            start: 30,
            end: 60,
            ..Default::default()
        };
        let after = Draft {
            notes: "Meet at the café".into(),
            ..before.clone()
        };
        assert_eq!(
            after.patch(Some(&before)),
            Ok(json!({"description": "Meet at the café"}))
        );
        assert_eq!(
            event_minute(&json!({"dateTime": "1970-01-01T02:30:00+02:00"})),
            Some((30, false))
        );
        let start = event_minute(&json!({"date": "2026-12-25"})).unwrap().0;
        assert_eq!(event_date(start, true), Ok(json!({"date": "2026-12-25"})));
    }

    #[test]
    fn invitation_is_read_only_and_occurrence_has_its_own_google_id() {
        let cal = Calendar {
            id: "team@example.com".into(),
            name: "Equipe".into(),
            primary: false,
            writable: true,
        };
        let mut data = json!({"id": "s/2026", "etag": "\"1\"", "start": {"date": "2026-12-25"}, "end": {"date": "2026-12-26"},
            "organizer": {"email": "other@example.com"}, "recurringEventId": "series"});
        let event = event_from_json(&data, &cal).unwrap();
        assert!(!event.editable);
        assert!(event.recurring);
        assert!(mutation_path(&event).ends_with("/s%2F2026"));
        data["organizer"]["email"] = json!(cal.id);
        assert!(event_from_json(&data, &cal).unwrap().editable);
    }

    #[test]
    fn google_sync_reads_multiple_calendars_and_writes_with_version_checks() {
        let make_event = |tag, title| {
            json!({
                "id": "event1", "summary": title, "etag": tag,
                "organizer": {"self": true},
                "start": {"dateTime": "2026-12-10T12:00:00Z"}, "end": {"dateTime": "2026-12-10T13:00:00Z"},
            })
        };
        let mut created = make_event("\"v1\"", "Created");
        created["description"] = json!("Notes");
        let mut updated = make_event("\"v2\"", "Updated");
        updated["description"] = json!("Notes");
        let ex = |verb, path, header, body, status, response| Exchange {
            host: GOOGLE,
            verb,
            path,
            header,
            body,
            status,
            response,
        };
        HTTP.with(|mock| mock.replace(Some(VecDeque::from([
            Exchange { host: TOKEN_HOST, verb: "POST", path: "/token", header: "application/x-www-form-urlencoded",
                body: "grant_type=refresh%5Ftoken", status: 200, response: json!({"access_token": "mock_access", "expires_in": 3600}) },
            ex("GET", "/calendar/v3/users/me/calendarList?maxResults=250", "Bearer mock_access", "", 200,
                json!({"items": [{"id": "main@example.com", "summary": "Personal", "primary": true, "accessRole": "owner"}], "nextPageToken": "pg2"})),
            ex("GET", "/calendar/v3/users/me/calendarList?maxResults=250&pageToken=pg2", "Bearer mock_access", "", 200,
                json!({"items": [{"id": "study@example.com", "summary": "Study", "accessRole": "reader"}]})),
            ex("GET", "/calendar/v3/calendars/main%40example.com/events?timeMin=", "Bearer mock_access", "", 200, json!({"items": [make_event("\"existing\"", "Existing")]})),
            ex("GET", "/calendar/v3/calendars/study%40example.com/events?timeMin=", "Bearer mock_access", "", 200, json!({"items": []})),
            ex("POST", "/calendar/v3/calendars/main%40example.com/events", "Bearer mock_access", r#""summary":"Created""#, 200, created),
            ex("PATCH", "/calendar/v3/calendars/main%40example.com/events/event1", "If-Match: \"v1\"", r#"{"summary":"Updated"}"#, 200, updated),
            ex("DELETE", "/calendar/v3/calendars/main%40example.com/events/event1", "If-Match: \"v2\"", "", 412, json!({})),
            ex("DELETE", "/calendar/v3/calendars/main%40example.com/events/event1", "If-Match: \"v2\"", "", 204, Value::Null),
        ]))));
        let desktop = DesktopClient {
            client_id: "mock.apps.googleusercontent.com".into(),
            client_secret: "mock".into(),
        };
        let mut client = Client::existing(desktop, "mock_refresh".into());
        let snapshot = client
            .snapshot(29_940_000, 29_995_000, &BTreeSet::new())
            .unwrap();
        assert_eq!(snapshot.calendars.len(), 2);
        assert!(!snapshot.calendars[1].writable);
        assert_eq!(
            snapshot.events[0].1.as_ref().unwrap()[0].draft.title,
            "Existing"
        );
        let draft = Draft {
            title: "Created".into(),
            start: 29_946_960,
            end: 29_947_020,
            notes: "Notes".into(),
            ..Draft::default()
        };
        let event = client.create(&snapshot.calendars[0], &draft).unwrap();
        let changed = Draft {
            title: "Updated".into(),
            ..event.draft.clone()
        };
        let saved = client
            .edit(&snapshot.calendars[0], &event, &changed)
            .unwrap();
        assert_eq!(saved.etag, "\"v2\"");
        assert_eq!(client.delete(&saved), Err(Error::Conflict));
        assert_eq!(client.delete(&saved), Ok(()));
        assert!(HTTP.with(|mock| mock.borrow().as_ref().unwrap().is_empty()));
    }

    #[test]
    fn settings_round_trip_using_windows_protection() {
        let path =
            std::env::temp_dir().join(format!("wacos-calendar-{}.bin", random_hex(12).unwrap()));
        let settings = Settings {
            refresh_token: Some("test-refresh-value".into()),
            ..Settings::default()
        };
        settings.save(&path).unwrap();
        let on_disk = std::fs::read(&path).unwrap();
        assert!(!on_disk
            .windows(b"test-refresh-value".len())
            .any(|fragment| fragment == b"test-refresh-value"));
        assert_eq!(
            Settings::read(&path).unwrap().refresh_token,
            settings.refresh_token
        );
        std::fs::remove_file(path).unwrap();
    }
}
