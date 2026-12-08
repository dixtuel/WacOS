//! Instalar, atualizar e desinstalar pelo winget (fonte `msstore` para os apps da Store, `winget` para o resto),
//! uma operação por vez, com o progresso lido da saída dele (a barra "██▒▒ 12.0 MB / 50.0 MB" ou "45%").
//! O estado (apps da Store instalados e atualizações disponíveis) vem das tabelas do `winget list` e `winget upgrade`.
//! Nada de conta nem senha: app pago, ou que o winget não consegue pegar sem conta, abre na Microsoft Store.

use std::collections::{HashSet, VecDeque};
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex};

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::UI::Shell::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;

pub const WM_WINGET: u32 = WM_APP + 41;
const SEM_JANELA: u32 = 0x0800_0000;

#[derive(Clone, Debug, Default)]
pub struct Atualizacao {
    pub nome: String,
    pub id: String,
    pub versao: String,
    pub disponivel: String,
    pub fonte: String,
    /// o executável/ícone do programa instalado (DisplayIcon do registro), para o ícone na lista
    pub icone: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Acao {
    Instalar,
    Atualizar,
    Desinstalar,
}

pub enum Resposta {
    /// pfns: famílias de pacote instaladas (o mesmo registro que a Store lê); programas: nomes em Programas e Recursos
    Estado { instalados: HashSet<String>, nomes: Vec<(String, String)>, atualizacoes: Vec<Atualizacao>, pfns: HashSet<String>, programas: HashSet<String> },
    Progresso { id: String, frac: f32, fase: String },
    Fim { id: String, acao: Acao, ok: bool, msg: String },
    Aberto { id: String, ok: bool },
}

static JANELA: AtomicUsize = AtomicUsize::new(0);
pub fn janela(h: HWND) {
    JANELA.store(h.0 as usize, Ordering::SeqCst);
}
fn enviar(r: Resposta) {
    let h = JANELA.load(Ordering::SeqCst);
    let p = Box::into_raw(Box::new(r));
    unsafe {
        if h == 0 || PostMessageW(HWND(h as *mut _), WM_WINGET, WPARAM(0), LPARAM(p as isize)).is_err() {
            drop(Box::from_raw(p));
        }
    }
}

// ---- rodar o winget
fn winget(args: &[&str]) -> Option<std::process::Child> {
    let mut c = Command::new("winget");
    c.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).creation_flags(SEM_JANELA);
    c.env("NO_COLOR", "1");
    c.spawn().ok()
}
fn saida(args: &[&str]) -> String {
    let Some(mut ch) = winget(args) else { return String::new() };
    let mut b = Vec::new();
    if let Some(o) = ch.stdout.as_mut() {
        let _ = o.read_to_end(&mut b);
    }
    let _ = ch.wait();
    String::from_utf8_lossy(&b).into_owned()
}

/// largura na tela (o winget alinha as colunas pela largura: CJK e emoji ocupam 2)
fn larg(c: char) -> usize {
    let u = c as u32;
    if (0x1100..=0x115F).contains(&u) || (0x2E80..=0xA4CF).contains(&u) || (0xAC00..=0xD7A3).contains(&u) || (0xF900..=0xFAFF).contains(&u) || (0xFE30..=0xFE4F).contains(&u) || (0xFF00..=0xFF60).contains(&u) || (0xFFE0..=0xFFE6).contains(&u) || (0x1F300..=0x1FAFF).contains(&u) || (0x20000..=0x3FFFD).contains(&u) {
        2
    } else {
        1
    }
}
/// as colunas de uma tabela do winget (cabeçalho, linha de traços, linhas); o texto das colunas pela posição
pub fn tabela(t: &str) -> Vec<Vec<String>> {
    // só o que vem depois do último \r de cada linha (o spinner "- \ | /" fica antes)
    let linhas: Vec<String> = t.split('\n').map(|l| l.rsplit('\r').find(|p| !p.trim().is_empty()).unwrap_or("").to_string()).collect();
    let Some(k) = linhas.iter().position(|l| l.trim_start().starts_with("---") && l.trim().chars().all(|c| c == '-')) else { return Vec::new() };
    if k == 0 {
        return Vec::new();
    }
    let cab: Vec<char> = linhas[k - 1].chars().collect();
    let mut ini = Vec::new();
    let mut col = 0usize;
    let mut antes_espaco = true;
    for &c in &cab {
        if c != ' ' && antes_espaco {
            ini.push(col);
        }
        antes_espaco = c == ' ';
        col += larg(c);
    }
    let mut v = Vec::new();
    for l in &linhas[k + 1..] {
        if l.trim().is_empty() {
            break;
        }
        let mut campos = vec![String::new(); ini.len()];
        let mut col = 0usize;
        for c in l.chars() {
            let i = ini.iter().rposition(|&s| col >= s).unwrap_or(0);
            campos[i].push(c);
            col += larg(c);
        }
        let campos: Vec<String> = campos.into_iter().map(|s| s.trim().to_string()).collect();
        if campos.len() >= 2 && !campos[1].is_empty() {
            v.push(campos);
        }
    }
    v
}

