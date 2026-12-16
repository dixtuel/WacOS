//! Base das páginas que trazem o Configurações do Windows (SystemSettings.exe) para o nosso Ajustes: registro,
//! confirmação ("Não" é o padrão), comandos como administrador, PowerShell escondido e o botão que abre a página
//! certa do Windows. O inventário completo está em docs\ajustes-windows-inventario.md.
#![allow(dead_code)]

use std::ffi::c_void;

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::System::Registry::*;
use comum::windows::Win32::System::Threading::*;
use comum::windows::Win32::UI::Shell::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::modelo::*;
use crate::paginas::*;

// ---- registro
pub fn dword(root: HKEY, key: &str, name: &str) -> Option<u32> {
    let (mut v, mut cb) = (0u32, 4u32);
    let (k, n) = (wz(key), wz(name));
    unsafe { RegGetValueW(root, pc(&k), pc(&n), RRF_RT_REG_DWORD, None, Some(&mut v as *mut u32 as *mut c_void), Some(&mut cb)).ok().ok()? };
    Some(v)
}
pub fn dword_or(root: HKEY, key: &str, name: &str, def: u32) -> u32 {
    dword(root, key, name).unwrap_or(def)
}
pub fn set_dword(root: HKEY, key: &str, name: &str, v: u32) -> bool {
    let (k, n) = (wz(key), wz(name));
    unsafe { RegSetKeyValueW(root, pc(&k), pc(&n), REG_DWORD.0, Some(&v as *const u32 as *const c_void), 4).is_ok() }
}
pub fn sz(root: HKEY, key: &str, name: &str) -> Option<String> {
    let (k, n) = (wz(key), wz(name));
    let mut cb = 0u32;
    unsafe {
        RegGetValueW(root, pc(&k), pc(&n), RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ, None, None, Some(&mut cb)).ok().ok()?;
        let mut b = vec![0u16; cb as usize / 2 + 2];
        let mut cb2 = (b.len() * 2) as u32;
        RegGetValueW(root, pc(&k), pc(&n), RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ, None, Some(b.as_mut_ptr() as *mut c_void), Some(&mut cb2)).ok().ok()?;
        Some(from_w(&b))
    }
}
pub fn set_sz(root: HKEY, key: &str, name: &str, v: &str) -> bool {
    let (k, n, d) = (wz(key), wz(name), wz(v));
    unsafe { RegSetKeyValueW(root, pc(&k), pc(&n), REG_SZ.0, Some(d.as_ptr() as *const c_void), (d.len() * 2) as u32).is_ok() }
}
pub fn binary(root: HKEY, key: &str, name: &str) -> Option<Vec<u8>> {
    let (k, n) = (wz(key), wz(name));
    let mut cb = 0u32;
    unsafe {
        RegGetValueW(root, pc(&k), pc(&n), RRF_RT_REG_BINARY, None, None, Some(&mut cb)).ok().ok()?;
        let mut b = vec![0u8; cb as usize];
        RegGetValueW(root, pc(&k), pc(&n), RRF_RT_REG_BINARY, None, Some(b.as_mut_ptr() as *mut c_void), Some(&mut cb)).ok().ok()?;
        b.truncate(cb as usize);
        Some(b)
    }
}
pub fn set_binary(root: HKEY, key: &str, name: &str, v: &[u8]) -> bool {
    let (k, n) = (wz(key), wz(name));
    unsafe { RegSetKeyValueW(root, pc(&k), pc(&n), REG_BINARY.0, Some(v.as_ptr() as *const c_void), v.len() as u32).is_ok() }
}
/// os nomes das subchaves
pub fn subkeys(root: HKEY, key: &str) -> Vec<String> {
    let mut r = Vec::new();
    let k = wz(key);
    unsafe {
        let mut h = HKEY::default();
        if RegOpenKeyExW(root, pc(&k), 0, KEY_READ, &mut h).is_err() {
            return r;
        }
        let mut i = 0;
        loop {
            let mut b = [0u16; 512];
            let mut n = b.len() as u32;
            if RegEnumKeyExW(h, i, PWSTR(b.as_mut_ptr()), &mut n, None, PWSTR::null(), None, None).is_err() {
                break;
            }
            r.push(String::from_utf16_lossy(&b[..n as usize]));
            i += 1;
        }
        let _ = RegCloseKey(h);
    }
    r
}

// ---- confirmação e administrador
/// pergunta com "Não" como padrão (ações que pedem administrador ou podem deixar o PC sem acesso)
pub fn confirma(titulo: &str, texto: &str) -> bool {
    if crate::modo_foto() {
        return false;
    }
    app2d::message_box(&tr(texto), &tr(titulo), MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) == IDYES
}
fn b64(bytes: &[u8]) -> String {
    const B: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::new();
    for ch in bytes.chunks(3) {
        let v = (ch[0] as u32) << 16 | (*ch.get(1).unwrap_or(&0) as u32) << 8 | *ch.get(2).unwrap_or(&0) as u32;
        s.push(B[(v >> 18 & 63) as usize] as char);
        s.push(B[(v >> 12 & 63) as usize] as char);
        s.push(if ch.len() > 1 { B[(v >> 6 & 63) as usize] as char } else { '=' });
        s.push(if ch.len() > 2 { B[(v & 63) as usize] as char } else { '=' });
    }
    s
}
pub fn ps_encoded(script: &str) -> String {
    let bytes: Vec<u8> = script.encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
    format!("-NoProfile -NonInteractive -ExecutionPolicy Bypass -WindowStyle Hidden -EncodedCommand {}", b64(&bytes))
}
/// roda um script do PowerShell como administrador (o Windows mostra o pedido de permissão), espera numa thread e
/// refaz a página no fim
pub fn admin_ps(script: &str) {
    admin_ps_result(script, 60000, |_| crate::rebuild());
}

