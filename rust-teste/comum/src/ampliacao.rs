//! Porte de src\comum\ampliacao.h: o botão verde (maximizar com a animação do Shell), o menu do verde e a
//! animação de abrir/fechar feita pelo Shell. Sem o Shell aberto, tudo cai no comportamento normal do Windows.

use std::{cell::RefCell, collections::HashMap, ffi::c_void, sync::OnceLock};

use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::{find_window, makelparam, pc, reg_msg, wz};

const T_SAFETY: usize = 0x4D4B;
const T_PHOTO: usize = 0x4D4C;
const SUBCLASS: usize = 0x414D504C;
const T_VERDE: usize = 0x4D4F;
const SUB_ABRIR: usize = 0x41425249;
const T_ABRIR: usize = 0x4D4D;
const T_ABRIR_SEG: usize = 0x4D4E;

pub const CANTOS_AO_MAXIMIZAR: &str = "cantos_ao_maximizar";
const PROP_CANTOS: &str = "WacOSZoomComCantos";
const PROP_ZOOM: &str = "WacOSZoomWindow";

thread_local! {
    static CANTOS: RefCell<HashMap<usize, ZoomComCantos>> = RefCell::new(HashMap::new());
}

/// A janela ampliada pode andar 1 px sozinha depois de expandir (o Chromium reajusta a moldura ~1,5 s
/// depois, medido: a borda direita foi e voltou 1 px). Com igualdade exata, esse passo apagava o
/// retângulo guardado e a janela ficava presa no tamanho ampliado para sempre: o próximo alternar
/// guardava o próprio tamanho ampliado como "antes". Perto o bastante ainda é a mesma janela ampliada.
const TOLERANCIA_CANTOS: i32 = 24;
fn perto(a: RECT, b: RECT) -> bool {
    (a.left - b.left).abs() <= TOLERANCIA_CANTOS
        && (a.top - b.top).abs() <= TOLERANCIA_CANTOS
        && (a.right - b.right).abs() <= TOLERANCIA_CANTOS
        && (a.bottom - b.bottom).abs() <= TOLERANCIA_CANTOS
}

#[derive(Clone, Copy)]
struct ZoomComCantos {
    antes: RECT,
    ampliada: RECT,
    canto: DWM_WINDOW_CORNER_PREFERENCE,
}

pub fn mensagem_cantos() -> u32 {
    static MSG: OnceLock<u32> = OnceLock::new();
    *MSG.get_or_init(|| reg_msg("WacOSAlternarCantosAoMaximizar"))
}

pub fn cantos_ao_maximizar() -> bool {
    crate::ajustes::caminho_padrao()
        .and_then(|p| crate::ajustes::ler(&p).ok())
        .is_some_and(|m| crate::ajustes::valor(&m, CANTOS_AO_MAXIMIZAR, "0") == "1")
}

/// Mesa e Dock > "Clicar duas vezes na barra de título de uma janela para" (como no macOS): zoom (o padrão: amplia e
/// volta, como sempre), preencher (maximiza e volta), minimizar ou nada. Lido a cada duplo clique, como o
/// cantos_ao_maximizar.
pub const TITULO_DUPLO: &str = "titulo_duplo";
pub fn acao_duplo_clique() -> String {
    crate::ajustes::caminho_padrao()
        .and_then(|p| crate::ajustes::ler(&p).ok())
        .map(|m| crate::ajustes::valor(&m, TITULO_DUPLO, "zoom").to_string())
        .unwrap_or_else(|| "zoom".to_string())
}
/// faz a ação escolhida para o duplo clique na barra de título; false = "zoom", o caminho de sempre de quem chamou
pub fn duplo_clique_barra(h: HWND, estilo: u32) -> bool {
    let cmd = match acao_duplo_clique().as_str() {
        "nada" => return true,
        "minimizar" if estilo & WS_MINIMIZEBOX.0 != 0 => SC_MINIMIZE,
        "preencher" if estilo & WS_MAXIMIZEBOX.0 != 0 => {
            if unsafe { IsZoomed(h).as_bool() } {
                SC_RESTORE
            } else {
                SC_MAXIMIZE
            }
        }
        "minimizar" | "preencher" => return true, // a janela não tem o botão: nada, como no Mac
        _ => return false,
    };
    unsafe {
        let _ = PostMessageW(h, WM_SYSCOMMAND, WPARAM(cmd as usize), LPARAM(0));
    }
    true
}

