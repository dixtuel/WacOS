//! palco.cpp: o Organizador Visual (Stage Manager do Mac). Ligado (organizador=1): só o app da frente fica no palco; os
//! outros vão para uma faixa à esquerda, com a miniatura ao vivo da janela e o ícone do app, agrupados por app.
//! O motor é o porte do stage-manager-for-windows de e1roy (licença MIT, Copyright (c) 2026 Renkai: o texto inteiro está
//! em THIRD-PARTY-NOTICES.md): as janelas que saem do palco são ESTACIONADAS logo fora da área de trabalho (só movidas),
//! não minimizadas; cada mudança vai para um diário (palco-estacionadas.txt) para voltar depois de uma queda; os diálogos
//! andam junto com a dona; a que o app trouxe de volta sozinho é estacionada de novo; a que não chega em casa é mandada
//! de novo e, por fim, encaixada na tela. O modelo (palco, grupos da faixa, de onde o app veio, recentes) segue o
//! stage.go dele. Só o monitor principal; sem as animações de voo, o arrastar de cartões e a visão geral.
//! Animação da faixa (pedido no Discord, 04/12/2026: "aparece do lado de forma seca"): cartão novo entra deslizando da
//! esquerda com fade, os cartões que mudam de lugar andam até o novo com mola, e a faixa trazida pela borda esquerda
//! (por cima das janelas) desliza para dentro. Tudo no ritmo da tela (ui::frame_clock); Reduzir Movimento corta seco.
#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap, HashSet};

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

use crate::{anim, apps, log, mesa, shell, ui};

/// quadro da animação da faixa (ui::frame_clock)
const WM_PALCO_FRAME: u32 = WM_APP + 61;
/// quanto o cartão novo vem de fora, e a faixa trazida pela borda (pt)
const ENTRA_DX: f32 = 46.0;
const SOBE_DX: f32 = 120.0;
/// duração da entrada (fade + deslize) e da subida da faixa pela borda
const ENTRA_MS: f64 = 320.0;
const SOBE_MS: f64 = 260.0;

