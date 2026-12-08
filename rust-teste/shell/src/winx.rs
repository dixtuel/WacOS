//! Win+X (o menu "Quick Link" do Windows, com Gerenciador de Dispositivos, Terminal, Desligar...) no menu do Mac:
//! os mesmos itens no menu de vidro do WacOS (comum::ctxmenu), abaixo da Apple, e cada um abre o nosso quando existe
//! (Monitor de Atividade, Ajustes do Sistema, Finder, Spotlight, Terminal). `winx_mac=1` liga; desligado por padrão;
//! fora do Leopard. Só com o gancho completo do teclado (o mesmo do Win+E/Win+D); desligado, o Win+X segue para o
//! Windows como sempre.
use comum::ctxmenu::{self, Item};
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::{liquid, log, menubar, mesa, shell};

pub fn ligado() -> bool {
    shell::setting("winx_mac", "0") == "1" && !liquid::leopard()
}
/// os itens, na ordem do Win+X do Windows 11 (ids: 1..=99 ações daqui; 100+ o menu da Apple), cada um com o seu
/// símbolo como no menu da Apple do macOS 26 (o Sequoia não mostra os símbolos; o menu de vidro decide pelo tema)
pub fn itens() -> Vec<Item> {
    vec![
        Item::new(tr("Aplicativos Instalados"), 1).icon(0xE71D),
        Item::new(tr("Opções de Energia"), 2).icon(0xE7E8),
        Item::new(tr("Visualizador de Eventos"), 3).icon(0xE81C),
        Item::new(tr("Sistema"), 4).icon(0xE7F8),
        Item::new(tr("Gerenciador de Dispositivos"), 5).icon(0xE772),
        Item::new(tr("Conexões de Rede"), 6).icon(0xE839),
        Item::new(tr("Gerenciamento de Disco"), 7).icon(0xEDA2),
        Item::new(tr("Gerenciamento do Computador"), 8).icon(0xE977),
        Item::new(tr("Terminal"), 9).icon(0xE756),
        Item::new(tr("Terminal (Administrador)"), 10).icon(0xE7EF),
        Item::sep(),
        Item::new(tr(if shell::setting("monitor_padrao", "1") == "0" { "Gerenciador de Tarefas" } else { "Monitor de Atividade" }), 11).icon(0xE9D9).shortcut("Ctrl+Shift+Esc"),
        Item::new(tr("Ajustes do Sistema"), 12).icon(0xE713),
        Item::new(tr("Finder"), 13).icon(0xE8B7).shortcut("Win+E"),
        Item::new(tr("Spotlight"), 14).icon(0xE721).shortcut(tr("Win+Espaço")),
        Item::new(tr("Executar…"), 15).icon(0xE768).shortcut("Win+R"),
        Item::sep(),
        Item::new(tr("Desligar ou Encerrar Sessão"), 16).icon(0xE7E8).sub(vec![
            Item::new(tr("Repousar"), 104).icon(0xE708),
            Item::new(tr("Reiniciar…"), 105).icon(0xE777),
            Item::new(tr("Desligar…"), 106).icon(0xE7E8),
            Item::sep(),
            Item::new(tr("Bloquear Tela"), 107).icon(0xE72E),
            Item::new(tr("Encerrar Sessão…"), 108).icon(0xE748),
        ]),
        Item::new(tr("Mesa"), 17).icon(0xE7F4).shortcut("Win+D"),
    ]
}
unsafe extern "system" fn dono_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    DefWindowProcW(h, m, w_, l)
}
/// o dono do menu, na frente: o menu de vidro (ctxmenu) fecha na hora se o dono não for a janela da frente, e a janela
/// de mensagens do Shell, escondida, não fica na frente. Uma janela de 1 px, transparente, no ponto do menu
pub fn dono_na_frente(p: POINT) -> HWND {
    static DONO: comum::Global<isize> = comum::Global::new(0);
    unsafe {
        let mut h = HWND(*DONO.get() as *mut _);
        if h.0.is_null() || !IsWindow(h).as_bool() {
            let hi = shell::inst();
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(dono_proc), hInstance: hi, lpszClassName: comum::windows::core::w!("ShellMenuDono"), ..Default::default() });
            h = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TOPMOST, comum::windows::core::w!("ShellMenuDono"), comum::windows::core::w!(""), WS_POPUP, 0, 0, 1, 1, None, None, hi, None).unwrap_or_default();
            let _ = SetLayeredWindowAttributes(h, COLORREF(0), 0, LWA_ALPHA);
            crate::apps::ours().push(h);
            *DONO.get() = h.0 as isize;
        }
        let _ = SetWindowPos(h, HWND_TOPMOST, p.x, p.y, 1, 1, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        shell::traz_pra_frente(h);
        if GetForegroundWindow() != h {
            let _ = SetForegroundWindow(h); // depois do libera_frente do traz_pra_frente
        }
        h
    }
}
pub fn esconde_dono(h: HWND) {
    unsafe {
        let _ = ShowWindow(h, SW_HIDE);
    }
}
fn abre(arquivo: &str, args: &str) {
    shell::abrir(Some("open"), arquivo, args, "", SW_SHOWNORMAL);
}
/// abre o menu abaixo da Apple, no monitor do ponteiro (o Mac não tem Win+X; o lugar dele é o menu da Apple)
pub fn abrir() {
    let p = unsafe {
        let mut c = POINT::default();
        let _ = GetCursorPos(&mut c);
        let mon = MonitorFromPoint(c, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let k = crate::ui::scale_mon(mon);
        POINT { x: mi.rcMonitor.left + (8.0 * k) as i32, y: mi.rcMonitor.top + menubar::height_on(mon) }
    };
    log!("winx: menu do Mac no lugar do Win+X");
    let dono = dono_na_frente(p);
    let id = ctxmenu::show_items(dono, p, &itens());
    esconde_dono(dono);
    match id {
        1 => shell::open_settings("ms-settings:appsfeatures"),
        2 => shell::open_settings("ms-settings:powersleep"),
        3 => abre("eventvwr.msc", ""),
        4 => shell::open_settings("ms-settings:about"),
        5 => abre("devmgmt.msc", ""),
        6 => shell::open_settings("ms-settings:network"),
        7 => abre("diskmgmt.msc", ""),
        8 => abre("compmgmt.msc", ""),
        9 => abre(&format!("{}\\{}", shell::dir(), nomes::EXE_TERMINAL), ""),
        10 => shell::abrir(Some("runas"), "powershell.exe", "-NoExit", "", SW_SHOWNORMAL), // o UAC pergunta
        11 => shell::open_monitor(),
        12 => shell::open_settings(""),
        13 => mesa::win_key('E' as u16),
        14 => crate::spotlight::toggle(),
        // num processo à parte: a Executar do Mac (executar_mac) pega essa também
        15 => abre("rundll32.exe", "shell32.dll,#61"),
        17 => mesa::win_key('D' as u16),
        104..=108 => menubar::acao_da_apple(id),
        _ => {}
    }
}
