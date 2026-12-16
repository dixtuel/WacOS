//! palco.rs: Organizador Visual (Stage Manager do macOS Sequoia/Tahoe).
//! Motor de estacionamento fora da tela (baseado em stage-manager-for-windows de e1roy, licença MIT)
//! combinado com renderização 3D em GPU (D3D11 4x MSAA + DirectComposition), animações de voo e molas,
//! pilhas de múltiplas janelas, arrastar para agrupar, menu de contexto e ajustes do macOS.
#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap, HashSet};

use comum::ctxmenu::{self, Item as MItem};
use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::System::SystemInformation::GetTickCount;
use comum::windows::Win32::System::Threading::*;
use comum::windows::Win32::UI::Accessibility::*;
use comum::windows::Win32::UI::Controls::WM_MOUSELEAVE;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::palco_gpu::{self, FlyCard, SmSpring, StripTileRender};
use crate::{anim, apps, dock, log, mesa, shell, ui};

const T_FRENTE: usize = 1;
const T_REFRESH: usize = 2;
const T_BORDA: usize = 3;
const T_LOGO: usize = 4;
const T_FLY_GUARD: usize = 5;
const WM_SM_FRAME: u32 = WM_APP + 198;
/// quadro da animação 2D clássica da faixa (build-67)
const WM_PALCO_FRAME: u32 = WM_APP + 61;
const ENTRA_DX: f32 = 46.0;
const SOBE_DX: f32 = 120.0;
const ENTRA_MS: f64 = 320.0;
const SOBE_MS: f64 = 260.0;
const STRIP_W: f32 = 204.0;
const THUMB_W: f32 = 148.0;
const THUMB_H: f32 = 98.0;
const ICON: f32 = 30.0;
const GAP: f32 = 24.0;
const MAX_TILES: usize = 6;
/// depois de uma troca, o palco não é "podado" nem estaciona nada (stage.SettleTime)
const ASSENTAR_MS: u32 = 1000;
/// janela vista há pouco não é estacionada (ela pode estar abrindo para virar a da frente)
const NOVA_MS: u32 = 1500;
/// closeGrace: fechou uma janela do palco, a frente vai para a outra janela dele
const FECHOU_MS: u32 = 1000;
const FOLGA: i32 = 160;

fn show_recent_apps() -> bool {
    shell::setting("palco_recentes", "1") != "0"
}
fn one_at_a_time() -> bool {
    shell::setting("palco_janelas", "todas") == "uma"
}
fn parse_gpu_mode(v: &str) -> bool {
    v == "macos"
}
fn gpu_mode() -> bool {
    parse_gpu_mode(&shell::setting("palco_visual", "classico"))
}
fn classic_slide_dir(right: bool) -> f32 {
    if right { -1.0 } else { 1.0 }
}
fn strip_on_right() -> bool {
    dock::posicao() == 1
}
pub fn window_key(app: &str, h: HWND, one_each: bool) -> String {
    if one_each {
        format!("{app}#{:x}", hk(h))
    } else {
        app.to_string()
    }
}

fn agora() -> u32 {
    unsafe { GetTickCount() }
}
fn hk(h: HWND) -> isize {
    h.0 as isize
}
fn hw(k: isize) -> HWND {
    HWND(k as *mut _)
}

// ---------------------------------------------------------------- janelas (catalog.go)
#[derive(Clone)]
struct Jan {
    h: HWND,
    app: String,
    key: String,
    pid: u32,
    r: RECT,
}
fn classe(h: HWND) -> String {
    let mut c = [0u16; 128];
    let n = unsafe { GetClassNameW(h, &mut c) };
    String::from_utf16_lossy(&c[..n.max(0) as usize])
}
fn encoberta(h: HWND) -> bool {
    let mut c = 0u32;
    unsafe {
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut c as *mut _ as *mut _, 4);
    }
    c != 0
}
fn caminho_do(pid: u32) -> String {
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut b = [0u16; 520];
        let mut n = b.len() as u32;
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(p);
        if ok {
            String::from_utf16_lossy(&b[..n as usize]).to_uppercase()
        } else {
            String::new()
        }
    }
}
struct Filho {
    pid: u32,
    achado: u32,
}
unsafe extern "system" fn core_cb(ch: HWND, l: LPARAM) -> BOOL {
    let c = &mut *(l.0 as *mut Filho);
    if classe(ch) != "Windows.UI.Core.CoreWindow" {
        return TRUE;
    }
    let mut p = 0u32;
    GetWindowThreadProcessId(ch, Some(&mut p));
    if p != 0 && p != c.pid {
        c.achado = p;
        return FALSE;
    }
    TRUE
}
/// o app da janela: o exe do processo; nas da Loja (ApplicationFrameHost), o processo da CoreWindow de dentro
fn app_de(h: HWND, cls: &str, mut pid: u32) -> String {
    let st = s();
    if cls == "ApplicationFrameWindow" {
        let mut c = Filho { pid, achado: 0 };
        unsafe {
            let _ = EnumChildWindows(h, Some(core_cb), LPARAM(&mut c as *mut _ as isize));
        }
        if c.achado == 0 {
            let mut t = [0u16; 256];
            let n = unsafe { GetWindowTextW(h, &mut t) };
            return format!("FRAME:{}", String::from_utf16_lossy(&t[..n.max(0) as usize])).to_uppercase();
        }
        pid = c.achado;
    }
    if let Some(a) = st.app_do_pid.get(&pid) {
        return a.clone();
    }
    let mut k = caminho_do(pid);
    if k.is_empty() {
        k = format!("PID:{pid}");
    }
    st.app_do_pid.insert(pid, k.clone());
    k
}
const FORA: [&str; 7] = ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd", "Windows.UI.Core.CoreWindow", "Windows.UI.Composition.DesktopWindowContentBridge", "XamlExplorerHostIslandWindow"];
/// é uma janela de app que o palco organiza? (catalog.inspect)
fn janela_de_app(h: HWND) -> Option<Jan> {
    unsafe {
        if !IsWindowVisible(h).as_bool() || GetAncestor(h, GA_ROOT) != h || IsIconic(h).as_bool() {
            return None; // minimizada é do Dock
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if pid == 0 || pid == GetCurrentProcessId() || apps::is_shell_window(h) || shell::nossa(h) {
            return None;
        }
        // o jogo não entra no Organizador: sem borda ele não é mais minimizado ao trocar de app, e estacionado fora da tela
        // não voltava
        if crate::jogo::e_do_jogo(h) {
            return None;
        }
        let ex = WINDOW_EX_STYLE(GetWindowLongW(h, GWL_EXSTYLE) as u32);
        let app_win = ex.contains(WS_EX_APPWINDOW);
        if ex.contains(WS_EX_TOOLWINDOW) && !app_win {
            return None;
        }
        if (ex.contains(WS_EX_NOACTIVATE) && !app_win) || ex.contains(WS_EX_TOPMOST) {
            return None; // sobreposições e "sempre por cima" flutuam
        }
        if encoberta(h) {
            return None;
        }
        let cls = classe(h);
        if FORA.contains(&cls.as_str()) {
            return None;
        }
        let mut t = [0u16; 8];
        if GetWindowTextW(h, &mut t) == 0 {
            return None; // sem título: não é janela de app
        }
        let fr = moldura(h);
        if fr.right - fr.left < 40 || fr.bottom - fr.top < 30 {
            return None;
        }
        let mut r = RECT::default();
        let _ = GetWindowRect(h, &mut r);
        let app = app_de(h, &cls, pid);
        let key = window_key(&app, h, one_at_a_time());
        Some(Jan { h, pid, app, key, r })
    }
}
fn moldura(h: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe {
        if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32).is_err() {
            let _ = GetWindowRect(h, &mut r);
        }
    }
    r
}
fn owner(h: HWND) -> HWND {
    unsafe { GetWindow(h, GW_OWNER).unwrap_or_default() }
}
fn dono_na_lista(h: HWND, lista: &HashSet<isize>) -> bool {
    let mut o = owner(h);
    for _ in 0..16 {
        if o.0.is_null() {
            break;
        }
        if lista.contains(&hk(o)) {
            return true;
        }
        o = owner(o);
    }
    false
}
unsafe extern "system" fn collect_cb(h: HWND, l: LPARAM) -> BOOL {
    (*(l.0 as *mut Vec<HWND>)).push(h);
    TRUE
}
fn todas() -> Vec<HWND> {
    let mut v: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(collect_cb), LPARAM(&mut v as *mut _ as isize));
    }
    v
}
/// as janelas de app, da frente para trás; as que têm dono na lista (diálogos) ficam de fora: vão com o dono
fn janelas() -> Vec<Jan> {
    let v: Vec<Jan> = todas().into_iter().filter_map(janela_de_app).collect();
    let lista: HashSet<isize> = v.iter().map(|j| hk(j.h)).collect();
    v.into_iter().filter(|j| !dono_na_lista(j.h, &lista)).collect()
}
/// as janelas visíveis cuja corrente de donos chega a `dono`
fn possuidas(dono: HWND) -> Vec<HWND> {
    todas()
        .into_iter()
        .filter(|&h| {
            if h == dono || !unsafe { IsWindowVisible(h).as_bool() } {
                return false;
            }
            let mut o = owner(h);
            for _ in 0..16 {
                if o.0.is_null() {
                    return false;
                }
                if o == dono {
                    return true;
                }
                o = owner(o);
            }
            false
        })
        .collect()
}
/// sobe pelos donos visíveis até a janela que representa o app
fn dono_raiz(h: HWND) -> HWND {
    let mut r = unsafe { GetAncestor(h, GA_ROOT) };
    if r.0.is_null() {
        r = h;
    }
    for _ in 0..16 {
        let o = owner(r);
        if o.0.is_null() || !unsafe { IsWindowVisible(o).as_bool() } {
            break;
        }
        r = o;
    }
    r
}
// ---------------------------------------------------------------- geometria dos monitores
fn mon_info(m: HMONITOR) -> MONITORINFO {
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let _ = GetMonitorInfoW(m, &mut mi);
    }
    mi
}
fn intersect(a: &RECT, b: &RECT) -> Option<RECT> {
    let r = RECT { left: a.left.max(b.left), top: a.top.max(b.top), right: a.right.min(b.right), bottom: a.bottom.min(b.bottom) };
    if r.left < r.right && r.top < r.bottom {
        Some(r)
    } else {
        None
    }
}
/// algum monitor mostra parte dela
fn na_tela(r: &RECT) -> bool {
    let m = unsafe { MonitorFromRect(r, MONITOR_DEFAULTTONULL) };
    !m.is_invalid() && intersect(r, &mon_info(m).rcMonitor).is_some()
}
unsafe extern "system" fn mon_cb(m: HMONITOR, _: HDC, _: *mut RECT, l: LPARAM) -> BOOL {
    (*(l.0 as *mut Vec<RECT>)).push(mon_info(m).rcMonitor);
    TRUE
}
/// menos da metade dela aparece em algum monitor
fn quase_fora(r: &RECT) -> bool {
    let area = (r.right - r.left) as i64 * (r.bottom - r.top) as i64;
    if area <= 0 {
        return true;
    }
    let mut mons: Vec<RECT> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(mon_cb), LPARAM(&mut mons as *mut _ as isize));
    }
    let vista: i64 = mons.iter().filter_map(|m| intersect(r, m)).map(|x| (x.right - x.left) as i64 * (x.bottom - x.top) as i64).sum();
    vista * 2 < area
}
/// o mínimo para caber na área de trabalho do monitor mais próximo
fn encaixa(r: RECT) -> RECT {
    let w_ = mon_info(unsafe { MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST) }).rcWork;
    let (ww, hh) = (r.right - r.left, r.bottom - r.top);
    let x = r.left.clamp(w_.left, w_.left.max(w_.right - ww));
    let y = r.top.clamp(w_.top, w_.top.max(w_.bottom - hh));
    RECT { left: x, top: y, right: x + ww, bottom: y + hh }
}
/// para onde a janela pode voltar (parking.onDesktop)
fn na_mesa(casa: RECT) -> RECT {
    if !na_tela(&casa) {
        // o monitor dela sumiu: no meio do principal
        let w_ = mon_info(principal()).rcWork;
        let (ww, hh) = (casa.right - casa.left, casa.bottom - casa.top);
        let x = w_.left + ((w_.right - w_.left - ww) / 2).max(0);
        let y = w_.top + ((w_.bottom - w_.top - hh) / 2).max(0);
        return RECT { left: x, top: y, right: x + ww, bottom: y + hh };
    }
    if quase_fora(&casa) {
        encaixa(casa)
    } else {
        casa
    }
}
fn principal() -> HMONITOR {
    unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) }
}
// ---------------------------------------------------------------- estacionar (parking.go)
// SWP_NOREDRAW: o Windows não pinta janela fora da tela; voltando, ela mostra a imagem que já tinha (sem piscar branco).
// Na volta, SWP_FRAMECHANGED: o Chromium recalcula a moldura (senão volta sem cantos e sem sombra).
const MOVER: SET_WINDOW_POS_FLAGS = SET_WINDOW_POS_FLAGS(SWP_NOREDRAW.0 | SWP_NOSIZE.0 | SWP_NOZORDER.0 | SWP_NOACTIVATE.0 | SWP_NOOWNERZORDER.0 | SWP_ASYNCWINDOWPOS.0);
const VOLTAR: SET_WINDOW_POS_FLAGS = SET_WINDOW_POS_FLAGS(MOVER.0 | SWP_FRAMECHANGED.0);