const T_FRENTE: usize = 1;
const T_REFRESH: usize = 2;
const T_BORDA: usize = 3;
const T_LOGO: usize = 4;
const STRIP_W: f32 = 190.0;
const THUMB_W: f32 = 138.0;
const THUMB_H: f32 = 92.0;
const ICON: f32 = 30.0;
const GAP: f32 = 26.0;
const LEFT: f32 = 10.0;
const MAX_TILES: usize = 6;
/// depois de uma troca, o palco não é "podado" nem estaciona nada (stage.SettleTime)
const ASSENTAR_MS: u32 = 1000;
/// janela vista há pouco não é estacionada (ela pode estar abrindo para virar a da frente)
const NOVA_MS: u32 = 1500;
/// closeGrace: fechou uma janela do palco, a frente vai para a outra janela dele
const FECHOU_MS: u32 = 1000;
const FOLGA: i32 = 160;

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
        Some(Jan { h, pid, app: app_de(h, &cls, pid), r })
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
    win: HWND,
    apps: Vec<String>,
    thumb: RectF,
    icon: RectF,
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
    /// animação de cada cartão, pela janela dele: (y de onde sai, y para onde vai, início em ms, é novo)
    mov: HashMap<isize, (f32, f32, f64, bool)>,
    /// início da subida da faixa pela borda esquerda (0 = parada)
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
        mov: HashMap::new(),
        sobe_t0: 0.0,
        animando: false,
    })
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
        if !v.contains(&j.app) {
            v.push(j.app.clone());
        }
    }
    v
}
/// leva `prox` ao palco: estaciona as do que sai, traz as do que entra, e a `foco` vai para a frente (se ativar)
fn troca_palco(prox: Vec<String>, mut foco: HWND, ativar: bool) {
    if s().ocupado {
        return;
    }
    s().ocupado = true;
    lista();
    let vem = |a: &str| prox.iter().any(|p| p == a);
    let (mut saem, mut entram) = (Vec::new(), Vec::new());
    for j in &s().jan {
        if vem(&j.app) {
            if estacionada_(j.h) {
                entram.push(j.h);
            }
        } else if !estacionada_(j.h) {
            saem.push(j.h);
        }
    }
    if ativar && foco.0.is_null() {
        if let Some(j) = s().jan.iter().find(|j| vem(&j.app)) {
            foco = j.h;
        }
    }
    // a que vai para a frente vem primeiro (as outras na ordem em que estavam)
    if let Some(i) = entram.iter().position(|&h| h == foco) {
        entram[..=i].rotate_right(1);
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
    let nomes: Vec<String> = prox.iter().map(|a| s().jan.iter().find(|j| j.app == *a).and_then(|j| apps::of_window(j.h)).map(|ap| ap.name.clone()).unwrap_or_else(|| a.clone())).collect();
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
        // voltou sozinha: se o app não está no palco, estaciona de novo
        if let Some(j) = acha_jan(h) {
            if h != unsafe { GetForegroundWindow() } && !no_palco(&j.app) {
                estaciona(h);
            }
        }
    }
    let now = agora();
    let visiveis: HashSet<String> = s().jan.iter().filter(|j| !estacionada_(j.h)).map(|j| j.app.clone()).collect();
    // o app do palco fechou (ou foi minimizado): sai, e o anterior volta (refill)
    if !assentando() {
        let foram: Vec<String> = s().palco.iter().filter(|a| !visiveis.contains(*a)).cloned().collect();
        for a in &foram {
            sai(a);
        }
        if !foram.is_empty() && s().palco.is_empty() {
            let fg = dono_raiz(unsafe { GetForegroundWindow() });
            if acha_jan(fg).is_none_or(|j| estacionada_(j.h)) {
                // a frente não ficou com outra janela deste monitor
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
            if !no_palco(&j.app) && !estacionada_(j.h) && j.h != fg && now.wrapping_sub(vista) > NOVA_MS {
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
        // ainda não é janela de app (abrindo): tenta mais algumas vezes
        st.fg_tentativas += 1;
        if st.fg_tentativas < 6 && unsafe { IsWindow(h).as_bool() } {
            unsafe { SetTimer(st.strip, T_FRENTE, 70, None) };
        } else {
            st.fg_pendente = HWND::default();
        }
        return;
    };
    st.fg_pendente = HWND::default();
    if no_palco(&j.app) {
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
            if let Some(o) = st.jan.iter().find(|o| o.h != fh && !estacionada_(o.h) && no_palco(&o.app)) {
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
    troca_palco(grupo_completo(&j.app), j.h, false);
}
unsafe extern "system" fn na_frente(_: HWINEVENTHOOK, _: u32, h: HWND, obj: i32, _: i32, _: u32, _: u32) {
    let st = s();
    if !st.on || st.strip.0.is_null() || obj != OBJID_WINDOW.0 || h.0.is_null() {
        return;
    }
    if mesa::is_desk_window(h) || apps::is_shell_window(h) {
        return; // a mesa e as janelas do WacOS não mudam o palco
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
        // noteClosed
        if let Some(j) = acha_jan(h) {
            if !estacionada_(h) && no_palco(&j.app) {
                st.fechou = Some((h, agora()));
            }
        }
    } else if GetAncestor(h, GA_ROOT) != h {
        return;
    }
    SetTimer(st.strip, T_LOGO, 120, None); // refreshSoon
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
/// logo acima da mesa: abaixo de todas as janelas dos apps
fn place_strip() {
    let st = s();
    let wa = area_principal();
    let w_ = (STRIP_W * sc()).round() as i32;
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
        // Issue #141 (a faixa piscava com o Organizador ligado): a atualização roda a cada 1,5 s e a cada evento de janela,
        // e cada chamada reposicionava e reordenava a faixa mesmo parada no lugar certo: o DWM recompunha a pilha e a faixa
        // (e as miniaturas) piscavam. Só mexe quando o retângulo, a visibilidade ou a ordem de fato mudaram.
        let mut cur = RECT::default();
        let _ = GetWindowRect(st.strip, &mut cur);
        let mesmo_ret = cur.left == wa.left && cur.top == wa.top && cur.right - cur.left == w_ && cur.bottom - cur.top == wa.bottom - wa.top;
        let ordem_ok = after.0.is_null() || GetWindow(st.strip, GW_HWNDPREV).unwrap_or_default() == after;
        if mesmo_ret && ordem_ok && IsWindowVisible(st.strip).as_bool() {
            return;
        }
        let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW | if after.0.is_null() { SWP_NOZORDER } else { SET_WINDOW_POS_FLAGS(0) };
        let _ = SetWindowPos(st.strip, if after.0.is_null() { HWND_BOTTOM } else { after }, wa.left, wa.top, w_, wa.bottom - wa.top, flags);
    }
}
fn pinta() {
    let st = s();
    if st.strip.0.is_null() || !st.on {
        return;
    }
    let k = sc();
    let mut wr = RECT::default();
    unsafe {
        let _ = GetWindowRect(st.strip, &mut wr);
    }
    let (wpx, hpx) = (wr.right - wr.left, wr.bottom - wr.top);
    st.tiles.clear();
    for gi in 0..st.grupos.len() {
        if st.tiles.len() >= MAX_TILES {
            break;
        }
        let mut t = Tile { grupo: gi, win: HWND::default(), apps: Vec::new(), thumb: rf(0.0, 0.0, 0.0, 0.0), icon: rf(0.0, 0.0, 0.0, 0.0) };
        for a in &st.grupos[gi] {
            // a janela mais à frente de cada app do cartão
            if let Some(j) = st.jan.iter().find(|j| j.app == *a) {
                if t.win.0.is_null() {
                    t.win = j.h;
                }
                if let Some(ap) = apps::of_window(j.h) {
                    if !t.apps.contains(&ap.id) {
                        t.apps.push(ap.id.clone());
                    }
                }
            }
        }
        if !t.win.0.is_null() {
            st.tiles.push(t);
        }
    }
    let hh = hpx as f32 / k;
    let n = st.tiles.len() as f32;
    let total = n * THUMB_H + if n > 0.0 { (n - 1.0) * GAP } else { 0.0 };
    let mut y = 16.0f32.max((hh - total) / 2.0);
    for t in st.tiles.iter_mut() {
        t.thumb = rf(LEFT + 22.0, y, LEFT + 22.0 + THUMB_W, y + THUMB_H);
        t.icon = rf(LEFT, y + THUMB_H - ICON + 8.0, LEFT + ICON, y + THUMB_H + 8.0);
        y += THUMB_H + GAP;
    }
    // animação: cada cartão desenhado deslocado (dx, dy) e com opacidade `a`; o lugar final (t.thumb) fica para o clique
    let agora_ms = anim::now();
    let reduz = anim::reduce_motion();
    let mut mov: HashMap<isize, (f32, f32, f64, bool)> = HashMap::new();
    let mut desl: Vec<(f32, f32, f32)> = Vec::with_capacity(st.tiles.len());
    let mut vivo = false;
    // a faixa trazida pela borda esquerda entra deslizando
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
    for t in st.tiles.iter() {
        let alvo = t.thumb.top;
        let rec = match st.mov.get(&hk(t.win)) {
            None => (alvo, alvo, agora_ms, true), // cartão novo: entra deslizando da esquerda
            Some(&(de, para, t0, nova)) if (para - alvo).abs() > 0.5 => {
                // mudou de lugar no meio do caminho: parte de onde está agora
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
            let (dx, a) = if rec.3 { (-ENTRA_DX * (1.0 - pe), pe) } else { (0.0, 1.0) };
            if p < 0.999 || (rec.3 && el < ENTRA_MS) {
                vivo = true;
            }
            (dx, dy, a)
        };
        desl.push((dx - SOBE_DX * (1.0 - sobe), dy, a * sobe));
        mov.insert(hk(t.win), rec);
    }
    st.mov = mov;
    if vivo != st.animando {
        st.animando = vivo;
        ui::frame_clock(st.strip, WM_PALCO_FRAME, vivo);
    }
    // miniaturas ao vivo (a janela estacionada continua viva fora da tela; o DWM desenha por cima da faixa)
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
        // os ícones dos apps do cartão, um ao lado do outro no canto de baixo
        let (odx, ody, oa) = desl[ti];
        let mut dx = odx;
        for id in &t.apps {
            if !st.icons.contains_key(id) {
                if let Some(a) = apps::list().iter_mut().find(|a| a.id == *id) {
                    apps::ensure_icon(a, (ICON * 2.0 * k).round() as i32);
                    if let Some(b) = ui::bitmap(&rt, a.iw, a.ih, &a.icon) {
                        st.icons.insert(id.clone(), b);
                    }
                }
            }
            if let Some(b) = st.icons.get(id) {
                unsafe { dc.DrawBitmap(b, Some(&rf(t.icon.left + dx, t.icon.top + ody, t.icon.right + dx, t.icon.bottom + ody)), oa.clamp(0.0, 1.0), D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None) };
            }
            dx += ICON * 0.7;
        }
    }
    ui::gpu_end(&mut st.s);
    if !st.raised {
        place_strip();
    }
}
fn hit_tile(x: f32, y: f32) -> Option<usize> {
    s().tiles.iter().position(|t| in_rect(&t.thumb, x, y) || (x >= t.icon.left && x < t.icon.right + ICON && y >= t.icon.top && y < t.icon.bottom))
}
unsafe extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    let st = s();
    let k = sc();
    match m {
        WM_PALCO_FRAME => {
            ui::frame_ack(h, WM_PALCO_FRAME);
            pinta(); // desliga o relógio sozinho quando nada mais anda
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
                }
                T_BORDA => {
                    // janela grande por cima da faixa: o mouse na borda esquerda traz a faixa (como no Mac)
                    let mut c = POINT::default();
                    let _ = GetCursorPos(&mut c);
                    let wa = area_principal();
                    let mut sr = RECT::default();
                    let _ = GetWindowRect(h, &mut sr);
                    let edge = c.x <= wa.left + 1 && c.y >= wa.top && c.y < wa.bottom && GetAsyncKeyState(VK_LBUTTON.0 as i32) >= 0;
                    let dentro = c.x >= sr.left && c.x < sr.right && c.y >= sr.top && c.y < sr.bottom;
                    if !st.raised && edge && !st.tiles.is_empty() && !tela_cheia_na_frente() {
                        st.raised = true;
                        // a faixa desliza para dentro (antes ela só pulava para a frente)
                        st.sobe_t0 = anim::now();
                        pinta();
                        let _ = SetWindowPos(h, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                    } else if st.raised && !dentro {
                        st.raised = false;
                        let _ = SetWindowPos(h, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                        place_strip();
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_NCHITTEST => {
            let mut p = POINT { x: get_x_lparam(l), y: get_y_lparam(l) };
            let _ = ScreenToClient(h, &mut p);
            LRESULT(if hit_tile(p.x as f32 / k, p.y as f32 / k).is_some() { HTCLIENT as isize } else { HTTRANSPARENT as isize })
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => {
            let i = hit_tile(get_x_lparam(l) as f32 / k, get_y_lparam(l) as f32 / k);
            if i != st.hover {
                st.hover = i;
                pinta();
            }
            let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut t);
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if st.hover.take().is_some() {
                pinta();
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            // o cartão vai para o palco; com Shift, entra junto com o que já está (dois apps lado a lado)
            let Some(i) = hit_tile(get_x_lparam(l) as f32 / k, get_y_lparam(l) as f32 / k) else { return LRESULT(0) };
            let Some(g) = st.grupos.get(st.tiles[i].grupo).cloned() else { return LRESULT(0) };
            let mut prox = g.clone();
            if w_.0 & 0x0004 != 0 {
                // MK_SHIFT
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
    st.raised = false;
    // o palco começa com o app da frente (Init); os outros vão para a faixa no primeiro refresh
    lista();
    if let Some(j) = acha_jan(dono_raiz(unsafe { GetForegroundWindow() })) {
        s().palco = vec![j.app];
    }
    let st = s();
    st.trocou_em = 0;
    for v in st.vista.values_mut() {
        *v = 0; // as que já estavam abertas podem ir para a faixa já
    }
    unsafe {
        st.hook_frente = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(na_frente), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        st.hook_obj = SetWinEventHook(EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, None, Some(no_objeto), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        SetTimer(st.strip, T_REFRESH, 1500, None);
        SetTimer(st.strip, T_BORDA, 100, None);
    }
    log!("organizador: ligado (motor do stage-manager-for-windows: janelas estacionadas fora da tela)");
    atualiza();
}
fn turn_off() {
    let st = s();
    if !st.on {
        return;
    }
    st.on = false;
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
    if st.animando {
        ui::frame_clock(st.strip, WM_PALCO_FRAME, false);
    }
    st.animando = false;
    st.mov.clear();
    st.sobe_t0 = 0.0;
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
    traz_todas(); // todas as estacionadas em casa, atrás da da frente
    let st = s();
    st.palco.clear();
    st.grupos.clear();
    st.recentes.clear();
    st.tiles.clear();
    st.jan.clear();
    log!("organizador: desligado ({n} janelas de volta)");
}
/// Organizador Visual ligado
pub fn on() -> bool {
    s().on
}
pub fn sync() {
    if shell::setting("organizador", "0") == "1" {
        turn_on();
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
