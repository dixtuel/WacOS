// ---- o Claude Code aberto entre as perguntas da Ilha (02/12/2026: "tem como ser mais rápido as respostas?"). Abrir o
// "claude -p" a cada pergunta custava ~2-3 s só para o app subir; aberto com --input-format/--output-format stream-json
// ele recebe uma mensagem por linha e responde na hora (medido: 6,0 s abrindo -> 1,3-3 s aberto).
//   - até dois abertos: o modelo escolhido e o Haiku, para as perguntas simples (claude_modelo_para)
//   - cada mensagem leva as instruções e o histórico inteiros (as duas conversas ficam iguais); reabre depois de 8
//     mensagens, 5 min parado, quando o comando muda (modelo, modo agente) ou quando cai
//   - abre antes: quando a Ilha começa a ouvir (claude_prepara), já está pronto quando a pergunta chega
//   - fala enquanto escreve: com --include-partial-messages chegam os pedaços; cada frase completa vai para a voz
//     (voz::fluxo_trecho), sem as linhas de comando "@..." e sem as fontes
// Fica num Job Object: fecha junto com o Shell. Incluído no siri.rs.

struct ClaudeAberto {
    cmd: String,
    cwd: std::path::PathBuf,
    ch: std::process::Child,
    entrada: std::process::ChildStdin,
    rx: std::sync::mpsc::Receiver<String>,
    usado: u64,
    msgs: u32,
}
static CLAUDES: Mutex<Vec<ClaudeAberto>> = Mutex::new(Vec::new());
static CLAUDE_JOB: Mutex<isize> = Mutex::new(0);
/// a voz para falar enquanto escreve (motor, voz), pedida pela Ilha para a próxima pergunta
static FLUXO_PEDIDO: Mutex<Option<(String, String)>> = Mutex::new(None);
fn agora_ms() -> u64 {
    unsafe { comum::windows::Win32::System::SystemInformation::GetTickCount64() }
}
fn claude_abre(cmd: &str, cwd: &std::path::Path) -> Option<ClaudeAberto> {
    use std::io::BufRead;
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::CommandExt;
    let _ = std::fs::create_dir_all(cwd);
    let t0 = agora_ms();
    let mut ch = std::process::Command::new("cmd.exe")
        .raw_arg(format!("/d /c {cmd} --input-format stream-json --output-format stream-json --include-partial-messages --verbose"))
        .current_dir(cwd)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .creation_flags(0x0800_0000)
        .spawn()
        .ok()?;
    unsafe {
        use comum::windows::Win32::System::JobObjects::*;
        let mut j = CLAUDE_JOB.lock().unwrap();
        if *j == 0 {
            if let Ok(h) = CreateJobObjectW(None, PCWSTR::null()) {
                let mut li = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
                li.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let _ = SetInformationJobObject(
                    h,
                    JobObjectExtendedLimitInformation,
                    &li as *const _ as *const std::ffi::c_void,
                    std::mem::size_of_val(&li) as u32,
                );
                *j = h.0 as isize;
            }
        }
        if *j != 0 {
            let _ = AssignProcessToJobObject(
                HANDLE(*j as *mut std::ffi::c_void),
                HANDLE(ch.as_raw_handle()),
            );
        }
    }
    let entrada = ch.stdin.take()?;
    let saida = ch.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for l in std::io::BufReader::new(saida).lines() {
            let Ok(l) = l else { break };
            if tx.send(l).is_err() {
                break;
            }
        }
    });
    log!("siri: Claude Code aberto ({} ms)", agora_ms() - t0);
    Some(ClaudeAberto {
        cmd: cmd.to_string(),
        cwd: cwd.to_path_buf(),
        ch,
        entrada,
        rx,
        usado: agora_ms(),
        msgs: 0,
    })
}
/// o índice de um aberto que serve para este comando (abre se preciso)
fn claude_pega(v: &mut Vec<ClaudeAberto>, cmd: &str, cwd: &std::path::Path) -> Option<usize> {
    // tira os mortos, os parados há 5 min e os que já responderam 8 vezes
    v.retain_mut(|c| {
        let ok =
            matches!(c.ch.try_wait(), Ok(None)) && agora_ms() - c.usado < 5 * 60000 && c.msgs < 8;
        if !ok {
            let _ = c.ch.kill();
        }
        ok
    });
    if let Some(i) = v.iter().position(|c| c.cmd == cmd && c.cwd == cwd) {
        return Some(i);
    }
    // no máximo dois (o escolhido e o Haiku): o mais velho sai
    while v.len() >= 2 {
        let mut c = v.remove(0);
        let _ = c.ch.kill();
    }
    v.push(claude_abre(cmd, cwd)?);
    Some(v.len() - 1)
}
/// abre antes (a Ilha começou a ouvir): os comandos que a próxima pergunta pode usar
pub fn claude_prepara() {
    let Some(pv) = PROVEDORES.get(
        shell::setting("siri_provedor", "0")
            .parse::<usize>()
            .unwrap_or(0),
    ) else {
        return;
    };
    if !pv.caminho.starts_with("claude ") {
        return;
    }
    // só a Ilha prepara: o modo agente dela vale aqui
    let ag = agente();
    let cwd = crate::siri::workspace_for_current_conversation();
    let cmds = vec![
        comando_cli(pv, ag),
        comando_cli_modelo(pv, Some(MODELO_RAPIDO), ag),
    ];
    std::thread::spawn(move || {
        let mut v = CLAUDES.lock().unwrap();
        for c in cmds {
            let _ = claude_pega(&mut v, &c, &cwd);
        }
    });
}
fn claude_fecha() {
    for mut c in CLAUDES.lock().unwrap().drain(..) {
        let _ = c.ch.kill();
    }
}
/// a fala da Ilha pede: a próxima resposta já sai falada enquanto é escrita
pub fn fala_enquanto_escreve(pedido: Option<(String, String)>) {
    *FLUXO_PEDIDO.lock().unwrap() = pedido;
}
/// as frases prontas de `acum` a partir de `de` (até a última pontuação de fim de frase), sem comandos e sem fontes;
/// devolve (frases limpas, novo `de`, achou as fontes)
fn frases_prontas(acum: &str, de: usize, fim: bool) -> (Vec<String>, usize, bool) {
    let resto = &acum[de..];
    // onde termina a última frase completa (pontuação seguida de espaço/quebra), ou tudo no fim
    let corte = if fim {
        resto.len()
    } else {
        let mut k = 0;
        let b = resto.as_bytes();
        for i in 0..b.len().saturating_sub(1) {
            if matches!(b[i], b'.' | b'!' | b'?' | b'\n') && (b[i + 1] == b' ' || b[i + 1] == b'\n')
            {
                k = i + 1;
            }
        }
        k
    };
    if corte == 0 {
        return (Vec::new(), de, false);
    }
    let pedaco = &resto[..corte];
    let mut v = Vec::new();
    let mut fontes = false;
    for linha in pedaco.lines() {
        let l = linha.trim();
        if l.starts_with('@') || l.is_empty() {
            continue; // os comandos não são falados
        }
        let baixo = l.to_lowercase();
        if ["sources:", "fontes:", "fuentes:"]
            .iter()
            .any(|f| baixo.starts_with(f) || baixo.contains(&format!(" {f}")))
        {
            // as fontes no fim não são faladas (o que vem antes delas na linha, sim)
            let k = ["sources:", "fontes:", "fuentes:"]
                .iter()
                .filter_map(|f| baixo.find(f))
                .min()
                .unwrap_or(0);
            let antes = crate::ilha::limpa_fala(&l[..k]);
            if !antes.trim().is_empty() {
                v.push(antes);
            }
            fontes = true;
            break;
        }
        let t = crate::ilha::limpa_fala(l);
        if !t.trim().is_empty() {
            v.push(t);
        }
    }
    (v, de + corte, fontes)
}
/// pergunta ao Claude Code aberto (o prompt inteiro: instruções, histórico e a pergunta); None = não deu (o chamador
/// usa o jeito de antes)
fn claude_pergunta(
    cmd: &str,
    texto: &str,
    cancel: &dyn Fn() -> bool,
    limite_s: u64,
    cwd: &std::path::Path,
) -> Option<(String, bool)> {
    use std::io::Write;
    let fluxo = FLUXO_PEDIDO.lock().unwrap().take();
    let mut v = CLAUDES.lock().unwrap();
    let i = claude_pega(&mut v, cmd, cwd)?;
    let c = &mut v[i];
    let linha = format!(
        "{{\"type\":\"user\",\"message\":{{\"role\":\"user\",\"content\":{}}}}}\n",
        sr::jstr(texto)
    );
    if c.entrada
        .write_all(linha.as_bytes())
        .and_then(|_| c.entrada.flush())
        .is_err()
    {
        let mut c = v.remove(i);
        let _ = c.ch.kill();
        return None;
    }
    c.msgs += 1;
    let t0 = agora_ms();
    let (mut acum, mut falado, mut parou, mut primeira) = (String::new(), 0usize, false, true);
    let mut comecou = false;
    let mut fala =
        |acum: &str, falado: &mut usize, parou: &mut bool, fim: bool, comecou: &mut bool| {
            let Some((motor, voz)) = fluxo.as_ref() else {
                return;
            };
            if *parou {
                return;
            }
            let (frases, novo, fontes) = frases_prontas(acum, *falado, fim);
            *falado = novo;
            *parou = fontes;
            for f in frases {
                if !*comecou {
                    crate::voz::fluxo_comeca(motor, voz);
                    *comecou = true;
                }
                crate::voz::fluxo_trecho(&f);
            }
        };
    loop {
        match c.rx.recv_timeout(std::time::Duration::from_millis(50)) {
            Ok(l) => {
                if l.contains("\"text_delta\"") {
                    if let Some((t, _)) = sr::jle(&l, "text", l.find("\"text_delta\"").unwrap_or(0))
                    {
                        if primeira {
                            log!(
                                "siri: Claude Code começou a escrever em {} ms",
                                agora_ms() - t0
                            );
                            primeira = false;
                        }
                        acum.push_str(&t);
                        fala(&acum, &mut falado, &mut parou, false, &mut comecou);
                    }
                } else if l.contains("\"type\":\"result\"") {
                    c.usado = agora_ms();
                    let erro = l.contains("\"is_error\":true");
                    let r = sr::jle(&l, "result", 0).map(|x| x.0).unwrap_or_default();
                    log!(
                        "siri: Claude Code (aberto) respondeu em {} ms{}",
                        agora_ms() - t0,
                        if erro { " (erro)" } else { "" }
                    );
                    if !erro {
                        // o fim da resposta (o que faltou falar); a resposta final é a do "result"
                        if !r.is_empty() && acum.len() < r.len() {
                            acum = r.clone();
                        }
                        fala(&acum, &mut falado, &mut parou, true, &mut comecou);
                    }
                    if comecou {
                        crate::voz::fluxo_fim();
                    }
                    if r.is_empty() {
                        return None;
                    }
                    return Some((r, erro));
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if cancel() {
                    // outra pergunta ou a Ilha fechou: a resposta em andamento não serve mais
                    let mut c = v.remove(i);
                    let _ = c.ch.kill();
                    return Some((String::new(), true));
                }
                if agora_ms() - t0 > limite_s * 1000 {
                    let mut c = v.remove(i);
                    let _ = c.ch.kill();
                    if comecou {
                        crate::voz::fluxo_fim();
                    }
                    return Some((tr("O app demorou demais para responder."), true));
                }
            }
            Err(_) => {
                v.remove(i);
                if comecou {
                    crate::voz::fluxo_fim();
                }
                return None; // caiu
            }
        }
    }
}
/// o modelo rápido das perguntas simples
const MODELO_RAPIDO: &str = "claude-haiku-5-5";
/// qual modelo usar: o rápido para conversa simples; o escolhido para pedidos ao PC no modo agente e perguntas longas
fn claude_modelo_para(pergunta: &str) -> Option<&'static str> {
    let ultima = pergunta
        .rsplit("User now says: ")
        .next()
        .unwrap_or(pergunta);
    let ultima = ultima
        .rsplit("User: ")
        .next()
        .unwrap_or(ultima)
        .trim()
        .to_lowercase();
    let escolhido = shell::setting("siri_modelo", "");
    if escolhido.contains("haiku") || ultima.chars().count() > 160 {
        return None;
    }
    if agente() {
        // pedidos para agir no PC vão para o modelo escolhido
        const TAREFA: [&str; 30] = [
            "abr",
            "fech",
            "cri",
            "apag",
            "delet",
            "exclu",
            "instal",
            "desinstal",
            "mud",
            "configur",
            "escrev",
            "edit",
            "mov",
            "copi",
            "baix",
            "organiz",
            "rod",
            "execut",
            "renome",
            "salv",
            "limp",
            "ajust",
            "troc",
            "aument",
            "diminu",
            "open",
            "close",
            "create",
            "delete",
            "install",
        ];
        if ultima
            .split_whitespace()
            .any(|p| TAREFA.iter().any(|t| p.starts_with(t)))
        {
            return None;
        }
    }
    Some(MODELO_RAPIDO)
}
/// o teste sem voz: --teste-ia=<pergunta> faz três perguntas seguidas pelo caminho da Ilha e grava os tempos em
/// %TEMP%\wacos-teste-ia.txt
pub fn teste_ia(q: &str) -> i32 {
    let mut s = String::new();
    for (k, p) in [q, "e em inglês?", "obrigado"].iter().enumerate() {
        let t0 = agora_ms();
        let (r, erro) = pergunta_ilha(
            "You are a voice assistant. Answer in one short sentence.",
            &format!("User: {p}"),
        );
        s += &format!(
            "#{} {} ms{}: {}\r\n",
            k + 1,
            agora_ms() - t0,
            if erro { " (erro)" } else { "" },
            r
        );
    }
    claude_fecha();
    let _ = std::fs::write(std::env::temp_dir().join("wacos-teste-ia.txt"), s);
    0
}
