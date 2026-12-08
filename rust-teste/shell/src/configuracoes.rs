//! "Abrir o Ajustes do WacOS no lugar das Configurações do Windows" (ajustes_no_lugar_windows=1, desligado por padrão).
//! Com ele ligado:
//!  - os links ms-settings: que o próprio Shell abre (Spotlight, Central, barra de menus, notificações) vão direto
//!    para o nosso Ajustes, na página equivalente (shell::abrir);
//!  - o Configurações do Windows (SystemSettings.exe) aberto por outro programa ou por um link (ms-settings: de um
//!    app, o menu de contexto da área de trabalho, o Painel de Controle) some e o nosso Ajustes abre no lugar: o
//!    gancho de primeiro plano vê a janela, a deixa transparente, lê pela UI Automation em que página ela está (o
//!    item escolhido da barra lateral, pela posição, e os AutomationId "SystemSettings_*" da página, que não mudam com o
//!    idioma), fecha a janela e abre o WacOSSettings.exe com o ms-settings: equivalente (o mapa fica em
//!    apps\ajustes\src\w_mapa.rs).
//! O Configurações aberto pelo nosso Ajustes ("Abrir no Windows…") fica: o Ajustes avisa antes
//! (WacOSConfiguracoesDoWindows) e, por garantia, vale também quando a janela da frente antes era a do Ajustes.
//! O Win+I continua como antes (atalho_ajustes, issue #568): abre o nosso Ajustes com ou sem este ajuste.
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::SystemInformation::GetTickCount64;
use comum::windows::Win32::System::Threading::*;
use comum::windows::Win32::UI::Accessibility::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;

use crate::{log, shell};

pub fn ligado() -> bool {
    shell::setting("ajustes_no_lugar_windows", "0") == "1"
}

static PERMITIR_ATE: AtomicU64 = AtomicU64::new(0);
static ANTES_ERA_AJUSTES: AtomicBool = AtomicBool::new(false);
static OCUPADO: AtomicBool = AtomicBool::new(false);
/// janelas do Configurações que ficam (abertas pelo nosso Ajustes de propósito)
static PERMITIDAS: Mutex<Vec<isize>> = Mutex::new(Vec::new());

/// o Ajustes vai abrir o Configurações do Windows de propósito ("Abrir no Windows…")
pub fn permitir() {
    PERMITIR_ATE.store(unsafe { GetTickCount64() } + 8000, Ordering::Relaxed);
}

/// um link ms-settings: que o Shell ia abrir: com o ajuste ligado, vai para o nosso Ajustes
pub fn desvia(uri: &str) -> bool {
    if !uri.to_ascii_lowercase().starts_with("ms-settings:") || !ligado() {
        return false;
    }
    shell::open_settings(uri);
    true
}

pub fn iniciar() {
    unsafe {
        let _ = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(na_frente), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        // aberto por um processo de fundo, o Configurações nem sempre vem para a frente (teste ao vivo, 05/12/2026):
        // a janela aparecendo também conta
        let _ = SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, None, Some(na_frente), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
    }
}

fn classe(h: HWND) -> String {
    let mut b = [0u16; 128];
    let n = unsafe { GetClassNameW(h, &mut b) };
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}
fn exe_de(h: HWND) -> String {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut b = [0u16; 512];
        let mut n = b.len() as u32;
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(p);
        if ok {
            String::from_utf16_lossy(&b[..n as usize]).to_lowercase()
        } else {
            String::new()
        }
    }
}
/// a CoreWindow do SystemSettings.exe dentro da moldura (ApplicationFrameWindow)
fn core_do_configuracoes(frame: HWND) -> Option<HWND> {
    unsafe {
        let mut c = FindWindowExW(frame, None, w!("Windows.UI.Core.CoreWindow"), PCWSTR::null()).ok();
        while let Some(h) = c {
            if exe_de(h).ends_with("\\systemsettings.exe") {
                return Some(h);
            }
            c = FindWindowExW(frame, h, w!("Windows.UI.Core.CoreWindow"), PCWSTR::null()).ok();
        }
        None
    }
}