pub fn esquecer_cantos(h: HWND) {
    if let Some(zoom) = CANTOS.with(|janelas| janelas.borrow_mut().remove(&(h.0 as usize))) {
        unsafe { aplicar_canto(h, zoom.canto); }
        remove_prop(h, PROP_CANTOS);
    }
}

/// Expande uma janela normal e conserva seu retângulo para restaurar.
pub fn alternar_cantos(h: HWND, restaurar_apenas: bool) -> bool {
    unsafe {
        let mut atual = RECT::default();
        if IsIconic(h).as_bool() || IsZoomed(h).as_bool() || GetWindowRect(h, &mut atual).is_err() {
            return false;
        }
        let anterior = CANTOS.with(|janelas| janelas.borrow().get(&(h.0 as usize)).copied());
        if let Some(zoom) = anterior {
            esquecer_cantos(h);
            if perto(atual, zoom.ampliada) {
                return posicionar(h, zoom.antes);
            }
        }
        if restaurar_apenas || !cantos_ao_maximizar() || GetWindowLongW(h, GWL_STYLE) as u32 & WS_MAXIMIZEBOX.0 == 0 {
            return false;
        }
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() {
            return false;
        }
        let mut canto = DWMWCP_DEFAULT;
        let _ = DwmGetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, &mut canto as *mut _ as *mut c_void, 4);
        if !aplicar_canto(h, DWMWCP_ROUND) {
            return false;
        }
        let vis = visivel(h);
        let area = mi.rcWork;
        let destino = RECT {
            left: area.left + 2 - (vis.left - atual.left),
            top: area.top + 2 - (vis.top - atual.top),
            right: area.right - 2 + (atual.right - vis.right),
            bottom: area.bottom - 2 + (atual.bottom - vis.bottom),
        };
        if !posicionar(h, destino) {
            aplicar_canto(h, canto);
            return false;
        }
        let mut ampliada = destino;
        let _ = GetWindowRect(h, &mut ampliada);
        // já estava cheia (o estado se perdeu, ex.: o Shell reiniciou com a janela ampliada): guardar o
        // tamanho cheio como "antes" prendia a janela nele. Volta para 3/4 da área, no meio.
        let antes = if perto(atual, destino) {
            let (w, hh) = ((destino.right - destino.left) * 3 / 4, (destino.bottom - destino.top) * 3 / 4);
            let (x, y) = (destino.left + (destino.right - destino.left - w) / 2, destino.top + (destino.bottom - destino.top - hh) / 2);
            RECT { left: x, top: y, right: x + w, bottom: y + hh }
        } else {
            atual
        };
        CANTOS.with(|janelas| janelas.borrow_mut().insert(h.0 as usize, ZoomComCantos { antes, ampliada, canto }));
        set_prop(h, PROP_CANTOS);
        true
    }
}

pub fn revisar_cantos(h: HWND) {
    if !prop(h, PROP_CANTOS) {
        return;
    }
    unsafe {
        let mut atual = RECT::default();
        if IsIconic(h).as_bool() || IsZoomed(h).as_bool() || GetWindowRect(h, &mut atual).is_err() {
            return;
        }
        // Não esquece aqui: ao voltar de minimizada, o retângulo passa por valores intermediários e
        // esquecer nesse instante perdia o "antes" do mesmo jeito. Quem decide é o alternar: perto do
        // ampliado restaura, longe dele trata como janela mexida à mão e amplia de novo.
        CANTOS.with(|janelas| {
            if let Some(zoom) = janelas.borrow_mut().get_mut(&(h.0 as usize)) {
                if perto(atual, zoom.ampliada) {
                    zoom.ampliada = atual; // acompanha o passo de 1 px sem perder o "antes"
                }
            }
        });
    }
}

unsafe fn aplicar_canto(h: HWND, canto: DWM_WINDOW_CORNER_PREFERENCE) -> bool {
    DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, &canto as *const _ as *const c_void, 4).is_ok()
}

unsafe fn posicionar(h: HWND, r: RECT) -> bool {
    SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE).is_ok()
}

