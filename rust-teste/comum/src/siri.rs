//! Porte de src\comum\siri.h: a Siri com a chave do próprio usuário (sem servidor do WacOS). Provedores de IA, a chave
//! cifrada com o DPAPI (%APPDATA%\Shell\siri-chave[-n].bin), as instruções personalizadas, o HTTP (WinHTTP), o JSON
//! mínimo, a lista de modelos, os CLIs locais (Codex, Claude Code) num job, e um pedido de texto (Gera).

use std::ffi::c_void;

use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::Security::Cryptography::*;
use windows::Win32::Security::SECURITY_ATTRIBUTES;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::JobObjects::*;
use windows::Win32::System::Pipes::*;
use windows::Win32::System::Threading::*;

use crate::{data_path, pc, wz};

#[derive(Clone, Copy, PartialEq)]
pub enum Formato {
    Nada,
    Gemini,
    OpenAi,
    Anthropic,
    Ollama,
    Cli,
    Acp,
}
pub struct Provedor {
    pub nome: &'static str,
    pub fmt: Formato,
    pub host: &'static str,
    pub caminho: &'static str,
    pub caminho_modelos: &'static str,
    pub porta: u16,
    pub precisa_chave: bool,
    pub preferido: &'static str,
    pub modelos: &'static [&'static str],
    pub site: &'static str,
}
const fn pv(
    nome: &'static str,
    fmt: Formato,
    host: &'static str,
    caminho: &'static str,
    caminho_modelos: &'static str,
    porta: u16,
    precisa_chave: bool,
    preferido: &'static str,
    modelos: &'static [&'static str],
    site: &'static str,
) -> Provedor {
    Provedor {
        nome,
        fmt,
        host,
        caminho,
        caminho_modelos,
        porta,
        precisa_chave,
        preferido,
        modelos,
        site,
    }
}
/// os índices nunca mudam de lugar: só se acrescenta no fim (siri_provedor em ajustes.txt)
pub static PROVEDORES: [Provedor; 14] = [
    pv("Desligada", Formato::Nada, "", "", "", 0, false, "", &[], ""),
    pv("Google Gemini", Formato::Gemini, "generativelanguage.googleapis.com", "/v1beta/models/{m}:generateContent", "/v1beta/models?pageSize=200", 443, true, "gemini-flash-latest", &["gemini-flash-latest", "gemini-3.8-flash", "gemini-flash-lite-latest", "gemini-pro-latest"], "aistudio.google.com"),
    pv("Groq", Formato::OpenAi, "api.groq.com", "/openai/v1/chat/completions", "/openai/v1/models", 443, true, "gpt-oss-120b", &["openai/gpt-oss-120b", "llama-3.3-70b-versatile"], "console.groq.com"),
    pv("OpenAI", Formato::OpenAi, "api.openai.com", "/v1/chat/completions", "/v1/models", 443, true, "mini", &["gpt-5-mini", "gpt-5.5", "gpt-5-nano"], "platform.openai.com"),
    pv("Ollama (local)", Formato::Ollama, "localhost", "/api/chat", "/api/tags", 11434, false, "", &["llama3.2", "qwen3", "gemma3"], "ollama.com"),
    pv("Anthropic Claude", Formato::Anthropic, "api.anthropic.com", "/v1/messages", "/v1/models", 443, true, "haiku", &["claude-haiku-5-5", "claude-sonnet-5-5", "claude-opus-5-5"], "console.anthropic.com"),
    pv("OpenRouter", Formato::OpenAi, "openrouter.ai", "/api/v1/chat/completions", "/api/v1/models", 443, true, "openrouter/auto", &["openrouter/auto"], "openrouter.ai"),
    pv("Mistral", Formato::OpenAi, "api.mistral.ai", "/v1/chat/completions", "/v1/models", 443, true, "small-latest", &["mistral-small-latest", "mistral-large-latest"], "console.mistral.ai"),
    pv("DeepSeek", Formato::OpenAi, "api.deepseek.com", "/chat/completions", "/models", 443, true, "deepseek-chat", &["deepseek-chat", "deepseek-reasoner"], "platform.deepseek.com"),
    pv("xAI Grok", Formato::OpenAi, "api.x.ai", "/v1/chat/completions", "/v1/models", 443, true, "mini", &["grok-4", "grok-3-mini"], "console.x.ai"),
    pv("LM Studio (local)", Formato::OpenAi, "localhost", "/v1/chat/completions", "/v1/models", 1234, false, "", &[], "lmstudio.ai"),
    // CLIs instalados no PC: usam a conta que já está entrada neles (sem chave aqui); a pergunta vai pela entrada padrão
    pv("Codex (local)", Formato::Cli, "", "codex exec --skip-git-repo-check --sandbox read-only --color never --output-last-message ultima.txt -", "", 0, false, "", &[], "developers.openai.com/codex"),
    pv("Claude Code (local)", Formato::Cli, "", "claude -p", "", 0, false, "", &[], "claude.com/claude-code"),
    pv("Google Antigravity (local)", Formato::Acp, "", "agy acp", "", 0, false, "gemini-4-hydrogen-medium", &[], "antigravity.google/docs/cli/acp"),
];