unsafe extern "system" fn na_frente(_: HWINEVENTHOOK, ev: u32, h: HWND, obj: i32, child: i32, _: u32, _: u32) {
    if obj != OBJID_WINDOW.0 || child != 0 || h.0.is_null() {
        return;
    }
    let mut h = h;
    let mut cl = classe(h);
    let antes_ajustes = if ev == EVENT_SYSTEM_FOREGROUND {
        ANTES_ERA_AJUSTES.swap(cl == "AjustesJanela" || cl == "AjustesJanelaAvulsa", Ordering::Relaxed)
    } else {
        ANTES_ERA_AJUSTES.load(Ordering::Relaxed)
    };
    if cl == "Windows.UI.Core.CoreWindow" {
        // a CoreWindow do app: a moldura é a janela de cima
        let r = GetAncestor(h, GA_ROOT);
        if !r.0.is_null() && r != h {
            h = r;
            cl = classe(h);
        }
    }
    if cl != "ApplicationFrameWindow" || !ligado() || !IsWindowVisible(h).as_bool() {
        return;
    }
    {
        let mut p = PERMITIDAS.lock().unwrap_or_else(|e| e.into_inner());
        p.retain(|x| IsWindow(HWND(*x as *mut _)).as_bool());
        if p.contains(&(h.0 as isize)) {
            return;
        }
        if antes_ajustes || GetTickCount64() < PERMITIR_ATE.load(Ordering::Relaxed) {
            // aberto pelo nosso Ajustes: fica (e continua ficando ao voltar para ela)
            if core_do_configuracoes(h).is_some() {
                p.push(h.0 as isize);
            }
            return;
        }
    }
    if OCUPADO.swap(true, Ordering::SeqCst) {
        return;
    }
    let hv = h.0 as isize;
    std::thread::spawn(move || {
        troca(HWND(hv as *mut _));
        OCUPADO.store(false, Ordering::SeqCst);
    });
}

/// fecha o Configurações e abre o nosso Ajustes na página equivalente
fn troca(frame: HWND) {
    // a CoreWindow chega um pouco depois da moldura quando o Configurações está abrindo
    let mut core = None;
    for _ in 0..15 {
        core = core_do_configuracoes(frame);
        if core.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    if core.is_none() {
        return; // outro app UWP
    }
    log!("configuracoes: o Configurações do Windows apareceu; lendo a página");
    unsafe {
        // some da tela enquanto lê a página
        let ex = GetWindowLongPtrW(frame, GWL_EXSTYLE);
        SetWindowLongPtrW(frame, GWL_EXSTYLE, ex | WS_EX_LAYERED.0 as isize);
        let _ = SetLayeredWindowAttributes(frame, COLORREF(0), 0, LWA_ALPHA);
        let uri = le_pagina(frame).unwrap_or_else(|| "ms-settings:".into());
        log!("configuracoes: o Configurações do Windows ({uri}) virou o Ajustes do WacOS");
        let _ = PostMessageW(frame, WM_CLOSE, WPARAM(0), LPARAM(0));
        shell::open_settings(&uri);
        // se não fechou, volta a aparecer
        std::thread::sleep(std::time::Duration::from_millis(1500));
        if IsWindow(frame).as_bool() && IsWindowVisible(frame).as_bool() {
            let _ = SetLayeredWindowAttributes(frame, COLORREF(0), 255, LWA_ALPHA);
            SetWindowLongPtrW(frame, GWL_EXSTYLE, ex);
            PERMITIDAS.lock().unwrap_or_else(|e| e.into_inner()).push(frame.0 as isize);
        }
    }
}

/// a página aberta no Configurações, como link ms-settings:
fn le_pagina(frame: HWND) -> Option<String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
        let raiz = uia.ElementFromHandle(frame).ok()?;
        let cond_nav = uia.CreatePropertyCondition(UIA_ClassNamePropertyId, &VARIANT::from(BSTR::from("Microsoft.UI.Xaml.Controls.NavigationViewItem"))).ok()?;
        let cond_tudo = uia.CreateTrueCondition().ok()?;
        // a página carrega depois da janela: espera o item escolhido da barra lateral e algum AutomationId da página
        for _ in 0..12 {
            let mut cat: i32 = -1;
            if let Ok(arr) = raiz.FindAll(TreeScope_Descendants, &cond_nav) {
                for i in 0..arr.Length().unwrap_or(0) {
                    let Ok(e) = arr.GetElement(i) else { continue };
                    if let Ok(sel) = e.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId) {
                        if sel.CurrentIsSelected().map(|b| b.as_bool()).unwrap_or(false) {
                            cat = i;
                            break;
                        }
                    }
                }
            }
            let mut ids = String::new();
            if let Ok(arr) = raiz.FindAll(TreeScope_Descendants, &cond_tudo) {
                for i in 0..arr.Length().unwrap_or(0).min(400) {
                    let Ok(e) = arr.GetElement(i) else { continue };
                    let id = e.CurrentAutomationId().map(|b| b.to_string()).unwrap_or_default();
                    if id.starts_with("SystemSettings_") || id.starts_with("SettingsPage") {
                        ids.push_str(&id.to_lowercase());
                        ids.push(' ');
                    }
                }
            }
            if cat >= 0 && (!ids.is_empty() || cat == 0) {
                return Some(mapeia(cat, &ids));
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        None
    }
}

