//! limites.cpp: janelas comuns podem cobrir a barra de menus e o Dock ao serem movidas pelo usuário; só saem dos
//! limites físicos do monitor. A área de trabalho reservada continua sendo usada pela maximização. Janelas novas que
//! aparecem fora do monitor voltam direto, e as maximizadas que ignoram a área reservada voltam para ela (issue #24).
#![allow(dead_code)]

use std::collections::HashMap;
use std::sync::Mutex;

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Gdi::{ClientToScreen, CreateRectRgn, GetMonitorInfoW, GetWindowRgnBox, MonitorFromRect, MonitorFromWindow, SetWindowRgn, HRGN, MONITORINFO, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL};
use comum::windows::Win32::System::SystemInformation::GetTickCount;
use comum::windows::Win32::UI::Accessibility::*;
use comum::windows::Win32::UI::HiDpi::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::palco;
use crate::{anim, apps, log, principal, shell};

static SLIDING: Mutex<Vec<isize>> = Mutex::new(Vec::new());
/// maximizadas de moldura própria recortadas na área de trabalho (janela, recorte relativo à janela)
static RECORTADAS: Mutex<Vec<(isize, RECT)>> = Mutex::new(Vec::new());
/// tira o recorte posto por nós (a janela saiu de maximizada ou voltou a caber)
unsafe fn tira_recorte(h: HWND) {
    let k = h.0 as isize;
    let mut l = RECORTADAS.lock().unwrap();
    if l.iter().any(|(x, _)| *x == k) {
        l.retain(|(x, _)| *x != k);
        let _ = SetWindowRgn(h, HRGN::default(), true);
    }
}
struct S {
    hook_move: HWINEVENTHOOK,
    hook_show: HWINEVENTHOOK,
    rechecks: Vec<(isize, u32)>,
    timer: usize,
    feitas: Vec<isize>,
    antes: HashMap<isize, (RECT, i32, u32)>,
    era_max: Vec<isize>,
    // acabou de sair de maximizada: com barra de título e do tamanho do monitor não é tela cheia (é o tamanho "normal" que o
    // app guardou), então volta para a área de trabalho mesmo cobrindo o monitor inteiro. Vale até o tique guardado.
    saiu_max: HashMap<isize, u32>,
}
static SS: Global<Option<S>> = Global::new(None);
fn s() -> &'static mut S {
    SS.get().get_or_insert_with(|| S { hook_move: HWINEVENTHOOK::default(), hook_show: HWINEVENTHOOK::default(), rechecks: Vec::new(), timer: 0, feitas: Vec::new(), antes: HashMap::new(), era_max: Vec::new(), saiu_max: HashMap::new() })
}
/// jogo em "tela cheia sem borda" (Discord, build 69: Rocket League e quase todo jogo sem borda, em um ou mais monitores):
/// sem barra de título e cobrindo o monitor inteiro, pela janela ou pela área do app. Quem guarda o WS_THICKFRAME sem
/// moldura (SDL, Unreal) tem a borda invisível no retângulo do DWM, que ficava menor que o monitor: o clamp achava que
/// não era tela cheia e descia o jogo para baixo da barra de menus (fresta em cima, o pé do jogo cortado). Nunca mexe nela.
fn sem_borda_cobrindo(h: HWND) -> bool {
    unsafe {
        let st = GetWindowLongW(h, GWL_STYLE) as u32;
        if st & WS_CAPTION.0 == WS_CAPTION.0 || st & WS_CHILD.0 != 0 {
            return false;
        }
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() {
            return false;
        }
        let m = mi.rcMonitor;
        let cobre = |r: &RECT, folga: i32| r.left <= m.left + folga && r.top <= m.top + folga && r.right >= m.right - folga && r.bottom >= m.bottom - folga;
        let mut wr = RECT::default();
        if GetWindowRect(h, &mut wr).is_ok() && cobre(&wr, 0) {
            return true;
        }
        // a área do app (o "border in fullscreen" de 1 px do Qt e afins: até 2 px de folga)
        let mut cr = RECT::default();
        let mut o = POINT::default();
        if GetClientRect(h, &mut cr).is_ok() && ClientToScreen(h, &mut o).as_bool() {
            let cr = RECT { left: cr.left + o.x, top: cr.top + o.y, right: cr.right + o.x, bottom: cr.bottom + o.y };
            return cobre(&cr, 2);
        }
        false
    }
}
/// janela de jogo do tamanho do monitor, ainda com a barra de título: muitos jogos abrem a janela comum já do tamanho da
/// tela e só depois tiram a barra para a tela cheia sem borda, às vezes sem mover de novo (SWP_NOMOVE). O clamp na hora
/// de aparecer descia a janela para baixo da barra de menus e ela ficava assim depois de virar tela cheia
fn jogo_do_tamanho_do_monitor(h: HWND) -> bool {
    unsafe {
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let mut wr = RECT::default();
        if !GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() || GetWindowRect(h, &mut wr).is_err() {
            return false;
        }
        let m = mi.rcMonitor;
        wr.right - wr.left >= m.right - m.left && wr.bottom - wr.top >= m.bottom - m.top && crate::menubar::janela_de_jogo(h)
    }
}
fn candidate(h: HWND) -> bool {
    unsafe {
        if !IsWindow(h).as_bool() || GetAncestor(h, GA_ROOT) != h || !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() || IsZoomed(h).as_bool() {
            return false;
        }
        if sem_borda_cobrindo(h) || jogo_do_tamanho_do_monitor(h) {
            return false; // tela cheia sem borda (jogo): fica onde o programa pôs
        }
        if crate::janelas::fora_de_tudo(h) {
            return false; // pedido de 02/12/2026: o WacOS não toca nesses programas
        }
        let st = GetWindowLongW(h, GWL_STYLE) as u32;
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        if st & WS_CHILD.0 != 0 || ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0 | WS_EX_TOPMOST.0) != 0 {
            return false;
        }
        if st & WS_CAPTION.0 == 0 && st & WS_THICKFRAME.0 == 0 {
            return false; // popups sem moldura (menus, avisos, splash)
        }
        // o Organizador Visual a deixou fora da tela; ampliada pelo botão verde já ocupa a área certa
        !shell::nossa(h) && !palco::estacionada(h) && GetPropW(h, w!("MacJanelaAmpliada")).is_invalid()
    }
}
/// volta deslizando (ease-out, ~0,18 s), a cada quadro da tela (DwmFlush)
fn slide_thread(h: isize, from: RECT, to: RECT) {
    let hw = HWND(h as *mut _);
    let t0 = anim::now();
    loop {
        unsafe {
            let _ = DwmFlush();
            let u = ((anim::now() - t0) / 180.0).min(1.0);
            let e = 1.0 - (1.0 - u).powi(3); // desacelera no fim
            let lerp = |a: i32, b: i32| (a as f64 + (b - a) as f64 * e).round() as i32;
            // virou tela cheia sem borda no meio do caminho (o jogo tirou a barra e foi para o monitor inteiro): para
            if !IsWindow(hw).as_bool() || IsZoomed(hw).as_bool() || IsIconic(hw).as_bool() || sem_borda_cobrindo(hw) || in_move_size(hw) {
                break;
            }
            let (l, t, r, b) = (lerp(from.left, to.left), lerp(from.top, to.top), lerp(from.right, to.right), lerp(from.bottom, to.bottom));
            let _ = SetWindowPos(hw, None, l, t, r - l, b - t, SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
            if u >= 1.0 {
                break;
            }
        }
    }
    SLIDING.lock().unwrap().retain(|x| *x != h);
}
/// o usuário está arrastando/redimensionando esta janela agora; não reposicione até o gesto terminar
fn in_move_size(h: HWND) -> bool {
    unsafe {
        let mut gi = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        GetGUIThreadInfo(GetWindowThreadProcessId(h, None), &mut gi).is_ok() && gi.flags.0 & GUI_INMOVESIZE.0 != 0 && gi.hwndMoveSize == h
    }
}
/// na_hora = janela que acabou de aparecer: vai direto para o lugar (issue #29)
fn clamp(h: HWND, na_hora: bool) {
    if !candidate(h) || crate::revelar::parked(h) || in_move_size(h) {
        return;
    }
    unsafe {
        let mut wr = RECT::default();
        let _ = GetWindowRect(h, &mut wr);
        let mut vis = RECT::default();
        if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut vis as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32).is_err() {
            vis = wr;
        }
        // fora da tela de propósito (o alerta do Mac esconde a caixa original em -32000)
        if wr.left <= -30000 || wr.top <= -30000 {
            return;
        }
        let mac = !GetPropW(h, w!("MacJanela")).is_invalid();
        let mut bx = RECT::default();
        if mac && GetWindowRgnBox(h, &mut bx).0 != 0 && bx.right > bx.left {
            vis = RECT { left: wr.left + bx.left, top: wr.top + bx.top, right: wr.left + bx.right, bottom: wr.top + bx.bottom };
        }
        let hm = MonitorFromRect(&vis, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(hm, &mut mi).as_bool() {
            return;
        }
        let mon = mi.rcMonitor;
        if principal::work_area_for(hm) == mon {
            return; // nenhum Dock ou barra de menus reservando espaço
        }
        // só com barra de título: o jogo que sai de maximizado e logo tira a barra para a tela cheia sem borda não desce
        let com_titulo = GetWindowLongW(h, GWL_STYLE) as u32 & WS_CAPTION.0 == WS_CAPTION.0;
        let saiu_max = com_titulo && s().saiu_max.get(&(h.0 as isize)).is_some_and(|t| (GetTickCount().wrapping_sub(*t) as i32) < 0);
        if !saiu_max && vis.left <= mon.left && vis.top <= mon.top && vis.right >= mon.right && vis.bottom >= mon.bottom {
            return; // tela cheia
        }
        let (w_, hh) = (vis.right - vis.left, vis.bottom - vis.top);
        if w_ < 120 || hh < 80 {
            return;
        }
        // Uma janela arrastada pode ficar parcialmente fora da tela. Enquanto o título continuar
        // acessível em qualquer monitor, preserve exatamente a posição escolhida pelo usuário.
        let title = RECT { bottom: vis.top + GetSystemMetricsForDpi(SM_CYCAPTION, GetDpiForWindow(h)).max(32), ..vis };
        let mut title_monitor = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetMonitorInfoW(MonitorFromRect(&title, MONITOR_DEFAULTTONULL), &mut title_monitor).as_bool()
            && title_reachable(&title, &title_monitor.rcMonitor)
        {
            return;
        }
        // O Dock e a barra de menus ficam sobre a tela como superfícies próprias. Eles definem a
        // área de maximização, mas não devem puxar nem redimensionar uma janela que o usuário moveu.
        // Só recuamos quando o quadro sai do monitor físico, mantendo a janela inteira e seu tamanho.
        let (dx, dy) = (
            keep_inside_monitor(vis.left, vis.right, mon.left, mon.right),
            keep_inside_monitor(vis.top, vis.bottom, mon.top, mon.bottom),
        );
        if dy == 0 && dx == 0 {
            return;
        }
        {
            let mut sl = SLIDING.lock().unwrap();
            if sl.contains(&(h.0 as isize)) {
                return; // já deslizando
            }
            sl.push(h.0 as isize);
        }
        let to = RECT { left: wr.left + dx, top: wr.top + dy, right: wr.right + dx, bottom: wr.bottom + dy };
        let msg_move = RegisterWindowMessageW(w!("MacJanelaMover"));
        let mut ok = 0usize;
        // a DLL das janelas só sabe deslizar na vertical: na horizontal a janela anda pela thread
        if na_hora {
            let _ = SetWindowPos(h, None, to.left, to.top, to.right - to.left, to.bottom - to.top, SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
            SLIDING.lock().unwrap().retain(|x| *x != h.0 as isize);
        } else if dx == 0 && mac && SendMessageTimeoutW(h, msg_move, WPARAM(dy as isize as usize), LPARAM((to.bottom - to.top) as isize), SMTO_ABORTIFHUNG, 300, Some(&mut ok)).0 != 0 && ok != 0 {
            SLIDING.lock().unwrap().retain(|x| *x != h.0 as isize);
        } else {
            let hv = h.0 as isize;
            std::thread::spawn(move || slide_thread(hv, wr, to));
        }
        log!("limites: {} voltando para dentro do monitor{} (dx {dx}, dy {dy})", shell::class_name(h), if na_hora { " na hora" } else { "" });
    }
}
fn title_reachable(title: &RECT, monitor: &RECT) -> bool {
    title.right.min(monitor.right) - title.left.max(monitor.left) >= 64
        && title.bottom.min(monitor.bottom) - title.top.max(monitor.top) >= 24
}
/// Deslocamento mínimo para manter um quadro dentro dos limites físicos do monitor. Quando a janela
/// é maior que o monitor, alinha o início ao limite para manter acessível a barra de título.
fn keep_inside_monitor(start: i32, end: i32, min: i32, max: i32) -> i32 {
    if end - start >= max - min {
        min - start
    } else if start < min {
        min - start
    } else if end > max {
        max - end
    } else {
        0
    }
}
#[cfg(test)]
mod tests {
    use super::{keep_inside_monitor, title_reachable, RECT};

    #[test]
    fn partially_offscreen_windows_keep_the_user_position() {
        let monitor = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        assert!(title_reachable(&RECT { left: 500, top: 990, right: 1300, bottom: 1022 }, &monitor));
        assert!(!title_reachable(&RECT { left: 500, top: 1070, right: 1300, bottom: 1102 }, &monitor));
        assert!(title_reachable(&RECT { left: -100, top: 60, right: 700, bottom: 92 }, &monitor));
    }

    #[test]
    fn dock_overlap_inside_monitor_does_not_move_window() {
        assert_eq!(keep_inside_monitor(700, 950, 0, 1000), 0);
    }

    #[test]
    fn window_below_monitor_moves_without_changing_its_size() {
        let offset = keep_inside_monitor(950, 1150, 0, 1000);
        assert_eq!((950 + offset, 1150 + offset), (800, 1000));
    }

    #[test]
    fn oversized_window_keeps_its_leading_edge_reachable() {
        assert_eq!(keep_inside_monitor(80, 1080, 100, 900), 20);
    }
}
unsafe extern "system" fn on_move_end(_: HWINEVENTHOOK, _: u32, h: HWND, obj: i32, child: i32, _: u32, _: u32) {
    if obj == OBJID_WINDOW.0 && child == CHILDID_SELF as i32 && !crate::encaixe::vai_encaixar(h) {
        clamp(h, false);
    }
}
unsafe extern "system" fn enum_clamp(h: HWND, _: LPARAM) -> BOOL {
    if IsZoomed(h).as_bool() {
        // a maximizada que não se mexeu quando a área de trabalho mudou (o Zen, ao trocar do Windows para o WacOS) não gera
        // aviso de posição: ficava com o topo debaixo da barra de menus até ser restaurada à mão
        maximizada(h);
    } else if candidate(h) {
        clamp(h, false);
    }
    TRUE
}
/// confere de novo um pouco depois: apps como o Ableton aparecem pequenos e só depois crescem
unsafe extern "system" fn recheck_tick(_: HWND, _: u32, _: usize, _: u32) {
    let st = s();
    let now = GetTickCount();
    let mut due = Vec::new();
    st.rechecks.retain(|(h, at)| {
        if now.wrapping_sub(*at) as i32 >= 0 {
            due.push(*h);
            false
        } else {
            true
        }
    });
    if st.rechecks.is_empty() && st.timer != 0 {
        let _ = KillTimer(None, st.timer);
        st.timer = 0;
    }
    for h in due {
        if h != 0 {
            clamp(HWND(h as *mut _), false);
        } else {
            clamp_agora();
        }
    }
}
fn later(h: isize, delays: &[u32]) {
    let st = s();
    let now = unsafe { GetTickCount() };
    for d in delays {
        st.rechecks.push((h, now.wrapping_add(*d)));
    }
    if st.timer == 0 {
        st.timer = unsafe { SetTimer(None, 0, 150, Some(recheck_tick)) };
    }
}
unsafe extern "system" fn on_show(_: HWINEVENTHOOK, _: u32, h: HWND, obj: i32, child: i32, _: u32, _: u32) {
    if obj != OBJID_WINDOW.0 || child != CHILDID_SELF as i32 || !candidate(h) {
        return;
    }
    if !GetPropW(h, w!("ShellLimiteVisto")).is_invalid() {
        return; // só na primeira vez (depois o usuário manda)
    }
    let _ = SetPropW(h, w!("ShellLimiteVisto"), HANDLE(1 as *mut _));
    clamp(h, true);
    later(h.0 as isize, &[600, 1800, 4500]);
}
unsafe extern "system" fn enum_inicio(h: HWND, _: LPARAM) -> BOOL {
    if candidate(h) {
        let _ = SetPropW(h, w!("ShellLimiteVisto"), HANDLE(1 as *mut _));
        clamp(h, false);
    }
    TRUE
}
pub fn clamp_agora() {
    if shell::foto() || shell::setting("limitar_janelas", "1") != "1" {
        return;
    }
    let st = s();
    st.feitas.clear();
    st.antes.clear();
    unsafe extern "system" fn enum_snap(h: HWND, _: LPARAM) -> BOOL {
        if IsZoomed(h).as_bool() {
            maximizada(h);
        } else if candidate(h) {
            clamp(h, true);
        }
        TRUE
    }
    unsafe {
        let _ = EnumWindows(Some(enum_snap), LPARAM(0));
    }
}
/// confere todas as janelas de novo daqui a pouco (ao acordar e quando a área de trabalho volta a ter a barra de menus):
/// o Windows reposiciona as janelas contra a tela inteira nessa hora e elas ficavam debaixo da barra (Huli_Reece, #Discord)
pub fn reconferir_todas() {
    if shell::foto() || shell::setting("limitar_janelas", "1") != "1" {
        return;
    }
    clamp_agora();
    let st = s();
    if st.rechecks.iter().filter(|(h, _)| *h == 0).count() >= 6 {
        return; // já há conferências marcadas
    }
    later(0, &[80, 300, 1200]);
}
pub fn start() {
    if shell::foto() || shell::setting("limitar_janelas", "1") != "1" {
        return;
    }
    let st = s();
    unsafe {
        let f = WINEVENT_OUTOFCONTEXT | shell::sem_proprio();
        if st.hook_move.is_invalid() {
            st.hook_move = SetWinEventHook(EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZEEND, None, Some(on_move_end), 0, 0, f);
        }
        if st.hook_show.is_invalid() {
            st.hook_show = SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, None, Some(on_show), 0, 0, f);
        }
        // as que já estavam abertas (Shell reiniciado)
        let _ = EnumWindows(Some(enum_inicio), LPARAM(0));
    }
    later(0, &[2500, 8000, 20000]); // ao ligar o PC os apps ainda estão abrindo e se ajeitando
}
pub fn stop() {
    let st = s();
    unsafe {
        if !st.hook_move.is_invalid() {
            let _ = UnhookWinEvent(st.hook_move);
            st.hook_move = HWINEVENTHOOK::default();
        }
        if !st.hook_show.is_invalid() {
            let _ = UnhookWinEvent(st.hook_show);
            st.hook_show = HWINEVENTHOOK::default();
        }
        if st.timer != 0 {
            let _ = KillTimer(None, st.timer);
            st.timer = 0;
        }
    }
    st.rechecks.clear();
}
/// maximizada por cima da barra de menus e do Dock (issue #24): volta para a área de trabalho, com as bordas invisíveis
/// para fora; até 3 vezes a cada maximizar, e quem volta exatamente para onde estava insiste no lugar dele
pub fn maximizada(h: HWND) {
    let st = s();
    let k = h.0 as isize;
    unsafe {
        if h.0.is_null() {
            return;
        }
        // Saindo de maximizada (duplo clique na barra, botão de restaurar): a janela volta para o tamanho "normal" que o app
        // guardou, e esse tamanho pode ser o monitor inteiro (o Chrome guardava 0,0-2560x1440: restaurada, ficava atrás da
        // barra de menus como se estivesse maximizada). O clamp só olhava ao soltar um arraste e ao aparecer; agora olha aqui também.
        if IsZoomed(h).as_bool() && !IsIconic(h).as_bool() {
            if !st.era_max.contains(&k) {
                if st.era_max.len() > 64 {
                    st.era_max.clear();
                }
                st.era_max.push(k);
            }
        } else if !IsIconic(h).as_bool() && st.era_max.contains(&k) {
            st.era_max.retain(|x| *x != k);
            if GetWindowLongW(h, GWL_STYLE) as u32 & WS_CAPTION.0 == WS_CAPTION.0 {
                if st.saiu_max.len() > 64 {
                    st.saiu_max.clear();
                }
                st.saiu_max.insert(k, GetTickCount().wrapping_add(1500));
                later(k, &[150, 700]);
            }
        }
        if !IsZoomed(h).as_bool() || IsIconic(h).as_bool() {
            tira_recorte(h);
            st.feitas.retain(|x| *x != k);
            st.antes.remove(&k);
            return;
        }
        if !IsWindowVisible(h).as_bool() || apps::is_shell_window(h) || st.feitas.contains(&k) {
            return;
        }
        // como no clamp: o que o Organizador estacionou fora da tela e os programas em que o WacOS não toca (#550)
        if palco::estacionada(h) || crate::janelas::fora_de_tudo(h) || crate::jogo::e_do_jogo(h) {
            return;
        }
        if !GetPropW(h, w!("MacJanela")).is_invalid() {
            return; // a da DLL usa o ampliar
        }
        // moldura própria (Electron sem moldura e afins): maximizada, ela pinta também a borda de 8 px que o Windows deixa
        // para fora da área de trabalho, e essa faixa escura aparecia através da barra de menus (a barra parecia cortada)
        let sem_titulo = GetWindowLongW(h, GWL_STYLE) as u32 & WS_CAPTION.0 != WS_CAPTION.0;
        let hm = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
        let wa = principal::work_area_for(hm);
        let mut wr = RECT::default();
        // fora da tela de propósito (o alerta do Mac esconde a caixa original em -32000)
        if GetWindowRect(h, &mut wr).is_err() || wr.left <= -30000 || wr.top <= -30000 {
            return;
        }
        let mut fb = RECT::default();
        if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut fb as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32).is_err() {
            fb = wr;
        }
        // a borda invisível de redimensionar fica para fora numa maximizada comum: só corrige quem passa dela
        let dpi = GetDpiForWindow(h);
        let borda = GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi) + 2;
        // Com barra de título, mas a área de cliente vai até o topo da janela (janela de reunião de vídeo): o quadro do DWM
        // fica certo, só que o app pinta a borda de 8 px de cima, que aparecia através da barra de menus. O app devolve a
        // janela ao lugar se ela for movida, então ela também é recortada
        let mut co = POINT::default();
        let topo_cliente = if ClientToScreen(h, &mut co).as_bool() { co.y } else { fb.top };
        let conteudo_em_cima = !sem_titulo && topo_cliente < wa.top && topo_cliente < fb.top;
        if sem_titulo || conteudo_em_cima {
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            if !GetMonitorInfoW(hm, &mut mi).as_bool() {
                return;
            }
            let m = mi.rcMonitor;
            // tela cheia de verdade (jogo sem borda) cobre o monitor: nunca mexe
            let dentro = fb.top >= wa.top && fb.bottom <= wa.bottom && fb.left >= wa.left && fb.right <= wa.right;
            if (fb.top <= m.top && fb.bottom >= m.bottom) || (dentro && !conteudo_em_cima) {
                tira_recorte(h);
                return;
            }
            // o Chromium ignora o SetWindowPos numa maximizada: em vez de mover, recorta a janela na área de trabalho (a faixa
            // de fora deixa de ser desenhada; o conteúdo continua igual)
            let rel = RECT { left: (wa.left - wr.left).max(0), top: (wa.top - wr.top).max(0), right: (wa.right - wr.left).min(wr.right - wr.left), bottom: (wa.bottom - wr.top).min(wr.bottom - wr.top) };
            let mut l = RECORTADAS.lock().unwrap();
            if l.iter().any(|(x, r)| *x == k && *r == rel) {
                return;
            }
            let nossa = l.iter().any(|(x, _)| *x == k);
            let mut bx = RECT::default();
            if !nossa && GetWindowRgnBox(h, &mut bx).0 != 0 {
                return; // a janela já tem uma região do próprio app
            }
            if l.len() > 64 {
                l.clear();
            }
            l.retain(|(x, _)| *x != k);
            l.push((k, rel));
            drop(l);
            let _ = SetWindowRgn(h, CreateRectRgn(rel.left, rel.top, rel.right, rel.bottom), true);
            log!("limites: maximizada '{}' pintava fora da área de trabalho: recortada nela", shell::class_name(h));
            return;
        } else if fb.top >= wa.top - borda && fb.bottom <= wa.bottom + borda {
            return;
        }
        if st.feitas.len() > 64 {
            st.feitas.clear();
        }
        if st.antes.len() > 64 {
            st.antes.clear();
        }
        let now = GetTickCount();
        let a = st.antes.entry(k).or_insert((RECT::default(), 0, 0));
        if a.1 > 0 && a.0 == wr && now.wrapping_sub(a.2) < 300 {
            return; // a correção ainda não chegou
        }
        if a.1 >= 3 || (a.1 > 0 && a.0 == wr) {
            st.feitas.push(k);
            log!("limites: maximizada '{}' fica onde o programa quer (insistiu)", shell::class_name(h));
            return;
        }
        *a = (wr, a.1 + 1, now);
        let (dl, dt, dr, db) = (fb.left - wr.left, fb.top - wr.top, wr.right - fb.right, wr.bottom - fb.bottom);
        let _ = SetWindowPos(h, None, wa.left - dl, wa.top - dt, (wa.right - wa.left) + dl + dr, (wa.bottom - wa.top) + dt + db, SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS);
        log!("limites: maximizada '{}' por cima da barra/do Dock: volta para a área de trabalho", shell::class_name(h));
    }
}
