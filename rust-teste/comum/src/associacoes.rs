//! Os apps do WacOS em "Abrir com" e em Configurações > Aplicativos > Aplicativos padrão do Windows (só HKCU, reversível).
//! Como no Mac: imagens e PDF na Pré-Visualização, vídeo no QuickTime Player, áudio no Música, texto no TextEdit.
//! O Windows não deixa um programa se pôr como padrão sozinho (a escolha do usuário é protegida por um hash): aqui o
//! app só se registra; quem escolhe é o usuário, na página de Aplicativos padrão (Ajustes a abre) ou no "Abrir com".
//! Usado pelo instalador (apps/setup) e pelos Ajustes (Geral > Apps Padrão).

use windows::core::PCWSTR;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};

use crate::edicao;
use crate::util::{pc, wz};

pub struct Assoc {
    pub exe_name: &'static str,
    pub prog: &'static str,
    pub type_name: &'static str,
    pub app: &'static str,
    pub cap_key: &'static str,
    pub reg_name: &'static str,
    pub exts: &'static [&'static str],
}

// nomes em inglês (aparecem em Configurações > Aplicativos padrão e no "Abrir com"; issue #2). As extensões são as que
// cada app abre de verdade
pub const ASSOC: [Assoc; 4] = [
    // issue #442: a Pré-Visualização abre imagens e PDF, como no Mac
    Assoc { exe_name: "WacOSPreview.exe", prog: edicao::PROG_PREVIEW, type_name: "Image", app: "Preview", cap_key: edicao::CAP_PREVIEW, reg_name: edicao::REG_PREVIEW, exts: &[".jpg", ".jpeg", ".png", ".gif", ".bmp", ".webp", ".tif", ".tiff", ".heic", ".heif", ".avif", ".ico", ".pdf"] },
    Assoc { exe_name: "WacOSQuickTime.exe", prog: edicao::PROG_QUICKTIME, type_name: "Movie", app: "QuickTime Player", cap_key: edicao::CAP_QUICKTIME, reg_name: edicao::REG_QUICKTIME, exts: &[".mp4", ".mov", ".m4v", ".mkv", ".avi", ".wmv", ".webm", ".mpg", ".mpeg", ".3gp"] },
    Assoc { exe_name: "WacOSMusic.exe", prog: edicao::PROG_MUSICA, type_name: "Audio File", app: "Music", cap_key: edicao::CAP_MUSICA, reg_name: edicao::REG_MUSICA, exts: &[".mp3", ".m4a", ".flac", ".wav", ".aac", ".ogg", ".opus", ".wma", ".aif", ".aiff"] },
    Assoc { exe_name: "WacOSTextEdit.exe", prog: edicao::PROG_TEXTEDIT, type_name: "Text Document", app: "TextEdit", cap_key: edicao::CAP_TEXTEDIT, reg_name: edicao::REG_TEXTEDIT, exts: &[".txt", ".rtf"] },
];
/// nomes antigos em Aplicativos padrão (das primeiras versões): saem ao registrar
const ANTIGOS_REG: [&str; 2] = ["Música (Sequoia)", "QuickTime Player (Sequoia)"];

pub fn por_exe(exe_name: &str) -> Option<&'static Assoc> {
    ASSOC.iter().find(|a| a.exe_name.eq_ignore_ascii_case(exe_name))
}

/// registra o app de `bin` (a pasta dos .exe) em "Abrir com" e em Aplicativos padrão
pub fn registrar(bin: &str, a: &Assoc) {
    let hk = HKEY_CURRENT_USER;
    let exe = format!("{}\\{}", bin.trim_end_matches('\\'), a.exe_name);
    let cmd = format!("\"{exe}\" \"%1\"");
    let cls = format!("Software\\Classes\\{}", a.prog);
    set_str(hk, &cls, None, a.type_name);
    set_str(hk, &cls, Some("FriendlyTypeName"), a.type_name);
    set_str(hk, &format!("{cls}\\DefaultIcon"), None, &format!("\"{exe}\",0"));
    set_str(hk, &format!("{cls}\\shell\\open\\command"), None, &cmd);
    let ap = format!("Software\\Classes\\Applications\\{}", a.exe_name);
    set_str(hk, &ap, Some("FriendlyAppName"), a.app);
    set_str(hk, &format!("{ap}\\shell\\open\\command"), None, &cmd);
    set_str(hk, a.cap_key, Some("ApplicationName"), a.app);
    set_str(hk, a.cap_key, Some("ApplicationDescription"), &format!("{} (WacOS)", a.app));
    set_str(hk, a.cap_key, Some("ApplicationIcon"), &format!("\"{exe}\",0"));
    for e in a.exts {
        set_none(hk, &format!("Software\\Classes\\{e}\\OpenWithProgids"), a.prog);
        set_str(hk, &format!("{ap}\\SupportedTypes"), Some(e), "");
        set_str(hk, &format!("{}\\FileAssociations", a.cap_key), Some(e), a.prog);
    }
    for antigo in ANTIGOS_REG {
        del_value(hk, "Software\\RegisteredApplications", antigo);
    }
    set_str(hk, "Software\\RegisteredApplications", Some(a.reg_name), a.cap_key);
}