#[derive(Clone, Copy)]
struct Vaga {
    casa: RECT,
    lugar: POINT,
    dono: isize,
    em: u32,
}
#[derive(Clone, Copy)]
struct Volta {
    para: POINT,
    em: u32,
    tentativas: i32,
}
fn diario() -> String {
    format!("{}\\Shell\\palco-estacionadas.txt", std::env::var("APPDATA").unwrap_or_default())
}
/// o diário: cada estacionada com a casa e a vaga (para voltar depois de uma queda)
fn grava() {
    let f = diario();
    let st = s();
    if st.vagas.is_empty() {
        let _ = std::fs::remove_file(&f);
        return;
    }
    let t: String = st.vagas.iter().map(|(h, v)| format!("{} {} {} {} {}\n", *h as u64, v.casa.left, v.casa.top, v.lugar.x, v.lugar.y)).collect();
    if std::fs::write(format!("{f}.tmp"), t).is_ok() {
        let _ = std::fs::rename(format!("{f}.tmp"), &f);
    }
}
/// onde a janela aparece, ou, minimizada, onde ela volta
fn onde(h: HWND) -> RECT {
    unsafe {
        if IsIconic(h).as_bool() {
            let mut wp = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
            if GetWindowPlacement(h, &mut wp).is_ok() {
                return wp.rcNormalPosition;
            }
        }
        let mut r = RECT::default();
        let _ = GetWindowRect(h, &mut r);
        r
    }
}
fn por(h: HWND, p: POINT, flags: SET_WINDOW_POS_FLAGS) -> bool {
    unsafe {
        if IsIconic(h).as_bool() {
            // minimizada: muda onde ela volta
            let mut wp = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
            if GetWindowPlacement(h, &mut wp).is_ok() {
                let r = &mut wp.rcNormalPosition;
                let (dx, dy) = (p.x - r.left, p.y - r.top);
                *r = RECT { left: r.left + dx, top: r.top + dy, right: r.right + dx, bottom: r.bottom + dy };
                let _ = SetWindowPlacement(h, &wp);
            }
            return true;
        }
        SetWindowPos(h, None, p.x, p.y, 0, 0, flags).is_ok()
    }
}
fn offset(r: RECT, dx: i32, dy: i32) -> RECT {
    RECT { left: r.left + dx, top: r.top + dy, right: r.right + dx, bottom: r.bottom + dy }
}
/// uma vaga fora da área de trabalho cujo monitor mais próximo ainda é o da janela (o DPI não muda enquanto espera)
fn vaga_para(casa: &RECT) -> POINT {
    unsafe {
        let (l, t) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
        let (r, b) = (l + GetSystemMetrics(SM_CXVIRTUALSCREEN), t + GetSystemMetrics(SM_CYVIRTUALSCREEN));
        let (ww, hh) = (casa.right - casa.left, casa.bottom - casa.top);
        let mon = MonitorFromRect(casa, MONITOR_DEFAULTTONEAREST);
        let cand = [POINT { x: r + FOLGA, y: casa.top }, POINT { x: l - ww - FOLGA, y: casa.top }, POINT { x: casa.left, y: b + FOLGA }, POINT { x: casa.left, y: t - hh - FOLGA }];
        for p in cand {
            let rr = RECT { left: p.x, top: p.y, right: p.x + ww, bottom: p.y + hh };
            if MonitorFromRect(&rr, MONITOR_DEFAULTTONEAREST) == mon {
                return p;
            }
        }
        cand[0]
    }
}
fn estaciona_uma(h: HWND, dono: HWND, casa: RECT, lugar: POINT) -> bool {
    if unsafe { SetWindowPos(h, None, lugar.x, lugar.y, 0, 0, MOVER) }.is_err() {
        return false;
    }
    s().vagas.insert(hk(h), Vaga { casa, lugar, dono: hk(dono), em: agora() });
    true
}
fn estaciona(h: HWND) -> bool {
    let st = s();
    if st.vagas.contains_key(&hk(h)) || !unsafe { IsWindow(h).as_bool() } || unsafe { IsIconic(h).as_bool() } {
        return false;
    }
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(h, &mut r);
    }
    if r.right <= r.left || r.bottom <= r.top || !na_tela(&r) {
        return false; // já fora: a vaga viraria a casa e ela nunca voltaria
    }
    let casa = na_mesa(r);
    let lugar = vaga_para(&casa);
    if !estaciona_uma(h, HWND::default(), casa, lugar) {
        return false;
    }
    let (dx, dy, sx, sy) = (lugar.x - r.left, lugar.y - r.top, casa.left - r.left, casa.top - r.top);
    for o in possuidas(h) {
        // os diálogos (e a sombra que alguns apps desenham numa janela) vão junto
        if st.vagas.contains_key(&hk(o)) {
            continue;
        }
        let mut orr = RECT::default();
        unsafe {
            let _ = GetWindowRect(o, &mut orr);
        }
        if orr.right <= orr.left || !na_tela(&orr) {
            continue;
        }
        let em = offset(orr, dx, dy);
        if na_tela(&em) {
            let oc = na_mesa(orr); // longe do dono: espera à parte
            estaciona_uma(o, h, oc, vaga_para(&oc));
        } else {
            estaciona_uma(o, h, offset(orr, sx, sy), POINT { x: em.left, y: em.top });
        }
    }
    grava();
    true
}
fn manda(h: HWND, p: POINT) {
    por(h, p, VOLTAR);
    s().voltando.insert(hk(h), Volta { para: p, em: agora(), tentativas: 0 });
}
fn alcancavel(r: RECT) -> POINT {
    let r = if na_tela(&r) { r } else { encaixa(r) };
    POINT { x: r.left, y: r.top }
}
fn desestaciona(h: HWND) -> bool {
    let st = s();
    let Some(raiz) = st.vagas.get(&hk(h)).copied() else { return false };
    let casa = na_mesa(raiz.casa);
    let (sx, sy) = (casa.left - raiz.casa.left, casa.top - raiz.casa.top);
    let leva: Vec<(isize, Vaga)> = st.vagas.iter().filter(|(k, v)| **k == hk(h) || v.dono == hk(h)).map(|(k, v)| (*k, *v)).collect();
    for (k, v) in leva {
        st.vagas.remove(&k);
        manda(hw(k), alcancavel(offset(v.casa, sx, sy)));
    }
    // um diálogo aberto enquanto o dono esperava fora nasceu perto dele: volta junto, pela mesma distância
    let (dx, dy) = (casa.left - raiz.lugar.x, casa.top - raiz.lugar.y);
    for o in possuidas(h) {
        let mut r = RECT::default();
        unsafe {
            let _ = GetWindowRect(o, &mut r);
        }
        if quase_fora(&r) {
            manda(o, alcancavel(offset(r, dx, dy)));
        }
    }
    true
}
/// traz janelas para casa, por cima das outras, a primeira na frente
fn traz(hs: &[HWND]) {
    let casa: Vec<HWND> = hs.iter().copied().filter(|&h| desestaciona(h)).collect();
    if casa.is_empty() {
        return;
    }
    grava();
    for &h in casa.iter().rev() {
        // de trás para a frente: a primeira termina por cima
        let f = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOREDRAW;
        unsafe {
            if IsHungAppWindow(h).as_bool() || SetWindowPos(h, HWND_TOP, 0, 0, 0, 0, f).is_err() {
                let _ = SetWindowPos(h, HWND_TOP, 0, 0, 0, 0, f | SWP_ASYNCWINDOWPOS);
            }
        }
    }
}
fn chegou(h: HWND, p: POINT) -> bool {
    let r = onde(h);
    (r.left == p.x && r.top == p.y) || !quase_fora(&r)
}
/// as mandadas para casa que não chegaram: de novo (até 3 vezes); depois, encaixadas na tela
fn persegue() {
    let st = s();
    let now = agora();
    let ks: Vec<isize> = st.voltando.keys().copied().collect();
    for k in ks {
        let h = hw(k);
        let v = st.voltando[&k];
        if !unsafe { IsWindow(h).as_bool() } || st.vagas.contains_key(&k) || chegou(h, v.para) {
            st.voltando.remove(&k);
            continue;
        }
        if now.wrapping_sub(v.em) < 300 {
            continue;
        }
        if v.tentativas < 3 {
            log!("organizador: janela {k:x} não chegou em casa; de novo");
            por(h, v.para, VOLTAR);
            st.voltando.insert(k, Volta { em: now, tentativas: v.tentativas + 1, ..v });
            continue;
        }
        let r = encaixa(onde(h));
        por(h, POINT { x: r.left, y: r.top }, VOLTAR);
        log!("organizador: janela {k:x} não voltou para casa; encaixada na tela");
        st.voltando.remove(&k);
    }
}
/// as estacionadas que voltaram sozinhas (o Windows reencaixa as maximizadas quando a área muda, ou o próprio app)
fn fugidas() -> Vec<HWND> {
    let st = s();
    let mut fug = Vec::new();
    let mut mudou = false;
    let ks: Vec<isize> = st.vagas.keys().copied().collect();
    for k in ks {
        let h = hw(k);
        let v = st.vagas[&k];
        if !unsafe { IsWindow(h).as_bool() } {
            st.vagas.remove(&k);
            mudou = true;
            continue;
        }
        if agora().wrapping_sub(v.em) < 1000 {
            continue;
        }
        let mut r = RECT::default();
        unsafe {
            let _ = GetWindowRect(h, &mut r);
        }
        if (r.left == v.lugar.x && r.top == v.lugar.y) || unsafe { IsIconic(h).as_bool() } {
            continue;
        }
        if quase_fora(&r) {
            st.vagas.insert(k, Vaga { lugar: POINT { x: r.left, y: r.top }, ..v }); // parou na borda: a vaga é ali
            mudou = true;
            continue;
        }
        log!("organizador: janela {k:x} voltou sozinha para a tela");
        st.vagas.remove(&k);
        mudou = true;
        if v.dono == 0 && na_tela(&r) {
            fug.push(h);
        }
    }
    if mudou {
        grava();
    }
    fug
}
/// desligar, sair: tudo em casa (e espera até 1 s elas chegarem)
fn traz_todas() {
    let st = s();
    let vs: Vec<(isize, Vaga)> = st.vagas.iter().map(|(k, v)| (*k, *v)).collect();
    for (k, v) in vs {
        let h = hw(k);
        if unsafe { IsWindow(h).as_bool() } {
            let c = na_mesa(v.casa);
            manda(h, POINT { x: c.left, y: c.top });
            unsafe {
                let _ = RedrawWindow(h, None, None, RDW_INVALIDATE | RDW_ERASE | RDW_FRAME | RDW_ALLCHILDREN);
            }
        }
    }
    st.vagas.clear();
    grava();
    let t0 = agora();
    let mut reenviou = false;
    while !st.voltando.is_empty() && agora().wrapping_sub(t0) < 1000 {
        st.voltando.retain(|k, v| unsafe { IsWindow(hw(*k)).as_bool() } && !chegou(hw(*k), v.para));
        if !reenviou && agora().wrapping_sub(t0) > 500 {
            reenviou = true;
            for (k, v) in st.voltando.iter() {
                por(hw(*k), v.para, VOLTAR);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    for k in st.voltando.keys().copied().collect::<Vec<_>>() {
        let r = encaixa(onde(hw(k)));
        por(hw(k), POINT { x: r.left, y: r.top }, VOLTAR);
    }
    st.voltando.clear();
}
// ---------------------------------------------------------------- o modelo do palco (stage.go, um monitor)
type Grupo = Vec<String>;
fn no_palco(a: &str) -> bool {
    s().palco.iter().any(|x| x == a)
}
fn grupo_de(a: &str) -> Option<usize> {
    s().grupos.iter().position(|g| g.iter().any(|x| x == a))
}
fn assentando() -> bool {
    agora().wrapping_sub(s().trocou_em) < ASSENTAR_MS
}
fn veio_de() -> usize {
    let st = s();
    if st.acima.is_empty() {
        return 0;
    }
    grupo_de(&st.acima.clone()).map(|i| i + 1).unwrap_or(0)
}
fn tira(sai: impl Fn(&str) -> bool) {
    let st = s();
    for g in st.grupos.iter_mut() {
        g.retain(|a| !sai(a));
    }
    st.grupos.retain(|g| !g.is_empty());
}
/// SetOf
fn grupo_completo(a: &str) -> Grupo {
    if no_palco(a) {
        return s().palco.clone();
    }
    match grupo_de(a) {
        Some(i) => s().grupos[i].clone(),
        None => vec![a.to_string()],
    }
}
/// Strip: tira os que fecharam; os novos entram no topo
fn faixa_com(presentes: &[String]) {
    let ausente = |a: &str| !presentes.iter().any(|p| p == a);
    tira(ausente);
    let st = s();
    st.recentes.retain(|a| !ausente(a));
    let mut novos: Vec<Grupo> = Vec::new();
    for a in presentes {
        if grupo_de(a).is_some() || no_palco(a) || novos.iter().any(|g| g[0] == *a) {
            continue;
        }
        novos.push(vec![a.clone()]);
    }
    let st = s();
    st.grupos.splice(0..0, novos);
}
/// Switch
fn troca(prox: &[String]) {
    let st = s();
    let vem = |a: &str| prox.iter().any(|p| p == a);
    let saindo: Vec<String> = st.palco.iter().filter(|a| !vem(a)).cloned().collect();
    let mut vaga = st.grupos.iter().position(|g| g.iter().any(|a| vem(a)));
    let mut acima = st.acima.clone();
    if !st.palco.iter().any(|a| vem(a)) {
        acima.clear();
        if let Some(v) = vaga.filter(|&v| v > 0) {
            acima = st.grupos[v - 1][0].clone();
        }
    }
    if !saindo.is_empty() {
        if vaga.is_none() {
            vaga = Some(veio_de());
        }
        let at = vaga.unwrap().min(st.grupos.len());
        st.grupos.insert(at, saindo.clone()); // o que sai fica onde o novo estava
        st.recentes.retain(|a| !saindo.contains(a));
        st.recentes.splice(0..0, saindo);
    }
    tira(vem);
    let st = s();
    st.palco = prox.to_vec();
    st.acima = acima;
    st.trocou_em = agora();
}
/// Leave: o app fechou todas as janelas do palco
fn sai(a: &str) {
    if !no_palco(a) {
        return;
    }
    let st = s();
    st.palco.retain(|x| x != a);
    tira(|x| x == a);
    let st = s();
    st.grupos.insert(0, vec![a.to_string()]);
    st.recentes.retain(|x| x != a);
}
/// Previous: o grupo do último que saiu do palco e ainda está na faixa
fn anterior() -> Grupo {
    for a in s().recentes.clone() {
        if no_palco(&a) {
            continue;
        }
        if let Some(i) = grupo_de(&a) {
            return s().grupos[i].clone();
        }
    }
    Vec::new()
}
// ---------------------------------------------------------------- o organizador
#[derive(Clone)]
struct Tile {
    grupo: usize,
    key: String,
    win: HWND,
    wins: Vec<HWND>,
    apps: Vec<String>,
    label: String,
    thumb: RectF,
    icon: RectF,
    icon_rects: Vec<RectF>,
}
#[derive(Clone, Copy)]
struct TileAnim {
    y: SmSpring,
    hover: SmSpring,
}
struct PendingBring {
    entram: Vec<HWND>,
    foco: HWND,
    ativar: bool,
}
struct S {
    strip: HWND,
    s: ui::GpuSurface,
    hook_frente: HWINEVENTHOOK,
    hook_obj: HWINEVENTHOOK,
    on: bool,
    app_do_pid: HashMap<u32, String>,
    vagas: BTreeMap<isize, Vaga>,
    voltando: BTreeMap<isize, Volta>,
    palco: Vec<String>,
    grupos: Vec<Grupo>,
    acima: String,
    recentes: Vec<String>,
    trocou_em: u32,
    jan: Vec<Jan>,
    vista: HashMap<isize, u32>,
    fg_pendente: HWND,
    fg_tentativas: i32,
    fechou: Option<(HWND, u32)>,
    ocupado: bool,
    thumbs: HashMap<isize, isize>,
    tiles: Vec<Tile>,
    hover: Option<usize>,
    raised: bool,
    icons: HashMap<String, ID2D1Bitmap>,
    tile_anim: HashMap<String, TileAnim>,
    slide: SmSpring,
    clock_on: bool,
    last_frame_ms: f64,
    flying_hwnds: HashSet<isize>,
    pending_bring: Option<PendingBring>,
    refresh_cursor: usize,
    drag_tile: Option<usize>,
    dragging: bool,
    drag_start: POINT,
    drag_last_over: bool,
    last_recentes: bool,
    last_uma: bool,
    last_visual: bool,
    last_right: bool,
    last_mesa_ic: bool,
    mov: HashMap<isize, (f32, f32, f64, bool)>,
    sobe_t0: f64,
    animando: bool,
}
static SS: Global<Option<S>> = Global::new(None);
fn s() -> &'static mut S {
    SS.get().get_or_insert_with(|| S {
        strip: HWND::default(),
        s: ui::GpuSurface::default(),
        hook_frente: HWINEVENTHOOK::default(),
        hook_obj: HWINEVENTHOOK::default(),
        on: false,
        app_do_pid: HashMap::new(),
        vagas: BTreeMap::new(),
        voltando: BTreeMap::new(),
        palco: Vec::new(),
        grupos: Vec::new(),
        acima: String::new(),
        recentes: Vec::new(),
        trocou_em: 0,
        jan: Vec::new(),
        vista: HashMap::new(),
        fg_pendente: HWND::default(),
        fg_tentativas: 0,
        fechou: None,
        ocupado: false,
        thumbs: HashMap::new(),
        tiles: Vec::new(),
        hover: None,
        raised: false,
        icons: HashMap::new(),
        tile_anim: HashMap::new(),
        slide: SmSpring::at(1.0, 18.0),
        clock_on: false,
        last_frame_ms: 0.0,
        flying_hwnds: HashSet::new(),
        pending_bring: None,
        refresh_cursor: 0,
        drag_tile: None,
        dragging: false,
        drag_start: POINT::default(),
        drag_last_over: false,
        last_recentes: true,
        last_uma: false,
        last_visual: true,
        last_right: false,
        last_mesa_ic: true,
        mov: HashMap::new(),
        sobe_t0: 0.0,
        animando: false,
    })
}

pub fn split_group_list(grupos: &mut Vec<Grupo>, gi: usize) -> bool {
    if gi >= grupos.len() || grupos[gi].len() <= 1 {
        return false;
    }
    let g = grupos.remove(gi);
    for (offset, k) in g.into_iter().enumerate() {
        grupos.insert(gi + offset, vec![k]);
    }
    true
}

pub fn split_stage_list(palco: &mut Vec<String>, grupos: &mut Vec<Grupo>, keep_key: &str) -> bool {
    if palco.len() <= 1 {
        return false;
    }
    let keep = if palco.iter().any(|k| k == keep_key) {
        keep_key.to_string()
    } else {
        palco[0].clone()
    };
    let rest: Vec<String> = palco.iter().filter(|k| *k != &keep).cloned().collect();
    *palco = vec![keep];
    for (i, k) in rest.into_iter().enumerate() {
        grupos.insert(i, vec![k]);
    }
    true
}

/// Computes adaptive card rects and icon slot centers in strip DIP coordinates.
pub fn compute_tile_rects(n: usize, hh: f32, right_side: bool) -> Vec<(RectF, f32)> {
    if n == 0 {
        return Vec::new();
    }
    let pad_y = 20.0f32;
    let base_total = n as f32 * THUMB_H + (n.saturating_sub(1) as f32) * GAP;
    let avail = (hh - pad_y * 2.0).max(60.0);
    let fit = if base_total > avail { (avail / base_total).clamp(0.45, 1.0) } else { 1.0 };
    let tw = THUMB_W * fit;
    let th = THUMB_H * fit;
    let gap = GAP * fit;
    let total = n as f32 * th + (n.saturating_sub(1) as f32) * gap;
    let mut y = pad_y.max((hh - total) * 0.5);
    let x0 = if right_side {
        STRIP_W - 22.0 - tw
    } else {
        22.0
    };
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        out.push((rf(x0, y, x0 + tw, y + th), fit));
        y += th + gap;
    }
    out
}

/// estacionada: pelo monitor da casa
fn no_principal(j: &Jan) -> bool {
    let r = s().vagas.get(&hk(j.h)).map(|v| v.casa).unwrap_or(j.r);
    unsafe { MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST) == principal() }
}
fn lista() {
    let js: Vec<Jan> = janelas().into_iter().filter(no_principal).collect();
    let st = s();
    st.jan = js;
    let now = agora();
    let vivas: HashSet<isize> = st.jan.iter().map(|j| hk(j.h)).collect();
    for k in &vivas {
        st.vista.entry(*k).or_insert(now);
    }
    st.vista.retain(|k, _| vivas.contains(k));
    palco_gpu::prune_textures(&vivas);
}
fn acha_jan(h: HWND) -> Option<Jan> {
    s().jan.iter().find(|j| j.h == h).cloned()
}
fn estacionada_(h: HWND) -> bool {
    s().vagas.contains_key(&hk(h))
}
/// na ordem da frente para trás
fn apps_presentes() -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    for j in &s().jan {
        if !v.contains(&j.key) {
            v.push(j.key.clone());
        }
    }
    v
}

