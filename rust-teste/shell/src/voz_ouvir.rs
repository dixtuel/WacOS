// ---- a transcrição grátis (02/12/2026, build-63: a OpenAI respondia "You have no credits remaining" e a Ilha não
// entendia nada). Incluído no voz.rs. Quem transcreve (ajuste ilha_ia_ouvir):
//   auto (padrão): Whisper local -> Groq -> (se nenhum estiver pronto) o reconhecimento do Windows
//   whisper / groq / openai / gemini: o escolhido primeiro; falhou (sem crédito, 429, sem internet), o próximo grátis
//   (Whisper local -> Groq). A OpenAI e o Gemini só entram quando escolhidos.
//   windows: o reconhecimento do Windows
// Cada troca vai para o log com o motivo e aparece um aviso curto na Ilha.
//
// Whisper local: o whisper-server.exe do whisper.cpp oficial (comum::whisper baixa e confere), aberto uma vez com o
// modelo carregado (na placa de vídeo com o motor CUDA; sem ele, na CPU) e reaproveitado: cada frase vai num POST para
// 127.0.0.1 e volta em ~1 s. Abre assim que a pessoa começa a falar (o modelo carrega enquanto ela fala) e fecha
// sozinho depois de 10 min sem uso (libera a memória da placa). Fica num Job Object: fecha junto com o Shell.
// Groq: a API compatível com a da OpenAI (whisper-large-v3-turbo), com a chave colada nos Ajustes (cifrada, índice 101).

pub const CHAVE_GROQ: usize = 101;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Fonte {
    Whisper,
    Groq,
    OpenAI,
    Gemini,
}
impl Fonte {
    fn nome(self) -> &'static str {
        match self {
            Fonte::Whisper => "Whisper (no PC)",
            Fonte::Groq => "Groq",
            Fonte::OpenAI => "OpenAI",
            Fonte::Gemini => "Gemini",
        }
    }
}
fn whisper_modelo() -> String {
    shell::setting("ilha_whisper_modelo", comum::whisper::modelo_padrao())
}
fn disponivel(f: Fonte) -> bool {
    match f {
        Fonte::Whisper => comum::whisper::pronto(&whisper_modelo()),
        Fonte::Groq => !siri::le_chave(CHAVE_GROQ).is_empty(),
        Fonte::OpenAI => !siri::le_chave(3).is_empty(),
        Fonte::Gemini => !siri::le_chave(1).is_empty(),
    }
}
/// a ordem de tentar; vazia = o reconhecimento do Windows
fn cadeia() -> Vec<Fonte> {
    let esc = shell::setting("ilha_ia_ouvir", "auto");
    let primeira = match esc.as_str() {
        "windows" => return Vec::new(),
        "whisper" => Some(Fonte::Whisper),
        "groq" => Some(Fonte::Groq),
        "openai" => Some(Fonte::OpenAI),
        "gemini" => Some(Fonte::Gemini),
        _ => None,
    };
    let mut v: Vec<Fonte> = primeira.into_iter().collect();
    for f in [Fonte::Whisper, Fonte::Groq] {
        if !v.contains(&f) {
            v.push(f);
        }
    }
    v.retain(|f| disponivel(*f));
    v
}
/// o idioma para o Whisper ("pt", "en"...): o do WacOS
fn idioma_whisper() -> String {
    let l = comum::idioma::locale();
    l.split(['-', '_']).next().unwrap_or("en").to_lowercase()
}
fn wav_de(pcm: &[u8]) -> Vec<u8> {
    let mut wav: Vec<u8> = Vec::with_capacity(pcm.len() + 44);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + pcm.len() as u32).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&16000u32.to_le_bytes());
    wav.extend_from_slice(&32000u32.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    wav.extend_from_slice(pcm);
    wav
}
/// o corpo multipart com o arquivo e os campos
fn multipart(campos: &[(&str, String)], wav: &[u8]) -> (String, Vec<u8>) {
    let bd = format!("WacOSOuvir{}", agora());
    let mut corpo: Vec<u8> = Vec::new();
    for (nome, v) in campos {
        corpo.extend_from_slice(format!("--{bd}\r\nContent-Disposition: form-data; name=\"{nome}\"\r\n\r\n{v}\r\n").as_bytes());
    }
    corpo.extend_from_slice(format!("--{bd}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"fala.wav\"\r\nContent-Type: audio/wav\r\n\r\n").as_bytes());
    corpo.extend_from_slice(wav);
    corpo.extend_from_slice(format!("\r\n--{bd}--\r\n").as_bytes());
    (bd, corpo)
}