/// apps da Store instalados (ids) e as atualizações; manda Resposta::Estado
pub fn atualizar_estado() {
    std::thread::spawn(|| {
        // um winget por vez: o "upgrade" rodando junto com uma instalação voltava vazio
        let _vez = VEZ.lock().unwrap_or_else(|e| e.into_inner());
        let l = saida(&["list", "--source", "msstore", "--accept-source-agreements", "--disable-interactivity"]);
        let mut inst = HashSet::new();
        let mut nomes = Vec::new();
        for c in tabela(&l) {
            inst.insert(c[1].to_uppercase());
            nomes.push((c[1].to_uppercase(), c[0].clone()));
        }
        let u = saida(&["upgrade", "--accept-source-agreements", "--disable-interactivity"]);
        let mut at = Vec::new();
        for c in tabela(&u) {
            if c.len() < 4 || c[3].is_empty() {
                continue;
            }
            at.push(Atualizacao { nome: c[0].clone(), id: c[1].clone(), versao: c[2].clone(), disponivel: c[3].clone(), fonte: c.get(4).cloned().unwrap_or_default(), icone: String::new() });
        }
        let icones = icones_instalados();
        for u in at.iter_mut() {
            let n = u.nome.trim_end_matches('…').to_lowercase();
            let icones: Vec<&(String, String)> = icones.iter().filter(|(_, ic)| !ic.is_empty()).collect();
            if let Some((_, ic)) = icones.iter().find(|(d, _)| *d == n).or_else(|| icones.iter().find(|(d, _)| n.len() >= 4 && (d.starts_with(&n) || n.starts_with(d.as_str())))) {
                u.icone = ic.clone();
            }
        }
        let programas = icones.iter().map(|(d, _)| d.clone()).collect();
        enviar(Resposta::Estado { instalados: inst, nomes, atualizacoes: at, pfns: pacotes(), programas });
    });
}

/// as famílias de pacote (PFN, em minúsculas) instaladas para o usuário: o repositório de pacotes do AppModel, que é o
/// que a Store consulta. "5319275A.WhatsAppDesktop_2.2647.101.0_x64__cv1g1gvanyjgm" -> "5319275a.whatsappdesktop_cv1g1gvanyjgm"
fn pacotes() -> HashSet<String> {
    use comum::windows::Win32::System::Registry::*;
    let mut v = HashSet::new();
    unsafe {
        let b = comum::wz(r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages");
        let mut h = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, comum::pc(&b), 0, KEY_READ, &mut h).is_err() {
            return v;
        }
        let mut i = 0u32;
        loop {
            let mut nome = [0u16; 512];
            let mut n = nome.len() as u32;
            if RegEnumKeyExW(h, i, PWSTR(nome.as_mut_ptr()), &mut n, None, PWSTR::null(), None, None).is_err() {
                break;
            }
            i += 1;
            let full = String::from_utf16_lossy(&nome[..n as usize]).to_lowercase();
            let partes: Vec<&str> = full.split('_').collect();
            if partes.len() >= 5 {
                v.insert(format!("{}_{}", partes[0], partes[partes.len() - 1]));
            }
        }
        let _ = RegCloseKey(h);
    }
    v
}