fn app_label_for_window(h: HWND, fallback: &str) -> String {
    if let Some(ap) = apps::of_window(h) {
        if !ap.name.is_empty() {
            return ap.name.clone();
        }
    }
    let mut buf = [0u16; 128];
    let n = unsafe { GetWindowTextW(h, &mut buf) };
    if n > 0 {
        let t = String::from_utf16_lossy(&buf[..n as usize]);
        if !t.is_empty() {
            return t;
        }
    }
    fallback
        .rsplit('\\')
        .next()
        .unwrap_or(fallback)
        .trim_end_matches(".EXE")
        .trim_end_matches(".exe")
        .to_string()
}

fn build_tiles() {
    let st = s();
    let k = sc().max(0.5);
    let mut wr = RECT::default();
    unsafe {
        let _ = GetWindowRect(st.strip, &mut wr);
    }
    let hh = ((wr.bottom - wr.top) as f32 / k).max(120.0);
    let right = strip_on_right();

    let mut raw: Vec<Tile> = Vec::new();
    for gi in 0..st.grupos.len() {
        if raw.len() >= MAX_TILES {
            break;
        }
        let mut wins: Vec<HWND> = Vec::new();
        let mut app_ids: Vec<String> = Vec::new();
        let mut names: Vec<String> = Vec::new();
        for key in &st.grupos[gi] {
            for j in st.jan.iter().filter(|j| j.key == *key) {
                if wins.len() < 3 && !wins.contains(&j.h) {
                    wins.push(j.h);
                }
                if let Some(ap) = apps::of_window(j.h) {
                    if !app_ids.contains(&ap.id) {
                        app_ids.push(ap.id.clone());
                    }
                }
                let nm = app_label_for_window(j.h, &j.app);
                if !nm.is_empty() && !names.contains(&nm) {
                    names.push(nm);
                }
            }
        }
        if let Some(&first_win) = wins.first() {
            let label = match names.len() {
                0 => String::new(),
                1 => names[0].clone(),
                _ => format!("{} + {}", names[0], names[1]),
            };
            raw.push(Tile {
                grupo: gi,
                key: st.grupos[gi].first().cloned().unwrap_or_default(),
                win: first_win,
                wins,
                apps: app_ids,
                label,
                thumb: rf(0.0, 0.0, 0.0, 0.0),
                icon: rf(0.0, 0.0, 0.0, 0.0),
                icon_rects: Vec::new(),
            });
        }
    }

    let rects = compute_tile_rects(raw.len(), hh, right);
    for (i, t) in raw.iter_mut().enumerate() {
        let (tr, fit) = rects[i];
        t.thumb = tr;
        let ic = ICON * fit.max(0.72);
        let n_ic = t.apps.len().clamp(1, 3) as f32;
        let step = ic * 0.72;
        let total_w = ic + (n_ic - 1.0) * step;
        let cx = (tr.left + tr.right) * 0.5;
        let start_x = cx - total_w * 0.5;
        let y_top = tr.bottom - ic * 0.65;
        t.icon = rf(start_x, y_top, start_x + total_w, y_top + ic);
        t.icon_rects.clear();
        for ii in 0..t.apps.len().min(3) {
            let x0 = start_x + ii as f32 * step;
            t.icon_rects.push(rf(x0, y_top, x0 + ic, y_top + ic));
        }

        let target_y = tr.top;
        let hover_target = if st.hover == Some(i) { 1.0 } else { 0.0 };
        let entry = st.tile_anim.entry(t.key.clone()).or_insert_with(|| TileAnim {
            y: SmSpring::at(target_y, 20.0),
            hover: SmSpring::at(hover_target, 22.0),
        });
        entry.y.set_target(target_y);
        entry.hover.set_target(hover_target);
    }

    let alive_keys: HashSet<String> = raw.iter().map(|t| t.key.clone()).collect();
    st.tile_anim.retain(|k, _| alive_keys.contains(k));
    st.tiles = raw;
}

