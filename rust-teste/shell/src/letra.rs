//! letra.cpp (PR #349, issue #342): a letra da música na Ilha Dinâmica e na barra de menus. O Windows (SMTC) manda o
//! título e o artista, mas quase nenhum app manda a letra, e o KuGou nem manda o tempo da música. Então: 1) um .lrc
//! local ou em cache; depois consulta LRCLIB e NetEase com a letra ligada na Ilha.
use std::sync::{Condvar, Mutex};

use serde_json::Value;
use comum::windows::core::PCWSTR;
use comum::windows::Win32::Globalization::{MultiByteToWideChar, MULTI_BYTE_TO_WIDE_CHAR_FLAGS};
use comum::windows::Win32::Networking::WinHttp::*;
use comum::{pc, wz};

use crate::{log, shell};

#[derive(Clone)]
struct Linha {
    t: f64,
    s: String,
}
#[derive(Default)]
struct Estado {
    acordar: bool,
    parar: bool,
    rodando: bool,
    buscando: bool,
    ped_t: String,
    ped_a: String,
    ped_dur: f64,
    linhas: Vec<Linha>,
    dur: f64,
}
static MX: Mutex<Option<Estado>> = Mutex::new(None);
static CV: Condvar = Condvar::new();

fn pasta() -> String {
    std::env::var("APPDATA").map(|a| format!("{a}\\Shell")).unwrap_or_default()
}
fn minus(s: &str) -> String {
    s.to_lowercase()
}
fn contem(onde: &str, o: &str) -> bool {
    !o.is_empty() && minus(onde).contains(&minus(o))
}
/// "如愿 (电影《我和我的父辈》主题曲)" -> "如愿": o parêntese e os espaços atrapalham a busca
fn simples(s: &str) -> String {
    let mut o = String::new();
    let mut dentro = 0;
    for c in s.chars() {
        match c {
            '(' | '[' | '（' => dentro += 1,
            ')' | ']' | '）' => {
                if dentro > 0 {
                    dentro -= 1
                }
            }
            ' ' | '\t' => {}
            _ if dentro == 0 => o.push(c),
            _ => {}
        }
    }
    o
}
/// tira o que vem entre parênteses/colchetes: "Rain (Live)" e "Rain" são a mesma faixa
fn limpo(s: &str) -> String {
    let mut o = String::new();
    let mut nivel = 0;
    for c in s.chars() {
        match c {
            '(' | '（' | '[' | '【' => nivel += 1,
            ')' | '）' | ']' | '】' => {
                if nivel > 0 {
                    nivel -= 1
                }
            }
            _ if nivel == 0 => o.push(c),
            _ => {}
        }
    }
    o.trim_matches(' ').to_string()
}
/// arquivo .lrc antigo costuma estar em GBK: se o UTF-8 der lixo, tenta o 936
fn decodifica(b: &[u8]) -> String {
    let o = String::from_utf8_lossy(b).to_string();
    let ruins = o.chars().filter(|&c| c == '\u{FFFD}').count();
    if !o.is_empty() && ruins * 8 > o.chars().count() {
        unsafe {
            let n = MultiByteToWideChar(936, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), b, None);
            if n > 0 {
                let mut w = vec![0u16; n as usize];
                MultiByteToWideChar(936, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), b, Some(&mut w));
                return String::from_utf16_lossy(&w);
            }
        }
    }
    o
}
fn ler_arquivo(p: &str) -> Option<String> {
    let mut b = std::fs::read(p).ok()?;
    if b.is_empty() || b.len() > 4 << 20 {
        return None;
    }
    if b.starts_with(&[0xEF, 0xBB, 0xBF]) {
        b.drain(..3);
    }
    let s = decodifica(&b);
    (!s.is_empty()).then_some(s)
}
fn nome_cache_segundos(t: &str, a: &str, dur: i64) -> String {
    let k = format!("{}\u{1f}{}\u{1f}{dur}", identidade(t), minus(a));
    caminho_cache(&k)
}
fn nome_cache(t: &str, a: &str, dur: f64) -> String {
    nome_cache_segundos(t, a, dur.round() as i64)
}
/// A mídia pode reportar duração diferente por alguns segundos da versão cuja letra já foi cacheada.
/// Mantém título/artista exatos e limita a busca ao mesmo intervalo já aceito pelos provedores.
fn duracoes_cache_vizinhas(dur: f64) -> Vec<i64> {
    if !dur.is_finite() || dur <= 1.0 || dur > i64::MAX as f64 {
        return Vec::new();
    }
    let base = dur.round() as i64;
    (1..=8).flat_map(|delta| [base - delta, base + delta]).filter(|&d| d > 1).collect()
}
fn caminho_cache(k: &str) -> String {
    let mut h: u64 = 1469598103934665603;
    for c in k.encode_utf16() {
        h ^= c as u64;
        h = h.wrapping_mul(1099511628211);
    }
    format!("{}\\letras\\{h:016x}.lrc", pasta())
}
// ---- LRC
fn ler_tag(s: &str) -> Option<f64> {
    let (m, g) = s.split_once(':')?;
    if m.is_empty() || !s.chars().all(|c| c.is_ascii_digit() || c == '.' || c == ':') {
        return None; // [ar:] [ti:] [length:]
    }
    Some(m.parse::<f64>().ok()? * 60.0 + g.parse::<f64>().unwrap_or(0.0))
}
fn parse_lrc(txt: &str) -> Vec<Linha> {
    let mut out = Vec::new();
    for ln in txt.split('\n') {
        let ln = ln.trim_end_matches(['\r', '\t']);
        let mut ts = Vec::new();
        let mut rest = ln;
        let mut meta = false;
        while rest.starts_with('[') {
            let Some(e) = rest.find(']') else { break };
            match ler_tag(&rest[1..e]) {
                Some(t) => ts.push(t),
                None => {
                    meta = true;
                    break;
                }
            }
            rest = &rest[e + 1..];
        }
        if meta || ts.is_empty() {
            continue;
        }
        let corpo = rest.trim_matches([' ', '\t']).to_string();
        for t in ts {
            out.push(Linha { t, s: corpo.clone() });
        }
    }
    out.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
    out
}
// ---- JSON mínimo (a resposta do NetEase é previsível: só algumas chaves)
fn pula_esp(s: &[u8], p: &mut usize) {
    while *p < s.len() && matches!(s[*p], b' ' | b'\t' | b'\n' | b'\r') {
        *p += 1;
    }
}
fn pega_str(s: &[u8], p: &mut usize) -> Option<String> {
    pula_esp(s, p);
    if *p >= s.len() || s[*p] != b'"' {
        return None;
    }
    *p += 1;
    let mut b: Vec<u8> = Vec::new();
    let mut par: u32 = 0;
    while *p < s.len() {
        let c = s[*p];
        *p += 1;
        if c == b'"' {
            return Some(String::from_utf8_lossy(&b).to_string());
        }
        if c != b'\\' {
            b.push(c);
            continue;
        }
        if *p >= s.len() {
            break;
        }
        let e = s[*p];
        *p += 1;
        let mut add = |cp: u32| {
            if let Some(ch) = char::from_u32(cp) {
                let mut tmp = [0u8; 4];
                b.extend_from_slice(ch.encode_utf8(&mut tmp).as_bytes());
            }
        };
        match e {
            b'n' => b.push(b'\n'),
            b't' => b.push(b'\t'),
            b'r' => b.push(b'\r'),
            b'u' if *p + 4 <= s.len() => {
                let v = u32::from_str_radix(std::str::from_utf8(&s[*p..*p + 4]).unwrap_or("0"), 16).unwrap_or(0);
                *p += 4;
                if (0xD800..=0xDBFF).contains(&v) {
                    par = v;
                    continue;
                }
                if (0xDC00..=0xDFFF).contains(&v) && par != 0 {
                    add(0x10000 + ((par - 0xD800) << 10) + (v - 0xDC00));
                    par = 0;
                    continue;
                }
                add(v);
                par = 0;
            }
            _ => b.push(e),
        }
    }
    None
}
fn chave(s: &[u8], from: usize, nome: &str) -> Option<usize> {
    let n = nome.as_bytes();
    let p = s[from.min(s.len())..].windows(n.len()).position(|w| w == n)? + from + n.len();
    let mut p = p;
    pula_esp(s, &mut p);
    (p < s.len() && s[p] == b':').then_some(p + 1)
}
/// as chaves do próprio objeto da música (nível de cima): o primeiro "id"/"name" lá dentro são do álbum/artista
fn chave_top(s: &[u8], nome: &str) -> Option<usize> {
    let n = nome.as_bytes();
    let mut d = 0i32;
    let mut em_str = false;
    let mut i = 0;
    while i < s.len() {
        let c = s[i];
        if em_str {
            if c == b'\\' {
                i += 2;
                continue;
            }
            if c == b'"' {
                em_str = false;
            }
            i += 1;
            continue;
        }
        if c == b'"' {
            if d == 1 && s[i..].starts_with(n) {
                let mut p = i + n.len();
                pula_esp(s, &mut p);
                if p < s.len() && s[p] == b':' {
                    return Some(p + 1);
                }
            }
            em_str = true;
            i += 1;
            continue;
        }
        if c == b'{' || c == b'[' {
            d += 1;
        } else if c == b'}' || c == b']' {
            d -= 1;
        }
        i += 1;
    }
    None
}
fn num_em(s: &[u8], mut p: usize) -> i64 {
    pula_esp(s, &mut p);
    let fim = s[p..].iter().position(|c| !(c.is_ascii_digit() || *c == b'-')).map(|x| x + p).unwrap_or(s.len());
    std::str::from_utf8(&s[p..fim]).ok().and_then(|x| x.parse().ok()).unwrap_or(0)
}
#[derive(Default, Clone)]
struct Achado {
    id: i64,
    dur: i64,
    nome: String,
    artista: String,
}
fn url_enc(s: &str) -> String {
    let mut o = String::new();
    for c in s.bytes() {
        if c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.' | b'~') {
            o.push(c as char);
        } else {
            o.push_str(&format!("%{c:02X}"));
        }
    }
    o
}
fn http(host: &str, caminho: &str) -> Option<Vec<u8>> {
    http_json(host, caminho, None)
}