/// (nome em minúsculas, ícone) dos programas em Programas e Recursos (HKLM 64/32 bits e HKCU)
fn icones_instalados() -> Vec<(String, String)> {
    use comum::windows::Win32::System::Registry::*;
    let mut v = Vec::new();
    let base = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall";
    for (raiz, flag) in [(HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY), (HKEY_LOCAL_MACHINE, KEY_WOW64_32KEY), (HKEY_CURRENT_USER, REG_SAM_FLAGS(0))] {
        unsafe {
            let mut h = HKEY::default();
            let b = comum::wz(base);
            if RegOpenKeyExW(raiz, comum::pc(&b), 0, KEY_READ | flag, &mut h).is_err() {
                continue;
            }
            let mut i = 0u32;
            loop {
                let mut nome = [0u16; 256];
                let mut n = nome.len() as u32;
                if RegEnumKeyExW(h, i, PWSTR(nome.as_mut_ptr()), &mut n, None, PWSTR::null(), None, None).is_err() {
                    break;
                }
                i += 1;
                let ler = |valor: &str| -> String {
                    let mut buf = [0u16; 1024];
                    let mut tam = (buf.len() * 2) as u32;
                    let v_ = comum::wz(valor);
                    if RegGetValueW(h, PCWSTR(nome.as_ptr()), comum::pc(&v_), RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ, None, Some(buf.as_mut_ptr() as *mut _), Some(&mut tam)).is_ok() {
                        comum::from_w(&buf)
                    } else {
                        String::new()
                    }
                };
                let dn = ler("DisplayName");
                let mut ic = ler("DisplayIcon");
                if dn.is_empty() {
                    continue;
                }
                // "C:\x\app.exe,0" ou "\"C:\x\app.exe\"": só o caminho
                if let Some(k) = ic.rfind(',') {
                    if ic[k + 1..].trim().parse::<i32>().is_ok() {
                        ic.truncate(k);
                    }
                }
                let ic = ic.trim().trim_matches('"').to_string();
                let ic = if !ic.is_empty() && std::path::Path::new(&ic).exists() { ic } else { String::new() };
                v.push((dn.to_lowercase(), ic));
            }
            let _ = RegCloseKey(h);
        }
    }
    v
}

// ---- a fila de operações (uma por vez)
struct Op {
    id: String,
    fonte: String,
    acao: Acao,
}
static FILA: Mutex<VecDeque<Op>> = Mutex::new(VecDeque::new());
/// a vez do winget (operações e leitura do estado não rodam juntas)
static VEZ: Mutex<()> = Mutex::new(());
static CV: Condvar = Condvar::new();
static INICIADA: std::sync::Once = std::sync::Once::new();

pub fn pedir(id: &str, fonte: &str, acao: Acao) {
    INICIADA.call_once(|| {
        std::thread::spawn(|| loop {
            let op = {
                let mut q = FILA.lock().unwrap();
                while q.is_empty() {
                    q = CV.wait(q).unwrap();
                }
                q.pop_front().unwrap()
            };
            rodar(op);
        });
    });
    FILA.lock().unwrap().push_back(Op { id: id.into(), fonte: fonte.into(), acao });
    CV.notify_one();
}
/// ids na fila (esperando a vez)
pub fn na_fila() -> Vec<String> {
    FILA.lock().unwrap().iter().map(|o| o.id.clone()).collect()
}

/// "12.0 MB / 50.0 MB" ou "45%" num pedaço da saída
fn progresso(seg: &str) -> Option<f32> {
    if let Some(p) = seg.find('%') {
        let antes = &seg[..p];
        let n: String = antes.chars().rev().take_while(|c| c.is_ascii_digit() || *c == '.').collect::<Vec<_>>().into_iter().rev().collect();
        if let Ok(v) = n.parse::<f32>() {
            return Some((v / 100.0).clamp(0.0, 1.0));
        }
    }
    let unid = |u: &str| match u {
        "KB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        _ => 1.0,
    };
    if let Some((a, b)) = seg.split_once(" / ") {
        let pa: Vec<&str> = a.split_whitespace().collect();
        let pb: Vec<&str> = b.split_whitespace().collect();
        if pa.len() >= 2 && pb.len() >= 2 {
            let x = pa[pa.len() - 2].parse::<f64>().ok()? * unid(pa[pa.len() - 1]);
            let y = pb[0].parse::<f64>().ok()? * unid(pb[1]);
            if y > 0.0 {
                return Some((x / y).clamp(0.0, 1.0) as f32);
            }
        }
    }
    None
}