fn ensure_strip_clock() {
    let st = s();
    if st.strip.0.is_null() || !st.on {
        return;
    }
    let needs = gpu_mode()
        && (!st.slide.is_settled()
            || st.tile_anim.values().any(|ta| !ta.y.is_settled() || !ta.hover.is_settled()));
    if needs && !st.clock_on {
        st.clock_on = true;
        st.last_frame_ms = anim::now();
        ui::frame_clock(st.strip, WM_SM_FRAME, true);
    } else if !needs && st.clock_on {
        st.clock_on = false;
        ui::frame_clock(st.strip, WM_SM_FRAME, false);
    }
}

fn window_screen_rect(h: HWND) -> RectF {
    let r = moldura(h);
    if r.right > r.left && r.bottom > r.top {
        rf(r.left as f32, r.top as f32, r.right as f32, r.bottom as f32)
    } else {
        let mut wr = RECT::default();
        unsafe {
            let _ = GetWindowRect(h, &mut wr);
        }
        rf(wr.left as f32, wr.top as f32, wr.right as f32, wr.bottom as f32)
    }
}

fn strip_rect_in_screen(thumb: RectF) -> RectF {
    let st = s();
    let k = sc().max(0.5);
    let mut sr = RECT::default();
    unsafe {
        let _ = GetWindowRect(st.strip, &mut sr);
    }
    rf(
        sr.left as f32 + thumb.left * k,
        sr.top as f32 + thumb.top * k,
        sr.left as f32 + thumb.right * k,
        sr.top as f32 + thumb.bottom * k,
    )
}

fn commit_fly_bring() {
    let Some(pb) = s().pending_bring.take() else { return };
    traz(&pb.entram);
    if pb.ativar && !pb.foco.0.is_null() {
        shell::traz_pra_frente(pb.foco);
        unsafe {
            let _ = SetForegroundWindow(pb.foco);
        }
    }
}

fn finish_fly_cb() {
    let st = s();
    if !st.strip.0.is_null() {
        unsafe {
            let _ = KillTimer(st.strip, T_FLY_GUARD);
        }
    }
    if st.pending_bring.is_some() {
        commit_fly_bring();
    }
    st.flying_hwnds.clear();
    pinta();
}