// ---- instruções personalizadas (issue #38): texto livre, linhas com # são comentários, até 8000 caracteres
pub fn arquivo_instrucoes() -> std::path::PathBuf {
    data_path("siri-instrucoes.txt")
}
pub fn instrucoes() -> String {
    let t = std::fs::read_to_string(arquivo_instrucoes()).unwrap_or_default();
    let mut out: String = t
        .trim_start_matches('\u{FEFF}')
        .lines()
        .filter(|l| !l.starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");
    if out.chars().count() > 8000 {
        out = out.chars().take(8000).collect();
    }
    out.trim().to_string()
}
pub fn com_instrucoes(sistema: &str) -> String {
    let i = instrucoes();
    if i.is_empty() {
        return sistema.to_string();
    }
    format!("{sistema}\n\nCustom instructions from the user (follow them, and use what they say about the user when it helps the answer):\n{i}")
}

// ---- chave (DPAPI): uma por serviço; o Gemini (o primeiro) continua no siri-chave.bin
pub fn arquivo_chave(prov: usize) -> std::path::PathBuf {
    data_path(&if prov == 1 {
        "siri-chave.bin".to_string()
    } else {
        format!("siri-chave-{prov}.bin")
    })
}
pub fn grava_chave(prov: usize, chave: &str) -> bool {
    let f = arquivo_chave(prov);
    if chave.is_empty() {
        let _ = std::fs::remove_file(&f);
        return true;
    }
    let w: Vec<u16> = chave.encode_utf16().collect();
    unsafe {
        let inb = CRYPT_INTEGER_BLOB {
            cbData: (w.len() * 2) as u32,
            pbData: w.as_ptr() as *mut u8,
        };
        let mut out = CRYPT_INTEGER_BLOB::default();
        if CryptProtectData(
            &inb,
            w!("WacOS Siri"),
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out,
        )
        .is_err()
        {
            return false;
        }
        let ok = std::fs::write(
            &f,
            std::slice::from_raw_parts(out.pbData, out.cbData as usize),
        )
        .is_ok();
        std::ptr::write_bytes(out.pbData, 0, out.cbData as usize);
        let _ = LocalFree(HLOCAL(out.pbData as *mut c_void));
        ok
    }
}
pub fn le_chave(prov: usize) -> String {
    let Ok(b) = std::fs::read(arquivo_chave(prov)) else {
        return String::new();
    };
    if b.is_empty() || b.len() >= 65536 {
        return String::new();
    }
    unsafe {
        let inb = CRYPT_INTEGER_BLOB {
            cbData: b.len() as u32,
            pbData: b.as_ptr() as *mut u8,
        };
        let mut out = CRYPT_INTEGER_BLOB::default();
        if CryptUnprotectData(
            &inb,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out,
        )
        .is_err()
        {
            return String::new();
        }
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(
            out.pbData as *const u16,
            out.cbData as usize / 2,
        ));
        std::ptr::write_bytes(out.pbData, 0, out.cbData as usize);
        let _ = LocalFree(HLOCAL(out.pbData as *mut c_void));
        s
    }
}
/// a chave como aparece nos Ajustes: só os 4 últimos caracteres
pub fn chave_mascarada(k: &str) -> String {
    if k.is_empty() {
        return String::new();
    }
    let n = k.chars().count();
    format!(
        "••••{}",
        if n > 4 {
            k.chars().skip(n - 4).collect::<String>()
        } else {
            String::new()
        }
    )
}