fn http_json(host: &str, caminho: &str, body: Option<&[u8]>) -> Option<Vec<u8>> {
    unsafe {
        let ag = wz("WacOS/1.0 (https://github.com/renzyxreal/WacOS)");
        let ses = WinHttpOpen(pc(&ag), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0);
        if ses.is_null() {
            log!("letra: WinHttpOpen falhou");
            return None;
        }
        let _ = WinHttpSetTimeouts(ses, 4000, 4000, 6000, 9000);
        let h = wz(host);
        let con = WinHttpConnect(ses, pc(&h), INTERNET_DEFAULT_HTTPS_PORT, 0);
        let mut corpo = Vec::new();
        let mut ok = false;
        if !con.is_null() {
            let verb = wz(if body.is_some() { "POST" } else { "GET" });
            let p = wz(caminho);
            let req = WinHttpOpenRequest(con, pc(&verb), pc(&p), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE);
            if !req.is_null() {
                let headers = match host {
                    "music.163.com" => "User-Agent: Mozilla/5.0 (Windows NT 10.0; Win64; x64)\r\nReferer: https://music.163.com/\r\nAccept: application/json\r\n",
                    _ => "Accept: application/json\r\n",
                };
                let hdr: Vec<u16> = headers.encode_utf16().collect();
                let (data, len) = body.map_or((None, 0), |b| (Some(b.as_ptr().cast()), b.len() as u32));
                if WinHttpSendRequest(req, Some(&hdr), data, len, len, 0).is_ok() && WinHttpReceiveResponse(req, std::ptr::null_mut()).is_ok() {
                    let (mut st, mut n) = (0u32, 4u32);
                    let _ = WinHttpQueryHeaders(req, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut st as *mut u32 as *mut _), &mut n, std::ptr::null_mut());
                    if st == 200 {
                        let mut avail = 0u32;
                        while WinHttpQueryDataAvailable(req, &mut avail).is_ok() && avail > 0 && corpo.len() < 4 << 20 {
                            let mut chunk = vec![0u8; (avail as usize).min((4 << 20) - corpo.len())];
                            let mut got = 0u32;
                            if WinHttpReadData(req, chunk.as_mut_ptr() as *mut _, chunk.len() as u32, &mut got).is_err() || got == 0 {
                                break;
                            }
                            corpo.extend_from_slice(&chunk[..got as usize]);
                        }
                        ok = !corpo.is_empty();
                    }
                }
                if !ok {
                    log!("letra: sem resposta útil de {host}");
                }
                let _ = WinHttpCloseHandle(req);
            }
            let _ = WinHttpCloseHandle(con);
        }
        let _ = WinHttpCloseHandle(ses);
        ok.then_some(corpo)
    }
}
/// a letra só serve quando o título e o artista batem; se a duração é conhecida, também tem de bater
fn nota(a: &Achado, t: &str, art: &str, dur_pedido: f64) -> i32 {
    if (ao_vivo(t) || ao_vivo(&a.nome))
        && (identidade(t) != identidade(&a.nome) || dur_pedido <= 1.0
            || a.dur <= 0 || (dur_pedido - a.dur as f64 / 1000.0).abs() > 3.0)
    {
        return -1;
    }
    let (an, at) = (simples(&a.nome), simples(t));
    if an.is_empty() || at.is_empty() {
        return -1;
    }
    let (ln, lt) = (limpo(&an), limpo(&at));
    let mut s = if an == at {
        100
    } else if !ln.is_empty() && ln == lt {
        85
    } else if an.contains(&at) || at.contains(&an) {
        40
    } else {
        return -1;
    };
    let (aa, ra) = (minus(&a.artista), minus(art));
    if !aa.is_empty() && !ra.is_empty() {
        if aa.contains(&ra) || ra.contains(&aa) {
            s += 50;
        } else {
            return -1; // outro artista: recusa
        }
    }
    if dur_pedido > 1.0 && a.dur > 0 {
        let dif = (dur_pedido - a.dur as f64 / 1000.0).abs();
        if dif <= 3.0 {
            s += 25;
        } else if dif <= 8.0 {
            s += 8;
        } else {
            return -1; // a duração não bate: recusa
        }
    }
    s
}
fn tem_letra(txt: &str) -> bool {
    parse_lrc(txt).iter().any(|x| !x.s.is_empty())
}
/// .lrc nosso: a pasta de cache e as pastas do ajuste letra_pasta (separadas por ';')
fn local(t: &str, a: &str) -> Option<String> {
    let chave_ = simples(t);
    let art = minus(a);
    if chave_.chars().count() < 2 {
        return None;
    }
    let mut pastas: Vec<String> = shell::setting("letra_pasta", "").split(';').map(|d| d.trim_matches([' ', '"', '\r']).to_string()).filter(|d| !d.is_empty()).collect();
    pastas.push(format!("{}\\letras", pasta()));
    for d in pastas {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        let (mut forte, mut fraco) = (None, None);
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if !n.to_lowercase().ends_with(".lrc") || e.path().is_dir() || !contem(&n, &chave_) {
                continue;
            }
            if ao_vivo(t) != ao_vivo(&n[..n.len() - 4]) {
                continue;
            }
            let Some(txt) = ler_arquivo(&format!("{d}\\{n}")) else { continue };
            if !tem_letra(&txt) {
                continue;
            }
            // o arquivo que também leva o nome do artista vale mais do que um homônimo
            if !art.is_empty() && contem(&n, &art) {
                forte = Some(txt);
                break;
            }
            if fraco.is_none() {
                fraco = Some(txt);
            }
        }
        if forte.is_some() {
            return forte;
        }
        if fraco.is_some() {
            return fraco;
        }
    }
    None
}
fn online(t: &str, a: &str, dur_pedido: f64) -> Option<(Vec<Linha>, f64)> {
    let q = url_enc(&if a.is_empty() { t.to_string() } else { format!("{t} {a}") });
    let Some(js) = http("music.163.com", &format!("/api/search/get/web?s={q}&type=1&limit=10")) else {
        log!("letra: busca sem resposta");
        return None;
    };
    let Some(mut p) = js.windows(7).position(|w| w == b"\"songs\"") else {
        log!("letra: sem songs em {} bytes", js.len());
        return None;
    };
    let mut cand: Vec<Achado> = Vec::new();
    while p < js.len() && cand.len() < 10 {
        let Some(ob) = js[p..].iter().position(|&c| c == b'{').map(|x| x + p) else { break };
        let mut d = 0;
        let mut k = ob;
        while k < js.len() {
            if js[k] == b'{' {
                d += 1;
            } else if js[k] == b'}' {
                d -= 1;
                if d == 0 {
                    break;
                }
            }
            k += 1;
        }
        if k >= js.len() {
            break;
        }
        let obj = &js[ob..=k];
        let mut x = Achado::default();
        if let Some(q) = chave_top(obj, "\"id\"") {
            x.id = num_em(obj, q);
        }
        if let Some(q) = chave_top(obj, "\"duration\"") {
            x.dur = num_em(obj, q);
        }
        if let Some(mut q) = chave_top(obj, "\"name\"") {
            x.nome = pega_str(obj, &mut q).unwrap_or_default();
        }
        if let Some(q) = chave(obj, 0, "\"artists\"") {
            if let Some(b) = obj[q..].iter().position(|&c| c == b'[').map(|x| x + q) {
                if let Some(mut n) = chave(obj, b, "\"name\"") {
                    x.artista = pega_str(obj, &mut n).unwrap_or_default();
                }
            }
        }
        if x.id > 0 && !x.nome.is_empty() {
            cand.push(x);
        }
        p = k + 1;
    }
    let mut melhor: Option<usize> = None;
    let mut nt = -1;
    for (i, c) in cand.iter().enumerate() {
        let n = nota(c, t, a, dur_pedido);
        if n > nt {
            nt = n;
            melhor = Some(i);
        }
    }
    let Some(m) = melhor.filter(|_| nt >= 0) else {
        log!("letra: {} candidato(s), nenhum serve para {t}", cand.len());
        return None;
    };
    let Some(js) = http("music.163.com", &format!("/api/song/lyric?id={}&lv=1&kv=0&tv=0", cand[m].id)) else {
        log!("letra: sem resposta da letra");
        return None;
    };
    let lrc = chave(&js, 0, "\"lyric\"").and_then(|mut q| pega_str(&js, &mut q)).unwrap_or_default();
    let ls = parse_lrc(&lrc);
    if !tem_tempos(&ls) {
        log!("letra: LRC sem linhas sincronizadas suficientes ({} chars)", lrc.chars().count());
        return None;
    }
    let dur = if cand[m].dur > 0 { cand[m].dur as f64 / 1000.0 } else { ls.last().map(|l| l.t + 6.0).unwrap_or(0.0) };
    Some((ls, dur))
}
fn identidade(s: &str) -> String {
    s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ")
}