// ---- o servidor do Whisper
struct WServ {
    ch: std::process::Child,
    porta: u16,
    modelo: String,
    motor: &'static str,
}
static WSERV: Mutex<Option<WServ>> = Mutex::new(None);
static WSERV_USO: AtomicU64 = AtomicU64::new(0);
static WSERV_VIGIA: AtomicBool = AtomicBool::new(false);
// 07/12/2026 (o usuário: "deixar esse whisper inativo depois de 10 minutos sem uso, por mais que seja legal acaba
// consumindo muito"): a escuta do nome não conta como uso. Antes ela renovava o uso a cada minuto e cada barulho
// transcrito também, e o Whisper (1 GB na placa de vídeo com o CUDA) nunca fechava. Agora, 10 min sem o assistente ser
// usado de verdade (o nome ouvido, uma pergunta, um ditado), o servidor fecha e a escuta do nome passa para o
// reconhecimento do Windows; o próximo uso abre o Whisper de novo.
thread_local! {
    static NA_ESCUTA: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
/// uso de verdade do Whisper (a thread da escuta do nome não conta)
fn marca_uso() {
    if !NA_ESCUTA.with(|e| e.get()) {
        WSERV_USO.store(agora(), Ordering::SeqCst);
    }
}
/// 10 min sem uso de verdade: a escuta do nome fica com o reconhecimento do Windows
fn whisper_ocioso() -> bool {
    // (11/12/2026, "se reiniciar o app a escuta do nome para": o uso começa a contar agora. Sem isso, o
    // WSERV_USO em 0 contra o GetTickCount64 do Windows (ligado há horas) já parecia 10 min de ociosidade no
    // primeiro segundo, e a escuta do nome começava no reconhecimento do Windows, que não pegava o nome; ela
    // só voltava ao Whisper depois que a pessoa usasse o assistente uma vez)
    static INICIO: std::sync::Once = std::sync::Once::new();
    INICIO.call_once(|| WSERV_USO.store(agora(), Ordering::SeqCst));
    agora().saturating_sub(WSERV_USO.load(Ordering::SeqCst)) > 10 * 60000
}
fn porta_livre() -> Option<u16> {
    std::net::TcpListener::bind("127.0.0.1:0").ok()?.local_addr().ok().map(|a| a.port())
}
/// espera o servidor aceitar conexão (o modelo carrega antes de ouvir a porta)
fn espera_porta(porta: u16, ch: &mut std::process::Child, ms: u64) -> bool {
    let t0 = agora();
    while agora() - t0 < ms {
        if std::net::TcpStream::connect_timeout(&std::net::SocketAddr::from(([127, 0, 0, 1], porta)), std::time::Duration::from_millis(200)).is_ok() {
            return true;
        }
        if matches!(ch.try_wait(), Ok(Some(_))) {
            return false; // saiu (o motor CUDA sem placa compatível, por exemplo)
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    false
}
/// abre o servidor (se ainda não estiver aberto com este modelo); Err = motivo
fn whisper_abre() -> std::result::Result<u16, String> {
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::CommandExt;
    let modelo = whisper_modelo();
    let mut g = WSERV.lock().unwrap();
    if let Some(w) = g.as_mut() {
        if w.modelo == modelo && matches!(w.ch.try_wait(), Ok(None)) {
            marca_uso();
            return Ok(w.porta);
        }
        let _ = w.ch.kill();
        let _ = w.ch.wait();
        *g = None;
    }
    let caminho = comum::whisper::caminho_modelo(&modelo);
    if !comum::whisper::modelo_instalado(&modelo) {
        return Err(tr("o modelo do Whisper não está baixado"));
    }
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(2, 8).to_string();
    for (motor, exe) in comum::whisper::motores() {
        let Some(porta) = porta_livre() else { continue };
        let t0 = agora();
        let Ok(mut ch) = std::process::Command::new(&exe)
            // a dica inicial com o nome do assistente: o Whisper acerta "Jarvis" em vez de "Já reviz"
            .args(["-m", &caminho.to_string_lossy(), "-l", &idioma_whisper(), "--host", "127.0.0.1", "--port", &porta.to_string(), "-t", &threads, "-nt"])
            .current_dir(exe.parent().unwrap_or(std::path::Path::new(".")))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .creation_flags(0x0800_0000)
            .spawn()
        else {
            continue;
        };
        unsafe {
            use comum::windows::Win32::System::JobObjects::*;
            let mut j = PIPER_JOB.lock().unwrap();
            if *j == 0 {
                if let Ok(h) = CreateJobObjectW(None, PCWSTR::null()) {
                    let mut li = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
                    li.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                    let _ = SetInformationJobObject(h, JobObjectExtendedLimitInformation, &li as *const _ as *const std::ffi::c_void, std::mem::size_of_val(&li) as u32);
                    *j = h.0 as isize;
                }
            }
            if *j != 0 {
                let _ = AssignProcessToJobObject(HANDLE(*j as *mut std::ffi::c_void), HANDLE(ch.as_raw_handle()));
            }
        }
        if espera_porta(porta, &mut ch, 60000) {
            log!("voz: Whisper ({motor}, {modelo}) pronto em {} ms na porta {porta}", agora() - t0);
            *g = Some(WServ { ch, porta, modelo: modelo.clone(), motor });
            marca_uso();
            whisper_vigia();
            return Ok(porta);
        }
        log!("voz: o Whisper com o motor {motor} não abriu; tenta o próximo");
        let _ = ch.kill();
        let _ = ch.wait();
    }
    Err(tr("o Whisper não abriu"))
}
/// fecha o servidor depois de 10 min sem uso
fn whisper_vigia() {
    if WSERV_VIGIA.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| loop {
        std::thread::sleep(std::time::Duration::from_secs(30));
        let mut g = WSERV.lock().unwrap();
        if g.is_none() {
            WSERV_VIGIA.store(false, Ordering::SeqCst);
            return;
        }
        if agora() - WSERV_USO.load(Ordering::SeqCst) > 10 * 60000 {
            if let Some(mut w) = g.take() {
                let _ = w.ch.kill();
                let _ = w.ch.wait();
                log!("voz: Whisper fechado depois de 10 min sem uso");
            }
            WSERV_VIGIA.store(false, Ordering::SeqCst);
            return;
        }
    });
}
/// já abre o servidor enquanto a pessoa fala (o modelo carrega no meio tempo)
fn whisper_prepara() {
    if cadeia().first() == Some(&Fonte::Whisper) {
        std::thread::spawn(|| {
            let _ = whisper_abre();
        });
    }
}
/// um POST simples num servidor local; (status, corpo)
fn http_local(porta: u16, caminho: &str, cab: &str, corpo: &[u8], ms: u64) -> (u32, String) {
    use std::io::{Read, Write};
    let Ok(mut s) = std::net::TcpStream::connect_timeout(&std::net::SocketAddr::from(([127, 0, 0, 1], porta)), std::time::Duration::from_secs(3)) else { return (0, String::new()) };
    let _ = s.set_read_timeout(Some(std::time::Duration::from_millis(ms)));
    let pedido = format!("POST {caminho} HTTP/1.1\r\nHost: 127.0.0.1:{porta}\r\nConnection: close\r\nContent-Length: {}\r\n{cab}\r\n", corpo.len());
    if s.write_all(pedido.as_bytes()).and_then(|_| s.write_all(corpo)).is_err() {
        return (0, String::new());
    }
    let mut r = Vec::new();
    let _ = s.read_to_end(&mut r);
    let t = String::from_utf8_lossy(&r).into_owned();
    let st = t.split(' ').nth(1).and_then(|x| x.parse().ok()).unwrap_or(0);
    let corpo = t.split_once("\r\n\r\n").map(|x| x.1.to_string()).unwrap_or_default();
    (st, corpo)
}
fn transcreve_whisper(wav: &[u8]) -> std::result::Result<String, String> {
    // a dica com o nome do assistente (por pedido): o Whisper acerta "Jarvis" em vez de "Já reviz"
    whisper_texto(wav, &format!("{},", shell::setting("ilha_ia_nome", "Jarvis")))
}
/// transcreve no Whisper aberto, com uma dica (prompt) ou nenhuma
fn whisper_texto(wav: &[u8], dica: &str) -> std::result::Result<String, String> {
    let porta = whisper_abre()?;
    let t0 = agora();
    let mut campos = vec![("temperature", "0.0".to_string()), ("response_format", "json".to_string()), ("language", idioma_whisper())];
    if !dica.is_empty() {
        campos.push(("prompt", dica.to_string()));
    }
    let (bd, corpo) = multipart(&campos, wav);
    let (st, r) = http_local(porta, "/inference", &format!("Content-Type: multipart/form-data; boundary={bd}\r\n"), &corpo, 30000);
    marca_uso();
    if st != 200 {
        // caiu no meio: na próxima abre de novo
        if let Some(mut w) = WSERV.lock().unwrap().take() {
            let _ = w.ch.kill();
        }
        return Err(if st == 0 { tr("o Whisper não respondeu") } else { format!("Whisper HTTP {st}") });
    }
    let t = siri::jle(&r, "text", 0).map(|x| x.0).unwrap_or_default().trim().to_string();
    let motor = WSERV.lock().unwrap().as_ref().map(|w| w.motor).unwrap_or("?");
    log!("voz: Whisper ({motor}) transcreveu {} letras em {} ms", t.chars().count(), agora() - t0);
    Ok(limpa_whisper(&t))
}
/// o Whisper escreve "[BLANK_AUDIO]", "(música)" e afins quando não há fala
fn limpa_whisper(t: &str) -> String {
    let s = t.trim();
    if (s.starts_with('[') && s.ends_with(']')) || (s.starts_with('(') && s.ends_with(')')) {
        return String::new();
    }
    s.to_string()
}
fn transcreve_groq(wav: &[u8]) -> std::result::Result<String, String> {
    let chave = siri::le_chave(CHAVE_GROQ);
    if chave.is_empty() {
        return Err(tr("sem a chave do Groq"));
    }
    let t0 = agora();
    let (bd, corpo) = multipart(&[("model", "whisper-large-v3-turbo".into()), ("response_format", "json".into()), ("temperature", "0".into()), ("language", idioma_whisper())], wav);
    let cab = format!("Authorization: Bearer {chave}\r\nContent-Type: multipart/form-data; boundary={bd}\r\nUser-Agent: WacOS\r\n");
    drop(chave);
    let mut r: Vec<u8> = Vec::new();
    let mut erro: Vec<u8> = Vec::new();
    let st = http_aos_pedacos_em("api.groq.com", 443, "/openai/v1/audio/transcriptions", &cab, &corpo, &mut |d: &[u8]| {
        r.extend_from_slice(d);
        true
    }, &mut erro);
    if st != 200 {
        let e = siri::erro_do_servico(&String::from_utf8_lossy(&erro)).chars().take(140).collect::<String>();
        return Err(match st {
            0 => tr("sem conexão"),
            401 => tr("a chave do Groq não vale"),
            429 => tr("limite do plano grátis do Groq"),
            _ => format!("Groq HTTP {st} {e}"),
        });
    }
    let t = siri::jle(&String::from_utf8_lossy(&r), "text", 0).map(|x| x.0).unwrap_or_default().trim().to_string();
    log!("voz: Groq transcreveu {} letras em {} ms", t.chars().count(), agora() - t0);
    Ok(t)
}
/// o teste sem microfone: --teste-ouvir=<arquivo.wav> (16 kHz mono 16 bits) passa pela cadeia como uma fala de verdade e
/// grava "<fonte>|<ms>|<texto>" (ou "ERRO|...") em <arquivo.wav>.txt; transcreve duas vezes para medir com o modelo quente
pub fn teste_ouvir(caminho: &str) -> i32 {
    let b = std::fs::read(caminho).unwrap_or_default();
    let Some((pcm, _)) = wav_pcm(&b) else { return 2 };
    let cad = cadeia();
    let mut saida = format!("cadeia: {}
", cad.iter().map(|f| f.nome()).collect::<Vec<_>>().join(" -> "));
    for _ in 0..2 {
        let t0 = agora();
        match transcreve_cadeia(pcm, &cad) {
            Ok(t) => saida += &format!("{}|{}|{t}|nome: {:?}
", cad.first().map(|f| f.nome()).unwrap_or("-"), agora() - t0, acha_nome(&t, &shell::setting("ilha_ia_nome", "Jarvis"))),
            Err(e) => saida += &format!("ERRO|{}|{e}
", agora() - t0),
        }
    }
    let _ = std::fs::write(format!("{caminho}.txt"), saida);
    0
}
/// transcreve pela cadeia; Ok(texto) ou Err(mensagem para a pessoa). Cada troca vai para o log e para o aviso da Ilha
fn transcreve_cadeia(pcm: &[u8], cad: &[Fonte]) -> std::result::Result<String, String> {
    let wav = wav_de(pcm);
    let mut ultimo = String::new();
    for (i, f) in cad.iter().enumerate() {
        let r = match f {
            Fonte::Whisper => transcreve_whisper(&wav),
            Fonte::Groq => transcreve_groq(&wav),
            Fonte::OpenAI => transcreve(pcm, 3),
            Fonte::Gemini => transcreve(pcm, 1),
        };
        match r {
            Ok(t) => {
                if i > 0 {
                    let (de, para) = (cad[0].nome(), f.nome());
                    let motivo = ultimo.clone();
                    shell::na_interface(Box::new(move || crate::ilha::ouvir_aviso(de, para, &motivo)));
                }
                return Ok(t);
            }
            Err(e) => {
                log!("voz: transcrição no {} falhou ({e}); {}", f.nome(), cad.get(i + 1).map(|p| format!("tenta o {}", p.nome())).unwrap_or_else(|| "nenhum outro".into()));
                ultimo = e;
            }
        }
    }
    Err(format!("{} {}", tr("O serviço não transcreveu o áudio:"), ultimo.chars().take(120).collect::<String>()))
}
/// modo jogo: fecha o servidor do Whisper (1 GB na placa de vídeo com o CUDA); abre de novo no próximo uso
pub fn whisper_fecha_jogo() {
    if let Some(mut w) = WSERV.lock().unwrap().take() {
        let _ = w.ch.kill();
        let _ = w.ch.wait();
        log!("voz: Whisper fechado (modo jogo: a placa de vídeo fica com o jogo)");
    }
}
/// fecha o servidor do Whisper (antes de apagar o modelo)
pub fn whisper_fecha() {
    if let Some(mut w) = WSERV.lock().unwrap().take() {
        let _ = w.ch.kill();
        let _ = w.ch.wait();
    }
}

// ---- chamar pelo nome com o Whisper (02/12/2026: "ele não está entendendo quando eu chamo ele"). O reconhecimento do
// Windows com a lista de frases errava muito o nome. Com o Whisper pronto, o microfone fica aberto e um detector de fala
// simples (nível acima do ruído da sala) corta cada trecho falado (0,35 a 6 s); o trecho vai para o Whisper SEM dica
// (com a dica, um ruído curto podia virar o nome) e o texto é comparado com o nome tolerando variações ("já revis",
// "jarves", "jaarvis"). Se a pessoa disse tudo de uma vez ("Jarvis, como está o tempo?"), o resto já vai como pergunta.

/// o nome sem acento, em minúsculas, só letras
fn so_letras(t: &str) -> String {
    let mut s = String::new();
    for c in t.to_lowercase().chars() {
        let b = match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            _ => c,
        };
        if b.is_alphanumeric() {
            s.push(b);
        }
    }
    s
}
fn distancia(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut ant: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            cur[j] = (ant[j] + 1).min(cur[j - 1] + 1).min(ant[j - 1] + if a[i - 1] == b[j - 1] { 0 } else { 1 });
        }
        ant = cur;
    }
    ant[b.len()]
}
/// o nome está no texto? Some(o resto depois dele)
/// o som de uma palavra: as letras que soam igual viram uma só ("jarbis", "chavis", "djarvis" -> "javis"...), sem dobras
fn som_de(p: &str) -> String {
    let p = p.replace("dj", "j").replace("ch", "j").replace("sh", "j").replace("ph", "f").replace("rv", "v").replace("rb", "v");
    let mut o = String::new();
    for c in p.chars() {
        let c = match c {
            'b' | 'w' => 'v',
            'z' | 'x' | 'c' => 's',
            'g' => 'j',
            'y' => 'i',
            'h' => continue,
            c => c,
        };
        if !o.ends_with(c) {
            o.push(c);
        }
    }
    o
}
/// o nome está no texto? Some(o resto depois dele). 02/12/2026: compara pelo som (b/v, ch/j, s/z/x, sem "r" antes de
/// v/b e sem letras dobradas), em até as 6 primeiras palavras, com 1 letra de folga; quando não acha, o log diz a
/// palavra mais parecida (só ela, não a frase), para ajustar
fn acha_nome(texto: &str, nome: &str) -> Option<String> {
    let mut base = so_letras(nome);
    for pre in ["hey", "ei", "ok", "oi"] {
        if base.len() > pre.len() + 2 && base.starts_with(pre) {
            base = base[pre.len()..].to_string();
            break;
        }
    }
    if base.len() < 3 {
        return None;
    }
    let base_som = som_de(&base);
    // 1 letra de diferença para nomes curtos (com 2, "jamais" passava por "jarvis"); 2 a partir de 8 letras
    let tol = if base.chars().count() >= 8 { 2 } else { 1 };
    let palavras: Vec<&str> = texto.split_whitespace().collect();
    let mut perto: Option<(usize, String)> = None;
    // a palavra sozinha, ou ela juntada com a seguinte ("já revis" -> "jarevis")
    for i in 0..palavras.len().min(6) {
        for junta in 1..=2usize {
            if i + junta > palavras.len() {
                continue;
            }
            let cand: String = palavras[i..i + junta].iter().map(|p| so_letras(p)).collect();
            if cand.len() < 3 {
                continue;
            }
            // pelo som só a palavra solta ("já vi" juntado daria "javi", que soa como o nome)
            let d = if junta == 1 { distancia(&cand, &base).min(distancia(&som_de(&cand), &base_som)) } else { distancia(&cand, &base) };
            if d <= tol {
                let resto = palavras[i + junta..].join(" ");
                return Some(resto.trim_matches(|c: char| c == ',' || c == '.' || c == '!' || c == '?' || c.is_whitespace()).to_string());
            }
            if junta == 1 && perto.as_ref().map_or(true, |x| d < x.0) {
                perto = Some((d, cand));
            }
        }
    }
    if let Some((d, p)) = perto {
        if d <= 3 {
            log!("voz: nome não reconhecido (mais parecido: \"{p}\", {d} letras de diferença)");
        }
    }
    None
}
/// a escuta do nome pelo Whisper; devolve quanto esperar para tentar de novo (0 = parada)
fn escuta_palavra_whisper(to: isize, msg: u32, nome: &str, gen: i32) -> u32 {
    // modo jogo: a escuta do nome pausa (o Whisper fica fora da placa de vídeo) e volta quando o jogo fechar
    if crate::jogo::ativo() {
        return 5000;
    }
    if whisper_ocioso() {
        return 1000; // volta pelo reconhecimento do Windows (palavra_pelo_whisper)
    }
    NA_ESCUTA.with(|e| e.set(true));
    if whisper_abre().is_err() {
        return 30000;
    }
    unsafe {
        let wf = WAVEFORMATEX { wFormatTag: WAVE_FORMAT_PCM as u16, nChannels: 1, nSamplesPerSec: 16000, nAvgBytesPerSec: 32000, nBlockAlign: 2, wBitsPerSample: 16, cbSize: 0 };
        let mut wi = HWAVEIN::default();
        if waveInOpen(Some(&mut wi), WAVE_MAPPER, &wf, 0, 0, CALLBACK_NULL) != MMSYSERR_NOERROR {
            log!("voz: o microfone não abriu para esperar o nome");
            return 30000;
        }
        const N: usize = 8;
        const B: usize = 3200; // 100 ms
        let tam = std::mem::size_of::<WAVEHDR>() as u32;
        let mut mem: Vec<Vec<u8>> = (0..N).map(|_| vec![0u8; B]).collect();
        let mut hd: Vec<WAVEHDR> = (0..N).map(|_| WAVEHDR::default()).collect();
        for i in 0..N {
            hd[i].lpData = PSTR(mem[i].as_mut_ptr());
            hd[i].dwBufferLength = B as u32;
            waveInPrepareHeader(wi, &mut hd[i], tam);
            waveInAddBuffer(wi, &mut hd[i], tam);
        }
        waveInStart(wi);
        log!("voz: esperando o nome \"{nome}\" (Whisper)");
        let mut toque = agora();
        let mut idx = 0usize;
        let mut piso = 0.01f64;
        let mut pre: std::collections::VecDeque<Vec<u8>> = std::collections::VecDeque::new(); // 0,3 s antes da fala
        let mut fala: Vec<u8> = Vec::new();
        let (mut falando, mut seguidos, mut silencio) = (false, 0, 0);
        let mut jogo = false;
        let mut ocioso = false;
        while gen == PAL_GEN.load(Ordering::SeqCst) {
            if crate::jogo::ativo() {
                log!("voz: escuta do nome pausada (modo jogo)");
                jogo = true;
                break;
            }
            std::sync::atomic::compiler_fence(Ordering::SeqCst);
            let flags = std::ptr::addr_of!((*hd.as_ptr().add(idx)).dwFlags).read_unaligned();
            if flags & WHDR_DONE == 0 {
                std::thread::sleep(std::time::Duration::from_millis(15));
                continue;
            }
            let n = hd[idx].dwBytesRecorded as usize;
            let pedaco = mem[idx][..n].to_vec();
            hd[idx].dwFlags &= !WHDR_DONE;
            waveInAddBuffer(wi, &mut hd[idx], tam);
            idx = (idx + 1) % N;
            // 10 min sem uso de verdade: o Whisper fecha e a escuta do nome passa para o reconhecimento do Windows
            if agora() - toque > 5000 {
                toque = agora();
                if whisper_ocioso() {
                    log!("voz: 10 min sem usar o assistente: a escuta do nome passa para o reconhecimento do Windows");
                    ocioso = true;
                    break;
                }
            }
            let a = std::slice::from_raw_parts(pedaco.as_ptr() as *const i16, pedaco.len() / 2);
            let rms = if a.is_empty() { 0.0 } else { (a.iter().map(|&x| x as f64 * x as f64).sum::<f64>() / a.len() as f64).sqrt() / 32768.0 };
            // o ruído da sala: desce na hora, sobe devagar
            piso = if rms < piso { rms.max(0.0002) } else { piso * 0.995 + rms * 0.005 };
            let lim = (piso * 3.0).max(0.006);
            // a própria voz da Ilha falando não conta
            let fala_da_ilha = falando_agora();
            if !falando {
                pre.push_back(pedaco);
                if pre.len() > 3 {
                    pre.pop_front();
                }
                if rms > lim && !fala_da_ilha {
                    seguidos += 1;
                    if seguidos >= 2 {
                        falando = true;
                        silencio = 0;
                        fala = pre.iter().flatten().copied().collect();
                    }
                } else {
                    seguidos = 0;
                }
                continue;
            }
            fala.extend_from_slice(&pedaco);
            silencio = if rms > lim { 0 } else { silencio + 1 };
            let dur = fala.len() as f64 / 32000.0;
            // 0,6 s de silêncio fecha o trecho; 6 s no máximo
            if silencio >= 6 || dur >= 6.0 {
                falando = false;
                seguidos = 0;
                let trecho = std::mem::take(&mut fala);
                if dur < 0.35 || fala_da_ilha {
                    continue;
                }
                match whisper_texto(&wav_de(&trecho), "") {
                    Ok(t) => {
                        let t = limpa_whisper(&t);
                        if let Some(resto) = acha_nome(&t, nome) {
                            log!("voz: nome ouvido pelo Whisper (\"{t}\")");
                            WSERV_USO.store(agora(), Ordering::SeqCst); // chamar pelo nome é uso de verdade
                            if gen == PAL_GEN.load(Ordering::SeqCst) {
                                let pergunta = if resto.chars().count() >= 3 { Box::into_raw(Box::new(resto)) as isize } else { 0 };
                                let _ = PostMessageW(HWND(to as *mut _), msg, WPARAM(1), LPARAM(pergunta));
                            }
                        }
                    }
                    Err(e) => log!("voz: a escuta do nome não transcreveu ({e})"),
                }
            }
        }
        waveInStop(wi);
        waveInReset(wi);
        for h in hd.iter_mut() {
            waveInUnprepareHeader(wi, h, tam);
        }
        waveInClose(wi);
        if jogo {
            return 5000;
        }
        if ocioso {
            return 1000;
        }
    }
    0
}
/// a Ilha está falando agora (para a escuta do nome não ouvir a própria voz)
fn falando_agora() -> bool {
    agora() < FALA_FIM.load(Ordering::SeqCst)
}
/// usar o Whisper para o nome: ele está pronto e a pessoa não escolheu o reconhecimento do Windows
fn palavra_pelo_whisper() -> bool {
    shell::setting("ilha_ia_ouvir", "auto") != "windows" && comum::whisper::pronto(&whisper_modelo()) && !whisper_ocioso()
}

// ---- interromper falando por cima (02/12/2026: "tem que ter a opção de interromper o bot enquanto ele está falando";
// depois: "a interrupção tem que ser de uma palavra dita pelo usuário, outros barulhos não podem interromper"). Ajuste
// ilha_ia_interromper (ligado). Enquanto a resposta toca, o microfone fica aberto; quando há som por 0,5 s, o último
// 1,6 s vai para o Whisper. Só interrompe se vierem palavras que NÃO estão na própria resposta (o eco da caixa de som
// é transcrito também e é ignorado): duas palavras novas, ou uma de "parar" ("para", "espera", o nome...). Barulho,
// música e tosse não viram palavras e não interrompem. Aí a Ilha se cala, avisa a interface (msg_int) e a mesma
// gravação continua (com o trecho já ouvido, para não perder o começo) até a pessoa parar; o texto vai pela cadeia de
// transcrição e chega como uma fala normal (msg_voz).
static VIGIA_INT: AtomicBool = AtomicBool::new(false);
pub fn vigia_interrupcao(to: HWND, msg_voz: u32, msg_int: u32, resposta: &str) {
    if shell::setting("ilha_ia_interromper", "1") == "0" {
        return;
    }
    let cad = cadeia();
    // precisa do Whisper no PC (rápido e sem custo para ouvir pedacinhos o tempo todo)
    if !cad.contains(&Fonte::Whisper) || VIGIA_INT.swap(true, Ordering::SeqCst) {
        return;
    }
    let fg = FALA_GEN.load(Ordering::SeqCst);
    let to = to.0 as isize;
    let resposta = resposta.to_string();
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        vigia_interrupcao_laco(to, msg_voz, msg_int, fg, cad, &resposta);
        VIGIA_INT.store(false, Ordering::SeqCst);
    });
}
/// as palavras de um texto (sem acento, minúsculas, 2+ letras)
fn palavras_de(t: &str) -> Vec<String> {
    t.split(|c: char| !c.is_alphanumeric() && c != '\'').map(so_letras).filter(|p| p.chars().count() >= 2).collect()
}
/// as palavras ditas que não são o eco da resposta; Some = é para interromper
fn fala_por_cima(ouvido: &str, resposta: &[String], nome: &str) -> bool {
    let novas: Vec<String> = palavras_de(ouvido)
        .into_iter()
        .filter(|p| !resposta.iter().any(|r| r == p || (p.chars().count() >= 4 && distancia(p, r) <= 1)))
        .collect();
    if novas.is_empty() {
        return false;
    }
    const PARA: [&str; 12] = ["para", "pare", "parar", "espera", "espere", "chega", "calma", "stop", "wait", "silencio", "cala", "ei"];
    let base = so_letras(nome);
    novas.len() >= 2 || novas.iter().any(|p| PARA.contains(&p.as_str()) || (!base.is_empty() && distancia(p, &base) <= 1))
}
fn vigia_interrupcao_laco(to: isize, msg_voz: u32, msg_int: u32, fg: i32, cad: Vec<Fonte>, resposta: &str) {
    let resp_palavras = palavras_de(resposta);
    let nome = shell::setting("ilha_ia_nome", "Jarvis");
    if whisper_abre().is_err() {
        return;
    }
    unsafe {
        let wf = WAVEFORMATEX { wFormatTag: WAVE_FORMAT_PCM as u16, nChannels: 1, nSamplesPerSec: 16000, nAvgBytesPerSec: 32000, nBlockAlign: 2, wBitsPerSample: 16, cbSize: 0 };
        let mut wi = HWAVEIN::default();
        if waveInOpen(Some(&mut wi), WAVE_MAPPER, &wf, 0, 0, CALLBACK_NULL) != MMSYSERR_NOERROR {
            return;
        }
        const N: usize = 8;
        const B: usize = 3200; // 100 ms
        let tam = std::mem::size_of::<WAVEHDR>() as u32;
        let mut mem: Vec<Vec<u8>> = (0..N).map(|_| vec![0u8; B]).collect();
        let mut hd: Vec<WAVEHDR> = (0..N).map(|_| WAVEHDR::default()).collect();
        for i in 0..N {
            hd[i].lpData = PSTR(mem[i].as_mut_ptr());
            hd[i].dwBufferLength = B as u32;
            waveInPrepareHeader(wi, &mut hd[i], tam);
            waveInAddBuffer(wi, &mut hd[i], tam);
        }
        waveInStart(wi);
        let t0 = agora();
        let mut idx = 0usize;
        let mut janela: std::collections::VecDeque<Vec<u8>> = std::collections::VecDeque::new(); // o último 1,6 s
        let (mut som, mut ultimo_teste) = (0u32, 0u64);
        let mut piso_sala = 1.0f64;
        let mut fala: Option<Vec<u8>> = None; // Some depois da interrupção
        let (mut piso, mut silencio) = (1.0f64, 0);
        let mut gen = 0;
        loop {
            if fala.is_none() && (FALA_GEN.load(Ordering::SeqCst) != fg || (!falando_agora() && agora() - t0 > 1500)) {
                break; // a resposta acabou (ou outra começou) sem interrupção
            }
            if fala.is_some() && gen != GEN.load(Ordering::SeqCst) {
                break; // a pessoa fechou a Ilha no meio
            }
            std::sync::atomic::compiler_fence(Ordering::SeqCst);
            let flags = std::ptr::addr_of!((*hd.as_ptr().add(idx)).dwFlags).read_unaligned();
            if flags & WHDR_DONE == 0 {
                std::thread::sleep(std::time::Duration::from_millis(10));
                continue;
            }
            let n = hd[idx].dwBytesRecorded as usize;
            let pedaco = mem[idx][..n].to_vec();
            hd[idx].dwFlags &= !WHDR_DONE;
            waveInAddBuffer(wi, &mut hd[idx], tam);
            idx = (idx + 1) % N;
            let a = std::slice::from_raw_parts(pedaco.as_ptr() as *const i16, pedaco.len() / 2);
            let rms = if a.is_empty() { 0.0 } else { (a.iter().map(|&x| x as f64 * x as f64).sum::<f64>() / a.len() as f64).sqrt() / 32768.0 };
            match fala.as_mut() {
                None => {
                    janela.push_back(pedaco);
                    if janela.len() > 16 {
                        janela.pop_front();
                    }
                    piso_sala = piso_sala.min(rms.max(0.0002));
                    som = if rms > (piso_sala * 3.0).max(0.004) { som + 1 } else { som.saturating_sub(1) };
                    // som por 0,5 s e o último teste há mais de 0,7 s: o Whisper diz se são palavras novas
                    if som >= 5 && agora() - ultimo_teste > 700 && janela.len() >= 8 {
                        ultimo_teste = agora();
                        let trecho: Vec<u8> = janela.iter().flatten().copied().collect();
                        let ouvido = whisper_texto(&wav_de(&trecho), "").map(|t| limpa_whisper(&t)).unwrap_or_default();
                        if !ouvido.is_empty() && fala_por_cima(&ouvido, &resp_palavras, &nome) && FALA_GEN.load(Ordering::SeqCst) == fg {
                            log!("voz: interrompida por palavras ditas por cima");
                            calar();
                            gen = GEN.fetch_add(1, Ordering::SeqCst) + 1;
                            ATIVA.store(true, Ordering::SeqCst);
                            let _ = PostMessageW(HWND(to as *mut _), msg_int, WPARAM(0), LPARAM(0));
                            fala = Some(trecho);
                        }
                    }
                }
                Some(f) => {
                    f.extend_from_slice(&pedaco);
                    // agora sem a voz da Ilha: o ruído da sala é o menor nível visto
                    piso = piso.min(rms.max(0.0002));
                    let lim = (piso * 3.0).max(0.006);
                    silencio = if rms > lim { 0 } else { silencio + 1 };
                    if silencio >= 16 || f.len() >= 32000 * 25 {
                        break;
                    }
                }
            }
        }
        waveInStop(wi);
        waveInReset(wi);
        for h in hd.iter_mut() {
            waveInUnprepareHeader(wi, h, tam);
        }
        waveInClose(wi);
        let Some(f) = fala else { return };
        if gen != GEN.load(Ordering::SeqCst) {
            ATIVA.store(false, Ordering::SeqCst);
            return;
        }
        manda(to, msg_voz, gen, Tipo::Parcial, tr("Entendendo…"));
        match transcreve_cadeia(&f, &cad) {
            Ok(t) => manda(to, msg_voz, gen, Tipo::Final, t),
            Err(e) => manda(to, msg_voz, gen, Tipo::Erro, e),
        }
        if gen == GEN.load(Ordering::SeqCst) {
            ATIVA.store(false, Ordering::SeqCst);
        }
    }
}

/// os áudios temporários da voz (02/12/2026: "onde estão ficando os áudios salvos? tem que excluir todos e deixar
/// apenas temporariamente"). A fala gravada nunca vai para o disco (fica na memória e vai direto ao Whisper/Groq); o que
/// pode sobrar são os WAVs do Piper de uma fala interrompida e as amostras das vozes. Uma vez por abertura do Shell,
/// tudo isso é apagado
pub fn limpa_temporarios() {
    static FEITO: std::sync::Once = std::sync::Once::new();
    FEITO.call_once(|| {
        std::thread::spawn(|| {
            let t = std::env::temp_dir();
            let mut n = 0;
            for pasta in ["WacOS-piper", "WacOS-amostras"] {
                if let Ok(rd) = std::fs::read_dir(t.join(pasta)) {
                    for e in rd.flatten() {
                        let p = e.path();
                        if p.extension().is_some_and(|x| matches!(x.to_str(), Some("wav" | "mp3" | "baixando"))) && std::fs::remove_file(&p).is_ok() {
                            n += 1;
                        }
                    }
                }
            }
            if n > 0 {
                log!("voz: {n} áudios temporários apagados");
            }
        });
    });
}