fn rodar(op: Op) {
    let mut args: Vec<&str> = match op.acao {
        Acao::Instalar => vec!["install"],
        Acao::Atualizar => vec!["upgrade"],
        Acao::Desinstalar => vec!["uninstall"],
    };
    args.extend(["--id", &op.id, "--exact", "--disable-interactivity", "--accept-source-agreements", "--silent"]);
    if op.acao != Acao::Desinstalar {
        args.push("--accept-package-agreements");
    }
    if !op.fonte.is_empty() {
        args.extend(["--source", &op.fonte]);
    }
    enviar(Resposta::Progresso { id: op.id.clone(), frac: -1.0, fase: String::new() });
    let mut ultimo = -2.0f32;
    let mut fase = String::new();
    let id = op.id.clone();
    // cada pedaço da saída (já sem as sequências do terminal)
    let mut tratar = |t: &str| {
        for seg in t.split(['\r', '\n']) {
            let s = seg.trim();
            if s.is_empty() {
                continue;
            }
            let l = s.to_lowercase();
            let nova = if l.starts_with("downloading") || l.starts_with("baixando") {
                "baixar"
            } else if l.contains("uninstall") || l.contains("desinstala") {
                "remover"
            } else if l.starts_with("starting package install") || l.starts_with("iniciando a instala") || l.starts_with("installing") || l.starts_with("instalando") {
                "instalar"
            } else {
                ""
            };
            if !nova.is_empty() && nova != fase {
                fase = nova.into();
                enviar(Resposta::Progresso { id: id.clone(), frac: -1.0, fase: fase.clone() });
                ultimo = -1.0;
            }
            if let Some(f) = progresso(s) {
                if (f - ultimo).abs() >= 0.01 {
                    ultimo = f;
                    enviar(Resposta::Progresso { id: id.clone(), frac: f, fase: fase.clone() });
                }
            }
        }
    };
    // com a saída num pipe o winget não desenha a barra de progresso: ele roda num pseudoconsole (ConPTY), como num
    // terminal, e a barra é lida dali; sem ConPTY, cai no pipe (só as fases)
    let _vez = VEZ.lock().unwrap_or_else(|e| e.into_inner());
    let t0 = std::time::Instant::now();
    let mut r = unsafe { pty(&args, &mut tratar) };
    // falhou na hora sem dizer nada (visto uma vez logo depois de outra operação): tenta de novo uma vez
    if let Some((false, t)) = &r {
        if t0.elapsed().as_secs() < 3 && !sem_vt(&String::from_utf8_lossy(t)).contains('[') {
            std::thread::sleep(std::time::Duration::from_millis(800));
            r = unsafe { pty(&args, &mut tratar) };
        }
    }
    let (ok, tudo) = match r {
        Some(r) => r,
        None => {
            let Some(mut ch) = winget(&args) else {
                enviar(Resposta::Fim { id: op.id, acao: op.acao, ok: false, msg: "winget".into() });
                return;
            };
            let mut out = ch.stdout.take().unwrap();
            let mut tudo = Vec::new();
            let mut buf = [0u8; 4096];
            loop {
                let n = match out.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                tudo.extend_from_slice(&buf[..n]);
                tratar(&String::from_utf8_lossy(&buf[..n]));
            }
            (ch.wait().map(|s| s.success()).unwrap_or(false), tudo)
        }
    };
    let txt = sem_vt(&String::from_utf8_lossy(&tudo));
    // a última linha que diz algo (sem barras de progresso)
    let msg = txt
        .split(['\r', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.contains('█') && !s.contains('▒') && s.chars().count() > 3)
        .last()
        .unwrap_or("")
        .to_string();
    let _ = std::fs::write(crate::loja::pasta().join("ultima-operacao.txt"), format!("winget {}\r\n\r\n{}", args.join(" "), txt.replace('\r', "\n")));
    enviar(Resposta::Fim { id: op.id, acao: op.acao, ok, msg });
}

/// tira as sequências de controle do terminal (ESC [ ... letra, ESC ] ... BEL) da saída do ConPTY
fn sem_vt(t: &str) -> String {
    let mut o = String::with_capacity(t.len());
    let mut it = t.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\u{1b}' {
            o.push(c);
            continue;
        }
        match it.next() {
            Some('[') => {
                // parâmetros até a letra final; o "mover o cursor" vira quebra de linha (cada linha da tela é um pedaço)
                for d in it.by_ref() {
                    if ('@'..='~').contains(&d) {
                        if d == 'H' || d == 'G' || d == 'K' {
                            o.push('\n');
                        }
                        break;
                    }
                }
            }
            Some(']') => {
                while let Some(d) = it.next() {
                    if d == '\u{7}' || (d == '\u{1b}' && it.peek() == Some(&'\\')) {
                        if d == '\u{1b}' {
                            it.next();
                        }
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    o
}

/// roda o winget num pseudoconsole e passa cada pedaço da saída (sem VT) para `cada`; (sucesso, tudo que saiu)
unsafe fn pty(args: &[&str], cada: &mut dyn FnMut(&str)) -> Option<(bool, Vec<u8>)> {
    use comum::windows::Win32::Storage::FileSystem::{ReadFile, WriteFile};
    use comum::windows::Win32::System::Console::*;
    use comum::windows::Win32::System::Pipes::CreatePipe;
    use comum::windows::Win32::System::Threading::*;
    let la = std::env::var("LOCALAPPDATA").ok()?;
    let exe = format!("{la}\\Microsoft\\WindowsApps\\winget.exe");
    let exe = if std::path::Path::new(&exe).exists() { exe } else { "winget.exe".to_string() };
    let mut cmd = format!("\"{exe}\"");
    for a in args {
        if a.contains(' ') {
            cmd.push_str(&format!(" \"{a}\""));
        } else {
            cmd.push(' ');
            cmd.push_str(a);
        }
    }
    let (mut in_r, mut in_w, mut out_r, mut out_w) = (HANDLE::default(), HANDLE::default(), HANDLE::default(), HANDLE::default());
    CreatePipe(&mut in_r, &mut in_w, None, 0).ok()?;
    CreatePipe(&mut out_r, &mut out_w, None, 0).ok()?;
    let fechar = |h: HANDLE| {
        let _ = CloseHandle(h);
    };
    let Ok(hpc) = CreatePseudoConsole(COORD { X: 160, Y: 40 }, in_r, out_w, 0) else {
        for h in [in_r, in_w, out_r, out_w] {
            fechar(h);
        }
        return None;
    };
    fechar(in_r);
    fechar(out_w);
    let mut tam = 0usize;
    let _ = InitializeProcThreadAttributeList(LPPROC_THREAD_ATTRIBUTE_LIST::default(), 1, 0, &mut tam);
    let mut mem = vec![0u8; tam.max(64)];
    let lista = LPPROC_THREAD_ATTRIBUTE_LIST(mem.as_mut_ptr() as *mut _);
    let mut si = STARTUPINFOEXW::default();
    si.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
    let mut pi = PROCESS_INFORMATION::default();
    let mut cw = comum::wz(&cmd);
    let criado = InitializeProcThreadAttributeList(lista, 1, 0, &mut tam).is_ok()
        && UpdateProcThreadAttribute(lista, 0, 0x0002_0016 /* PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE */, Some(hpc.0 as *const std::ffi::c_void), std::mem::size_of::<HPCON>(), None, None).is_ok()
        && {
            si.lpAttributeList = lista;
            CreateProcessW(None, PWSTR(cw.as_mut_ptr()), None, None, false, EXTENDED_STARTUPINFO_PRESENT, None, None, &si.StartupInfo, &mut pi).is_ok()
        };
    if !criado {
        ClosePseudoConsole(hpc);
        fechar(in_w);
        fechar(out_r);
        return None;
    }
    // lê numa thread (o ConPTY trava se ninguém esvaziar a saída)
    let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
    let leitor = out_r.0 as usize;
    let th = std::thread::spawn(move || {
        let h = HANDLE(leitor as *mut _);
        let mut b = [0u8; 8192];
        loop {
            let mut n = 0u32;
            if ReadFile(h, Some(&mut b), Some(&mut n), None).is_err() || n == 0 {
                break;
            }
            if tx.send(b[..n as usize].to_vec()).is_err() {
                break;
            }
        }
    });
    let mut tudo = Vec::new();
    let mut resto = Vec::new();
    let entrega = |v: Vec<u8>, tudo: &mut Vec<u8>, resto: &mut Vec<u8>, cada: &mut dyn FnMut(&str)| {
        tudo.extend_from_slice(&v);
        // pode cortar um caractere UTF-8 no meio: o que sobra vai com o próximo pedaço
        resto.extend_from_slice(&v);
        let ate = match std::str::from_utf8(resto) {
            Ok(_) => resto.len(),
            Err(e) => e.valid_up_to(),
        };
        let t = String::from_utf8_lossy(&resto[..ate]).into_owned();
        resto.drain(..ate);
        // o console pergunta a posição do cursor (ESC[6n) e espera a resposta
        if t.contains("\u{1b}[6n") {
            let r = b"\x1b[1;1R";
            let _ = WriteFile(in_w, Some(r), None, None);
        }
        cada(&sem_vt(&t));
    };
    loop {
        match rx.recv_timeout(std::time::Duration::from_millis(200)) {
            Ok(v) => entrega(v, &mut tudo, &mut resto, cada),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            Err(_) => {}
        }
        if WaitForSingleObject(pi.hProcess, 0) == WAIT_OBJECT_0 {
            break;
        }
    }
    let mut cod = 1u32;
    let _ = WaitForSingleObject(pi.hProcess, INFINITE);
    let _ = GetExitCodeProcess(pi.hProcess, &mut cod);
    // fechar o pseudoconsole solta o leitor (fim do arquivo); o que ainda estava no cano chega antes
    ClosePseudoConsole(hpc);
    while let Ok(v) = rx.recv_timeout(std::time::Duration::from_millis(500)) {
        entrega(v, &mut tudo, &mut resto, cada);
    }
    fechar(out_r);
    let _ = th.join();
    fechar(in_w);
    fechar(pi.hProcess);
    fechar(pi.hThread);
    DeleteProcThreadAttributeList(lista);
    if cod != 0 {
        tudo.extend_from_slice(format!("\r\n(exit 0x{cod:08X})\r\n").as_bytes());
    }
    Some((cod == 0, tudo))
}

// ---- Abrir: o app no shell:AppsFolder (pela família do pacote ou pelo nome)
pub fn abrir(id: String, pfn: Vec<String>, titulo: String) {
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let mut alvo: Option<String> = None;
        let r = (|| -> Result<()> {
            let pasta: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)?;
            let en: IEnumShellItems = pasta.BindToHandler(None, &BHID_EnumItems)?;
            let tl = titulo.to_lowercase();
            let mut parecido: Option<String> = None;
            loop {
                let mut it = [None];
                let mut n = 0u32;
                if en.Next(&mut it, Some(&mut n)).is_err() || n == 0 {
                    break;
                }
                let Some(it) = it[0].take() else { break };
                let pn = it.GetDisplayName(SIGDN_PARENTRELATIVEPARSING)?;
                let parse = comum::from_pcwstr(PCWSTR(pn.0));
                CoTaskMemFree(Some(pn.0 as *const _));
                if pfn.iter().any(|f| parse.to_lowercase().starts_with(&format!("{}!", f.to_lowercase()))) {
                    alvo = Some(parse);
                    break;
                }
                if let Ok(dn) = it.GetDisplayName(SIGDN_NORMALDISPLAY) {
                    let nome = comum::from_pcwstr(PCWSTR(dn.0)).to_lowercase();
                    CoTaskMemFree(Some(dn.0 as *const _));
                    if nome == tl {
                        alvo = Some(parse.clone());
                    } else if parecido.is_none() && tl.len() >= 4 && (nome.starts_with(&tl) || tl.starts_with(&nome)) && nome.len() >= 4 {
                        parecido = Some(parse);
                    }
                }
            }
            if alvo.is_none() {
                alvo = parecido;
            }
            Ok(())
        })();
        let _ = r;
        let ok = alvo.map(|a| comum::shell_open(&format!("shell:AppsFolder\\{a}"), None)).unwrap_or(false);
        enviar(Resposta::Aberto { id, ok });
        CoUninitialize();
    });
}