/// tira o registro. Applications\<exe> tem o mesmo nome no WacOS do C++: só sai se aponta para `bin`
pub fn desfazer(bin: &str, a: &Assoc) {
    let hk = HKEY_CURRENT_USER;
    for e in a.exts {
        del_value(hk, &format!("Software\\Classes\\{e}\\OpenWithProgids"), a.prog);
    }
    del_tree(hk, &format!("Software\\Classes\\{}", a.prog));
    let ap = format!("Software\\Classes\\Applications\\{}", a.exe_name);
    if aponta_para(&get_str(hk, &format!("{ap}\\shell\\open\\command")), bin) {
        del_tree(hk, &ap);
    }
    del_value(hk, "Software\\RegisteredApplications", a.reg_name);
    for antigo in ANTIGOS_REG {
        del_value(hk, "Software\\RegisteredApplications", antigo);
    }
    let cap = a.cap_key.rfind('\\').map(|i| &a.cap_key[..i]).unwrap_or(a.cap_key);
    del_tree(hk, cap);
}

/// o app de `bin` está registrado (o comando do ProgID aponta para esta instalação)
pub fn registrado(bin: &str, a: &Assoc) -> bool {
    aponta_para(&get_str(HKEY_CURRENT_USER, &format!("Software\\Classes\\{}\\shell\\open\\command", a.prog)), bin)
}

/// avisa o Explorador que as associações mudaram ("Abrir com" e os ícones dos arquivos se atualizam)
pub fn avisar() {
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
}

/// a página de Aplicativos padrão do Windows já no app (Windows 11); no Windows 10 o parâmetro é ignorado e abre a
/// lista de Aplicativos padrão
pub fn pagina_padrao(a: &Assoc) -> String {
    format!("ms-settings:defaultapps?registeredAppUser={}", a.reg_name.replace(' ', "%20"))
}

fn aponta_para(cmd: &str, bin: &str) -> bool {
    let pasta = format!("{}\\", bin.trim_end_matches('\\')).to_lowercase();
    !cmd.is_empty() && cmd.to_lowercase().contains(&pasta)
}

fn nome<'a>(name: Option<&str>, buf: &'a mut Vec<u16>) -> PCWSTR {
    match name {
        Some(n) => {
            *buf = wz(n);
            pc(buf)
        }
        None => PCWSTR::null(),
    }
}
fn criar(root: HKEY, key: &str) -> Option<HKEY> {
    let mut k = HKEY::default();
    let kz = wz(key);
    unsafe { RegCreateKeyExW(root, pc(&kz), 0, PCWSTR::null(), REG_OPTION_NON_VOLATILE, KEY_WRITE, None, &mut k, None).is_ok().then_some(k) }
}
fn set_str(root: HKEY, key: &str, name: Option<&str>, v: &str) {
    let Some(k) = criar(root, key) else { return };
    let mut nb = Vec::new();
    let vz = wz(v);
    let bytes = unsafe { std::slice::from_raw_parts(vz.as_ptr() as *const u8, vz.len() * 2) };
    unsafe {
        let _ = RegSetValueExW(k, nome(name, &mut nb), 0, REG_SZ, Some(bytes));
        let _ = RegCloseKey(k);
    }
}
fn set_none(root: HKEY, key: &str, name: &str) {
    let Some(k) = criar(root, key) else { return };
    let mut nb = Vec::new();
    unsafe {
        let _ = RegSetValueExW(k, nome(Some(name), &mut nb), 0, REG_NONE, None);
        let _ = RegCloseKey(k);
    }
}
fn get_str(root: HKEY, key: &str) -> String {
    let mut b = [0u16; 1024];
    let mut n = (b.len() * 2) as u32;
    let kz = wz(key);
    unsafe {
        if RegGetValueW(root, pc(&kz), PCWSTR::null(), RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND, None, Some(b.as_mut_ptr() as *mut _), Some(&mut n)).is_err() {
            return String::new();
        }
    }
    let len = b.iter().position(|&c| c == 0).unwrap_or(0);
    String::from_utf16_lossy(&b[..len])
}
fn del_value(root: HKEY, key: &str, name: &str) {
    let mut k = HKEY::default();
    let kz = wz(key);
    unsafe {
        if RegOpenKeyExW(root, pc(&kz), 0, KEY_SET_VALUE, &mut k).is_ok() {
            let n = wz(name);
            let _ = RegDeleteValueW(k, pc(&n));
            let _ = RegCloseKey(k);
        }
    }
}
fn del_tree(root: HKEY, key: &str) {
    let kz = wz(key);
    unsafe {
        let _ = RegDeleteTreeW(root, pc(&kz));
        let _ = RegDeleteKeyW(root, pc(&kz));
    }
}