fn artista_confere(a: &str, b: &str) -> bool {
    let (a, b) = (identidade(a), identidade(b));
    !a.is_empty() && !b.is_empty() && (a == b
        || format!(" {a} ").contains(&format!(" {b} "))
        || format!(" {b} ").contains(&format!(" {a} ")))
}

fn ao_vivo(t: &str) -> bool {
    let t = t.to_lowercase();
    t.trim_end().ends_with(" live")
        || t.split_once(['(', '[', '–', '—']).is_some_and(|(_, sufixo)| {
            sufixo.split(|c: char| !c.is_alphabetic()).any(|p| p == "live")
        })
        || t.contains(" - live ")
}

#[derive(Default)]
struct LetrasLrclib {
    sincronizada: Option<(Vec<Linha>, f64)>,
    estimada: Option<(Vec<Linha>, f64)>,
}

fn lrclib(t: &str, a: &str, dur: f64) -> LetrasLrclib {
    let mut resultado = LetrasLrclib::default();
    let base = limpo(t);
    let live = ao_vivo(t);
    let mut melhor = None;
    let mut texto_live = None;
    let mut alternativas = Vec::new();
    for titulo in [Some(t), (!base.is_empty() && base != t).then_some(base.as_str())].into_iter().flatten() {
        let caminho = format!("/api/search?track_name={}&artist_name={}", url_enc(titulo), url_enc(a));
        let Some(dados) = http("lrclib.net", &caminho) else { break };
        let Ok(registros) = serde_json::from_slice::<Vec<Value>>(&dados) else { break };
        for r in registros {
            let nome = r["trackName"].as_str().unwrap_or("");
            let exato = identidade(nome) == identidade(t);
            let mesma_base = identidade(&limpo(nome)) == identidade(&base);
            if (!exato && !mesma_base)
                || (!a.is_empty() && !artista_confere(r["artistName"].as_str().unwrap_or(""), a))
                || r["instrumental"].as_bool() == Some(true)
            {
                continue;
            }
            let segundos = r["duration"].as_f64().unwrap_or(0.0);
            let dif = (segundos - dur).abs();
            let lrc = r["syncedLyrics"].as_str().unwrap_or("");
            let texto = r["plainLyrics"].as_str().filter(|s| !s.trim().is_empty());
            // O LRCLIB pode indicar a gravação ao vivo só no álbum (ex.: "Nine Live").
            let album = r["albumName"].as_str().unwrap_or("");
            let registro_live = ao_vivo(nome) || ao_vivo(album);
            let mesma_versao = registro_live == live && (exato || (live && mesma_base));
            if mesma_versao && ((dur > 1.0 && segundos > 0.0 && dif <= 3.0) || (dur <= 1.0 && !live && !a.is_empty())) {
                let linhas = parse_lrc(lrc);
                if tem_tempos(&linhas) && melhor.as_ref().is_none_or(|(dist, _)| dif < *dist) {
                    melhor = Some((dif, (linhas, segundos)));
                }
                if live && texto_live.as_ref().is_none_or(|(dist, _)| dif < *dist) {
                    if let Some(texto) = texto {
                        texto_live = Some((dif, identidade(texto)));
                    }
                }
            }
            if live && !a.is_empty() && mesma_base && dur > 1.0 && segundos > 1.0
                && dif <= dur * 0.03 && !lrc.is_empty()
            {
                if let Some(texto) = texto {
                    alternativas.push((dif, segundos, identidade(texto), lrc.to_string()));
                }
            }
        }
        if melhor.is_some() {
            break;
        }
    }
    resultado.sincronizada = melhor.map(|(_, letra)| letra);
    // Só estima quando a letra da gravação ao vivo é igual à da faixa de referência.
    if resultado.sincronizada.is_none() {
        if let Some((_, referencia)) = texto_live {
            alternativas.sort_by(|a, b| a.0.total_cmp(&b.0));
            resultado.estimada = alternativas.into_iter().find_map(|(_, segundos, texto, lrc)| {
                if texto != referencia {
                    return None;
                }
                let mut linhas = parse_lrc(&lrc);
                if !tem_tempos(&linhas) {
                    return None;
                }
                for linha in &mut linhas {
                    linha.t *= dur / segundos;
                }
                Some((linhas, dur))
            });
        }
    }
    resultado
}