fn prop(h: HWND, nome: &str) -> bool {
    let t = wz(nome);
    unsafe { !GetPropW(h, pc(&t)).0.is_null() }
}
fn set_prop(h: HWND, nome: &str) {
    let t = wz(nome);
    unsafe {
        let _ = SetPropW(h, pc(&t), HANDLE(1 as *mut c_void));
    }
}
fn remove_prop(h: HWND, nome: &str) -> bool {
    let t = wz(nome);
    unsafe { RemovePropW(h, pc(&t)).map(|v| !v.0.is_null()).unwrap_or(false) }
}
unsafe fn cloak(h: HWND, on: bool) -> bool {
    let v = BOOL::from(on);
    DwmSetWindowAttribute(h, DWMWA_CLOAK, &v as *const _ as *const c_void, 4).is_ok()
}
fn shell() -> Option<HWND> {
    find_window("ShellMensagens")
}

pub fn visivel(h: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe {
        if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as *mut c_void, std::mem::size_of::<RECT>() as u32).is_err() {
            let _ = GetWindowRect(h, &mut r);
        }
    }
    r
}

pub fn mostrar(h: HWND) {
    unsafe {
        let _ = KillTimer(h, T_SAFETY);
        cloak(h, false);
        let _ = RedrawWindow(h, None, None, RDW_FRAME | RDW_INVALIDATE | RDW_UPDATENOW | RDW_ALLCHILDREN);
        let _ = SetWindowPos(h, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
        if let Some(s) = shell() {
            let _ = PostMessageW(s, reg_msg("ShellAmpliarPronto"), WPARAM(h.0 as usize), LPARAM(0));
        }
    }
}

extern "system" fn seguranca(h: HWND, _: u32, _: usize, _: u32) {
    mostrar(h);
}
extern "system" fn foto(h: HWND, _: u32, id: usize, _: u32) {
    unsafe {
        let _ = KillTimer(h, id);
        if let Some(s) = shell() {
            let _ = PostMessageW(s, reg_msg("ShellAmpliarFoto"), WPARAM(h.0 as usize), LPARAM(0));
        }
    }
}
extern "system" fn sub(h: HWND, m: u32, w: WPARAM, l: LPARAM, _: usize, _: usize) -> LRESULT {
    let msg = reg_msg("MacJanelaMostrar");
    if m == msg && msg != 0 {
        mostrar(h);
        return LRESULT(1);
    }
    unsafe { DefSubclassProc(h, m, w, l) }
}

extern "system" fn verde_tick(h: HWND, _: u32, id: usize, _: u32) {
    unsafe {
        let _ = KillTimer(h, id);
        if !remove_prop(h, "MacVerdeEspera") || GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0 {
            return;
        }
        let mut c = POINT::default();
        let _ = GetCursorPos(&mut c);
        let mut p = c;
        let _ = ScreenToClient(h, &mut p);
        let mut k = GetDpiForWindow(h) as f32 / 96.0;
        if k <= 0.0 {
            k = 1.0;
        }
        if (p.x as f32) < 54.0 * k || (p.x as f32) > 84.0 * k || p.y < 0 || (p.y as f32) > 52.0 * k {
            return;
        }
        if let Some(sh) = shell() {
            let _ = PostMessageW(sh, reg_msg("ShellMenuVerde"), WPARAM(h.0 as usize), makelparam(c.x, c.y + 14));
        }
    }
}

/// o ponteiro em cima do verde (ou não): pede o menu de encaixe ao Shell depois de ~0,65 s
pub fn verde(h: HWND, over: bool) {
    unsafe {
        if over {
            if !prop(h, "MacVerdeEspera") {
                set_prop(h, "MacVerdeEspera");
                SetTimer(h, T_VERDE, 650, Some(verde_tick));
            }
        } else if remove_prop(h, "MacVerdeEspera") {
            let _ = KillTimer(h, T_VERDE);
        }
    }
}

#[repr(C)]
struct Msg {
    hwnd: u64,
    from: RECT,
    to: RECT,
    flags: i32,
    cap: u32,
}

/// maximizar/restaurar com a animação do Shell
pub fn alternar(h: HWND) {
    verde(h, false);
    if prop(h, PROP_ZOOM) && alternar_cantos(h, false) {
        return;
    }
    unsafe {
        let cmd = if IsZoomed(h).as_bool() { SW_RESTORE } else { SW_MAXIMIZE };
        let _ = SetWindowSubclass(h, Some(sub), SUBCLASS, 0);
        let no = BOOL(1);
        let _ = DwmSetWindowAttribute(h, DWMWA_TRANSITIONS_FORCEDISABLED, &no as *const _ as *const c_void, 4);
        let from = visivel(h);
        let m = Msg { hwnd: h.0 as u64, from, to: from, flags: 4, cap: 0 };
        let cd = COPYDATASTRUCT { dwData: 0x414D504C, cbData: std::mem::size_of::<Msg>() as u32, lpData: &m as *const _ as *mut c_void };
        let mut ok = 0usize;
        let anim = match shell() {
            Some(sh) if IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool() => {
                SendMessageTimeoutW(sh, WM_COPYDATA, WPARAM(h.0 as usize), LPARAM(&cd as *const _ as isize), SMTO_ABORTIFHUNG, 400, Some(&mut ok)).0 != 0 && ok != 0
            }
            _ => false,
        };
        if anim {
            cloak(h, true);
            SetTimer(h, T_SAFETY, 1500, Some(seguranca));
        }
        let _ = ShowWindow(h, cmd);
        if anim {
            let _ = UpdateWindow(h);
            SetTimer(h, T_PHOTO, 40, Some(foto));
        }
    }
}

fn abrir_mostrar(h: HWND) {
    unsafe {
        let _ = KillTimer(h, T_ABRIR);
        let _ = KillTimer(h, T_ABRIR_SEG);
        remove_prop(h, "MacJanelaAbrindoAvisou");
        if !remove_prop(h, "MacJanelaAbrindo") {
            return;
        }
        cloak(h, false);
        let _ = SetWindowPos(h, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
    }
}
extern "system" fn abrir_seg(h: HWND, _: u32, _: usize, _: u32) {
    abrir_mostrar(h);
}
extern "system" fn abrir_pronto(h: HWND, _: u32, id: usize, _: u32) {
    unsafe {
        let _ = KillTimer(h, id);
        if !prop(h, "MacJanelaAbrindo") || prop(h, "MacJanelaAbrindoAvisou") {
            return;
        }
        set_prop(h, "MacJanelaAbrindoAvisou");
        let _ = DwmFlush();
        match shell() {
            Some(sh) if PostMessageW(sh, reg_msg("ShellJanelaAbrir"), WPARAM(h.0 as usize), LPARAM(0)).is_ok() => {}
            _ => abrir_mostrar(h),
        }
    }
}
fn anima_janela(h: HWND) -> bool {
    unsafe {
        if IsZoomed(h).as_bool() || IsIconic(h).as_bool() || GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0 {
            return false;
        }
        let mut r = RECT::default();
        let _ = GetWindowRect(h, &mut r);
        if r.right - r.left < 200 || r.bottom - r.top < 120 {
            return false;
        }
        shell().is_some()
    }
}
extern "system" fn sub_abrir(h: HWND, m: u32, w: WPARAM, l: LPARAM, _: usize, _: usize) -> LRESULT {
    unsafe {
        if (m == WM_SYSCOMMAND || m == mensagem_cantos()) && prop(h, PROP_ZOOM) {
            if m != WM_SYSCOMMAND {
                atalho_cantos(h, w.0 == 1);
                return LRESULT(0);
            }
            if m == WM_SYSCOMMAND && w.0 & 0xfff0 == SC_MAXIMIZE as usize && alternar_cantos(h, false) {
                return LRESULT(0);
            }
        }
        if m == WM_WINDOWPOSCHANGED {
            revisar_cantos(h);
        }
        let abriu = reg_msg("MacJanelaAbriu");
        if m == abriu && abriu != 0 {
            abrir_mostrar(h);
            return LRESULT(1);
        }
        let wp = if l.0 != 0 && (m == WM_WINDOWPOSCHANGING) { Some(&*(l.0 as *const WINDOWPOS)) } else { None };
        let showing = (m == WM_SHOWWINDOW && w.0 != 0) || wp.map(|p| (p.flags & SWP_SHOWWINDOW).0 != 0 && !IsWindowVisible(h).as_bool()).unwrap_or(false);
        if showing && !prop(h, "MacJanelaAbrindo") && anima_janela(h) {
            let mut ja = BOOL(0);
            let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut ja as *mut _ as *mut c_void, 4);
            if cloak(h, true) {
                set_prop(h, "MacJanelaAbrindo");
                SetTimer(h, T_ABRIR, if ja.as_bool() { 400 } else { 250 }, Some(abrir_pronto));
                SetTimer(h, T_ABRIR_SEG, 1200, Some(abrir_seg));
            }
        }
        if m == WM_PAINT && prop(h, "MacJanelaAbrindo") && !prop(h, "MacJanelaAbrindoAvisou") {
            let r = DefSubclassProc(h, m, w, l);
            SetTimer(h, T_ABRIR, 16, Some(abrir_pronto));
            return r;
        }
        if let Some(p) = wp {
            if (p.flags & SWP_HIDEWINDOW).0 != 0 && IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool() && !prop(h, "MacJanelaAbrindo") {
                let mut cl = BOOL(0);
                let ok = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cl as *mut _ as *mut c_void, 4).is_ok() && cl.as_bool();
                if !ok {
                    if let Some(sh) = shell() {
                        let mut r = 0usize;
                        SendMessageTimeoutW(sh, reg_msg("ShellJanelaFechar"), WPARAM(h.0 as usize), LPARAM(0), SMTO_ABORTIFHUNG, 150, Some(&mut r));
                    }
                }
            }
            if (p.flags & SWP_NOMOVE).0 == 0 && p.x <= -30000 && p.y <= -30000 && IsWindowVisible(h).as_bool() {
                let mut cl = BOOL(0);
                let ok = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cl as *mut _ as *mut c_void, 4).is_ok() && cl.as_bool();
                let mut wr = RECT::default();
                if !ok && GetWindowRect(h, &mut wr).is_ok() && wr.left > -30000 {
                    minimizar(h);
                }
            }
        }
        if m == WM_NCDESTROY {
            esquecer_cantos(h);
            remove_prop(h, PROP_ZOOM);
            let _ = RemoveWindowSubclass(h, Some(sub_abrir), SUB_ABRIR);
        }
        DefSubclassProc(h, m, w, l)
    }
}