/// a categoria da barra lateral do Windows 11 (pela posição: Início, Sistema, Bluetooth e dispositivos, Rede e
/// internet, Personalização, Aplicativos, Contas, Hora e idioma, Jogos, Acessibilidade, Privacidade e segurança,
/// Windows Update) e as palavras dos AutomationId da página
fn mapeia(cat: i32, ids: &str) -> String {
    let tem = |ks: &[&str]| ks.iter().any(|k| ids.contains(k));
    let u = match cat {
        1 => {
            if tem(&["_display_", "bluelight", "scaling"]) {
                "display"
            } else if tem(&["_audio", "_sound", "volume"]) {
                "sound"
            } else if tem(&["notification", "quiethours", "donotdisturb"]) {
                "notifications"
            } else if tem(&["_power", "battery", "energy"]) {
                "powersleep"
            } else if tem(&["storage"]) {
                "storagesense"
            } else if tem(&["multitask", "snap"]) {
                "multitasking"
            } else if tem(&["clipboard"]) {
                "clipboard"
            } else if tem(&["about", "deviceinfo", "rename"]) {
                "about"
            } else if tem(&["activation"]) {
                "activation"
            } else if tem(&["recovery"]) {
                "recovery"
            } else {
                "about"
            }
        }
        2 => {
            if tem(&["bluetooth"]) {
                "bluetooth"
            } else if tem(&["printer"]) {
                "printers"
            } else if tem(&["touchpad"]) {
                "devices-touchpad"
            } else if tem(&["mouse"]) {
                "mousetouchpad"
            } else if tem(&["typing", "keyboard"]) {
                "typing"
            } else if tem(&["autoplay"]) {
                "autoplay"
            } else {
                "bluetooth"
            }
        }
        3 => {
            if tem(&["proxy"]) {
                "network-proxy"
            } else if tem(&["wifi", "wlan", "wireless"]) {
                "network-wifi"
            } else {
                "network"
            }
        }
        4 => {
            if tem(&["lockscreen"]) {
                "lockscreen"
            } else if tem(&["taskbar"]) {
                "taskbar"
            } else if tem(&["colors", "accent", "theme"]) {
                "colors"
            } else {
                "personalization-background"
            }
        }
        5 => {
            if tem(&["defaultapps", "default"]) {
                "defaultapps"
            } else if tem(&["startup"]) {
                "startupapps"
            } else if tem(&["optionalfeature"]) {
                "optionalfeatures"
            } else {
                "appsfeatures"
            }
        }
        6 => {
            if tem(&["signin", "hello", "password", "pin"]) {
                "signinoptions"
            } else if tem(&["otherusers", "family"]) {
                "otherusers"
            } else if tem(&["email"]) {
                "emailandaccounts"
            } else {
                "yourinfo"
            }
        }
        7 => {
            // as páginas citam umas às outras nos links do fim: vale o primeiro AutomationId
            let primeiro = ids.split(' ').next().unwrap_or("");
            if primeiro.contains("_datetime_") {
                "dateandtime"
            } else if primeiro.contains("_language_") || primeiro.contains("_region_") {
                "regionlanguage"
            } else if tem(&["datetime", "timezone", "dateandtime", "_time_", "clock"]) {
                "dateandtime"
            } else if tem(&["region", "language", "format"]) {
                "regionlanguage"
            } else if tem(&["typing", "keyboard"]) {
                "typing"
            } else if tem(&["speech"]) {
                "speech"
            } else {
                "dateandtime"
            }
        }
        8 => "gaming",
        9 => "easeofaccess",
        10 => {
            if tem(&["webcam", "camera"]) {
                "privacy-webcam"
            } else if tem(&["microphone"]) {
                "privacy-microphone"
            } else if tem(&["location"]) {
                "privacy-location"
            } else if tem(&["notification"]) {
                "privacy-notifications"
            } else {
                "privacy"
            }
        }
        11 => "windowsupdate",
        _ => "",
    };
    format!("ms-settings:{u}")
}

/// WacOSShell.exe --teste-configuracoes=<arquivo>: para cada Configurações do Windows aberto, grava no arquivo a página
/// lida e o link ms-settings: que o nosso Ajustes abriria. Não fecha nem esconde nada.
pub fn teste(out: &str) -> i32 {
    let mut r = String::new();
    unsafe {
        let mut h = FindWindowExW(None, None, w!("ApplicationFrameWindow"), PCWSTR::null()).ok();
        while let Some(f) = h {
            if core_do_configuracoes(f).is_some() {
                r.push_str(&format!("{:?} -> {}
", f.0, le_pagina(f).unwrap_or_else(|| "(não leu)".into())));
            }
            h = FindWindowExW(None, f, w!("ApplicationFrameWindow"), PCWSTR::null()).ok();
        }
    }
    if r.is_empty() {
        r = "nenhum Configurações aberto
".into();
    }
    let _ = std::fs::write(out, r);
    0
}