fn tem_tempos(linhas: &[Linha]) -> bool {
    linhas.iter().find(|l| !l.s.trim().is_empty()).is_some_and(|primeira| {
        linhas.iter().any(|l| l.t > primeira.t && !l.s.trim().is_empty())
    })
}

fn buscar(t: &str, a: &str, dur_pedido: f64) -> Option<(Vec<Linha>, f64)> {
    let cache = nome_cache(t, a, dur_pedido);
    if let Some(txt) = ler_arquivo(&cache) {
        let ls = parse_lrc(&txt);
        if tem_tempos(&ls) {
            let l = ls.last().unwrap();
            let d = l.t + 6.0;
            return Some((ls, d));
        }
    }
    if !a.trim().is_empty() {
        for cache_dur in duracoes_cache_vizinhas(dur_pedido) {
            let cache_proxima = nome_cache_segundos(t, a, cache_dur);
            let Some(txt) = ler_arquivo(&cache_proxima) else { continue };
            let ls = parse_lrc(&txt);
            if tem_tempos(&ls) {
                log!("letra: cache reutilizado com duração próxima ({cache_dur}s; pedido {:.0}s)", dur_pedido);
                return Some((ls, dur_pedido));
            }
        }
    }
    let _ = std::fs::create_dir_all(format!("{}\\letras", pasta()));
    if let Some(txt) = local(t, a) {
        let ls = parse_lrc(&txt);
        if tem_tempos(&ls) {
            let l = ls.last().unwrap();
            let d = l.t + 6.0;
            let _ = std::fs::write(&cache, txt.as_bytes());
            return Some((ls, d));
        }
    }
    let lrclib = lrclib(t, a, dur_pedido);
    let (ls, dur) = if let Some(resultado) = lrclib.sincronizada {
        log!("letra: sincronizada via LRCLIB");
        resultado
    } else if let Some(resultado) = online(t, a, dur_pedido) {
        resultado
    } else if let Some(estimada) = lrclib.estimada {
        // Não grava a estimativa no cache de letras sincronizadas.
        log!("letra: tempos estimados para a versão ao vivo via LRCLIB");
        return Some(estimada);
    } else {
        // O cache antigo usava a mesma chave para títulos com sufixos como "(Live)".
        if dur_pedido <= 1.0 && !ao_vivo(t) {
            let legado = caminho_cache(&format!("{}\u{1f}{}", simples(t), minus(a)));
            if let Some(txt) = ler_arquivo(&legado) {
                let linhas = parse_lrc(&txt);
                if tem_tempos(&linhas) {
                    let ultima = linhas.last().unwrap();
                    let dur = ultima.t + 6.0;
                    return Some((linhas, dur));
                }
            }
        }
        // Sem timestamps não há como manter a linha em sincronia; não exibir a primeira linha como se fosse ao vivo.
        return None;
    };
    let mut saida = String::new();
    for x in &ls {
        let m = (x.t / 60.0) as i32;
        let s = x.t as i32 - m * 60;
        let cs = (((x.t - x.t.trunc()) * 100.0 + 0.5) as i32).min(99);
        saida.push_str(&format!("[{m:02}:{s:02}.{cs:02}]{}\n", x.s));
    }
    let _ = std::fs::write(&cache, saida.as_bytes());
    Some((ls, dur))
}
fn thread() {
    loop {
        let (t, a, dur_pedido) = {
            let mut g = MX.lock().unwrap();
            loop {
                let e = g.get_or_insert_with(Estado::default);
                if e.parar {
                    return;
                }
                if e.acordar {
                    break;
                }
                g = CV.wait(g).unwrap();
            }
            let e = g.as_mut().unwrap();
            e.acordar = false;
            e.buscando = true;
            (e.ped_t.clone(), e.ped_a.clone(), e.ped_dur)
        };
        let r = if t.is_empty() { None } else { buscar(&t, &a, dur_pedido) };
        let ok = r.is_some();
        let (ls, dur) = r.unwrap_or_default();
        let n = ls.len();
        let atual = {
            let mut g = MX.lock().unwrap();
            let e = g.get_or_insert_with(Estado::default);
            if e.ped_t == t && e.ped_a == a && e.ped_dur == dur_pedido {
                e.buscando = false;
                e.linhas = ls;
                e.dur = if ok { dur } else { 0.0 };
                true
            } else {
                false
            }
        };
        if atual {
            crate::ilha::letra_pronta();
        }
        if ok {
            log!("letra: {t} -> {n} linha(s)");
        } else {
            log!("letra: {t} sem letra");
        }
    }
}
/// faixa nova (qualquer thread); dur = o que a Ilha sabe (0 = nada)
pub fn pedir(t: &str, a: &str, dur: f64) {
    pedir_interno(t, a, dur, false);
}
/// Rechamada explícita do botão: repete uma busca que já terminou sem letra, sem duplicar buscas ativas.
pub fn tentar_novamente(t: &str, a: &str, dur: f64) {
    pedir_interno(t, a, dur, true);
}
fn pedir_interno(t: &str, a: &str, dur: f64, tentar_falha: bool) {
    if t.is_empty() && a.is_empty() {
        return;
    }
    let mut g = MX.lock().unwrap();
    let e = g.get_or_insert_with(Estado::default);
    let mudou_dur = dur > 1.0 && (e.ped_dur <= 1.0 || (dur - e.ped_dur).abs() > 3.0);
    if t == e.ped_t && a == e.ped_a && !mudou_dur {
        let falhou_e_pode_repetir = tentar_falha && e.linhas.is_empty() && !e.buscando && !e.acordar;
        if !falhou_e_pode_repetir {
            return;
        }
    }
    e.ped_t = t.into();
    e.ped_a = a.into();
    e.ped_dur = dur;
    e.linhas.clear();
    e.dur = 0.0;
    e.acordar = true;
    if !e.rodando {
        e.rodando = true;
        std::thread::spawn(thread);
    }
    CV.notify_one();
}
/// a faixa de agora tem letra carregada
pub fn tem() -> bool {
    MX.lock().unwrap().as_ref().map(|e| e.linhas.iter().any(|x| !x.s.is_empty())).unwrap_or(false)
}
/// a duração que a letra conhece (0 = nada): é o que salva a barra de progresso dos apps que não informam o tempo
pub fn duracao() -> f64 {
    MX.lock().unwrap().as_ref().map(|e| e.linhas.last().map(|l| e.dur.max(l.t + 1.0)).unwrap_or(e.dur)).unwrap_or(0.0)
}
/// a linha da letra na posição pos (na introdução, a primeira frase)
pub fn texto(pos: f64) -> String {
    let g = MX.lock().unwrap();
    let Some(e) = g.as_ref() else { return String::new() };
    texto_em(&e.linhas, pos)
}
fn texto_em(linhas: &[Linha], pos: f64) -> String {
    let at = linhas.partition_point(|l| l.t <= pos);
    if at > 0 && !linhas[at - 1].s.is_empty() {
        return linhas[at - 1].s.clone();
    }
    linhas[at..].iter().find(|l| !l.s.is_empty()).map(|l| l.s.clone()).unwrap_or_default()
}
#[allow(dead_code)]
pub fn parar() {
    let mut g = MX.lock().unwrap();
    g.get_or_insert_with(Estado::default).parar = true;
    CV.notify_all();
}