/// Executa a ação uma vez e comunica o código de saída. None inclui cancelamento do UAC.
pub fn admin_ps_result(script: &str, timeout: u32, done: impl FnOnce(Option<u32>) + Send + 'static) {
    if crate::modo_foto() {
        return;
    }
    let args = ps_encoded(script);
    std::thread::spawn(move || unsafe {
        use comum::windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE};
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        let a = wz(&args);
        let mut se = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
            lpVerb: w!("runas"),
            lpFile: w!("powershell.exe"),
            lpParameters: pc(&a),
            nShow: SW_HIDE.0,
            ..Default::default()
        };
        let mut result = None;
        if ShellExecuteExW(&mut se).is_ok() && !se.hProcess.is_invalid() {
            let mut code = 0;
            if WaitForSingleObject(se.hProcess, timeout) == WAIT_OBJECT_0 && GetExitCodeProcess(se.hProcess, &mut code).is_ok() {
                result = Some(code);
            }
            let _ = CloseHandle(se.hProcess);
        }
        done(result);
    });
}
/// roda o PowerShell escondido, sem administrador, e devolve a saída (UTF-8). Só de threads de trabalho.
pub fn ps_saida(script: &str, timeout_ms: u32) -> Option<String> {
    let pre = "[Console]::OutputEncoding=[Text.Encoding]::UTF8;$ErrorActionPreference='SilentlyContinue';";
    let out = std::process::Command::new("powershell.exe")
        .args(ps_encoded(&format!("{pre}{script}")).split(' '))
        .creation_flags_hidden()
        .output_timeout(timeout_ms)?;
    Some(out)
}
trait Escondido {
    fn creation_flags_hidden(&mut self) -> &mut Self;
    fn output_timeout(&mut self, ms: u32) -> Option<String>;
}
impl Escondido for std::process::Command {
    fn creation_flags_hidden(&mut self) -> &mut Self {
        use std::os::windows::process::CommandExt;
        self.creation_flags(0x0800_0000) // CREATE_NO_WINDOW
    }
    fn output_timeout(&mut self, ms: u32) -> Option<String> {
        use std::io::Read;
        let mut ch = self.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).stdin(std::process::Stdio::null()).spawn().ok()?;
        let mut so = ch.stdout.take()?;
        let leitor = std::thread::spawn(move || {
            let mut v = Vec::new();
            let _ = so.read_to_end(&mut v);
            v
        });
        let t0 = std::time::Instant::now();
        loop {
            if let Ok(Some(_)) = ch.try_wait() {
                break;
            }
            if t0.elapsed().as_millis() as u32 > ms {
                let _ = ch.kill();
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let v = leitor.join().ok()?;
        Some(String::from_utf8_lossy(&v).trim_start_matches('\u{feff}').to_string())
    }
}

// ---- o que só o Windows deixa mudar
/// linha com a explicação e o botão "Abrir no Windows…" que leva à página certa do Configurações
pub fn so_windows(label: &str, uri: &str, detail: &str) -> Row {
    let u = uri.to_string();
    button(label, "Abrir no Windows…", move || crate::open_uri(&u), detail)
}
/// "Ligado"/"Desligado" para valores só de leitura
pub fn ligado(on: bool) -> String {
    tr(if on { "Ligado" } else { "Desligado" })
}

// ---- nomes de apps (AUMID, família de pacote, caminho de exe)
/// nome amigável de um app pelo AUMID (shell:AppsFolder\<AUMID>)
pub fn nome_aumid(aumid: &str) -> Option<String> {
    unsafe {
        let p = wz(&format!("shell:AppsFolder\\{aumid}"));
        let it: IShellItem = SHCreateItemFromParsingName(pc(&p), None).ok()?;
        let s = it.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?;
        let n = s.to_string().ok();
        comum::windows::Win32::System::Com::CoTaskMemFree(Some(s.0 as *const c_void));
        n.filter(|x| !x.is_empty() && !x.contains('!'))
    }
}
/// descrição do arquivo (FileDescription) ou o nome do .exe sem a extensão
pub fn nome_exe(caminho: &str) -> String {
    let base = std::path::Path::new(caminho).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| caminho.to_string());
    unsafe {
        use comum::windows::Win32::Storage::FileSystem::*;
        let p = wz(caminho);
        let n = GetFileVersionInfoSizeW(pc(&p), None);
        if n == 0 {
            return base;
        }
        let mut buf = vec![0u8; n as usize];
        if GetFileVersionInfoW(pc(&p), 0, n, buf.as_mut_ptr() as *mut c_void).is_err() {
            return base;
        }
        let mut tp: *mut c_void = std::ptr::null_mut();
        let mut tl = 0u32;
        let mut lang = "040904b0".to_string();
        if VerQueryValueW(buf.as_ptr() as *const c_void, w!("\\VarFileInfo\\Translation"), &mut tp, &mut tl).as_bool() && tl >= 4 {
            let t = *(tp as *const [u16; 2]);
            lang = format!("{:04x}{:04x}", t[0], t[1]);
        }
        let q = wz(&format!("\\StringFileInfo\\{lang}\\FileDescription"));
        let mut vp: *mut c_void = std::ptr::null_mut();
        let mut vl = 0u32;
        if VerQueryValueW(buf.as_ptr() as *const c_void, pc(&q), &mut vp, &mut vl).as_bool() && vl > 1 {
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(vp as *const u16, vl as usize - 1)).trim().to_string();
            if !s.is_empty() {
                return s;
            }
        }
    }
    base
}