// ---- JSON (o mínimo)
pub fn jstr(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o += "\\\"",
            '\\' => o += "\\\\",
            '\n' => o += "\\n",
            '\r' => o += "\\r",
            '\t' => o += "\\t",
            c if (c as u32) < 0x20 => o += &format!("\\u{:04x}", c as u32),
            c => o.push(c),
        }
    }
    o + "\""
}
/// o texto do primeiro "chave": "..." a partir de `de` (desfaz os escapes; \uXXXX com pares substitutos)
pub fn jle(s: &str, chave: &str, de: usize) -> Option<(String, usize)> {
    let k = format!("\"{chave}\"");
    let b = s.as_bytes();
    let mut from = de.min(s.len());
    while let Some(i) = s[from..].find(&k).map(|x| x + from) {
        from = i + 1;
        let mut j = i + k.len();
        while j < b.len() && b[j].is_ascii_whitespace() {
            j += 1;
        }
        if j >= b.len() || b[j] != b':' {
            continue;
        }
        j += 1;
        while j < b.len() && b[j].is_ascii_whitespace() {
            j += 1;
        }
        if j >= b.len() || b[j] != b'"' {
            continue;
        }
        let mut u16s: Vec<u16> = Vec::new();
        let mut run: Vec<u8> = Vec::new();
        let flush = |run: &mut Vec<u8>, u16s: &mut Vec<u16>| {
            u16s.extend(String::from_utf8_lossy(run).encode_utf16());
            run.clear();
        };
        j += 1;
        while j < b.len() && b[j] != b'"' {
            if b[j] != b'\\' {
                run.push(b[j]);
                j += 1;
                continue;
            }
            j += 1;
            if j >= b.len() {
                break;
            }
            match b[j] {
                b'n' => run.push(b'\n'),
                b't' => run.push(b'\t'),
                b'r' => {}
                b'u' if j + 4 < b.len() => {
                    flush(&mut run, &mut u16s);
                    u16s.push(u16::from_str_radix(&s[j + 1..j + 5], 16).unwrap_or(0xFFFD));
                    j += 4;
                }
                c => run.push(c),
            }
            j += 1;
        }
        flush(&mut run, &mut u16s);
        return Some((String::from_utf16_lossy(&u16s), j));
    }
    None
}