#[cfg(test)]
mod testes {
    use super::{duracoes_cache_vizinhas, parse_lrc, tem_tempos, texto_em};

    #[test]
    fn seek_recalcula_a_linha_inclusive_ao_voltar() {
        let linhas = parse_lrc("[00:00.00]Início\n[00:04.00]Meio\n[00:08.00]Fim");
        assert!(tem_tempos(&linhas));
        assert_eq!(texto_em(&linhas, 0.5), "Início");
        assert_eq!(texto_em(&linhas, 5.0), "Meio");
        assert_eq!(texto_em(&linhas, 9.0), "Fim");
        assert_eq!(texto_em(&linhas, 1.0), "Início");
    }

    #[test]
    fn uma_linha_sem_trocas_de_tempo_nao_parece_letra_sincronizada() {
        assert!(!tem_tempos(&parse_lrc("[00:00.00]Linha sem sincronização")));
    }

    #[test]
    fn cache_aceita_variacao_pequena_de_duracao_sem_ampliar_a_busca() {
        let vizinhas = duracoes_cache_vizinhas(461.0);
        assert!(vizinhas.contains(&468));
        assert!(vizinhas.iter().all(|d| (d - 461).abs() <= 8));
        assert!(duracoes_cache_vizinhas(0.0).is_empty());
        assert!(duracoes_cache_vizinhas(f64::NAN).is_empty());
    }
}