/// leva `prox` ao palco: estaciona as do que sai, traz as do que entra, e a `foco` vai para a frente (se ativar)
fn troca_palco(prox: Vec<String>, mut foco: HWND, ativar: bool) {
    if s().ocupado {
        return;
    }
    s().ocupado = true;
    if palco_gpu::is_flying() {
        palco_gpu::finish_fly();
    }
    lista();
    let vem = |a: &str| prox.iter().any(|p| p == a);
    let (mut saem, mut entram) = (Vec::new(), Vec::new());
    for j in &s().jan {
        if vem(&j.key) {
            if estacionada_(j.h) {
                entram.push(j.h);
            }
        } else if !estacionada_(j.h) {
            saem.push(j.h);
        }
    }
    if ativar && foco.0.is_null() {
        if let Some(j) = s().jan.iter().find(|j| vem(&j.key)) {
            foco = j.h;
        }
    }
    if let Some(i) = entram.iter().position(|&h| h == foco) {
        entram[..=i].rotate_right(1);
    }

    let use_fly = gpu_mode()
        && !anim::reduce_motion()
        && palco_gpu::available()
        && (!saem.is_empty() || !entram.is_empty());

    let mut fly_cards: Vec<FlyCard> = Vec::new();
    let right = strip_on_right();
    let dir = if right { -1.0f32 } else { 1.0f32 };
    let yaw_strip = (24.0 * dir).to_radians();

    let k = sc().max(0.5);
    if use_fly {
        build_tiles();

        // Snapshot pre-switch strip positions & captures for incoming windows
        for &eh in &entram {
            let _ = palco_gpu::capture_window(eh, true);
            let casa = s().vagas.get(&hk(eh)).map(|v| na_mesa(v.casa)).unwrap_or_else(|| {
                let mut r = RECT::default();
                unsafe {
                    let _ = GetWindowRect(eh, &mut r);
                }
                r
            });
            let to = rf(casa.left as f32, casa.top as f32, casa.right as f32, casa.bottom as f32);
            let from = s()
                .tiles
                .iter()
                .find(|t| t.wins.contains(&eh))
                .map(|t| strip_rect_in_screen(t.thumb))
                .unwrap_or_else(|| {
                    let wa = area_principal();
                    let sx = if right { wa.right as f32 - 170.0 * k } else { wa.left as f32 + 22.0 * k };
                    let sy = (wa.top + wa.bottom) as f32 * 0.5 - 48.0 * k;
                    rf(sx, sy, sx + 148.0 * k, sy + 98.0 * k)
                });
            fly_cards.push(FlyCard {
                hwnd: eh,
                from,
                to,
                from_yaw: yaw_strip,
                to_yaw: 0.0,
                from_r: 10.0,
                to_r: 8.0,
                arc_x: 18.0 * dir,
                arc_y: -26.0,
                incoming: true,
                spring: SmSpring::at(0.0, 15.5),
            });
        }

        // Snapshot live visible positions & fresh captures for outgoing windows
        let mut out_from: Vec<(HWND, RectF)> = Vec::new();
        for &sh in &saem {
            if sh != foco {
                let _ = palco_gpu::capture_window(sh, true);
                out_from.push((sh, window_screen_rect(sh)));
            }
        }

        // Apply logical switch and compute post-switch strip destination rects
        troca(&prox);
        build_tiles();

        for (sh, from) in out_from {
            let to = s()
                .tiles
                .iter()
                .find(|t| t.wins.contains(&sh))
                .map(|t| strip_rect_in_screen(t.thumb))
                .unwrap_or_else(|| {
                    let wa = area_principal();
                    let sx = if right { wa.right as f32 - 170.0 * k } else { wa.left as f32 + 22.0 * k };
                    let sy = wa.top as f32 + 40.0 * k;
                    rf(sx, sy, sx + 148.0 * k, sy + 98.0 * k)
                });
            fly_cards.push(FlyCard {
                hwnd: sh,
                from,
                to,
                from_yaw: 0.0,
                to_yaw: yaw_strip,
                from_r: 8.0,
                to_r: 10.0,
                arc_x: -14.0 * dir,
                arc_y: 18.0,
                incoming: false,
                spring: SmSpring::at(0.0, 16.5),
            });
        }

        for fc in &mut fly_cards {
            fc.spring.set_target(1.0);
            s().flying_hwnds.insert(hk(fc.hwnd));
        }

        let mon = mon_info(principal()).rcMonitor;
        let k = sc().max(0.5);
        s().pending_bring = Some(PendingBring { entram: entram.clone(), foco, ativar });

        if palco_gpu::start_fly(mon, k, fly_cards, commit_fly_bring, finish_fly_cb) {
            for &h in &saem {
                if h != foco {
                    estaciona(h);
                }
            }
            if !s().strip.0.is_null() {
                unsafe {
                    SetTimer(s().strip, T_FLY_GUARD, 700, None);
                }
            }
            let nomes: Vec<String> = prox
                .iter()
                .map(|a| {
                    s().jan
                        .iter()
                        .find(|j| j.key == *a)
                        .map(|j| app_label_for_window(j.h, &j.app))
                        .unwrap_or_else(|| a.clone())
                })
                .collect();
            log!("organizador: no palco {} ({} saem, {} entram, {} estacionadas)", nomes.join(", "), saem.len(), entram.len(), s().vagas.len());
            s().ocupado = false;
            pinta();
            return;
        } else {
            s().flying_hwnds.clear();
            s().pending_bring = None;
        }
    }

    traz(&entram);
    for &h in &saem {
        if h != foco {
            estaciona(h);
        }
    }
    troca(&prox);
    if ativar && !foco.0.is_null() {
        shell::traz_pra_frente(foco);
        unsafe {
            let _ = SetForegroundWindow(foco);
        }
    }
    let nomes: Vec<String> = prox
        .iter()
        .map(|a| {
            s().jan
                .iter()
                .find(|j| j.key == *a)
                .map(|j| app_label_for_window(j.h, &j.app))
                .unwrap_or_else(|| a.clone())
        })
        .collect();
    log!("organizador: no palco {} ({} saem, {} entram, {} estacionadas)", nomes.join(", "), saem.len(), entram.len(), s().vagas.len());
    s().ocupado = false;
    pinta();
}
/// refresh
fn atualiza() {
    let st = s();
    if !st.on || st.ocupado {
        return;
    }
    persegue();
    lista();
    for h in fugidas() {
        if let Some(j) = acha_jan(h) {
            if h != unsafe { GetForegroundWindow() } && !no_palco(&j.key) {
                estaciona(h);
            }
        }
    }
    let now = agora();
    let visiveis: HashSet<String> = s().jan.iter().filter(|j| !estacionada_(j.h)).map(|j| j.key.clone()).collect();
    // o app do palco fechou (ou foi minimizado): sai, e o anterior volta (refill)
    if !assentando() {
        let foram: Vec<String> = s().palco.iter().filter(|a| !visiveis.contains(*a)).cloned().collect();
        for a in &foram {
            sai(a);
        }
        if !foram.is_empty() && s().palco.is_empty() {
            let fg = dono_raiz(unsafe { GetForegroundWindow() });
            if acha_jan(fg).is_none_or(|j| estacionada_(j.h)) {
                let ant = anterior();
                if !ant.is_empty() {
                    faixa_com(&apps_presentes());
                    troca_palco(ant, HWND::default(), true);
                    return;
                }
            }
        }
    }
    // as janelas de apps fora do palco que ainda aparecem (abertas por trás, por exemplo) vão para a faixa
    if !assentando() {
        let fg = dono_raiz(unsafe { GetForegroundWindow() });
        let js = s().jan.clone();
        for j in js {
            let vista = s().vista.get(&hk(j.h)).copied().unwrap_or(now);
            if !no_palco(&j.key) && !estacionada_(j.h) && j.h != fg && now.wrapping_sub(vista) > NOVA_MS {
                estaciona(j.h);
            }
        }
    }
    faixa_com(&apps_presentes());
    pinta();
}
/// settleForeground
/// GitHub #16: jogo (o detectado pelo jogo.rs) ou janela sem barra cobrindo o monitor inteiro na frente. Aí o
/// Organizador não mexe em nada: não estaciona as outras janelas nem traz a faixa pela borda esquerda (num jogo o
/// ponteiro encosta nela o tempo todo)
fn tela_cheia_na_frente() -> bool {
    if crate::jogo::na_frente() {
        return true;
    }
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() || mesa::is_desk_window(fg) || apps::is_shell_window(fg) {
            return false;
        }
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() {
            return false;
        }
        let m = mi.rcMonitor;
        let mut r = RECT::default();
        let _ = GetWindowRect(fg, &mut r);
        r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom && GetWindowLongW(fg, GWL_STYLE) as u32 & WS_CAPTION.0 != WS_CAPTION.0
    }
}
fn assenta_frente() {
    let st = s();
    if tela_cheia_na_frente() {
        st.fg_pendente = HWND::default();
        return;
    }
    let mut h = st.fg_pendente;
    let fg = unsafe { GetForegroundWindow() };
    if !h.0.is_null() && !fg.0.is_null() && fg != h {
        h = fg;
        st.fg_pendente = fg;
    }
    if h.0.is_null() || st.ocupado || !st.on {
        return;
    }
    let raiz = dono_raiz(h);
    lista();
    let Some(j) = acha_jan(raiz) else {
        st.fg_tentativas += 1;
        if st.fg_tentativas < 6 && unsafe { IsWindow(h).as_bool() } {
            unsafe { SetTimer(st.strip, T_FRENTE, 70, None) };
        } else {
            st.fg_pendente = HWND::default();
        }
        return;
    };
    st.fg_pendente = HWND::default();
    if no_palco(&j.key) {
        st.fechou = None;
        if estacionada_(j.h) {
            traz(&[j.h]);
            pinta();
        }
        return;
    }
    // fechou uma janela do palco e o Windows passou a frente para outro app: o palco fica com a outra janela dele
    if let Some((fh, em)) = st.fechou {
        if agora().wrapping_sub(em) < FECHOU_MS {
            if let Some(o) = st.jan.iter().find(|o| o.h != fh && !estacionada_(o.h) && no_palco(&o.key)) {
                st.fechou = None;
                shell::traz_pra_frente(o.h);
                unsafe {
                    let _ = SetForegroundWindow(o.h);
                }
                return;
            }
        }
    }
    st.fechou = None;
    troca_palco(grupo_completo(&j.key), j.h, false);
}
unsafe extern "system" fn na_frente(_: HWINEVENTHOOK, _: u32, h: HWND, obj: i32, _: i32, _: u32, _: u32) {
    let st = s();
    if !st.on || st.strip.0.is_null() || obj != OBJID_WINDOW.0 || h.0.is_null() {
        return;
    }
    if mesa::is_desk_window(h) || apps::is_shell_window(h) {
        return;
    }
    st.fg_pendente = h;
    st.fg_tentativas = 0;
    SetTimer(st.strip, T_FRENTE, 70, None);
}
unsafe extern "system" fn no_objeto(_: HWINEVENTHOOK, ev: u32, h: HWND, obj: i32, _: i32, _: u32, _: u32) {
    let st = s();
    if !st.on || st.strip.0.is_null() || obj != OBJID_WINDOW.0 || h.0.is_null() {
        return;
    }
    if ev == EVENT_OBJECT_DESTROY || ev == EVENT_OBJECT_HIDE {
        if let Some(j) = acha_jan(h) {
            if !estacionada_(h) && no_palco(&j.key) {
                st.fechou = Some((h, agora()));
            }
        }
    } else if GetAncestor(h, GA_ROOT) != h {
        return;
    }
    SetTimer(st.strip, T_LOGO, 120, None);
}
// ---------------------------------------------------------------- a faixa
fn sc() -> f32 {
    ui::scale(s().strip)
}
fn area_principal() -> RECT {
    mon_info(principal()).rcWork
}
fn clear_thumbs() {
    for (_, t) in s().thumbs.drain() {
        unsafe {
            let _ = DwmUnregisterThumbnail(t);
        }
    }
}
/// logo acima da mesa: abaixo de todas as janelas dos apps (esquerda ou direita conforme Dock)
fn place_strip() {
    let st = s();
    let wa = area_principal();
    let w_ = (STRIP_W * sc()).round() as i32;
    let x_pos = if strip_on_right() { wa.right - w_ } else { wa.left };
    unsafe {
        let mut desk = HWND::default();
        let mut x = GetWindow(GetDesktopWindow(), GW_CHILD).unwrap_or_default();
        while !x.0.is_null() {
            if mesa::is_desk_window(x) {
                desk = x;
            }
            x = GetWindow(x, GW_HWNDNEXT).unwrap_or_default();
        }
        let mut after = if desk.0.is_null() { HWND_BOTTOM } else { GetWindow(desk, GW_HWNDPREV).unwrap_or_default() };
        if after == st.strip {
            after = HWND::default();
        }
        let mut cur = RECT::default();
        let _ = GetWindowRect(st.strip, &mut cur);
        let mesmo_ret = cur.left == x_pos && cur.top == wa.top && cur.right - cur.left == w_ && cur.bottom - cur.top == wa.bottom - wa.top;
        let ordem_ok = after.0.is_null() || GetWindow(st.strip, GW_HWNDPREV).unwrap_or_default() == after;
        if mesmo_ret && ordem_ok && IsWindowVisible(st.strip).as_bool() {
            return;
        }
        let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW | if after.0.is_null() { SWP_NOZORDER } else { SET_WINDOW_POS_FLAGS(0) };
        let _ = SetWindowPos(st.strip, if after.0.is_null() { HWND_BOTTOM } else { after }, x_pos, wa.top, w_, wa.bottom - wa.top, flags);
    }
}