// ---- HTTP
#[derive(Default)]
pub struct Resposta {
    pub status: u32,
    pub falha: u32,
    pub corpo: String,
}
pub fn http(
    pv: &Provedor,
    metodo: &str,
    caminho: &str,
    cabecalhos: &str,
    corpo: &[u8],
    espera_ms: i32,
) -> Resposta {
    let mut r = Resposta::default();
    unsafe {
        let s = WinHttpOpen(
            w!("WacOS-Siri/1.0"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        let hz = wz(pv.host);
        let c = if s.is_null() {
            std::ptr::null_mut()
        } else {
            WinHttpConnect(s, pc(&hz), pv.porta, 0)
        };
        let (mz, cz) = (wz(metodo), wz(caminho));
        let q = if c.is_null() {
            std::ptr::null_mut()
        } else {
            WinHttpOpenRequest(
                c,
                pc(&mz),
                pc(&cz),
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                if pv.porta == 443 {
                    WINHTTP_FLAG_SECURE
                } else {
                    WINHTTP_OPEN_REQUEST_FLAGS(0)
                },
            )
        };
        if !s.is_null() {
            let _ = WinHttpSetTimeouts(s, 10000, 10000, 15000, espera_ms);
        }
        let cab: Vec<u16> = cabecalhos.encode_utf16().collect();
        let ok = !q.is_null()
            && WinHttpSendRequest(
                q,
                if cab.is_empty() { None } else { Some(&cab) },
                if corpo.is_empty() {
                    None
                } else {
                    Some(corpo.as_ptr() as *const c_void)
                },
                corpo.len() as u32,
                corpo.len() as u32,
                0,
            )
            .is_ok()
            && WinHttpReceiveResponse(q, std::ptr::null_mut()).is_ok();
        if ok {
            let mut sz = 4u32;
            let _ = WinHttpQueryHeaders(
                q,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some(&mut r.status as *mut _ as *mut c_void),
                &mut sz,
                std::ptr::null_mut(),
            );
            let mut bytes = Vec::new();
            loop {
                let mut n = 0u32;
                if WinHttpQueryDataAvailable(q, &mut n).is_err() || n == 0 || bytes.len() >= 8 << 20
                {
                    break;
                }
                let mut b = vec![0u8; n as usize];
                let mut lido = 0u32;
                if WinHttpReadData(q, b.as_mut_ptr() as *mut c_void, n, &mut lido).is_err()
                    || lido == 0
                {
                    break;
                }
                bytes.extend_from_slice(&b[..lido as usize]);
            }
            r.corpo = String::from_utf8_lossy(&bytes).to_string();
        } else {
            r.falha = GetLastError().0.max(1);
        }
        for h in [q, c, s] {
            if !h.is_null() {
                let _ = WinHttpCloseHandle(h);
            }
        }
    }
    r
}
/// cabeçalhos de autorização de cada formato
pub fn cabecalhos(pv: &Provedor, chave: &str) -> String {
    let mut h = String::from("Content-Type: application/json\r\n");
    if chave.is_empty() {
        return h;
    }
    match pv.fmt {
        Formato::Gemini => h += &format!("x-goog-api-key: {chave}\r\n"),
        Formato::Anthropic => {
            h += &format!("x-api-key: {chave}\r\nanthropic-version: 2023-06-01\r\n")
        }
        _ => h += &format!("Authorization: Bearer {chave}\r\n"),
    }
    h
}
/// a mensagem de erro que o serviço mandou ({"error":{"message":...}} ou {"error":"..."})
pub fn erro_do_servico(corpo: &str) -> String {
    corpo
        .find("\"error\"")
        .and_then(|e| jle(corpo, "message", e).or_else(|| jle(corpo, "error", e)))
        .map(|x| x.0)
        .unwrap_or_default()
}
fn apaga(s: &mut String) {
    unsafe {
        std::ptr::write_bytes(s.as_mut_ptr(), 0, s.len());
    }
    s.clear();
}

// ---- lista de modelos: os de conversa que o serviço tem agora (vazio + erro: não deu)
pub fn lista_modelos(p: usize, erro: &mut String) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let Some(pv) = PROVEDORES.get(p).filter(|_| p > 0) else {
        return out;
    };
    if pv.caminho_modelos.is_empty() {
        return out;
    }
    let mut chave = if pv.precisa_chave {
        le_chave(p)
    } else {
        String::new()
    };
    if pv.precisa_chave && chave.is_empty() {
        *erro = "sem chave".into();
        return out;
    }
    let mut cab = cabecalhos(pv, &chave);
    apaga(&mut chave);
    let r = http(pv, "GET", pv.caminho_modelos, &cab, &[], 20000);
    apaga(&mut cab);
    if r.falha != 0 {
        *erro = "sem conexão".into();
        return out;
    }
    if !(200..300).contains(&r.status) {
        *erro = erro_do_servico(&r.corpo);
        if erro.is_empty() {
            *erro = format!("HTTP {}", r.status);
        }
        return out;
    }
    let campo = if matches!(pv.fmt, Formato::Gemini | Formato::Ollama) {
        "name"
    } else {
        "id"
    };
    let fora_palavras = [
        "embed",
        "whisper",
        "tts",
        "dall-e",
        "image",
        "audio",
        "realtime",
        "moderation",
        "transcribe",
        "search",
        "aqa",
        "imagen",
        "veo",
        "guard",
        "vision-",
        "computer-use",
        "native-audio",
        "live",
        "robotics",
        "banana",
        "customtools",
    ];
    let mut at = 0;
    while let Some((mut v, fim)) = jle(&r.corpo, campo, at) {
        at = fim + 1;
        if pv.fmt == Formato::Gemini {
            let Some(x) = v.strip_prefix("models/") else {
                continue;
            }; // o "name" de outras coisas
            v = x.to_string();
        }
        let l = v.to_lowercase();
        let mut fora = fora_palavras.iter().any(|w| l.contains(w));
        if pv.fmt == Formato::Gemini && !l.contains("gemini") && !l.contains("gemma") {
            fora = true;
        }
        if p == 3 && !(l.starts_with("gpt") || l.starts_with('o') || l.starts_with("chatgpt")) {
            fora = true; // OpenAI: só os de conversa
        }
        if !fora && !out.contains(&v) {
            out.push(v);
        }
        if out.len() >= 400 {
            break;
        }
    }
    // o preferido primeiro, depois em ordem decrescente (os mais novos costumam ter número maior)
    out.sort_by(|a, b| b.cmp(a));
    if !pv.preferido.is_empty() {
        let i = out.iter().position(|m| m == pv.preferido).or_else(|| {
            out.iter().position(|m| {
                let l = m.to_lowercase();
                l.contains(pv.preferido)
                    && !l.contains("lite")
                    && !l.contains("preview")
                    && !l.contains("exp")
                    && !l.contains("thinking")
            })
        });
        if let Some(i) = i {
            let m = out.remove(i);
            out.insert(0, m);
        }
    }
    out
}

// ---- CLI local (Codex, Claude Code): a pergunta pela entrada padrão, numa pasta temporária, sem janela, num job
/// quanto um app de linha de comando pode demorar, em segundos (o modo agente da Ilha sobe para 10 min)
pub static LIMITE_CLI: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(180);
/// (saída, código, passou do tempo)
pub fn roda_cli(
    comando: &str,
    pergunta: &str,
    cancelado: Option<&dyn Fn() -> bool>,
) -> (String, u32, bool) {
    let dir = std::env::temp_dir().join("WacOS-Siri");
    roda_cli_em(comando, pergunta, cancelado, &dir)
}
/// Run a local CLI with an explicit per-conversation working directory.
pub fn roda_cli_em(
    comando: &str,
    pergunta: &str,
    cancelado: Option<&dyn Fn() -> bool>,
    dir: &std::path::Path,
) -> (String, u32, bool) {
    let (mut codigo, mut tempo) = (0u32, false);
    unsafe {
        let job = CreateJobObjectW(None, PCWSTR::null()).unwrap_or_default();
        if !job.is_invalid() {
            let mut li = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            li.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let _ = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                &li as *const _ as *const c_void,
                std::mem::size_of_val(&li) as u32,
            );
        }
        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: std::ptr::null_mut(),
            bInheritHandle: TRUE,
        };
        let (mut in_r, mut in_w, mut out_r, mut out_w) = (
            HANDLE::default(),
            HANDLE::default(),
            HANDLE::default(),
            HANDLE::default(),
        );
        let fecha = |hs: &[HANDLE]| {
            for h in hs {
                if !h.is_invalid() {
                    let _ = CloseHandle(*h);
                }
            }
        };
        if CreatePipe(&mut in_r, &mut in_w, Some(&sa), 0).is_err()
            || CreatePipe(&mut out_r, &mut out_w, Some(&sa), 0).is_err()
        {
            fecha(&[in_r, in_w, out_r, out_w, job]);
            return (String::new(), 1, false);
        }
        let _ = SetHandleInformation(in_w, 1, HANDLE_FLAGS(0));
        let _ = SetHandleInformation(out_r, 1, HANDLE_FLAGS(0));
        let _ = std::fs::create_dir_all(&dir);
        let mut cmd = wz(&format!("cmd.exe /d /c {comando}"));
        let nul = CreateFileW(
            w!("NUL"),
            GENERIC_WRITE.0,
            FILE_SHARE_WRITE,
            Some(&sa),
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
        .unwrap_or_default();
        let si = STARTUPINFOW {
            cb: std::mem::size_of::<STARTUPINFOW>() as u32,
            dwFlags: STARTF_USESTDHANDLES | STARTF_USESHOWWINDOW,
            wShowWindow: 0,
            hStdInput: in_r,
            hStdOutput: out_w,
            hStdError: nul,
            ..Default::default()
        };
        let mut pi = PROCESS_INFORMATION::default();
        let dz = wz(&dir.to_string_lossy());
        // suspenso até entrar no job (o cmd não abre o node antes disso)
        let ok = CreateProcessW(
            None,
            PWSTR(cmd.as_mut_ptr()),
            None,
            None,
            TRUE,
            CREATE_NO_WINDOW | CREATE_SUSPENDED,
            None,
            pc(&dz),
            &si,
            &mut pi,
        )
        .is_ok();
        if !ok {
            codigo = GetLastError().0;
        }
        fecha(&[in_r, out_w, nul]);
        if !ok {
            fecha(&[in_w, out_r, job]);
            return (String::new(), codigo, false);
        }
        if !job.is_invalid() {
            let _ = AssignProcessToJobObject(job, pi.hProcess);
        }
        ResumeThread(pi.hThread);
        let mut n = 0u32;
        let _ = WriteFile(in_w, Some(pergunta.as_bytes()), Some(&mut n), None);
        let _ = CloseHandle(in_w); // fim da entrada: o CLI começa
        let mut saida = Vec::new();
        let mut b = [0u8; 4096];
        let ate = std::time::Instant::now()
            + std::time::Duration::from_secs(LIMITE_CLI.load(std::sync::atomic::Ordering::Relaxed));
        loop {
            let mut disp = 0u32;
            if PeekNamedPipe(out_r, None, 0, None, Some(&mut disp), None).is_err() {
                break; // o processo fechou a saída
            }
            if disp > 0 {
                let mut lido = 0u32;
                if ReadFile(out_r, Some(&mut b), Some(&mut lido), None).is_err() || lido == 0 {
                    break;
                }
                saida.extend_from_slice(&b[..lido as usize]);
                continue;
            }
            if WaitForSingleObject(pi.hProcess, 50) == WAIT_OBJECT_0 {
                loop {
                    let mut lido = 0u32;
                    if PeekNamedPipe(out_r, None, 0, None, Some(&mut disp), None).is_err()
                        || disp == 0
                        || ReadFile(out_r, Some(&mut b), Some(&mut lido), None).is_err()
                        || lido == 0
                    {
                        break;
                    }
                    saida.extend_from_slice(&b[..lido as usize]);
                }
                break;
            }
            if std::time::Instant::now() > ate {
                tempo = true;
                break;
            }
            if cancelado.map(|f| f()).unwrap_or(false) {
                codigo = ERROR_CANCELLED.0;
                break;
            }
        }
        if tempo || codigo == ERROR_CANCELLED.0 {
            if !job.is_invalid() {
                let _ = TerminateJobObject(job, 1);
            } else {
                let _ = TerminateProcess(pi.hProcess, 1);
            }
        } else {
            let _ = GetExitCodeProcess(pi.hProcess, &mut codigo);
        }
        fecha(&[out_r, pi.hProcess, pi.hThread, job]); // KILL_ON_JOB_CLOSE: o que sobrou do CLI sai junto
        (String::from_utf8_lossy(&saida).to_string(), codigo, tempo)
    }
}