/// avisa o Shell antes de minimizar para o gênio começar com a janela ainda na tela (sem piscar a mesa)
pub fn minimizar(h: HWND) {
    unsafe {
        if let Some(sh) = shell() {
            let mut r = 0usize;
            SendMessageTimeoutW(sh, reg_msg("ShellJanelaMinimizar"), WPARAM(h.0 as usize), LPARAM(0), SMTO_ABORTIFHUNG, 400, Some(&mut r));
        }
    }
}
/// chamar logo depois de criar a janela, antes de mostrar
pub fn janela(h: HWND) {
    if !h.0.is_null() {
        unsafe {
            let _ = SetWindowSubclass(h, Some(sub_abrir), SUB_ABRIR, 0);
        }
    }
}

pub fn janela_com_cantos(h: HWND) {
    janela(h);
    set_prop(h, PROP_ZOOM);
}

/// está ampliada com cantos agora (estado guardado e retângulo ainda perto do ampliado)?
pub fn cantos_ampliada(h: HWND) -> bool {
    unsafe {
        let mut atual = RECT::default();
        !IsIconic(h).as_bool()
            && GetWindowRect(h, &mut atual).is_ok()
            && CANTOS.with(|janelas| janelas.borrow().get(&(h.0 as usize)).is_some_and(|zoom| perto(atual, zoom.ampliada)))
    }
}

/// w = 0: maximizar; w = 1: restaurar ou minimizar.
pub fn atalho_cantos(h: HWND, restaurar: bool) {
    unsafe {
        if restaurar {
            if !alternar_cantos(h, true) {
                let _ = ShowWindow(h, if IsZoomed(h).as_bool() { SW_RESTORE } else { SW_MINIMIZE });
            }
        } else if !IsZoomed(h).as_bool() && !cantos_ampliada(h) && !alternar_cantos(h, false) {
            let _ = ShowWindow(h, SW_MAXIMIZE);
        }
    }
}

/// para os apps que se escondem até o primeiro quadro
pub fn revelar(h: HWND) {
    if prop(h, "MacJanelaAbrindo") {
        if !prop(h, "MacJanelaAbrindoAvisou") {
            abrir_pronto(h, 0, T_ABRIR, 0);
        }
        return;
    }
    unsafe {
        cloak(h, false);
    }
    let _ = PCWSTR::null();
}