fn ensure_tile_icons(k: f32) {
    let st = s();
    let Some(dc) = ui::gpu() else { return };
    let rt: ID2D1RenderTarget = dc.cast().unwrap();
    for t in &st.tiles {
        for id in &t.apps {
            if !st.icons.contains_key(id) {
                if let Some(a) = apps::list().iter_mut().find(|a| a.id == *id) {
                    apps::ensure_icon(a, (ICON * 2.0 * k).round() as i32);
                    if let Some(b) = ui::bitmap(&rt, a.iw, a.ih, &a.icon) {
                        st.icons.insert(id.clone(), b);
                    }
                }
            }
        }
    }
}

fn pinta_classic() {
    let st = s();
    let k = sc();
    let mut wr = RECT::default();
    unsafe {
        let _ = GetWindowRect(st.strip, &mut wr);
    }
    let (wpx, hpx) = (wr.right - wr.left, wr.bottom - wr.top);
    let agora_ms = anim::now();
    let reduz = anim::reduce_motion();
    let mut mov: HashMap<isize, (f32, f32, f64, bool)> = HashMap::new();
    let mut desl: Vec<(f32, f32, f32)> = Vec::with_capacity(st.tiles.len());
    let mut vivo = false;
    let sobe = if st.sobe_t0 > 0.0 && !reduz {
        let p = ((agora_ms - st.sobe_t0) / SOBE_MS).clamp(0.0, 1.0) as f32;
        if p >= 1.0 {
            st.sobe_t0 = 0.0;
        } else {
            vivo = true;
        }
        anim::ease_out(p)
    } else {
        1.0
    };
    let slide_dir = classic_slide_dir(strip_on_right());
    for t in st.tiles.iter() {
        let alvo = t.thumb.top;
        let rec = match st.mov.get(&hk(t.win)) {
            None => (alvo, alvo, agora_ms, true),
            Some(&(de, para, t0, nova)) if (para - alvo).abs() > 0.5 => {
                let p = anim::spring(((agora_ms - t0) / 1000.0) as f32, 0.42, 0.9).min(1.0);
                (de + (para - de) * p, alvo, agora_ms, nova && agora_ms - t0 < ENTRA_MS)
            }
            Some(&r) => r,
        };
        let el = (agora_ms - rec.2).max(0.0);
        let (dx, dy, a) = if reduz {
            (0.0, 0.0, 1.0)
        } else {
            let p = anim::spring((el / 1000.0) as f32, 0.42, 0.9).min(1.0);
            let pe = anim::ease_out((el / ENTRA_MS).min(1.0) as f32);
            let dy = (rec.0 - rec.1) * (1.0 - p);
            let (dx, a) = if rec.3 { (-ENTRA_DX * slide_dir * (1.0 - pe), pe) } else { (0.0, 1.0) };
            if p < 0.999 || (rec.3 && el < ENTRA_MS) {
                vivo = true;
            }
            (dx, dy, a)
        };
        desl.push((dx - SOBE_DX * slide_dir * (1.0 - sobe), dy, a * sobe));
        mov.insert(hk(t.win), rec);
    }
    st.mov = mov;
    if vivo != st.animando {
        st.animando = vivo;
        ui::frame_clock(st.strip, WM_PALCO_FRAME, vivo);
    }

    let mut keep: HashMap<isize, isize> = HashMap::new();
    for (i, t) in st.tiles.iter().enumerate() {
        let (odx, ody, oa) = desl[i];
        let th = match st.thumbs.remove(&hk(t.win)) {
            Some(x) => x,
            None => match unsafe { DwmRegisterThumbnail(st.strip, t.win) } {
                Ok(x) => x,
                Err(_) => continue,
            },
        };
        let src = unsafe { DwmQueryThumbnailSourceSize(th) }.unwrap_or_default();
        let (bw, bh) = (t.thumb.right - t.thumb.left, t.thumb.bottom - t.thumb.top);
        let kk = if src.cx > 0 && src.cy > 0 { (bw / src.cx as f32).min(bh / src.cy as f32) } else { 1.0 };
        let grow = if st.hover == Some(i) { 1.06 } else { 1.0 };
        let (w_, h_) = ((if src.cx > 0 { src.cx as f32 * kk } else { bw }) * grow, (if src.cy > 0 { src.cy as f32 * kk } else { bh }) * grow);
        let (cx, cy) = (t.thumb.left + bw / 2.0 + odx, t.thumb.top + bh / 2.0 + ody);
        let tp = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY,
            rcDestination: RECT { left: ((cx - w_ / 2.0) * k).round() as i32, top: ((cy - h_ / 2.0) * k).round() as i32, right: ((cx + w_ / 2.0) * k).round() as i32, bottom: ((cy + h_ / 2.0) * k).round() as i32 },
            fVisible: true.into(),
            opacity: (oa.clamp(0.0, 1.0) * 255.0).round() as u8,
            fSourceClientAreaOnly: false.into(),
            ..Default::default()
        };
        unsafe {
            let _ = DwmUpdateThumbnailProperties(th, &tp);
        }
        keep.insert(hk(t.win), th);
    }
    clear_thumbs();
    st.thumbs = keep;
    let Some(dc) = ui::gpu_begin(&mut st.s, wpx, hpx, k) else { return };
    let rt: ID2D1RenderTarget = dc.cast().unwrap();
    for (ti, t) in st.tiles.iter().enumerate() {
        let (odx, ody, oa) = desl[ti];
        for (ii, id) in t.apps.iter().enumerate() {
            if !st.icons.contains_key(id) {
                if let Some(a) = apps::list().iter_mut().find(|a| a.id == *id) {
                    apps::ensure_icon(a, (ICON * 2.0 * k).round() as i32);
                    if let Some(b) = ui::bitmap(&rt, a.iw, a.ih, &a.icon) {
                        st.icons.insert(id.clone(), b);
                    }
                }
            }
            if let (Some(b), Some(ir)) = (st.icons.get(id), t.icon_rects.get(ii)) {
                let rr = rf(ir.left + odx, ir.top + ody, ir.right + odx, ir.bottom + ody);
                unsafe { dc.DrawBitmap(b, Some(&rr), oa.clamp(0.0, 1.0), D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None) };
            }
        }
    }
    ui::gpu_end(&mut st.s);
}

fn pinta() {
    let st = s();
    if st.strip.0.is_null() || !st.on {
        return;
    }
    if !st.raised {
        place_strip();
    }
    build_tiles();
    let k = sc().max(0.5);
    let mut wr = RECT::default();
    unsafe {
        let _ = GetWindowRect(st.strip, &mut wr);
    }
    let (wpx, hpx) = (wr.right - wr.left, wr.bottom - wr.top);
    let right = strip_on_right();

    if gpu_mode() && palco_gpu::available() {
        if st.animando {
            st.animando = false;
            ui::frame_clock(st.strip, WM_PALCO_FRAME, false);
        }
        clear_thumbs();
        ui::gpu_free(&mut st.s);
        ensure_tile_icons(k);

        let slide_off = if right {
            (1.0 - st.slide.value) * (STRIP_W + 28.0) * k
        } else {
            -(1.0 - st.slide.value) * (STRIP_W + 28.0) * k
        };
        let drag_idx = if st.dragging { st.drag_tile } else { None };
        let render_tiles: Vec<StripTileRender> = st
            .tiles
            .iter()
            .map(|t| {
                let anim = st.tile_anim.get(&t.key).copied().unwrap_or(TileAnim {
                    y: SmSpring::at(t.thumb.top, 20.0),
                    hover: SmSpring::at(0.0, 22.0),
                });
                let y_off = anim.y.value - t.thumb.top;
                let icons = t.apps.iter().filter_map(|id| st.icons.get(id).cloned()).collect();
                StripTileRender {
                    wins: t.wins.clone(),
                    thumb_rect: t.thumb,
                    y_offset: y_off,
                    hover_t: anim.hover.value,
                    icon_rects: t.icon_rects.clone(),
                    icons,
                    label: t.label.clone(),
                }
            })
            .collect();

        if palco_gpu::render_strip(st.strip, wpx, hpx, k, slide_off, right, &render_tiles, &st.flying_hwnds, drag_idx) {
            ensure_strip_clock();
            return;
        }
    }

    palco_gpu::free_strip_gpu();
    pinta_classic();
    ensure_strip_clock();
}