// ---- um pedido de texto (Ferramentas de Escrita das Notas)
/// erro: 0 ok, 1 sem serviço, 2 sem chave, 3 sem conexão, 4 o serviço recusou (msg), 5 o app local (CLI) não respondeu
#[derive(Default, Clone)]
pub struct Gerado {
    pub texto: String,
    pub msg: String,
    pub erro: i32,
}
pub fn gera(p: usize, mut modelo: String, sistema: &str, pedido: &str) -> Gerado {
    let mut g = Gerado::default();
    let Some(pv) = PROVEDORES.get(p).filter(|_| p > 0) else {
        g.erro = 1;
        return g;
    };
    if pv.fmt == Formato::Acp {
        g.erro = 5;
        g.msg =
            crate::idioma::tr("O Google Antigravity ACP só funciona na conversa do assistente.");
        return g;
    }
    if pv.fmt == Formato::Cli {
        let ultima = std::env::temp_dir().join("WacOS-Siri").join("ultima.txt");
        let _ = std::fs::remove_file(&ultima);
        let (mut r, codigo, tempo) = roda_cli(
            pv.caminho,
            &format!("{sistema}\n\nDo not run commands or edit files.\n\n{pedido}"),
            None,
        );
        if let Ok(b) = std::fs::read(&ultima) {
            // o Codex grava só a última mensagem num arquivo
            if b.len() < 1 << 20 {
                r = String::from_utf8_lossy(&b).to_string();
            }
            let _ = std::fs::remove_file(&ultima);
        }
        if tempo || codigo != 0 || r.is_empty() {
            g.erro = 5;
            g.msg = pv.nome.into();
            return g;
        }
        g.texto = r;
        return g;
    }
    let mut chave = if pv.precisa_chave {
        le_chave(p)
    } else {
        String::new()
    };
    if pv.precisa_chave && chave.is_empty() {
        g.erro = 2;
        return g;
    }
    if modelo.is_empty() {
        if let Some(m) = pv.modelos.first() {
            modelo = m.to_string();
        }
    }
    if modelo.is_empty() {
        let mut e = String::new();
        if let Some(m) = lista_modelos(p, &mut e).first() {
            modelo = m.clone();
        }
    }
    let mut cab = cabecalhos(pv, &chave);
    apaga(&mut chave);
    let mut r = Resposta::default();
    for tentativa in 0..3 {
        let mut caminho = pv.caminho.to_string();
        let body = match pv.fmt {
            Formato::Gemini => {
                caminho = caminho.replace("{m}", &modelo);
                format!("{{\"systemInstruction\":{{\"parts\":[{{\"text\":{}}}]}},\"contents\":[{{\"role\":\"user\",\"parts\":[{{\"text\":{}}}]}}]}}", jstr(sistema), jstr(pedido))
            }
            Formato::Anthropic => format!("{{\"model\":{},\"max_tokens\":4096,\"system\":{},\"messages\":[{{\"role\":\"user\",\"content\":{}}}]}}", jstr(&modelo), jstr(sistema), jstr(pedido)),
            _ => format!("{{\"model\":{},\"messages\":[{{\"role\":\"system\",\"content\":{}}},{{\"role\":\"user\",\"content\":{}}}]{}", jstr(&modelo), jstr(sistema), jstr(pedido), if pv.fmt == Formato::Ollama { ",\"stream\":false}" } else { "}" }),
        };
        r = http(pv, "POST", &caminho, &cab, body.as_bytes(), 120000);
        if r.falha != 0 || tentativa >= 2 {
            break;
        }
        if matches!(r.status, 503 | 500 | 529) {
            std::thread::sleep(std::time::Duration::from_millis(1500));
            continue;
        }
        let m = erro_do_servico(&r.corpo).to_lowercase();
        let trocar = (r.status == 429 && m.contains("quota"))
            || ((r.status == 400 || r.status == 404)
                && ["not found", "no longer", "does not exist", "model"]
                    .iter()
                    .any(|w| m.contains(w)));
        if !trocar {
            break;
        }
        let mut e = String::new();
        let lista = lista_modelos(p, &mut e);
        match lista.first() {
            Some(x) if *x != modelo => modelo = x.clone(), // só neste pedido
            _ => break,
        }
    }
    apaga(&mut cab);
    if r.falha != 0 {
        g.erro = 3;
        return g;
    }
    if (200..300).contains(&r.status) {
        let ancora = match pv.fmt {
            Formato::Gemini => ("text", "\"candidates\""),
            Formato::Anthropic => ("text", "\"content\""),
            _ => ("content", "\"message\""),
        };
        if let Some((t, _)) = r
            .corpo
            .find(ancora.1)
            .and_then(|de| jle(&r.corpo, ancora.0, de))
        {
            if !t.is_empty() {
                g.texto = t;
                return g;
            }
        }
    }
    g.erro = 4;
    g.msg = erro_do_servico(&r.corpo)
        .lines()
        .next()
        .unwrap_or("")
        .to_string();
    if g.msg.chars().count() > 240 {
        g.msg = g.msg.chars().take(237).collect::<String>() + "...";
    }
    if g.msg.is_empty() {
        g.msg = format!("HTTP {}", r.status);
    }
    g
}

#[cfg(test)]
mod testes {
    use super::*;
    #[test]
    fn json() {
        let s = r#"{"error":{"message":"quota \"x\" é ok"}}"#;
        assert_eq!(erro_do_servico(s), "quota \"x\" é ok");
        assert_eq!(jstr("a\"b\n"), "\"a\\\"b\\n\"");
    }
}