fn hit_tile(x: f32, y: f32) -> Option<usize> {
    s().tiles.iter().position(|t| {
        in_rect(&t.thumb, x, y) || in_rect(&t.icon, x, y)
    })
}

fn step_strip_springs() {
    let st = s();
    if !st.on || st.strip.0.is_null() {
        return;
    }
    let now = anim::now();
    let dt = ((now - st.last_frame_ms) / 1000.0).clamp(0.001, 0.05) as f32;
    st.last_frame_ms = now;
    st.slide.step(dt);
    for ta in st.tile_anim.values_mut() {
        ta.y.step(dt);
        ta.hover.step(dt);
    }
    if st.raised && st.slide.target <= 0.01 && st.slide.is_settled() {
        st.raised = false;
        unsafe {
            let _ = SetWindowPos(st.strip, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
        place_strip();
    }
    pinta();
}

fn strip_zone_covered() -> bool {
    let st = s();
    let wa = area_principal();
    let w_ = (STRIP_W * sc()).round() as i32;
    let zone = if strip_on_right() {
        RECT { left: wa.right - w_, top: wa.top, right: wa.right, bottom: wa.bottom }
    } else {
        RECT { left: wa.left, top: wa.top, right: wa.left + w_, bottom: wa.bottom }
    };
    for j in &st.jan {
        if !estacionada_(j.h) && no_palco(&j.key) {
            let fr = moldura(j.h);
            if intersect(&fr, &zone).is_some() {
                return true;
            }
        }
    }
    false
}

fn open_tile_context_menu(h: HWND, screen: POINT, tile_idx: usize) {
    let st = s();
    let Some(g) = st.grupos.get(st.tiles[tile_idx].grupo).cloned() else { return };
    let can_split_group = g.len() > 1;
    let can_split_stage = st.palco.len() > 1;
    let auto_hide = !show_recent_apps();
    let one_win = one_at_a_time();
    let win = st.tiles[tile_idx].win;
    let gi = st.tiles[tile_idx].grupo;

    let items = vec![
        MItem::new(tr_pick("Adicionar ao Palco Atual", "Add to Current Stage"), 1),
        MItem::new(tr_pick("Separar Grupo", "Split Group"), 2).disabled(!can_split_group),
        MItem::new(tr_pick("Separar Palco Atual", "Split Current Stage"), 3).disabled(!can_split_stage),
        MItem::sep(),
        MItem::new(tr_pick("Ocultar Apps Recentes Automaticamente", "Auto-Hide Recent Apps"), 4).checked(auto_hide),
        MItem::new(tr_pick("Mostrar Uma Janela por Vez", "Show Windows One at a Time"), 5).checked(one_win),
    ];

    match ctxmenu::show_items(h, screen, &items) {
        1 => {
            let mut prox = s().palco.clone();
            for a in g {
                if !no_palco(&a) {
                    prox.push(a);
                }
            }
            s().raised = false;
            troca_palco(prox, win, true);
        }
        2 => {
            if split_group_list(&mut s().grupos, gi) {
                pinta();
            }
        }
        3 => {
            let keep = dono_raiz(unsafe { GetForegroundWindow() });
            let keep_key = acha_jan(keep).map(|j| j.key).unwrap_or_default();
            let (mut palco, mut grupos) = (s().palco.clone(), s().grupos.clone());
            if split_stage_list(&mut palco, &mut grupos, &keep_key) {
                s().grupos = grupos;
                troca_palco(palco, keep, true);
            }
        }
        4 => {
            shell::set_setting("palco_recentes", if auto_hide { "1" } else { "0" });
            sync();
        }
        5 => {
            shell::set_setting("palco_janelas", if one_win { "todas" } else { "uma" });
            sync();
        }
        _ => {}
    }
}

unsafe extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    let st = s();
    let k = sc();
    match m {
        WM_SM_FRAME => {
            ui::frame_ack(h, WM_SM_FRAME);
            step_strip_springs();
            LRESULT(0)
        }
        WM_PALCO_FRAME => {
            ui::frame_ack(h, WM_PALCO_FRAME);
            pinta();
            LRESULT(0)
        }
        WM_TIMER => {
            match w_.0 {
                T_FRENTE => {
                    let _ = KillTimer(h, T_FRENTE);
                    assenta_frente();
                }
                T_LOGO => {
                    let _ = KillTimer(h, T_LOGO);
                    if !st.raised {
                        atualiza();
                    }
                }
                T_REFRESH => {
                    if !st.raised {
                        atualiza();
                    } else {
                        persegue();
                    }
                    if gpu_mode() && !palco_gpu::is_flying() && !st.dragging && !st.tiles.is_empty() {
                        let idx = st.refresh_cursor % st.tiles.len();
                        st.refresh_cursor = st.refresh_cursor.wrapping_add(1);
                        let wh = st.tiles[idx].win;
                        if !st.flying_hwnds.contains(&(wh.0 as isize)) && palco_gpu::capture_window(wh, true) {
                            pinta();
                        }
                    }
                }
                T_BORDA => {
                    let mut c = POINT::default();
                    let _ = GetCursorPos(&mut c);
                    let wa = area_principal();
                    let mut sr = RECT::default();
                    let _ = GetWindowRect(h, &mut sr);
                    let right = strip_on_right();
                    let btn_up = GetAsyncKeyState(VK_LBUTTON.0 as i32) >= 0;
                    let edge = if right {
                        c.x >= wa.right - 2
                    } else {
                        c.x <= wa.left + 2
                    } && c.y >= wa.top
                        && c.y < wa.bottom
                        && btn_up;
                    let pad = (16.0 * k).round() as i32;
                    let dentro = if right {
                        c.x >= sr.left - pad && c.x <= wa.right
                    } else {
                        c.x >= wa.left && c.x <= sr.right + pad
                    } && c.y >= sr.top
                        && c.y < sr.bottom;

                    let auto_hide = !show_recent_apps() || strip_zone_covered();
                    if auto_hide && !st.dragging {
                        if !st.raised && edge && !st.tiles.is_empty() && !tela_cheia_na_frente() {
                            st.raised = true;
                            if !gpu_mode() {
                                st.sobe_t0 = anim::now();
                                pinta();
                            }
                            let _ = SetWindowPos(h, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                            st.slide.set_target(1.0);
                            ensure_strip_clock();
                        } else if st.raised && !dentro && btn_up {
                            st.slide.set_target(0.0);
                            ensure_strip_clock();
                            if !gpu_mode() || anim::reduce_motion() {
                                st.raised = false;
                                let _ = SetWindowPos(h, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                                place_strip();
                            }
                        } else if !st.raised {
                            st.slide.set_target(0.0);
                            ensure_strip_clock();
                        }
                    } else {
                        if st.raised && !dentro && btn_up {
                            st.raised = false;
                            let _ = SetWindowPos(h, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                            place_strip();
                        }
                        if (st.slide.target - 1.0).abs() > 0.01 {
                            st.slide.set_target(1.0);
                            ensure_strip_clock();
                        }
                    }
                }
                T_FLY_GUARD => {
                    let _ = KillTimer(h, T_FLY_GUARD);
                    palco_gpu::finish_fly();
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_NCHITTEST => {
            if st.slide.value < 0.25 && !st.raised {
                return LRESULT(HTTRANSPARENT as isize);
            }
            let mut p = POINT { x: get_x_lparam(l), y: get_y_lparam(l) };
            let _ = ScreenToClient(h, &mut p);
            LRESULT(if hit_tile(p.x as f32 / k, p.y as f32 / k).is_some() { HTCLIENT as isize } else { HTTRANSPARENT as isize })
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_LBUTTONDOWN => {
            let x = get_x_lparam(l) as f32 / k;
            let y = get_y_lparam(l) as f32 / k;
            if let Some(i) = hit_tile(x, y) {
                let mut sp = POINT { x: get_x_lparam(l), y: get_y_lparam(l) };
                let _ = ClientToScreen(h, &mut sp);
                st.drag_tile = Some(i);
                st.dragging = false;
                st.drag_start = sp;
                st.drag_last_over = false;
                let _ = SetCapture(h);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if let Some(ti) = st.drag_tile {
                if GetCapture() == h {
                    let mut sp = POINT { x: get_x_lparam(l), y: get_y_lparam(l) };
                    let _ = ClientToScreen(h, &mut sp);
                    let dx = (sp.x - st.drag_start.x) as f32;
                    let dy = (sp.y - st.drag_start.y) as f32;
                    if !st.dragging && (dx * dx + dy * dy).sqrt() > 8.0 * k {
                        st.dragging = true;
                        if let Some(t) = st.tiles.get(ti) {
                            let _ = palco_gpu::capture_window(t.win, false);
                        }
                        pinta();
                    }
                    if st.dragging {
                        if let Some(t) = st.tiles.get(ti) {
                            let wa = area_principal();
                            let w_px = (STRIP_W * k).round() as i32;
                            let over_stage = if strip_on_right() {
                                sp.x < wa.right - w_px
                            } else {
                                sp.x > wa.left + w_px
                            };
                            st.drag_last_over = over_stage;
                            let mon = mon_info(principal()).rcMonitor;
                            let bw = (t.thumb.right - t.thumb.left) * 1.15;
                            let bh = (t.thumb.bottom - t.thumb.top) * 1.15;
                            let yaw = if over_stage { 0.0 } else { (if strip_on_right() { -12.0 } else { 12.0f32 }).to_radians() };
                            let _ = palco_gpu::update_drag_overlay(mon, k, t.win, sp.x as f32, sp.y as f32, bw, bh, yaw, over_stage);
                        }
                    }
                    return LRESULT(0);
                }
            }
            let i = hit_tile(get_x_lparam(l) as f32 / k, get_y_lparam(l) as f32 / k);
            if i != st.hover {
                st.hover = i;
                for (idx, t) in st.tiles.iter().enumerate() {
                    if let Some(ta) = st.tile_anim.get_mut(&t.key) {
                        ta.hover.set_target(if Some(idx) == i { 1.0 } else { 0.0 });
                    }
                }
                pinta();
            }
            let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut t);
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if st.hover.take().is_some() {
                for ta in st.tile_anim.values_mut() {
                    ta.hover.set_target(0.0);
                }
                pinta();
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let was_dragging = st.dragging;
            let drag_ti = st.drag_tile.take();
            let over_stage = st.drag_last_over;
            st.dragging = false;
            st.drag_last_over = false;
            if GetCapture() == h {
                let _ = ReleaseCapture();
            }
            palco_gpu::end_drag_overlay();

            if was_dragging {
                if let Some(ti) = drag_ti {
                    if over_stage {
                        if let Some(t) = st.tiles.get(ti).cloned() {
                            if let Some(g) = st.grupos.get(t.grupo).cloned() {
                                let mut prox = st.palco.clone();
                                for a in g {
                                    if !no_palco(&a) {
                                        prox.push(a);
                                    }
                                }
                                st.raised = false;
                                troca_palco(prox, t.win, true);
                                return LRESULT(0);
                            }
                        }
                    }
                }
                pinta();
                return LRESULT(0);
            }

            let Some(i) = hit_tile(get_x_lparam(l) as f32 / k, get_y_lparam(l) as f32 / k) else { return LRESULT(0) };
            let Some(g) = st.grupos.get(st.tiles[i].grupo).cloned() else { return LRESULT(0) };
            let mut prox = g.clone();
            if w_.0 & 0x0004 != 0 {
                prox = st.palco.clone();
                for a in g {
                    if !no_palco(&a) {
                        prox.push(a);
                    }
                }
            }
            st.raised = false;
            let win = st.tiles[i].win;
            troca_palco(prox, win, true);
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let x = get_x_lparam(l) as f32 / k;
            let y = get_y_lparam(l) as f32 / k;
            if let Some(i) = hit_tile(x, y) {
                let mut sp = POINT { x: get_x_lparam(l), y: get_y_lparam(l) };
                let _ = ClientToScreen(h, &mut sp);
                open_tile_context_menu(h, sp, i);
            }
            LRESULT(0)
        }
        WM_DPICHANGED | WM_DISPLAYCHANGE => {
            atualiza();
            LRESULT(0)
        }
        _ => DefWindowProcW(h, m, w_, l),
    }
}
fn turn_on() {
    let st = s();
    if st.on {
        return;
    }
    unsafe {
        let hi = shell::inst();
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hi, lpszClassName: w!("ShellOrganizador"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() });
        st.strip = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP, w!("ShellOrganizador"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
    }
    if st.strip.0.is_null() {
        return;
    }
    st.s.hwnd = st.strip;
    apps::ours().push(st.strip);
    st.on = true;
    st.palco.clear();
    st.grupos.clear();
    st.recentes.clear();
    st.acima.clear();
    st.vista.clear();
    st.tile_anim.clear();
    st.flying_hwnds.clear();
    st.pending_bring = None;
    st.raised = false;
    st.clock_on = false;
    st.last_recentes = show_recent_apps();
    st.last_uma = one_at_a_time();
    st.last_visual = gpu_mode();
    st.last_right = strip_on_right();
    st.last_mesa_ic = shell::setting("palco_mesa_icones", "1") != "0";
    st.slide.snap(if st.last_recentes { 1.0 } else { 0.0 });

    lista();
    if let Some(j) = acha_jan(dono_raiz(unsafe { GetForegroundWindow() })) {
        s().palco = vec![j.key];
    }
    let st = s();
    st.trocou_em = 0;
    for v in st.vista.values_mut() {
        *v = 0;
    }
    unsafe {
        st.hook_frente = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(na_frente), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        st.hook_obj = SetWinEventHook(EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, None, Some(no_objeto), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        SetTimer(st.strip, T_REFRESH, 650, None);
        SetTimer(st.strip, T_BORDA, 33, None);
    }
    log!("organizador: ligado (macOS 1:1 GPU + estacionamento)");
    mesa::settings_changed();
    atualiza();
}
fn turn_off() {
    let st = s();
    if !st.on {
        return;
    }
    st.on = false;
    if st.clock_on && !st.strip.0.is_null() {
        ui::frame_clock(st.strip, WM_SM_FRAME, false);
        st.clock_on = false;
    }
    if st.animando && !st.strip.0.is_null() {
        ui::frame_clock(st.strip, WM_PALCO_FRAME, false);
    }
    st.animando = false;
    st.mov.clear();
    st.sobe_t0 = 0.0;
    palco_gpu::free_all();
    unsafe {
        if !st.hook_frente.is_invalid() {
            let _ = UnhookWinEvent(st.hook_frente);
            st.hook_frente = HWINEVENTHOOK::default();
        }
        if !st.hook_obj.is_invalid() {
            let _ = UnhookWinEvent(st.hook_obj);
            st.hook_obj = HWINEVENTHOOK::default();
        }
    }
    clear_thumbs();
    st.icons.clear();
    ui::gpu_free(&mut st.s);
    if !st.strip.0.is_null() {
        let sp = st.strip;
        apps::ours().retain(|&h| h != sp);
        unsafe {
            let _ = DestroyWindow(sp);
        }
        st.strip = HWND::default();
    }
    let n = st.vagas.len();
    traz_todas();
    let st = s();
    st.palco.clear();
    st.grupos.clear();
    st.recentes.clear();
    st.tiles.clear();
    st.jan.clear();
    st.tile_anim.clear();
    st.flying_hwnds.clear();
    st.pending_bring = None;
    log!("organizador: desligado ({n} janelas de volta)");
    mesa::settings_changed();
}
/// Organizador Visual ligado
pub fn on() -> bool {
    s().on
}
pub fn sync() {
    if shell::setting("organizador", "0") == "1" {
        if !s().on {
            turn_on();
            return;
        }
        let st = s();
        let rec = show_recent_apps();
        let uma = one_at_a_time();
        let vis = gpu_mode();
        let right = strip_on_right();
        let mic = shell::setting("palco_mesa_icones", "1") != "0";

        if uma != st.last_uma {
            st.last_uma = uma;
            lista();
            let fg_key = acha_jan(dono_raiz(unsafe { GetForegroundWindow() })).map(|j| j.key);
            if let Some(fk) = fg_key {
                st.palco = vec![fk];
            } else {
                st.palco.clear();
            }
            st.grupos.clear();
            st.recentes.clear();
            faixa_com(&apps_presentes());
        }
        if right != st.last_right {
            st.last_right = right;
            place_strip();
        }
        if rec != st.last_recentes {
            st.last_recentes = rec;
            st.slide.set_target(if rec { 1.0 } else { 0.0 });
            ensure_strip_clock();
        }
        if vis != st.last_visual {
            st.last_visual = vis;
        }
        if mic != st.last_mesa_ic {
            st.last_mesa_ic = mic;
            mesa::settings_changed();
        }
        pinta();
    } else {
        turn_off();
    }
}
pub fn toggle() {
    shell::set_setting("organizador", if s().on { "0" } else { "1" });
    sync();
}
pub fn stop() {
    turn_off();
}
pub fn estacionada(h: HWND) -> bool {
    estacionada_(h)
}
/// o Shell abrindo: as janelas que uma execução anterior deixou estacionadas (o Shell caiu) voltam para casa, pelo
/// diário. Só as que ainda estão na vaga ou fora da tela (o app pode tê-las trazido sozinho)
pub fn recupera() {
    let f = diario();
    let Ok(t) = std::fs::read_to_string(&f) else { return };
    let mut n = 0;
    for l in t.lines() {
        let v: Vec<i64> = l.split_whitespace().filter_map(|x| x.parse().ok()).collect();
        if v.len() != 5 {
            continue;
        }
        let h = hw(v[0] as isize);
        if !unsafe { IsWindow(h).as_bool() } {
            continue;
        }
        let r = onde(h);
        if (r.left != v[3] as i32 || r.top != v[4] as i32) && !quase_fora(&r) {
            continue;
        }
        let casa = na_mesa(RECT { left: v[1] as i32, top: v[2] as i32, right: v[1] as i32 + (r.right - r.left), bottom: v[2] as i32 + (r.bottom - r.top) });
        por(h, POINT { x: casa.left, y: casa.top }, VOLTAR);
        unsafe {
            let _ = RedrawWindow(h, None, None, RDW_INVALIDATE | RDW_ERASE | RDW_FRAME | RDW_ALLCHILDREN);
        }
        n += 1;
    }
    let _ = std::fs::remove_file(&f);
    if n > 0 {
        log!("organizador: {n} janelas estacionadas por uma execução anterior voltaram para a tela");
    }
}

#[cfg(test)]
mod palco_tests {
    use super::*;

    #[test]
    fn adaptive_strip_layout_fits_small_and_tall_screens() {
        let small = compute_tile_rects(6, 768.0, false);
        assert_eq!(small.len(), 6);
        assert!(small[0].0.top >= 19.0);
        assert!(small[5].0.bottom <= 749.0);
        assert!((small[0].0.left - 22.0).abs() < 0.01);

        let tall = compute_tile_rects(6, 1440.0, true);
        assert_eq!(tall.len(), 6);
        assert!((tall[0].0.right - (STRIP_W - 22.0)).abs() < 0.01);
        assert!((tall[0].1 - 1.0).abs() < 0.01);
    }

    #[test]
    fn window_key_all_at_once_vs_one_at_a_time_and_split() {
        let h1 = HWND(0x1234 as *mut _);
        let h2 = HWND(0x5678 as *mut _);
        assert_eq!(window_key("C:\\APP.EXE", h1, false), "C:\\APP.EXE");
        assert_eq!(window_key("C:\\APP.EXE", h1, false), window_key("C:\\APP.EXE", h2, false));
        assert_ne!(window_key("C:\\APP.EXE", h1, true), window_key("C:\\APP.EXE", h2, true));

        let mut grupos = vec![vec!["A".into(), "B".into(), "C".into()]];
        assert!(split_group_list(&mut grupos, 0));
        assert_eq!(grupos, vec![vec!["A".to_string()], vec!["B".to_string()], vec!["C".to_string()]]);

        let mut palco = vec!["X".into(), "Y".into()];
        let mut g2 = vec![vec!["Z".into()]];
        assert!(split_stage_list(&mut palco, &mut g2, "Y"));
        assert_eq!(palco, vec!["Y".to_string()]);
        assert_eq!(g2, vec![vec!["X".to_string()], vec!["Z".to_string()]]);
    }

    #[test]
    fn classic_mode_is_default_and_slide_direction_follows_strip_side() {
        assert!(!parse_gpu_mode("classico"));
        assert!(!parse_gpu_mode(""));
        assert!(parse_gpu_mode("macos"));
        assert_eq!(classic_slide_dir(false), 1.0);
        assert_eq!(classic_slide_dir(true), -1.0);
    }
}
