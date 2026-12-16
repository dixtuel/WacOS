//! missioncontrol.cpp: as janelas da mesa atual espalhadas sem se sobrepor (miniaturas vivas do DWM, perto de onde já
//! estavam), a barra de Mesas no topo e o Dock por cima, como no macOS Sequoia. As Mesas são as áreas de trabalho
//! virtuais do Windows (trocar e criar com Win+Ctrl+setas/D).
//! Abrir e fechar são feitos pelo compositor (DirectComposition): o papel de parede e o escurecer são camadas paradas, e
//! as janelas viram fotos (fotojanela.rs) que a mola leva sozinha, na placa de vídeo, sem quadros do Shell. Quando
//! assentam, as fotos dão lugar às miniaturas vivas do DWM. Ajuste: mc_motor=composicao (padrão) ou antigo.
//! Modo foto: --painel=missioncontrol[:aberta] (o fundo e a barra de Mesas; sem janelas, para não fotografar as do
//! usuário).
#![allow(dead_code)]

use std::collections::HashMap;
use std::sync::Mutex;

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::Common::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectComposition::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Dxgi::Common::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::Registry::*;
use comum::windows::Win32::System::Threading::*;
use comum::windows::Win32::UI::HiDpi::GetDpiForWindow;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::Shell::{IVirtualDesktopManager, VirtualDesktopManager};
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::{anim, apps, dock, espacos, fotojanela, liquid, log, mesa, mesas, shell, ui};

const WM_MC_FRAME: u32 = WM_APP + 60;
const ANIM_MS: f32 = 300.0;
/// mola suave do Mac (sem quique) para as janelas e a barra
const RESPONSE: f32 = 0.40;
const DAMPING: f32 = 0.92;
/// teclas injetadas pelo shell (o gancho deixa passar)
const KEY_MARK: usize = 0x53484C4C;
const FLY_MS: f64 = 380.0;
const T_COMP: usize = 7;
const T_XCHECK: usize = 8;
const T_DESK_SNAP: usize = 9;
const T_WS_SETTLE: usize = 10;
const X_D: f32 = 36.0;
const WM_MOUSELEAVE_: u32 = 0x02A3;

#[derive(Clone, Default)]
struct Win {
    h: HWND,
    /// PR #355: minimizada ou noutra Mesa (sem miniatura viva): um cartão com o título
    placeholder: bool,
    th: isize,
    /// miniatura dentro da Mesa atual, na barra aberta
    mini: isize,
    /// onde a janela está na tela (px, sem a borda invisível)
    frame: RECT,
    /// parte da janela mostrada (sem a borda invisível)
    src: RECT,
    from: RectF,
    to: RectF,
    title: String,
    // compositor: a foto da janela
    snap: Option<IDCompositionSurface>,
    sv: Option<IDCompositionVisual>,
    ss: Option<IDCompositionScaleTransform>,
    sw: u32,
    sh: u32,
}
struct Fly {
    th: isize,
    src: RECT,
    from: RectF,
    to: RectF,
    t0: f64,
}
#[derive(Clone, Default)]
struct DeskInfo {
    id: GUID,
    raw_id: [u8; 16],
    name: String,
    wall_path: String,
    wall_key: String,
}
#[derive(Clone, Default)]
struct DeskWin {
    h: HWND,
    desk_idx: usize,
    frame: RECT,
    src: RECT,
    title: String,
    bmp: Option<ID2D1Bitmap>,
    snap_tried: bool,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum DropTarget {
    #[default]
    None,
    Desk(usize),
    NewDesk,
}
#[derive(Default)]
struct S {
    wnd: HWND,
    s: ui::GpuSurface,
    open: bool,
    closing: bool,
    closing_for_switch: bool,
    /// início da animação atual (abrir, barra crescer, fechar), em ms de anim::now
    anim_at: f64,
    /// quando abriu (o fundo escurece junto)
    open_at: f64,
    dur_ms: f32,
    wins: Vec<Win>,
    desk_wins: Vec<DeskWin>,
    desk_win_bmp_cache: Vec<((isize, i32, i32), std::time::Instant, ID2D1Bitmap)>,
    hover: i32,
    hover_desk_win: Option<usize>,
    /// janela escolhida para receber o foco durante a saída
    pick: HWND,
    wall: Option<ID2D1Bitmap>,
    wall_bmp_key: String,
    /// papéis de parede individuais das miniaturas das Mesas (lidos em thread)
    desk_walls: HashMap<String, ID2D1Bitmap>,
    mon: RECT,
    /// 0 = barra fina (só nomes), 1 = aberta (miniaturas)
    bar_from: f32,
    bar_to: f32,
    tf_desk: Option<IDWriteTextFormat>,
    tf_title: Option<IDWriteTextFormat>,
    // arrastar uma janela até uma Mesa da faixa de cima (ou de outra Mesa até a atual) leva a janela para lá
    drag: i32,
    drag_desk_win: Option<usize>,
    dragging: bool,
    drag_start: Ponto,
    drag_pos: Ponto,
    drag_grab: Ponto,
    drag_base: RectF,
    drop_target: DropTarget,
    fly: Vec<Fly>,
    desks: Vec<DeskInfo>,
    cur: usize,
    /// Exposé do app: só as janelas deste app (vazio = Mission Control)
    app_id: String,
    app_name: String,
    app_next: bool,
    hover_desk: i32,
    hover_x: bool,
    x_wnd: HWND,
    x_for: HWND,
    x_pending: HWND,
    x_hot: bool,
    // compositor
    cd: Option<IDCompositionDevice>,
    ct: Option<IDCompositionTarget>,
    croot: Option<IDCompositionVisual>,
    cblack: Option<IDCompositionVisual>,
    cwall: Option<IDCompositionVisual>,
    cwins: Option<IDCompositionVisual>,
    wall_fx: Option<IDCompositionEffectGroup>,
    bar_fx: Option<IDCompositionEffectGroup>,
    black_sc: Option<IDCompositionScaleTransform>,
    wall_surf: Option<IDCompositionSurface>,
    wall_key: String,
    comp: bool,
    /// as fotos estão andando (miniaturas vivas escondidas)
    comp_anim: bool,
    live_hs: Vec<HWND>,
    live: Option<fotojanela::Live>,
    /// modo foto: a escala vem da foto
    foto_k: f32,
    scrub_active: bool,
    scrub_raw: f32,
    scrub_p: f32,
    scrub_vel: f32,
    scrub_settle_target: Option<f32>,
    scrub_last_ms: f64,
    vdm: Option<IVirtualDesktopManager>,
    gpu_gen: u32,
    pending_ws_dir: i32,
    ws_switch_grace: Option<std::time::Instant>,
}
static SS: Global<Option<S>> = Global::new(None);
fn s() -> &'static mut S {
    SS.get().get_or_insert_with(|| S { hover: -1, drag: -1, hover_desk: -1, dur_ms: 450.0, ..Default::default() })
}
/// pixels lidos numa thread (miniaturas das Mesas e o fundo do compositor)
#[derive(Default)]
struct DeskWallsPx {
    pending: Vec<String>,
    ready: Vec<(String, ui::Img)>,
}
static DESK_WALLS_PX: Mutex<DeskWallsPx> = Mutex::new(DeskWallsPx { pending: Vec::new(), ready: Vec::new() });
static WALL_PX: Mutex<(String, Option<ui::Img>)> = Mutex::new((String::new(), None));

fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}
fn desk_switch_close_progress(sec: f32, dur_ms: f32, reduce_motion: bool) -> f32 {
    if reduce_motion {
        return 1.0;
    }
    let d = (dur_ms / 1000.0).max(0.05);
    anim::ease_in_out((sec / d).clamp(0.0, 1.0))
}
/// Tahoe (guia macOS26-Theme-Reference, seções 38 e 44): entrar = mola rápida (0,36/0,66); sair = ease-in-out de ~0,24 s
fn curve(sec: f32) -> f32 {
    if anim::reduce_motion() {
        return 1.0; // Reduzir Movimento: as janelas vão direto para o lugar (o fundo ainda faz fade)
    }
    let st = s();
    if st.closing && st.closing_for_switch {
        return desk_switch_close_progress(sec, st.dur_ms, false);
    }
    if liquid::on() {
        return if st.closing { anim::ease_in_out((sec / 0.24).min(1.0)) } else { anim::spring(sec, 0.36, 0.66) };
    }
    anim::spring(sec, RESPONSE, DAMPING)
}
fn progress() -> f32 {
    let st = s();
    if st.scrub_active || st.scrub_settle_target.is_some() {
        return st.scrub_p;
    }
    curve(((anim::now() - st.anim_at) / 1000.0) as f32).min(1.0)
}
pub fn rubber_band(p: f32) -> f32 {
    if p <= 1.0 {
        p.max(0.0)
    } else {
        1.0 + 0.14 * (1.0 - (-(p - 1.0) * 3.0).exp())
    }
}
pub fn settle_should_open(p: f32, vel: f32) -> bool {
    (p + vel * 0.14) >= 0.35
}
fn ww() -> f32 {
    (s().mon.right - s().mon.left) as f32
}
fn hh() -> f32 {
    (s().mon.bottom - s().mon.top) as f32
}
fn sc() -> f32 {
    if s().foto_k > 0.0 {
        return s().foto_k;
    }
    ui::scale(s().wnd)
}
fn lerp(a: &RectF, b: &RectF, t: f32) -> RectF {
    rf(a.left + (b.left - a.left) * t, a.top + (b.top - a.top) * t, a.right + (b.right - a.right) * t, a.bottom + (b.bottom - a.bottom) * t)
}
fn current(w: &Win) -> RectF {
    lerp(&w.from, &w.to, progress())
}
fn bar_now() -> f32 {
    let st = s();
    let p = progress().clamp(0.0, 1.0);
    st.bar_from + (st.bar_to - st.bar_from) * p
}
fn frame_f(w: &Win) -> RectF {
    let m = s().mon;
    rf((w.frame.left - m.left) as f32, (w.frame.top - m.top) as f32, (w.frame.right - m.left) as f32, (w.frame.bottom - m.top) as f32)
}
/// a faixa de Mesas (no Exposé do app ela não existe; no Leopard também não: o Exposé do 10.5 só espalha as janelas)
/// PR #355: o Exposé de um app só (Dock, canto ativo, atalho)
fn app_expose() -> bool {
    !s().app_id.is_empty()
}
fn bar() -> bool {
    !app_expose() && !liquid::leopard()
}
fn guid_from_reg_bytes(b: &[u8; 16]) -> GUID {
    GUID::from_values(
        u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        u16::from_le_bytes([b[4], b[5]]),
        u16::from_le_bytes([b[6], b[7]]),
        [b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]],
    )
}
fn wall_cache_key(path: &str) -> String {
    let norm = path.trim().replace('/', "\\").to_lowercase();
    if norm.is_empty() {
        return String::new();
    }
    let mtime = std::fs::metadata(path.trim()).and_then(|m| m.modified()).ok();
    format!("{norm}|{mtime:?}")
}
fn current_desk_wall_path() -> String {
    let st = s();
    st.desks
        .get(st.cur)
        .map(|d| d.wall_path.clone())
        .filter(|p| !p.is_empty())
        .unwrap_or_else(wallpaper_path)
}
// ---- Mesas (áreas de trabalho virtuais): lidas do registro do Explorer
fn load_desks() {
    let st = s();
    st.desks.clear();
    st.cur = 0;
    let fallback_wall = wallpaper_path();
    let key = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\VirtualDesktops";
    unsafe {
        let mut ids = [0u8; 16 * 32];
        let mut cb = ids.len() as u32;
        let mut cur = [0u8; 16];
        let mut cc = 16u32;
        let has_cur = RegGetValueW(HKEY_CURRENT_USER, pc(&wz(key)), w!("CurrentVirtualDesktop"), RRF_RT_REG_BINARY, None, Some(cur.as_mut_ptr() as *mut _), Some(&mut cc)).is_ok() && cc == 16;
        if RegGetValueW(HKEY_CURRENT_USER, pc(&wz(key)), w!("VirtualDesktopIDs"), RRF_RT_REG_BINARY, None, Some(ids.as_mut_ptr() as *mut _), Some(&mut cb)).is_ok() && cb >= 16 {
            let mut i = 0usize;
            while i + 16 <= cb as usize {
                let raw: [u8; 16] = ids[i..i + 16].try_into().unwrap();
                let id = guid_from_reg_bytes(&raw);
                let gs = espacos::guid_string(&raw);
                let sub = format!("{key}\\Desktops\\{gs}");
                let mut name = [0u16; 128];
                let mut nb = 256u32;
                let n = if RegGetValueW(HKEY_CURRENT_USER, pc(&wz(&sub)), w!("Name"), RRF_RT_REG_SZ, None, Some(name.as_mut_ptr() as *mut _), Some(&mut nb)).is_ok() && name[0] != 0 {
                    from_w(&name)
                } else {
                    format!("{}{}", tr("Mesa "), i / 16 + 1)
                };
                if has_cur && cur == raw {
                    st.cur = st.desks.len();
                }
                let wall_path = espacos::desktop_wallpaper(&raw)
                    .filter(|p| std::path::Path::new(p).exists())
                    .unwrap_or_else(|| fallback_wall.clone());
                let wall_key = wall_cache_key(&wall_path);
                st.desks.push(DeskInfo { id, raw_id: raw, name: n, wall_path, wall_key });
                i += 16;
            }
        }
    }
    if st.desks.is_empty() {
        let mut raw = [0u8; 16];
        unsafe {
            let mut cc = 16u32;
            let _ = RegGetValueW(HKEY_CURRENT_USER, pc(&wz(key)), w!("CurrentVirtualDesktop"), RRF_RT_REG_BINARY, None, Some(raw.as_mut_ptr() as *mut _), Some(&mut cc));
        }
        let wall_key = wall_cache_key(&fallback_wall);
        st.desks.push(DeskInfo {
            id: guid_from_reg_bytes(&raw),
            raw_id: raw,
            name: tr("Mesa 1"),
            wall_path: fallback_wall,
            wall_key,
        });
    }
}
fn key(vk: VIRTUAL_KEY, up: bool) {
    let ext = vk == VK_LEFT || vk == VK_RIGHT;
    let inp = INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: (if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }) | (if ext { KEYEVENTF_EXTENDEDKEY } else { KEYBD_EVENT_FLAGS(0) }), time: 0, dwExtraInfo: KEY_MARK } } };
    unsafe {
        SendInput(&[inp], std::mem::size_of::<INPUT>() as i32);
    }
}
/// Win+Ctrl+tecla: o Windows troca ou cria a área de trabalho virtual
fn win_ctrl(vk: VIRTUAL_KEY) {
    key(VK_LWIN, false);
    key(VK_LCONTROL, false);
    key(vk, false);
    key(vk, true);
    key(VK_LCONTROL, true);
    key(VK_LWIN, true);
}
// ---- janelas da mesa atual
fn class_of(h: HWND) -> String {
    let mut c = [0u16; 64];
    let n = unsafe { GetClassNameW(h, &mut c) };
    String::from_utf16_lossy(&c[..n.max(0) as usize])
}
fn efb(h: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    unsafe { DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32) }
        .ok()
        .filter(|_| r.right > r.left && r.bottom > r.top)
        .map(|_| r)
}
fn is_window_candidate(h: HWND, allow_shell_cloak: bool, allow_iconic: bool) -> Option<(RECT, u32)> {
    unsafe {
        if !IsWindowVisible(h).as_bool() || apps::is_shell_window(h) || (IsIconic(h).as_bool() && !allow_iconic) {
            return None;
        }
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        if ex & WS_EX_TOOLWINDOW.0 != 0 && ex & WS_EX_APPWINDOW.0 == 0 {
            return None;
        }
        let owned = GetWindow(h, GW_OWNER).is_ok_and(|o| !o.0.is_null());
        let lone = owned && ex & WS_EX_APPWINDOW.0 == 0 && apps::lone_owned(h);
        if owned && ex & WS_EX_APPWINDOW.0 == 0 && !lone {
            return None;
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
        if cloaked != 0 && (!allow_shell_cloak || cloaked & !DWM_CLOAKED_SHELL != 0) {
            return None;
        }
        if GetWindowTextLengthW(h) == 0 && !lone {
            return None;
        }
        let cls = class_of(h);
        if mesa::is_desk_class(&cls) || cls == "Shell_TrayWnd" {
            return None;
        }
        // Barra de gravação (Ferramenta de Captura): sempre no topo e fora de captura; virava um retângulo preto no vídeo.
        // Só sempre-no-topo, para gerenciadores de senha (protegidos, mas janelas normais) continuarem aparecendo
        let mut afinidade = 0u32;
        if ex & WS_EX_TOPMOST.0 != 0 && GetWindowDisplayAffinity(h, &mut afinidade).is_ok() && afinidade != 0 {
            return None;
        }
        if IsIconic(h).as_bool() {
            let mut p = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
            if GetWindowPlacement(h, &mut p).is_err() {
                return None;
            }
            if MonitorFromRect(&p.rcNormalPosition, MONITOR_DEFAULTTONEAREST) != MonitorFromRect(&s().mon, MONITOR_DEFAULTTONEAREST) {
                return None;
            }
            return Some((p.rcNormalPosition, cloaked));
        }
        let r = efb(h).unwrap_or_else(|| {
            let mut r = RECT::default();
            let _ = GetWindowRect(h, &mut r);
            r
        });
        if r.right - r.left < 60 || r.bottom - r.top < 40 {
            return None;
        }
        let mut x = RECT::default();
        IntersectRect(&mut x, &r, &s().mon).as_bool().then_some((r, cloaked))
    }
}
fn wanted(h: HWND, vdm: Option<&IVirtualDesktopManager>) -> bool {
    let expose = app_expose();
    let Some((_, _)) = is_window_candidate(h, expose, expose) else {
        return false;
    };
    if expose {
        return apps::expose_id(h) == s().app_id;
    }
    if let Some(v) = vdm {
        if unsafe { v.IsWindowOnCurrentVirtualDesktop(h) }.is_ok_and(|on| !on.as_bool()) {
            return false;
        }
    }
    true
}
const DESK_WIN_CACHE_MAX: usize = 24;

fn desk_win_cache_get(
    cache: &mut Vec<((isize, i32, i32), std::time::Instant, ID2D1Bitmap)>,
    key: (isize, i32, i32),
) -> Option<(std::time::Instant, ID2D1Bitmap)> {
    let pos = cache.iter().position(|(k, _, _)| *k == key)?;
    let item = cache.remove(pos);
    let res = (item.1, item.2.clone());
    cache.push(item);
    Some(res)
}

fn desk_win_cache_insert(
    cache: &mut Vec<((isize, i32, i32), std::time::Instant, ID2D1Bitmap)>,
    key: (isize, i32, i32),
    bm: ID2D1Bitmap,
) {
    cache.retain(|(k, _, _)| *k != key);
    cache.push((key, std::time::Instant::now(), bm));
    while cache.len() > DESK_WIN_CACHE_MAX {
        cache.remove(0);
    }
}

fn ensure_vdm(st: &mut S) -> Option<IVirtualDesktopManager> {
    if mesa::standalone() {
        return None;
    }
    if st.vdm.is_none() {
        st.vdm = unsafe { CoCreateInstance(&VirtualDesktopManager, None, CLSCTX_ALL).ok() };
    }
    st.vdm.clone()
}

fn sync_gpu_gen(st: &mut S) {
    let gen = ui::gpu_geracao();
    if st.gpu_gen != gen {
        st.gpu_gen = gen;
        st.desk_walls.clear();
        st.desk_win_bmp_cache.clear();
        st.wall = None;
        st.wall_bmp_key.clear();
    }
}

fn collect_desk_wins() {
    let st = s();
    st.desk_wins.clear();
    st.drag_desk_win = None;
    st.hover_desk_win = None;
    if !bar() {
        return;
    }
    let vdm = ensure_vdm(st);
    let mut hs = Vec::new();
    unsafe {
        let mut h = GetTopWindow(None).unwrap_or_default();
        while !h.0.is_null() {
            if let Some((frame, cloaked)) = is_window_candidate(h, true, false) {
                hs.push((h, frame, cloaked));
            }
            h = GetWindow(h, GW_HWNDNEXT).unwrap_or_default();
        }
        for &(h, frame, cloaked) in hs.iter().rev() {
            let desk_idx = if let Some(v) = &vdm {
                if let Ok(gid) = v.GetWindowDesktopId(h) {
                    if let Some(idx) = st.desks.iter().position(|d| d.id == gid) {
                        idx
                    } else if cloaked == 0 {
                        st.cur
                    } else {
                        continue;
                    }
                } else if cloaked == 0 {
                    st.cur
                } else {
                    continue;
                }
            } else if cloaked == 0 {
                st.cur
            } else {
                continue;
            };
            let mut wr = RECT::default();
            let _ = GetWindowRect(h, &mut wr);
            let src = RECT {
                left: frame.left - wr.left,
                top: frame.top - wr.top,
                right: frame.right - wr.left,
                bottom: frame.bottom - wr.top,
            };
            let mut t = [0u16; 256];
            let n = GetWindowTextW(h, &mut t);
            let title = String::from_utf16_lossy(&t[..n.max(0) as usize]);
            let key = (h.0 as isize, frame.right - frame.left, frame.bottom - frame.top);
            let cached = desk_win_cache_get(&mut st.desk_win_bmp_cache, key);
            let fresh_cache = cached.as_ref().is_some_and(|(at, _)| at.elapsed().as_secs() < 10);
            let bmp = cached.map(|(_, b)| b);
            let has_live_mini = desk_idx == st.cur && st.wins.iter().any(|cw| cw.h == h && cw.mini != 0);
            st.desk_wins.push(DeskWin {
                h,
                desk_idx,
                frame,
                src,
                title,
                bmp,
                snap_tried: has_live_mini || fresh_cache,
            });
        }
        if !st.wnd.0.is_null() && st.desk_wins.iter().any(|w| !w.snap_tried) {
            let _ = SetTimer(st.wnd, T_DESK_SNAP, 25, None);
        }
    }
}
fn step_desk_snap() {
    let st = s();
    if !st.open || st.closing {
        unsafe {
            let _ = KillTimer(st.wnd, T_DESK_SNAP);
        }
        return;
    }
    let next_idx = st
        .desk_wins
        .iter()
        .position(|w| !w.snap_tried && w.desk_idx != st.cur)
        .or_else(|| st.desk_wins.iter().position(|w| !w.snap_tried));
    let Some(idx) = next_idx else {
        unsafe {
            let _ = KillTimer(st.wnd, T_DESK_SNAP);
        }
        return;
    };
    let (h, src, frame) = {
        let w = &mut st.desk_wins[idx];
        w.snap_tried = true;
        (w.h, w.src, w.frame)
    };
    let key = (h.0 as isize, frame.right - frame.left, frame.bottom - frame.top);
    let bmp = if let Some((px, bw, bh)) = fotojanela::window(h, src, 0.0) {
        let mut img = ui::Img { w: bw, h: bh, px };
        ui::downscale(&mut img, 320);
        let created = ui::gpu().and_then(|dc| {
            let rt: ID2D1RenderTarget = dc.cast().ok()?;
            ui::bitmap(&rt, img.w, img.h, &img.px)
        });
        if let Some(bm) = &created {
            desk_win_cache_insert(&mut st.desk_win_bmp_cache, key, bm.clone());
        }
        created
    } else {
        desk_win_cache_get(&mut st.desk_win_bmp_cache, key).map(|(_, b)| b)
    };
    if let Some(bm) = bmp {
        if let Some(w) = st.desk_wins.get_mut(idx) {
            if w.h == h {
                w.bmp = Some(bm);
            }
        }
        paint();
    }
}
fn unregister(w: &mut Win) {
    unsafe {
        if w.th != 0 {
            let _ = DwmUnregisterThumbnail(w.th);
        }
        if w.mini != 0 {
            let _ = DwmUnregisterThumbnail(w.mini);
        }
    }
    w.th = 0;
    w.mini = 0;
}
fn collect() {
    let st = s();
    for w in st.wins.iter_mut() {
        unregister(w);
    }
    st.wins.clear();
    let vdm = ensure_vdm(st); // sem o Explorador não há mesas virtuais
    let mut hs = Vec::new();
    unsafe {
        let mut h = GetTopWindow(None).unwrap_or_default();
        while !h.0.is_null() {
            if wanted(h, vdm.as_ref()) {
                hs.push(h);
            }
            h = GetWindow(h, GW_HWNDNEXT).unwrap_or_default();
        }
        // registra de baixo para cima: a miniatura registrada por último fica por cima
        for &h in hs.iter().rev() {
            let mut w = Win { h, ..Default::default() };
            let mut wr = RECT::default();
            let _ = GetWindowRect(h, &mut wr);
            w.frame = efb(h).unwrap_or(wr);
            w.src = RECT { left: w.frame.left - wr.left, top: w.frame.top - wr.top, right: w.frame.right - wr.left, bottom: w.frame.bottom - wr.top };
            let mut t = [0u16; 256];
            let n = GetWindowTextW(h, &mut t);
            w.title = String::from_utf16_lossy(&t[..n.max(0) as usize]);
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
            w.placeholder = IsIconic(h).as_bool() || cloaked != 0;
            if w.placeholder {
                let mut p = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
                if GetWindowPlacement(h, &mut p).is_ok() {
                    w.frame = p.rcNormalPosition;
                }
                if w.frame.right - w.frame.left < 60 || w.frame.bottom - w.frame.top < 40 {
                    w.frame = RECT { left: st.mon.left, top: st.mon.top, right: st.mon.left + 640, bottom: st.mon.top + 400 };
                }
            } else {
                match DwmRegisterThumbnail(st.wnd, h) {
                    Ok(th) => w.th = th,
                    Err(_) => w.placeholder = true,
                }
            }
            if bar() && !w.placeholder {
                w.mini = DwmRegisterThumbnail(st.wnd, h).unwrap_or(0);
            }
            log!("mission control: janela \"{}\" ({}) {}x{} ex={:08X}", w.title, class_of(h), w.frame.right - w.frame.left, w.frame.bottom - w.frame.top, GetWindowLongW(h, GWL_EXSTYLE) as u32);
            st.wins.push(w);
        }
    }
}
/// topo da área das janelas: abaixo da barra de Mesas (fina ou aberta); no Exposé do app, só o nome em cima
fn bar_height_px(b: f32) -> f32 {
    if bar() {
        (54.0 + (190.0 - 54.0) * b) * sc()
    } else {
        64.0 * sc()
    }
}
/// arrumação como a do Mac: as janelas em linhas, na ordem em que estão na tela (de cima para baixo, da esquerda para
/// a direita). Testa de 1 a n linhas e fica com a que deixa as janelas maiores.
fn layout(b: f32) {
    let st = s();
    let n = st.wins.len();
    if n == 0 {
        return;
    }
    let k_ = sc();
    let top = bar_height_px(b) + 14.0 * k_;
    // o Dock embaixo tira espaço de baixo; à esquerda ou à direita, daquele lado
    let dpos = dock::posicao();
    let rh = dock::reserved_height() as f32;
    let (dock_b, dock_l, dock_r) = (if dpos == 0 { rh } else { 0.0 }, if dpos == 1 { rh } else { 0.0 }, if dpos == 2 { rh } else { 0.0 });
    let bottom = hh() - dock_b - 18.0 * k_;
    let mut area = rf(dock_l + 28.0 * k_, top, ww() - dock_r - 28.0 * k_, bottom);
    if liquid::on() {
        // Tahoe (guia, seção 38): 20 dos lados, de y 80 até ~104 da borda de baixo
        area.left = dock_l + 20.0 * k_;
        area.right = ww() - dock_r - 20.0 * k_;
        area.top = top.max(80.0 * k_);
        area.bottom = hh() - if dpos == 0 { 104.0 * k_ } else { 24.0 * k_ };
    }
    let (aw, ah, gap) = (area.right - area.left, area.bottom - area.top, 34.0 * k_);
    let fr: Vec<RECT> = st.wins.iter().map(|w| w.frame).collect();
    let cy = |i: usize| (fr[i].top + fr[i].bottom) as f32 / 2.0;
    let cx = |i: usize| (fr[i].left + fr[i].right) as f32 / 2.0;
    let wd = |i: usize| (fr[i].right - fr[i].left) as f32;
    let ht = |i: usize| (fr[i].bottom - fr[i].top) as f32;
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&x, &y| cy(x).partial_cmp(&cy(y)).unwrap_or(std::cmp::Ordering::Equal));
    let (mut best_rows, mut best_score) = (1usize, -1f32);
    for rows in 1..=n {
        let cols = n.div_ceil(rows);
        let (cw, ch) = ((aw - gap * (cols as f32 - 1.0)) / cols as f32, (ah - gap * (rows as f32 - 1.0)) / rows as f32);
        if cw <= 0.0 || ch <= 0.0 {
            continue;
        }
        let score: f32 = (0..n).map(|i| {
            let k = (cw / wd(i)).min(ch / ht(i)).min(0.86);
            wd(i) * ht(i) * k * k
        }).sum();
        if score > best_score * 1.02 {
            best_score = score;
            best_rows = rows;
        }
    }
    let rows = best_rows;
    let cols = n.div_ceil(rows);
    let (cw, ch) = ((aw - gap * (cols as f32 - 1.0)) / cols as f32, (ah - gap * (rows as f32 - 1.0)) / rows as f32);
    for r in 0..rows {
        let (a, bb) = (r * cols, (r * cols + cols).min(n));
        if a >= n {
            break;
        }
        let mut row: Vec<usize> = order[a..bb].to_vec();
        row.sort_by(|&x, &y| cx(x).partial_cmp(&cx(y)).unwrap_or(std::cmp::Ordering::Equal));
        // largura real da linha (janelas encolhidas) para centralizar a linha incompleta
        let ks: Vec<f32> = row.iter().map(|&i| (cw / wd(i)).min(ch / ht(i)).min(0.86)).collect();
        let total: f32 = row.iter().zip(&ks).map(|(&i, k)| wd(i) * k).sum::<f32>() + gap * (row.len() as f32 - 1.0);
        let mut x = area.left + (aw - total) / 2.0;
        let yc = area.top + r as f32 * (ch + gap) + ch / 2.0;
        for (j, &i) in row.iter().enumerate() {
            let (w2, h2) = (wd(i) * ks[j], ht(i) * ks[j]);
            st.wins[i].to = rf(x, yc - h2 / 2.0, x + w2, yc + h2 / 2.0);
            x += w2 + gap;
        }
    }
    // trava: tudo dentro da área (nada cortado na borda nem por baixo do Dock)
    let mut bb = st.wins[0].to;
    for w in &st.wins {
        bb.left = bb.left.min(w.to.left);
        bb.top = bb.top.min(w.to.top);
        bb.right = bb.right.max(w.to.right);
        bb.bottom = bb.bottom.max(w.to.bottom);
    }
    let k = 1f32.min(aw / (bb.right - bb.left).max(1.0)).min(ah / (bb.bottom - bb.top).max(1.0));
    if k < 0.999 || bb.left < area.left - 0.5 || bb.top < area.top - 0.5 || bb.right > area.right + 0.5 || bb.bottom > area.bottom + 0.5 {
        log!("mission control: arrumação passou da área ({:.0},{:.0},{:.0},{:.0} em {:.0},{:.0},{:.0},{:.0}); encolhendo", bb.left, bb.top, bb.right, bb.bottom, area.left, area.top, area.right, area.bottom);
        let (bcx, bcy, acx, acy) = ((bb.left + bb.right) / 2.0, (bb.top + bb.bottom) / 2.0, (area.left + area.right) / 2.0, (area.top + area.bottom) / 2.0);
        let f = |v: f32, c0: f32, c1: f32| c1 + (v - c0) * k;
        for w in st.wins.iter_mut() {
            w.to = rf(f(w.to.left, bcx, acx), f(w.to.top, bcy, acy), f(w.to.right, bcx, acx), f(w.to.bottom, bcy, acy));
        }
    }
}
/// nova posição a partir de onde estão agora (barra cresceu/encolheu)
fn retarget(b: f32) {
    let st = s();
    for i in 0..st.wins.len() {
        st.wins[i].from = current(&st.wins[i]);
    }
    comp_stop();
    st.bar_from = bar_now();
    st.bar_to = b;
    layout(b);
    st.anim_at = anim::now();
    ui::frame_clock(st.wnd, WM_MC_FRAME, true);
}
fn thumb_props(dst: RectF, src: RECT, visible: bool, op: u8) -> DWM_THUMBNAIL_PROPERTIES {
    DWM_THUMBNAIL_PROPERTIES {
        dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_RECTSOURCE | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY,
        rcDestination: RECT { left: dst.left.round() as i32, top: dst.top.round() as i32, right: dst.right.round() as i32, bottom: dst.bottom.round() as i32 },
        rcSource: src,
        fVisible: visible.into(),
        opacity: op,
        fSourceClientAreaOnly: false.into(),
    }
}
fn update_fly() {
    let st = s();
    let now = anim::now();
    for f in &st.fly {
        let u = ((now - f.t0) / FLY_MS).min(1.0) as f32;
        let e = 1.0 - (1.0 - u).powi(3);
        let c = lerp(&f.from, &f.to, e);
        unsafe {
            let _ = DwmUpdateThumbnailProperties(f.th, &thumb_props(c, f.src, true, (255.0 * (1.0 - 0.6 * u)).round() as u8));
        }
    }
    st.fly.retain(|f| {
        if now - f.t0 > FLY_MS + 40.0 {
            unsafe {
                let _ = DwmUnregisterThumbnail(f.th);
            }
            false
        } else {
            true
        }
    });
}
fn update_thumbs() {
    update_fly();
    let st = s();
    let (b, k) = (bar_now(), sc());
    let a = (b * 2.0 - 1.0).clamp(0.0, 1.0);
    let dr = desk_thumb_rect(st.cur, k);
    let (kx, ky) = ((dr.right - dr.left) * k / ww(), (dr.bottom - dr.top) * k / hh());
    for w in &st.wins {
        if w.mini == 0 {
            continue;
        }
        let f = frame_f(w);
        let d = rf(dr.left * k + f.left * kx, dr.top * k + f.top * ky, dr.left * k + f.right * kx, dr.top * k + f.bottom * ky);
        unsafe {
            let _ = DwmUpdateThumbnailProperties(w.mini, &thumb_props(d, w.src, a > 0.01 && !st.closing && !st.dragging, (255.0 * a).round() as u8));
        }
    }
    let main_op = if st.dragging && st.drag_desk_win.is_some() && st.drop_target == DropTarget::Desk(st.cur) { 215 } else { 255 };
    for w in &st.wins {
        unsafe {
            let _ = DwmUpdateThumbnailProperties(w.th, &thumb_props(current(w), w.src, !st.comp_anim, main_op));
        }
    }
}
// ---- barra de Mesas
fn tw(t: &str) -> f32 {
    s().tf_desk.as_ref().map(|tf| ui::text_width(tf, t)).unwrap_or(0.0)
}
/// barra fina: nomes centralizados
fn desk_label_rect(i: usize, k: f32) -> RectF {
    let st = s();
    let w: f32 = st.desks.iter().map(|d| tw(&d.name) + 28.0).sum();
    let mut x = ww() / k / 2.0 - w / 2.0;
    for d in &st.desks[..i] {
        x += tw(&d.name) + 28.0;
    }
    rf(x, 10.0, x + tw(&st.desks[i].name) + 24.0, 38.0)
}
/// barra aberta: miniaturas das mesas
fn desk_thumb_rect(i: usize, k: f32) -> RectF {
    let n = s().desks.len().max(1) as f32;
    let (tw_, gap) = (180.0, 24.0);
    let th = tw_ * hh() / ww();
    let total = n * tw_ + (n - 1.0) * gap;
    let x = ww() / k / 2.0 - total / 2.0 + i as f32 * (tw_ + gap);
    rf(x, 26.0, x + tw_, 26.0 + th)
}
fn plus_rect(k: f32) -> RectF {
    rf(ww() / k - 58.0, 8.0, ww() / k - 18.0, 48.0)
}
fn plus_box_rect(k: f32, b: f32) -> RectF {
    let pr = plus_rect(k);
    let (px, py) = ((pr.left + pr.right) / 2.0, (pr.top + pr.bottom) / 2.0 + b * 50.0);
    rf(px - 22.0, py - 22.0, px + 22.0, py + 22.0)
}
fn desk_win_thumb_rect(desk_r: RectF, win_frame: RECT, mon: RECT) -> Option<RectF> {
    let mw = (mon.right - mon.left) as f32;
    let mh = (mon.bottom - mon.top) as f32;
    if mw <= 1.0 || mh <= 1.0 {
        return None;
    }
    let dw = desk_r.right - desk_r.left;
    let dh = desk_r.bottom - desk_r.top;
    let l = (desk_r.left + (win_frame.left - mon.left) as f32 / mw * dw).clamp(desk_r.left, desk_r.right);
    let t = (desk_r.top + (win_frame.top - mon.top) as f32 / mh * dh).clamp(desk_r.top, desk_r.bottom);
    let r = (desk_r.left + (win_frame.right - mon.left) as f32 / mw * dw).clamp(desk_r.left, desk_r.right);
    let b = (desk_r.top + (win_frame.bottom - mon.top) as f32 / mh * dh).clamp(desk_r.top, desk_r.bottom);
    (r - l > 2.0 && b - t > 2.0).then_some(rf(l, t, r, b))
}
fn resolve_desk_drop_target(d: Ponto, bar_h_dip: f32, desk_rects: &[RectF], plus_r: RectF, cur_desk: usize) -> DropTarget {
    if d.x >= plus_r.left - 6.0 && d.x <= plus_r.right + 6.0 && d.y >= plus_r.top - 6.0 && d.y <= plus_r.bottom + 6.0 {
        return DropTarget::NewDesk;
    }
    for (i, r) in desk_rects.iter().enumerate() {
        if d.x >= r.left - 6.0 && d.x <= r.right + 6.0 && d.y >= r.top - 6.0 && d.y <= r.bottom + 30.0 {
            return DropTarget::Desk(i);
        }
    }
    if d.y >= bar_h_dip {
        return DropTarget::Desk(cur_desk);
    }
    DropTarget::None
}
fn hit_desk_win(d: Ponto, k: f32) -> Option<usize> {
    let st = s();
    if !bar() || bar_now() < 0.5 {
        return None;
    }
    for (idx, dw) in st.desk_wins.iter().enumerate().rev() {
        if dw.desk_idx >= st.desks.len() || over_close(dw.desk_idx, d, k) {
            continue;
        }
        let r = desk_thumb_rect(dw.desk_idx, k);
        if let Some(wr) = desk_win_thumb_rect(r, dw.frame, st.mon) {
            if d.x >= wr.left && d.x <= wr.right && d.y >= wr.top && d.y <= wr.bottom {
                return Some(idx);
            }
        }
    }
    None
}
unsafe fn draw_cover_in_rect(dc: &ID2D1DeviceContext, bm: &ID2D1Bitmap, r: RectF) {
    let sz = bm.GetSize();
    let rw = (r.right - r.left).max(1.0);
    let rh = (r.bottom - r.top).max(1.0);
    let kk = (rw / sz.width.max(1.0)).max(rh / sz.height.max(1.0));
    let cx = (r.left + r.right) / 2.0;
    let cy = (r.top + r.bottom) / 2.0;
    let dst = rf(cx - sz.width * kk / 2.0, cy - sz.height * kk / 2.0, cx + sz.width * kk / 2.0, cy + sz.height * kk / 2.0);
    dc.DrawBitmap(bm, Some(&dst), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
}
fn close_center(i: usize, k: f32) -> Ponto {
    let r = desk_thumb_rect(i, k);
    pt(r.left + 3.0, r.top + 3.0)
}
fn over_close(i: usize, d: Ponto, k: f32) -> bool {
    let c = close_center(i, k);
    (d.x - c.x).powi(2) + (d.y - c.y).powi(2) <= 13.0 * 13.0
}
/// barra aberta: miniatura (com o nome embaixo) ou o X dela
fn hit_desk(d: Ponto, k: f32) -> i32 {
    for i in 0..s().desks.len() {
        let r = desk_thumb_rect(i, k);
        if (d.x >= r.left - 12.0 && d.x < r.right && d.y >= r.top - 12.0 && d.y < r.bottom + 30.0) || over_close(i, d, k) {
            return i as i32;
        }
    }
    -1
}
unsafe fn push_op(dc: &ID2D1DeviceContext, op: f32, mask: Option<&ID2D1Geometry>) {
    let lp = D2D1_LAYER_PARAMETERS1 { contentBounds: rf(-1e7, -1e7, 1e7, 1e7), geometricMask: std::mem::ManuallyDrop::new(mask.cloned()), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, maskTransform: mat::ident(), opacity: op, opacityBrush: std::mem::ManuallyDrop::new(None), layerOptions: D2D1_LAYER_OPTIONS1_NONE };
    dc.PushLayer(&lp, None);
    std::mem::ManuallyDrop::into_inner(lp.geometricMask);
}
unsafe fn text(dc: &ID2D1DeviceContext, t: &str, tf: &Option<IDWriteTextFormat>, r: RectF, br: &ID2D1SolidColorBrush) {
    if let Some(tf) = tf {
        dc.DrawText(&w(t), tf, &r, br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
    }
}
fn paint() {
    let st = s();
    if (st.wnd.0.is_null() && !ui::em_foto()) || !st.open {
        return;
    }
    let k = sc();
    let Some(dc) = ui::gpu_begin(&mut st.s, ww() as i32, hh() as i32, k) else { return };
    unsafe { draw(&dc, k) };
    ui::gpu_end(&mut s().s);
    if !ui::em_foto() {
        update_thumbs();
        place_x();
    }
}
unsafe fn draw(dc: &ID2D1DeviceContext, k: f32) {
    let st = s();
    let (wd, hd) = (ww() / k, hh() / k);
    // fundo: o papel de parede, escurecendo um pouco (no fechar, clareia de volta)
    let mut dim = if st.closing {
        1.0 - progress()
    } else if st.scrub_active || st.scrub_settle_target.is_some() {
        st.scrub_p.clamp(0.0, 1.0)
    } else {
        anim::ease_out(((anim::now() - st.open_at) / ANIM_MS as f64) as f32)
    };
    if st.comp {
        dim = 1.0;
    } else if let Some(wall) = &st.wall {
        let sz = wall.GetSize();
        let kk = (wd / sz.width).max(hd / sz.height);
        dc.DrawBitmap(wall, Some(&rf((wd - sz.width * kk) / 2.0, (hd - sz.height * kk) / 2.0, (wd + sz.width * kk) / 2.0, (hd + sz.height * kk) / 2.0)), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
    } else {
        dc.Clear(Some(&col(0.08, 0.12, 0.28, 1.0)));
    }
    // Leopard: escurece mais (cinza, sem desfoque)
    let Ok(br) = dc.CreateSolidColorBrush(&col(0.0, 0.0, 0.0, if liquid::leopard() { 0.45 } else { 0.22 } * dim), None) else { return };
    if !st.comp {
        dc.FillRectangle(&rf(0.0, 0.0, wd, hd), &br);
    }
    if !bar() {
        // Exposé do app: o nome do app no alto, no lugar da faixa de Mesas
        push_op(dc, dim, None);
        br.SetColor(&col(1.0, 1.0, 1.0, 0.92));
        if !st.app_id.is_empty() {
            text(dc, &st.app_name, &st.tf_desk, rf(0.0, 18.0, wd, 50.0), &br);
        }
        dc.PopLayer();
    } else {
        // barra de Mesas
        let b = bar_now();
        let bh = bar_height_px(b) / k;
        br.SetColor(&col(0.0, 0.0, 0.0, (0.10 + 0.12 * b) * dim));
        dc.FillRectangle(&rf(0.0, 0.0, wd, bh), &br);
        push_op(dc, dim, None);
        if b < 0.5 {
            let a = 1.0 - b * 2.0;
            for i in 0..st.desks.len() {
                let r = desk_label_rect(i, k);
                if i == st.cur {
                    br.SetColor(&col(1.0, 1.0, 1.0, 0.16 * a));
                    dc.FillRoundedRectangle(&rr(r, 7.0, 7.0), &br);
                }
                br.SetColor(&col(1.0, 1.0, 1.0, 0.92 * a));
                text(dc, &st.desks[i].name, &st.tf_desk, r, &br);
            }
        } else {
            let a = b * 2.0 - 1.0;
            {
                let mut px = DESK_WALLS_PX.lock().unwrap();
                for (key, img) in px.ready.drain(..) {
                    if !st.desk_walls.contains_key(&key) {
                        if let Some(bm) = ui::bitmap(&dc.cast().unwrap(), img.w, img.h, &img.px) {
                            if st.desk_walls.len() >= 24 {
                                st.desk_walls.clear();
                            }
                            st.desk_walls.insert(key, bm);
                        }
                    }
                }
            }
            let dark = ui::dark();
            for i in 0..st.desks.len() {
                let r = desk_thumb_rect(i, k);
                let desk_bmp = st
                    .desk_walls
                    .get(&st.desks[i].wall_key)
                    .or_else(|| if i == st.cur { st.wall.as_ref() } else { None });
                let f = dc.GetFactory().unwrap();
                if let Ok(rg) = f.CreateRoundedRectangleGeometry(&rr(r, 6.0, 6.0)) {
                    push_op(dc, a, Some(&rg.cast().unwrap()));
                    match desk_bmp {
                        None => {
                            br.SetColor(&col(0.18, 0.18, 0.20, 0.85));
                            dc.FillRectangle(&r, &br);
                        }
                        Some(bm) => draw_cover_in_rect(dc, bm, r),
                    }
                    for (dw_idx, dw) in st.desk_wins.iter().enumerate() {
                        if dw.desk_idx != i {
                            continue;
                        }
                        let Some(wr) = desk_win_thumb_rect(r, dw.frame, st.mon) else {
                            continue;
                        };
                        let w_alpha = if st.dragging && st.drag_desk_win == Some(dw_idx) { 0.35 } else { 1.0 };
                        if let Some(bm) = &dw.bmp {
                            dc.DrawBitmap(bm, Some(&wr), w_alpha, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
                            br.SetColor(&col(1.0, 1.0, 1.0, 0.22 * w_alpha));
                            dc.DrawRoundedRectangle(&rr(wr, 2.0, 2.0), &br, 0.8, None);
                        } else {
                            br.SetColor(&if dark { col(0.14, 0.15, 0.18, 0.92 * w_alpha) } else { col(0.92, 0.93, 0.95, 0.92 * w_alpha) });
                            dc.FillRoundedRectangle(&rr(wr, 2.5, 2.5), &br);
                            let tb_h = (wr.bottom - wr.top).min(4.0);
                            br.SetColor(&if dark { col(0.24, 0.25, 0.29, 0.95 * w_alpha) } else { col(0.82, 0.84, 0.88, 0.95 * w_alpha) });
                            dc.FillRectangle(&rf(wr.left, wr.top, wr.right, wr.top + tb_h), &br);
                            br.SetColor(&col(1.0, 1.0, 1.0, 0.30 * w_alpha));
                            dc.DrawRoundedRectangle(&rr(wr, 2.5, 2.5), &br, 0.8, None);
                        }
                        if st.hover_desk_win == Some(dw_idx) && !st.dragging && !st.closing {
                            br.SetColor(&ui::destaque_ou(col(0.04, 0.52, 1.0, 1.0)));
                            dc.DrawRoundedRectangle(&rr(wr, 2.5, 2.5), &br, 1.5, None);
                        }
                    }
                    dc.PopLayer();
                }
                let is_drop = st.dragging && st.drop_target == DropTarget::Desk(i) && (st.drag >= 0 && i != st.cur || st.drag_desk_win.is_some());
                if is_drop {
                    br.SetColor(&ui::destaque_ou(col(0.04, 0.52, 1.0, 0.16 * a)));
                    dc.FillRoundedRectangle(&rr(r, 6.0, 6.0), &br);
                    br.SetColor(&ui::destaque_ou(col(0.04, 0.52, 1.0, a)));
                    dc.DrawRoundedRectangle(&rr(rf(r.left - 2.5, r.top - 2.5, r.right + 2.5, r.bottom + 2.5), 8.0, 8.0), &br, 3.5, None);
                } else if i == st.cur {
                    br.SetColor(&col(0.04, 0.52, 1.0, a));
                    dc.DrawRoundedRectangle(&rr(rf(r.left - 2.5, r.top - 2.5, r.right + 2.5, r.bottom + 2.5), 8.0, 8.0), &br, 3.0, None);
                }
                br.SetColor(&col(1.0, 1.0, 1.0, 0.92 * a));
                text(dc, &st.desks[i].name, &st.tf_desk, rf(r.left - 20.0, r.bottom + 6.0, r.right + 20.0, r.bottom + 30.0), &br);
            }
            if let Some(dw_idx) = st.hover_desk_win {
                if !st.dragging && !st.closing {
                    if let Some(dw) = st.desk_wins.get(dw_idx) {
                        if dw.desk_idx < st.desks.len() && !dw.title.is_empty() {
                            let r = desk_thumb_rect(dw.desk_idx, k);
                            let ttw = st.tf_title.as_ref().map(|tf| ui::text_width(tf, &dw.title)).unwrap_or(0.0);
                            let pw = (ttw + 22.0).clamp(90.0, 260.0);
                            let cx = ((r.left + r.right) / 2.0).clamp(pw / 2.0 + 8.0, wd - pw / 2.0 - 8.0);
                            let pill = rf(cx - pw / 2.0, r.bottom + 32.0, cx + pw / 2.0, r.bottom + 54.0);
                            br.SetColor(&col(0.10, 0.11, 0.13, 0.88 * a));
                            dc.FillRoundedRectangle(&rr(pill, 7.0, 7.0), &br);
                            br.SetColor(&col(1.0, 1.0, 1.0, 0.96 * a));
                            text(dc, &dw.title, &st.tf_title, rf(pill.left + 10.0, pill.top, pill.right - 10.0, pill.bottom), &br);
                        }
                    }
                }
            }
            // X da Mesa sob o mouse (só com mais de uma): círculo escuro com borda clara
            if st.hover_desk >= 0 && (st.hover_desk as usize) < st.desks.len() && st.desks.len() > 1 && !st.closing {
                let c = close_center(st.hover_desk as usize, k);
                br.SetColor(&if st.hover_x { col(0.30, 0.30, 0.31, a) } else { col(0.17, 0.17, 0.18, 0.95 * a) });
                dc.FillEllipse(&ell(c, 11.0, 11.0), &br);
                br.SetColor(&col(1.0, 1.0, 1.0, 0.35 * a));
                dc.DrawEllipse(&ell(c, 10.5, 10.5), &br, 1.0, None);
                br.SetColor(&col(1.0, 1.0, 1.0, 0.95 * a));
                let x = 3.6;
                draw_strokes(dc, &br, &[(pt(c.x - x, c.y - x), pt(c.x + x, c.y + x)), (pt(c.x - x, c.y + x), pt(c.x + x, c.y - x))], 1.8, None);
            }
        }
        // "+": nova mesa, numa caixa translúcida na barra aberta
        let pbox = plus_box_rect(k, b);
        let (px, py) = ((pbox.left + pbox.right) / 2.0, (pbox.top + pbox.bottom) / 2.0);
        if b > 0.01 {
            if st.dragging && st.drop_target == DropTarget::NewDesk {
                br.SetColor(&ui::destaque_ou(col(0.04, 0.52, 1.0, 0.35 * b)));
                dc.FillRoundedRectangle(&rr(pbox, 8.0, 8.0), &br);
                br.SetColor(&ui::destaque_ou(col(0.04, 0.52, 1.0, b)));
                dc.DrawRoundedRectangle(&rr(pbox, 8.0, 8.0), &br, 2.5, None);
            } else {
                br.SetColor(&col(1.0, 1.0, 1.0, 0.14 * b));
                dc.FillRoundedRectangle(&rr(pbox, 8.0, 8.0), &br);
            }
        }
        br.SetColor(&col(1.0, 1.0, 1.0, 0.85));
        draw_strokes(dc, &br, &[(pt(px - 9.0, py), pt(px + 9.0, py)), (pt(px, py - 9.0), pt(px, py + 9.0))], 2.0, None);
        dc.PopLayer();
    }
    // PR #355: as minimizadas e as de outra Mesa (sem miniatura viva) viram cartões com o título; no Exposé do app,
    // todas as janelas têm o título embaixo
    for (i, wn) in st.wins.iter().enumerate() {
        let card = wn.placeholder || IsIconic(wn.h).as_bool();
        if !card && (!app_expose() || i as i32 == st.hover || st.closing) {
            continue;
        }
        let c = current(wn);
        let r = rf(c.left / k, c.top / k, c.right / k, c.bottom / k);
        let mut title = rf(r.left, r.bottom + 5.0, r.right, r.bottom + 24.0);
        if card {
            let dark = ui::dark();
            br.SetColor(&if dark { col(0.12, 0.13, 0.15, 0.98) } else { col(0.92, 0.93, 0.95, 0.98) });
            dc.FillRoundedRectangle(&rr(r, 10.0, 10.0), &br);
            br.SetColor(&if dark { col(0.63, 0.64, 0.67, 0.75) } else { col(0.32, 0.35, 0.39, 0.75) });
            dc.DrawRoundedRectangle(&rr(r, 10.0, 10.0), &br, 1.0, None);
            let cy = (r.top + r.bottom) / 2.0;
            title = rf(r.left + 10.0, cy - 10.0, r.right - 10.0, cy + 10.0);
            br.SetColor(&if dark { col(1.0, 1.0, 1.0, 1.0) } else { col(0.10, 0.11, 0.13, 1.0) });
        } else {
            br.SetColor(&col(1.0, 1.0, 1.0, 0.90));
        }
        text(dc, &wn.title, &st.tf_title, title, &br);
    }
    // janela sob o mouse: contorno azul e o título embaixo
    let hover_card = st.hover >= 0 && (st.hover as usize) < st.wins.len() && { let w = &st.wins[st.hover as usize]; w.placeholder || IsIconic(w.h).as_bool() };
    if hover_card && !st.closing && !st.comp_anim {
        let c = current(&st.wins[st.hover as usize]);
        br.SetColor(&ui::destaque_ou(col(0.04, 0.52, 1.0, 1.0)));
        dc.DrawRoundedRectangle(&rr(rf(c.left / k, c.top / k, c.right / k, c.bottom / k), 10.0, 10.0), &br, 3.0, None);
    } else if st.hover >= 0 && (st.hover as usize) < st.wins.len() && !st.closing && !st.comp_anim {
        let wn = &st.wins[st.hover as usize];
        let c = current(wn);
        let d = rf(c.left / k, c.top / k, c.right / k, c.bottom / k);
        let t2 = &wn.title;
        let ttw = st.tf_title.as_ref().map(|tf| ui::text_width(tf, t2)).unwrap_or(0.0);
        if liquid::leopard() {
            // Leopard: a janela clareia um pouco e o título vem numa pílula escura no meio dela
            br.SetColor(&col(1.0, 1.0, 1.0, 0.10));
            dc.FillRectangle(&d, &br);
            let tww = (ttw + 30.0).min(d.right - d.left + 60.0);
            let (cx, cy) = ((d.left + d.right) / 2.0, (d.top + d.bottom) / 2.0);
            let tr_ = rf(cx - tww / 2.0, cy - 13.0, cx + tww / 2.0, cy + 13.0);
            br.SetColor(&col(0.0, 0.0, 0.0, 0.70));
            dc.FillRoundedRectangle(&rr(tr_, 13.0, 13.0), &br);
            br.SetColor(&col(1.0, 1.0, 1.0, 0.95));
            text(dc, t2, &st.tf_title, rf(tr_.left + 15.0, tr_.top, tr_.right - 15.0, tr_.bottom), &br);
        } else {
            br.SetColor(&ui::destaque_ou(col(0.04, 0.52, 1.0, 1.0)));
            dc.DrawRoundedRectangle(&rr(rf(d.left - 3.0, d.top - 3.0, d.right + 3.0, d.bottom + 3.0), 10.0, 10.0), &br, 3.5, None);
            let tww = (ttw + 24.0).min(d.right - d.left + 80.0);
            let cx = (d.left + d.right) / 2.0;
            let mut tr_ = rf(cx - tww / 2.0, d.bottom + 10.0, cx + tww / 2.0, d.bottom + 36.0);
            if tr_.bottom > hd - if dock::posicao() == 0 { dock::reserved_height() as f32 } else { 0.0 } / k {
                tr_.top = d.bottom - 34.0;
                tr_.bottom = d.bottom - 8.0;
            }
            br.SetColor(&col(0.12, 0.12, 0.13, 0.82));
            dc.FillRoundedRectangle(&rr(tr_, 8.0, 8.0), &br);
            br.SetColor(&col(1.0, 1.0, 1.0, 0.95));
            text(dc, t2, &st.tf_title, rf(tr_.left + 12.0, tr_.top, tr_.right - 12.0, tr_.bottom), &br);
        }
    }
    if st.dragging {
        if let Some(dw_idx) = st.drag_desk_win {
            if let Some(dw) = st.desk_wins.get(dw_idx) {
                let dr = floating_drag_rect(st.drag_pos, dw.frame, k);
                br.SetColor(&col(0.0, 0.0, 0.0, 0.35));
                dc.FillRoundedRectangle(&rr(rf(dr.left + 4.0, dr.top + 6.0, dr.right + 4.0, dr.bottom + 8.0), 8.0, 8.0), &br);
                if let Some(bm) = &dw.bmp {
                    let f = dc.GetFactory().unwrap();
                    if let Ok(rg) = f.CreateRoundedRectangleGeometry(&rr(dr, 8.0, 8.0)) {
                        push_op(dc, 0.96, Some(&rg.cast().unwrap()));
                        dc.DrawBitmap(bm, Some(&dr), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
                        dc.PopLayer();
                    }
                } else {
                    br.SetColor(&if ui::dark() { col(0.14, 0.15, 0.18, 0.95) } else { col(0.92, 0.93, 0.95, 0.95) });
                    dc.FillRoundedRectangle(&rr(dr, 8.0, 8.0), &br);
                    br.SetColor(&col(1.0, 1.0, 1.0, 0.95));
                    text(dc, &dw.title, &st.tf_title, rf(dr.left + 10.0, dr.top + 8.0, dr.right - 10.0, dr.bottom - 8.0), &br);
                }
                br.SetColor(&ui::destaque_ou(col(0.04, 0.52, 1.0, 0.95)));
                dc.DrawRoundedRectangle(&rr(dr, 8.0, 8.0), &br, 2.0, None);
            }
        }
    }
}
fn floating_drag_rect(pos: Ponto, frame: RECT, k: f32) -> RectF {
    let fw = ((frame.right - frame.left) as f32 / k.max(0.5)).max(120.0);
    let fh = ((frame.bottom - frame.top) as f32 / k.max(0.5)).max(80.0);
    let pw = fw.min(260.0);
    let ph = (pw * fh / fw).min(180.0);
    rf(pos.x - pw / 2.0, pos.y - ph / 2.0, pos.x + pw / 2.0, pos.y + ph / 2.0)
}
fn hit_window(p: Ponto) -> i32 {
    let st = s();
    for i in (0..st.wins.len()).rev() {
        // a de cima primeiro
        let c = current(&st.wins[i]);
        if p.x >= c.left && p.x < c.right && p.y >= c.top && p.y < c.bottom {
            return i as i32;
        }
    }
    -1
}
// ---- compositor
/// papéis de parede individuais das miniaturas das Mesas: lidos em thread de fundo sem travar a UI
fn load_desk_walls() {
    let st = s();
    st.desk_walls.retain(|k, _| st.desks.iter().any(|d| d.wall_key == *k));
    let mut jobs: Vec<(String, String)> = Vec::new();
    {
        let mut px = DESK_WALLS_PX.lock().unwrap();
        for d in &st.desks {
            if d.wall_path.is_empty() || d.wall_key.is_empty() {
                continue;
            }
            if st.desk_walls.contains_key(&d.wall_key)
                || px.pending.contains(&d.wall_key)
                || px.ready.iter().any(|(k, _)| k == &d.wall_key)
                || jobs.iter().any(|(k, _)| k == &d.wall_key)
            {
                continue;
            }
            px.pending.push(d.wall_key.clone());
            jobs.push((d.wall_key.clone(), d.wall_path.clone()));
        }
    }
    if jobs.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
        }
        for (key, path) in jobs {
            let mut img = ui::load_png(&path);
            if let Some(i) = img.as_mut() {
                ui::downscale(i, 480);
                i.px.shrink_to_fit();
            }
            let mut px = DESK_WALLS_PX.lock().unwrap();
            px.pending.retain(|k| k != &key);
            if let Some(i) = img {
                px.ready.push((key, i));
            }
        }
        unsafe {
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_END);
            CoUninitialize();
        }
        shell::na_interface(Box::new(|| {
            if s().open {
                paint();
            }
        }));
    });
}
fn vis(cd: &IDCompositionDevice) -> Option<IDCompositionVisual> {
    unsafe { cd.CreateVisual().ok().and_then(|v| v.cast().ok()) }
}
fn comp_init() -> bool {
    let st = s();
    if st.ct.is_some() {
        return true;
    }
    let Some(cd) = ui::comp() else { return false };
    unsafe {
        let Ok(ct) = cd.CreateTargetForHwnd(st.wnd, false) else {
            log!("mission control: sem compositor");
            return false;
        };
        let (Some(root), Some(black), Some(wall), Some(wins)) = (vis(&cd), vis(&cd), vis(&cd), vis(&cd)) else { return false };
        let (Ok(wfx), Ok(bfx), Ok(bsc)) = (cd.CreateEffectGroup(), cd.CreateEffectGroup(), cd.CreateScaleTransform()) else { return false };
        if let Some(b) = ui::comp_surface(1, 1, &|dc| dc.Clear(Some(&col(0.0, 0.0, 0.0, 1.0)))) {
            let _ = black.SetContent(&b);
        }
        let _ = black.SetTransform(&bsc);
        let _ = wall.SetEffect(&wfx);
        let _ = root.SetBitmapInterpolationMode(DCOMPOSITION_BITMAP_INTERPOLATION_MODE_LINEAR);
        let _ = root.AddVisual(&black, false, None);
        let _ = root.AddVisual(&wall, true, &black);
        let _ = root.AddVisual(&wins, true, &wall);
        let _ = ct.SetRoot(&root);
        st.cd = Some(cd);
        st.ct = Some(ct);
        st.croot = Some(root);
        st.cblack = Some(black);
        st.cwall = Some(wall);
        st.cwins = Some(wins);
        st.wall_fx = Some(wfx);
        st.bar_fx = Some(bfx);
        st.black_sc = Some(bsc);
    }
    true
}
/// papel de parede (cobrindo a tela) numa superfície parada: desenhado uma vez por papel e tamanho
fn comp_wall(path: &str) {
    let st = s();
    unsafe {
        if let Some(b) = &st.black_sc {
            let _ = b.SetScaleX2(ww());
            let _ = b.SetScaleY2(hh());
        }
    }
    let key = format!("{path}|{}x{}", ww() as i32, hh() as i32);
    if st.wall_surf.is_some() && key == st.wall_key {
        return;
    }
    st.wall_surf = None;
    let (w_, h_) = (ww(), hh());
    st.wall_surf = ui::comp_surface(w_ as i32, h_ as i32, &|dc| unsafe {
        let pre = {
            let mut g = WALL_PX.lock().unwrap();
            if g.0 == path && g.1.is_some() {
                g.0.clear();
                g.1.take()
            } else {
                None
            }
        };
        let img = pre.or_else(|| if path.is_empty() { None } else { ui::load_png(path) });
        let wall = img.as_ref().and_then(|i| ui::bitmap(&dc.cast().unwrap(), i.w, i.h, &i.px));
        match wall {
            Some(wall) => {
                let sz = wall.GetSize();
                let kk = (w_ / sz.width).max(h_ / sz.height);
                dc.DrawBitmap(&wall, Some(&rf((w_ - sz.width * kk) / 2.0, (h_ - sz.height * kk) / 2.0, (w_ + sz.width * kk) / 2.0, (h_ + sz.height * kk) / 2.0)), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
            }
            None => dc.Clear(Some(&col(0.08, 0.12, 0.28, 1.0))),
        }
    });
    st.wall_key = key;
    unsafe {
        if let (Some(cw), Some(ws)) = (&st.cwall, &st.wall_surf) {
            let _ = cw.SetContent(ws);
        }
    }
}
fn free_snap(w: &mut Win) {
    w.sv = None;
    w.ss = None;
    w.snap = None;
}
/// a foto (superfície pronta) entra no visual da janela
fn attach_snap(w: &mut Win, surf: Option<IDCompositionSurface>, sw: u32, sh: u32) -> bool {
    let Some(surf) = surf else { return false };
    let Some(cd) = s().cd.clone() else { return false };
    unsafe {
        if w.sv.is_none() {
            w.sv = vis(&cd);
        }
        if w.ss.is_none() {
            w.ss = cd.CreateScaleTransform().ok();
        }
        let (Some(sv), Some(ss)) = (&w.sv, &w.ss) else { return false };
        let _ = sv.SetContent(&surf);
        let _ = ss.SetCenterX2(0.0);
        let _ = ss.SetCenterY2(0.0);
        let _ = sv.SetTransform(ss);
    }
    w.snap = Some(surf);
    w.sw = sw;
    w.sh = sh;
    true
}
fn snap_win(w: &mut Win) -> bool {
    let dpi = unsafe { GetDpiForWindow(w.h) }.max(96);
    let corner = if unsafe { IsZoomed(w.h) }.as_bool() { 0.0 } else { 8.0 * dpi as f32 / 96.0 };
    let Some((px, sw, sh)) = fotojanela::window(w.h, w.src, corner) else { return false };
    let surf = ui::comp_surface(sw as i32, sh as i32, &|dc| unsafe {
        if let Some(b) = ui::bitmap(&dc.cast().unwrap(), sw, sh, &px) {
            dc.DrawBitmap(&b, Some(&rf(0.0, 0.0, sw as f32, sh as f32)), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
        }
    });
    attach_snap(w, surf, sw, sh)
}
fn snap_all() -> bool {
    let st = s();
    let t0 = anim::now();
    // todas de uma vez pela placa de vídeo; a que falhar, pela CPU
    let hs: Vec<HWND> = st.wins.iter().map(|w| w.h).collect();
    let srcs: Vec<RECT> = st.wins.iter().map(|w| w.src).collect();
    if st.live.is_none() {
        st.live = fotojanela::start(&hs, &srcs);
        st.live_hs = hs.clone();
    }
    let got = fotojanela::grab(st.live.as_ref(), 120);
    // na ordem de agora (a escolhida pode ter ido para cima)
    let mut gpu: Vec<Option<fotojanela::Gpu>> = (0..st.wins.len()).map(|_| None).collect();
    for (kk, g) in got.into_iter().enumerate() {
        if kk >= st.live_hs.len() {
            break;
        }
        if let Some(p) = hs.iter().position(|&h| h == st.live_hs[kk]) {
            gpu[p] = Some(g);
        }
    }
    let mut by_gpu = 0;
    for i in 0..st.wins.len() {
        if let Some(g) = gpu[i].take() {
            if g.surf.is_some() && attach_snap(&mut st.wins[i], g.surf, g.w, g.h) {
                by_gpu += 1;
                continue;
            }
        }
        if !snap_win(&mut st.wins[i]) {
            log!("mission control: sem foto de \"{}\"; quadro a quadro", st.wins[i].title);
            return false;
        }
    }
    log!("mission control: {} fotos ({} pela GPU) em {:.1} ms", st.wins.len(), by_gpu, anim::now() - t0);
    true
}
/// as fotos andam de `from` a `to` pela mola (o mesmo caminho do current()); fundo e barra junto
fn comp_animate() {
    let st = s();
    const K: usize = 32;
    let d = st.dur_ms / 1000.0;
    let mut p: Vec<f32> = (0..K).map(|kk| curve(d * kk as f32 / (K - 1) as f32).min(1.0)).collect();
    p[K - 1] = 1.0;
    let (Some(cwins), Some(cd)) = (st.cwins.clone(), st.cd.clone()) else { return };
    unsafe {
        let _ = cwins.RemoveAllVisuals();
        let mut prev: Option<IDCompositionVisual> = None; // cada uma acima da anterior (wins vai de baixo para cima)
        for w in &st.wins {
            let (Some(sv), Some(ss)) = (&w.sv, &w.ss) else { continue };
            if w.sw == 0 || w.sh == 0 {
                continue;
            }
            let (mut ox, mut oy, mut sx, mut sy) = (vec![0f32; K], vec![0f32; K], vec![0f32; K], vec![0f32; K]);
            for kk in 0..K {
                let r = lerp(&w.from, &w.to, p[kk]);
                ox[kk] = r.left;
                oy[kk] = r.top;
                sx[kk] = (r.right - r.left) / w.sw as f32;
                sy[kk] = (r.bottom - r.top) / w.sh as f32;
            }
            if let Some(a) = ui::comp_curve(&ox, d) {
                let _ = sv.SetOffsetX(&a);
            }
            if let Some(a) = ui::comp_curve(&oy, d) {
                let _ = sv.SetOffsetY(&a);
            }
            if let Some(a) = ui::comp_curve(&sx, d) {
                let _ = ss.SetScaleX(&a);
            }
            if let Some(a) = ui::comp_curve(&sy, d) {
                let _ = ss.SetScaleY(&a);
            }
            let _ = cwins.AddVisual(sv, true, prev.as_ref());
            prev = Some(sv.clone());
        }
        // escurecer do fundo e a barra: abrindo, em 300 ms (ease-out); fechando, junto com a mola
        let dd = if st.closing { d } else { ANIM_MS / 1000.0 };
        let (mut wall, mut barv) = (vec![0f32; K], vec![0f32; K]);
        for kk in 0..K {
            let dim = if st.closing { 1.0 - p[kk] } else { anim::ease_out(kk as f32 / (K - 1) as f32) };
            wall[kk] = 1.0 - 0.22 * dim;
            barv[kk] = dim;
        }
        if let (Some(a), Some(fx)) = (ui::comp_curve(&wall, dd), &st.wall_fx) {
            let _ = fx.SetOpacity(&a);
        }
        if let (Some(a), Some(fx)) = (ui::comp_curve(&barv, dd), &st.bar_fx) {
            let _ = fx.SetOpacity(&a);
            if let Some(v) = &st.s.visual {
                let _ = v.SetEffect(fx); // a barra aparece pela opacidade do compositor, só enquanto anima
            }
        }
        st.comp_anim = true;
        let _ = cd.Commit();
        SetTimer(st.wnd, T_COMP, st.dur_ms as u32 + 20, None);
    }
}
fn comp_reset(wall_op: f32) {
    let st = s();
    unsafe {
        if let Some(c) = &st.cwins {
            let _ = c.RemoveAllVisuals();
        }
        if let Some(f) = &st.wall_fx {
            let _ = f.SetOpacity2(wall_op);
        }
        solta_efeito_barra();
        if let Some(cd) = &st.cd {
            let _ = cd.Commit();
        }
    }
}
/// a barra mexeu no meio da abertura: as miniaturas vivas (quadro a quadro) seguem de onde as fotos estão
fn comp_stop() {
    let st = s();
    if !st.comp_anim {
        return;
    }
    unsafe {
        let _ = KillTimer(st.wnd, T_COMP);
    }
    st.comp_anim = false;
    comp_reset(0.78);
}
/// fim (ou corte) do fade: a barra fica sem efeito nenhum. Só voltar a opacidade a 1 deixava a faixa de Mesas
/// meio transparente até o próximo desenho
fn solta_efeito_barra() {
    if let Some(v) = &s().s.visual {
        unsafe {
            let _ = v.SetEffect(None::<&IDCompositionEffect>);
        }
    }
}
/// as fotos assentaram: as miniaturas vivas entram no mesmo lugar e as fotos saem
fn comp_settle() {
    let st = s();
    unsafe {
        let _ = KillTimer(st.wnd, T_COMP);
    }
    if !st.comp_anim {
        return;
    }
    st.comp_anim = false;
    st.anim_at = anim::now() - st.dur_ms as f64 - 100.0; // progress() = 1
    unsafe {
        if let Some(f) = &st.wall_fx {
            let _ = f.SetOpacity2(0.78);
        }
        solta_efeito_barra();
    }
    paint(); // miniaturas vivas visíveis (e o contorno, se o mouse estiver em cima)
    unsafe {
        let _ = DwmFlush();
        if let Some(c) = &st.cwins {
            let _ = c.RemoveAllVisuals();
        }
        if let Some(cd) = &st.cd {
            let _ = cd.Commit();
        }
    }
}
fn wallpaper_path() -> String {
    let mut p = [0u16; 260];
    unsafe {
        let _ = SystemParametersInfoW(SPI_GETDESKWALLPAPER, p.len() as u32, Some(p.as_mut_ptr() as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
    }
    from_w(&p)
}
fn load_wall_bitmap(path: &str) -> Option<ID2D1Bitmap> {
    if path.is_empty() {
        return None;
    }
    let mut img = ui::load_png(path)?;
    ui::downscale(&mut img, 1920);
    let dc = ui::gpu()?;
    ui::bitmap(&dc.cast().ok()?, img.w, img.h, &img.px)
}

fn ensure_wall_cached(st: &mut S, path: &str) {
    if st.wall_bmp_key != path || st.wall.is_none() {
        st.wall_bmp_key = path.to_string();
        st.wall = load_wall_bitmap(path);
    }
}
fn raise_thumbnail(panel: HWND, win: &mut Win, visible: bool) {
    if win.th == 0 {
        return;
    }
    unsafe {
        // A nova miniatura precisa estar visível antes de soltar a anterior.
        let Ok(top) = DwmRegisterThumbnail(panel, win.h) else { return };
        let props = thumb_props(win.from, win.src, visible, 255);
        if DwmUpdateThumbnailProperties(top, &props).is_ok() {
            let _ = DwmUnregisterThumbnail(win.th);
            win.th = top;
        } else {
            let _ = DwmUnregisterThumbnail(top);
        }
    }
}

fn close(pick: HWND) {
    let st = s();
    if !st.open || st.closing {
        return;
    }
    st.closing = true;
    MC_OPEN.store(false, std::sync::atomic::Ordering::Release);
    st.pick = pick;
    st.hover = -1;
    for i in 0..st.wins.len() {
        st.wins[i].from = current(&st.wins[i]);
        st.wins[i].to = frame_f(&st.wins[i]);
    }
    // a escolhida volta por cima das outras
    if !pick.0.is_null() {
        if let Some(i) = st.wins.iter().position(|w| w.h == pick) {
            if i + 1 < st.wins.len() {
                let mut w = st.wins.remove(i);
                raise_thumbnail(st.wnd, &mut w, !st.comp_anim);
                st.wins.push(w);
            }
        }
    }
    st.bar_from = bar_now();
    st.bar_to = 0.0;
    st.scrub_active = false;
    st.scrub_settle_target = None;
    st.scrub_raw = 0.0;
    st.scrub_p = 0.0;
    st.scrub_vel = 0.0;
    st.anim_at = anim::now();
    if st.closing_for_switch {
        st.dur_ms = if anim::reduce_motion() { 60.0 } else { 160.0 };
    } else if liquid::on() {
        st.dur_ms = 260.0; // Tahoe: sair em ~0,28 s
    }
    // O painel é TOPMOST. Ative a janela real por baixo dele enquanto a
    // miniatura cresce, para que a janela anterior não apareça na saída.
    // Cartões do Exposé podem precisar de outra Mesa ou de restauração.
    if !pick.0.is_null() && st.wins.iter().any(|w| w.h == pick && !w.placeholder) {
        shell::traz_pra_frente(pick);
    }
    if st.comp {
        let ok = st.comp_anim || snap_all(); // abrindo ainda: as fotos de agora servem
        if ok {
            ui::frame_clock(st.wnd, WM_MC_FRAME, false);
            comp_animate();
            paint(); // esconde as miniaturas vivas (as fotos já estão no lugar delas)
            return;
        }
        st.comp = false; // sem foto: o jeito antigo
        st.comp_anim = false;
        comp_reset(0.78);
        if st.wall.is_none() {
            st.wall = load_wall_bitmap(&wallpaper_path()); // o fundo agora é desenhado pelo paint
        }
    }
    ui::frame_clock(st.wnd, WM_MC_FRAME, true);
}
fn refresh_after_move_into_cur(moved_hwnd: HWND, drop_px: RectF) {
    for _ in 0..6 {
        let mut cloak = 0u32;
        if unsafe { DwmGetWindowAttribute(moved_hwnd, DWMWA_CLOAKED, &mut cloak as *mut _ as *mut _, 4) }.is_ok() && cloak == 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    let st = s();
    let mut prev_pos: HashMap<isize, RectF> = HashMap::new();
    for w in &st.wins {
        prev_pos.insert(w.h.0 as isize, current(w));
    }
    collect();
    for w in st.wins.iter_mut() {
        if w.h == moved_hwnd {
            w.from = drop_px;
        } else if let Some(&p) = prev_pos.get(&(w.h.0 as isize)) {
            w.from = p;
        } else {
            w.from = frame_f(w);
        }
    }
    comp_stop();
    st.bar_from = bar_now();
    layout(st.bar_to);
    st.anim_at = anim::now();
    ui::frame_clock(st.wnd, WM_MC_FRAME, true);
    crate::sombras::workspace_changed();
}
fn finish() {
    let st = s();
    ui::frame_clock(st.wnd, WM_MC_FRAME, false);
    let mut switched_by_expose = false;
    unsafe {
        let _ = KillTimer(st.wnd, T_COMP);
        let _ = KillTimer(st.wnd, T_DESK_SNAP);
        let _ = KillTimer(st.wnd, T_WS_SETTLE);
        if !st.pick.0.is_null() && IsWindow(st.pick).as_bool() {
            let pick = std::mem::take(&mut st.pick);
            let mut cloak = 0u32;
            if app_expose() && DwmGetWindowAttribute(pick, DWMWA_CLOAKED, &mut cloak as *mut _ as *mut _, 4).is_ok() && cloak & DWM_CLOAKED_SHELL != 0 {
                crate::sombras::prepare_workspace_switch();
                switched_by_expose = crate::mesas::switch_to_window(pick);
            }
            let mut restored_by_genie = false;
            if IsIconic(pick).as_bool() {
                restored_by_genie = crate::genio::restore_auto(pick);
                if !restored_by_genie {
                    let _ = ShowWindowAsync(pick, SW_RESTORE);
                }
            }
            if !restored_by_genie && GetForegroundWindow() != pick {
                shell::traz_pra_frente(pick);
                let _ = SetForegroundWindow(pick);
            }
            log!("mission control: seleção em primeiro plano antes de ocultar = {}", GetForegroundWindow() == pick);
        }
        // Mantenha o último quadro completo até o painel sair da tela.
        st.open = false;
        let _ = ShowWindow(st.wnd, SW_HIDE);
        if !st.x_wnd.0.is_null() {
            let _ = ShowWindow(st.x_wnd, SW_HIDE);
        }
    }
    st.comp_anim = false;
    if let Some(l) = st.live.take() {
        fotojanela::stop(l);
        st.live_hs.clear();
    }
    for w in st.wins.iter_mut() {
        unregister(w);
        free_snap(w);
    }
    st.wins.clear();
    st.desk_wins.clear();
    for f in st.fly.drain(..) {
        unsafe {
            let _ = DwmUnregisterThumbnail(f.th);
        }
    }
    st.drag = -1;
    st.drag_desk_win = None;
    st.dragging = false;
    st.drop_target = DropTarget::None;
    st.hover = -1;
    st.hover_desk = -1;
    st.hover_desk_win = None;
    st.closing = false;
    st.closing_for_switch = false;
    st.pending_ws_dir = 0;
    st.ws_switch_grace = None;
    MC_OPEN.store(false, std::sync::atomic::Ordering::Release);
    st.scrub_active = false;
    st.scrub_settle_target = None;
    st.scrub_raw = 0.0;
    st.scrub_p = 0.0;
    st.scrub_vel = 0.0;
    st.x_for = HWND::default();
    st.x_hot = false;
    if st.cd.is_some() && st.cwins.is_some() {
        comp_reset(1.0);
    }
    crate::ilha::set_overview(false);
    crate::menubar::set_overview(HMONITOR::default());
    let sync_after = MC_BLOCKING_REVEAL.swap(false, std::sync::atomic::Ordering::AcqRel) || switched_by_expose;
    if sync_after && !mesa::sync_workspace_change() {
        crate::sombras::workspace_changed();
    }
}
fn px_of(l: LPARAM) -> Ponto {
    pt(get_x_lparam(l) as f32, get_y_lparam(l) as f32)
}
// ---- X para fechar a janela sob o mouse (como no Mac: no canto de cima à esquerda da miniatura). É uma janela
// própria por cima de tudo: as miniaturas do DWM ficam acima do desenho do Mission Control.
fn draw_x() {
    let st = s();
    if st.x_wnd.0.is_null() {
        return;
    }
    let k = sc();
    let n = (X_D * k).ceil() as i32;
    unsafe {
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: n, biHeight: -n, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let mem = CreateCompatibleDC(None);
        let Ok(dib) = CreateDIBSection(mem, &bi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(mem);
            return;
        };
        let old = SelectObject(mem, dib);
        let props = D2D1_RENDER_TARGET_PROPERTIES { r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT, pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0, ..Default::default() };
        if let Ok(rt) = ui::d2d().CreateDCRenderTarget(&props) {
            let rc = RECT { left: 0, top: 0, right: n, bottom: n };
            if rt.BindDC(mem, &rc).is_ok() {
                rt.BeginDraw();
                rt.Clear(Some(&col(0.0, 0.0, 0.0, 0.0)));
                if let Ok(br) = rt.CreateSolidColorBrush(&col(0.0, 0.0, 0.0, 0.0), None) {
                    // cinza da Apple (systemGray5/4 no claro) com o X cinza-escuro, um pouco mais escuro com o mouse em cima
                    let c = n as f32 / 2.0;
                    let (r, x) = (c - 2.0 * k, 5.2 * k);
                    br.SetColor(&col(0.0, 0.0, 0.0, 0.18)); // sombra leve
                    rt.FillEllipse(&ell(pt(c, c + k), r + 0.5 * k, r + 0.5 * k), &br);
                    br.SetColor(&if st.x_hot { col(0.82, 0.82, 0.84, 1.0) } else { col(0.90, 0.90, 0.92, 0.96) });
                    rt.FillEllipse(&ell(pt(c, c), r, r), &br);
                    br.SetColor(&col(0.0, 0.0, 0.0, 0.10));
                    rt.DrawEllipse(&ell(pt(c, c), r - 0.5, r - 0.5), &br, 1.0, None);
                    br.SetColor(&col(0.24, 0.24, 0.26, 1.0));
                    let round = ui::d2d().CreateStrokeStyle(&D2D1_STROKE_STYLE_PROPERTIES { startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, ..Default::default() }, None).ok();
                    draw_strokes(&rt, &br, &[(pt(c - x, c - x), pt(c + x, c + x)), (pt(c - x, c + x), pt(c + x, c - x))], 2.2 * k, round.as_ref());
                }
                let _ = rt.EndDraw(None, None);
            }
        }
        let src = POINT { x: 0, y: 0 };
        let sz = SIZE { cx: n, cy: n };
        let bf = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: 1 };
        let _ = UpdateLayeredWindow(st.x_wnd, None, None, Some(&sz), mem, Some(&src), COLORREF(0), Some(&bf), ULW_ALPHA);
        SelectObject(mem, old);
        let _ = DeleteObject(dib);
        let _ = DeleteDC(mem);
    }
}
fn place_x() {
    let st = s();
    if st.x_wnd.0.is_null() {
        return;
    }
    let show = st.open && !st.closing && !st.comp_anim && st.hover >= 0 && (st.hover as usize) < st.wins.len();
    unsafe {
        if !show {
            if IsWindowVisible(st.x_wnd).as_bool() {
                let _ = ShowWindow(st.x_wnd, SW_HIDE);
            }
            st.x_for = HWND::default();
            st.x_hot = false;
            return;
        }
        let wn = &st.wins[st.hover as usize];
        let c = current(wn);
        let k = sc();
        let n = (X_D * k).ceil() as i32;
        let (x, y) = (st.mon.left + (c.left + 6.0 * k).round() as i32 - n / 2, st.mon.top + (c.top + 6.0 * k).round() as i32 - n / 2);
        let fresh = st.x_for != wn.h || !IsWindowVisible(st.x_wnd).as_bool();
        st.x_for = wn.h;
        if fresh {
            draw_x();
        }
        let _ = SetWindowPos(st.x_wnd, HWND_TOPMOST, x, y, n, n, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
}
/// clicou no X: pede para a janela fechar e ela sai do Mission Control (as outras se rearrumam). Se ela não fechar
/// (pergunta se quer salvar), o Mission Control fecha com ela na frente para responder.
fn close_hovered() {
    let st = s();
    let t = st.x_for;
    if t.0.is_null() || st.closing {
        return;
    }
    log!("mission control: fechando janela pelo X");
    unsafe {
        let _ = PostMessageW(t, WM_CLOSE, WPARAM(0), LPARAM(0));
    }
    if let Some(i) = st.wins.iter().position(|w| w.h == t) {
        let mut w = st.wins.remove(i);
        unregister(&mut w);
        free_snap(&mut w);
    }
    st.hover = -1;
    st.x_for = HWND::default();
    st.x_hot = false;
    unsafe {
        let _ = ShowWindow(st.x_wnd, SW_HIDE);
    }
    if !st.wins.is_empty() {
        retarget(st.bar_to);
    } else {
        paint();
    }
    st.x_pending = t;
    unsafe {
        SetTimer(st.wnd, T_XCHECK, 500, None);
    }
}
unsafe extern "system" fn x_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    let st = s();
    match m {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize), // o Mission Control continua ativo (perder o foco o fecharia)
        WM_MOUSEMOVE => {
            if !st.x_hot {
                st.x_hot = true;
                draw_x();
                let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut t);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE_ => {
            st.x_hot = false;
            draw_x();
            LRESULT(0)
        }
        WM_LBUTTONDOWN => LRESULT(0),
        WM_LBUTTONUP => {
            close_hovered();
            LRESULT(0)
        }
        WM_SETCURSOR => {
            SetCursor(LoadCursorW(None, IDC_ARROW).unwrap_or_default());
            LRESULT(1)
        }
        _ => DefWindowProcW(h, m, w_, l),
    }
}
unsafe extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    let st = s();
    match m {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(h, &mut ps);
            let _ = EndPaint(h, &ps);
            paint();
            LRESULT(0)
        }
        WM_TIMER => {
            if w_.0 == T_XCHECK {
                // a janela fechada pelo X ainda está aberta: ela está perguntando algo
                let _ = KillTimer(h, T_XCHECK);
                let p = st.x_pending;
                if !p.0.is_null() && IsWindow(p).as_bool() && IsWindowVisible(p).as_bool() && st.open && !st.closing {
                    close(p);
                }
                st.x_pending = HWND::default();
                return LRESULT(0);
            }
            if w_.0 == T_DESK_SNAP {
                step_desk_snap();
                return LRESULT(0);
            }
            if w_.0 == T_WS_SETTLE {
                let _ = KillTimer(h, T_WS_SETTLE);
                if st.open && !st.closing && bar() {
                    collect();
                    collect_desk_wins();
                    layout(st.bar_to);
                    for w in st.wins.iter_mut() {
                        w.from = w.to;
                    }
                    paint();
                }
                return LRESULT(0);
            }
            if w_.0 == T_COMP {
                let _ = KillTimer(h, T_COMP);
                if st.closing {
                    if st.comp_anim {
                        finish();
                    }
                } else {
                    comp_settle();
                }
            }
            LRESULT(0)
        }
        WM_MC_FRAME => {
            ui::frame_ack(h, WM_MC_FRAME);
            if let Some(target) = st.scrub_settle_target {
                let now = anim::now();
                let dt = ((now - st.scrub_last_ms) / 1000.0).clamp(0.001, 0.05) as f32;
                st.scrub_last_ms = now;
                let omega = 22.0f32;
                let dist = st.scrub_p - target;
                let c = st.scrub_vel + omega * dist;
                let dec = (-omega * dt).exp();
                let next = (dist + c * dt) * dec;
                st.scrub_vel = (c - omega * (dist + c * dt)) * dec;
                st.scrub_p = target + next;
                paint();
                if next.abs() < 0.002 && st.scrub_vel.abs() < 0.02 {
                    st.scrub_settle_target = None;
                    st.scrub_p = target;
                    st.scrub_vel = 0.0;
                    ui::frame_clock(h, WM_MC_FRAME, false);
                    if target < 0.5 || st.closing {
                        finish();
                    } else {
                        st.anim_at = anim::now() - st.dur_ms as f64 - 100.0;
                        paint();
                    }
                }
                return LRESULT(0);
            }
            let done = anim::now() - st.anim_at >= st.dur_ms as f64 + 20.0 && st.fly.is_empty();
            if st.closing && done {
                paint();
                finish();
                return LRESULT(0);
            }
            paint();
            if done {
                ui::frame_clock(h, WM_MC_FRAME, false);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            if st.closing || st.comp_anim {
                return LRESULT(0);
            }
            L_DOWN.store(true, std::sync::atomic::Ordering::Relaxed);
            let p = px_of(l);
            let k = sc();
            st.drag = hit_window(p);
            st.drag_desk_win = None;
            st.dragging = false;
            st.drop_target = DropTarget::None;
            if st.drag >= 0 {
                st.drag_start = p;
                st.drag_pos = pt(p.x / k, p.y / k);
                let c = current(&st.wins[st.drag as usize]);
                st.drag_base = c;
                st.drag_grab = pt((p.x - c.left) / (c.right - c.left).max(1.0), (p.y - c.top) / (c.bottom - c.top).max(1.0));
                SetCapture(h);
            } else if bar() && bar_now() >= 0.5 {
                let d = pt(p.x / k, p.y / k);
                if let Some(dw_idx) = hit_desk_win(d, k) {
                    st.drag_desk_win = Some(dw_idx);
                    st.drag_start = p;
                    st.drag_pos = d;
                    SetCapture(h);
                }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if st.closing {
                return LRESULT(0);
            }
            let p = px_of(l);
            if st.drag >= 0 && (st.drag as usize) < st.wins.len() && GetKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000 != 0 {
                if !st.dragging && (p.x - st.drag_start.x).hypot(p.y - st.drag_start.y) > 6.0 {
                    st.dragging = true;
                    // por cima das outras (a miniatura registrada por último fica em cima)
                    let w = &mut st.wins[st.drag as usize];
                    if w.th != 0 {
                        let _ = DwmUnregisterThumbnail(w.th);
                        w.th = DwmRegisterThumbnail(st.wnd, w.h).unwrap_or(0);
                    }
                    st.hover = -1;
                    st.hover_desk_win = None;
                }
                if st.dragging {
                    let k = sc();
                    let over_bar = bar() && p.y < bar_height_px(st.bar_to) + 4.0;
                    if over_bar && st.bar_to == 0.0 {
                        retarget(1.0); // a faixa abre para receber a janela
                    }
                    // encolhe chegando perto da faixa (como no Mac), até uns 35%
                    let b1 = bar_height_px(1.0);
                    let kk = 1.0 - 0.65 * ((b1 + 220.0 * k - p.y) / (220.0 * k)).clamp(0.0, 1.0);
                    let (bw, bh) = ((st.drag_base.right - st.drag_base.left) * kk, (st.drag_base.bottom - st.drag_base.top) * kk);
                    let r = rf(p.x - st.drag_grab.x * bw, p.y - st.drag_grab.y * bh, p.x - st.drag_grab.x * bw + bw, p.y - st.drag_grab.y * bh + bh);
                    let w = &mut st.wins[st.drag as usize];
                    w.from = r;
                    w.to = r;
                    let d = pt(p.x / k, p.y / k);
                    let dt = if bar() && st.bar_to == 1.0 {
                        let desk_rects: Vec<RectF> = (0..st.desks.len()).map(|i| desk_thumb_rect(i, k)).collect();
                        let plus_r = plus_box_rect(k, bar_now());
                        match resolve_desk_drop_target(d, bar_height_px(1.0) / k, &desk_rects, plus_r, st.cur) {
                            DropTarget::Desk(i) if i == st.cur => DropTarget::None,
                            other => other,
                        }
                    } else {
                        DropTarget::None
                    };
                    if dt != st.drop_target {
                        st.drop_target = dt;
                        st.hover_desk = match dt {
                            DropTarget::Desk(i) => i as i32,
                            _ => -1,
                        };
                        st.hover_x = false;
                    }
                    if !st.open {
                        return LRESULT(0);
                    }
                    ui::frame_clock(h, WM_MC_FRAME, true);
                    paint();
                    return LRESULT(0);
                }
            }
            if let Some(dw_idx) = st.drag_desk_win {
                if dw_idx < st.desk_wins.len() && GetKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000 != 0 {
                    if !st.dragging && (p.x - st.drag_start.x).hypot(p.y - st.drag_start.y) > 6.0 {
                        st.dragging = true;
                        st.hover = -1;
                        st.hover_x = false;
                        st.hover_desk_win = None;
                    }
                    if st.dragging {
                        let k = sc();
                        let d = pt(p.x / k, p.y / k);
                        st.drag_pos = d;
                        let desk_rects: Vec<RectF> = (0..st.desks.len()).map(|i| desk_thumb_rect(i, k)).collect();
                        let plus_r = plus_box_rect(k, bar_now());
                        let dt = resolve_desk_drop_target(d, bar_height_px(1.0) / k, &desk_rects, plus_r, st.cur);
                        st.drop_target = dt;
                        st.hover_desk = match dt {
                            DropTarget::Desk(i) => i as i32,
                            _ => -1,
                        };
                        st.hover_x = false;
                        paint();
                        return LRESULT(0);
                    }
                }
            }
            let hv = if st.comp_anim { -1 } else { hit_window(p) };
            let mut need_paint = false;
            if hv != st.hover {
                st.hover = hv;
                need_paint = true;
            }
            {
                let k = sc();
                let d = pt(p.x / k, p.y / k);
                let hd = if bar() && st.bar_to == 1.0 { hit_desk(d, k) } else { -1 };
                let hx = hd >= 0 && over_close(hd as usize, d, k);
                let hdw = if bar() && st.bar_to == 1.0 && !hx { hit_desk_win(d, k) } else { None };
                if hd != st.hover_desk || hx != st.hover_x || hdw != st.hover_desk_win {
                    st.hover_desk = hd;
                    st.hover_x = hx;
                    st.hover_desk_win = hdw;
                    need_paint = true;
                }
            }
            if need_paint {
                paint();
            }
            let over_bar = bar() && p.y < bar_height_px(st.bar_to) + 4.0;
            if over_bar && st.bar_to == 0.0 {
                retarget(1.0);
            } else if bar() && !over_bar && st.bar_to == 1.0 && p.y > bar_height_px(1.0) + 30.0 {
                retarget(0.0);
            }
            let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut tme);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if st.closing {
                return LRESULT(0);
            }
            // o botão desceu em outra janela (ex.: o clique na Central de Controle que abriu o Mission Control): sem este
            // filtro, o "subir" caía aqui e fechava na hora — só funcionava segurando o clique (issue #99)
            if !L_DOWN.swap(false, std::sync::atomic::Ordering::Relaxed) {
                return LRESULT(0);
            }
            let p = px_of(l);
            let k = sc();
            if GetCapture() == h {
                let _ = ReleaseCapture();
            }
            if st.dragging && st.drag >= 0 && (st.drag as usize) < st.wins.len() {
                let dw = st.drag as usize;
                let target = std::mem::take(&mut st.drop_target);
                st.drag = -1;
                st.dragging = false;
                st.hover_desk = -1;
                let now = st.wins[dw].to;
                let dest_opt = match target {
                    DropTarget::NewDesk => {
                        if mesas::create() {
                            load_desks();
                            load_desk_walls();
                            st.desks.len().checked_sub(1)
                        } else {
                            None
                        }
                    }
                    DropTarget::Desk(i) if i < st.desks.len() && i != st.cur => Some(i),
                    _ => None,
                };
                if let Some(desk) = dest_opt {
                    let (moved_h, moved_frame, moved_src, moved_title) = (st.wins[dw].h, st.wins[dw].frame, st.wins[dw].src, st.wins[dw].title.clone());
                    if mesas::move_window(moved_h, desk) {
                        // solta na outra Mesa: voa até a miniatura dela
                        log!("mission control: \"{}\" levada para a mesa {}", moved_title, desk + 1);
                        let dr = desk_thumb_rect(desk, k);
                        let (cx, cy) = ((dr.left + dr.right) / 2.0 * k, (dr.top + dr.bottom) / 2.0 * k);
                        let tw_ = (dr.right - dr.left) * k * 0.45;
                        let th = tw_ * (now.bottom - now.top) / (now.right - now.left).max(1.0);
                        let mut w = st.wins.remove(dw);
                        st.fly.push(Fly { th: w.th, src: w.src, from: now, to: rf(cx - tw_ / 2.0, cy - th / 2.0, cx + tw_ / 2.0, cy + th / 2.0), t0: anim::now() });
                        w.th = 0;
                        unregister(&mut w);
                        free_snap(&mut w);
                        st.hover = -1;
                        if let Some(dwin) = st.desk_wins.iter_mut().find(|x| x.h == moved_h) {
                            dwin.desk_idx = desk;
                            if dwin.bmp.is_none() {
                                dwin.snap_tried = false;
                            }
                        } else {
                            let key = (moved_h.0 as isize, moved_frame.right - moved_frame.left, moved_frame.bottom - moved_frame.top);
                            let bmp = desk_win_cache_get(&mut st.desk_win_bmp_cache, key).map(|(_, b)| b);
                            st.desk_wins.push(DeskWin {
                                h: moved_h,
                                desk_idx: desk,
                                frame: moved_frame,
                                src: moved_src,
                                title: moved_title,
                                bmp,
                                snap_tried: false,
                            });
                        }
                        if !st.wnd.0.is_null() && st.desk_wins.iter().any(|x| !x.snap_tried) {
                            let _ = SetTimer(st.wnd, T_DESK_SNAP, 25, None);
                        }
                        crate::sombras::workspace_changed();
                        if !st.wins.is_empty() {
                            retarget(st.bar_to);
                        } else {
                            st.anim_at = anim::now();
                            ui::frame_clock(h, WM_MC_FRAME, true);
                        }
                        return LRESULT(0);
                    }
                }
                // solta em outro lugar: volta para o lugar dela na arrumação
                retarget(st.bar_to);
                if dw < st.wins.len() {
                    st.wins[dw].from = now;
                }
                return LRESULT(0);
            }
            if let Some(dw_idx) = st.drag_desk_win.take() {
                if st.dragging {
                    st.dragging = false;
                    let target = std::mem::take(&mut st.drop_target);
                    st.hover_desk = -1;
                    if let Some((h, src_desk, frame, title)) = st.desk_wins.get(dw_idx).map(|w| (w.h, w.desk_idx, w.frame, w.title.clone())) {
                        let dest_opt = match target {
                            DropTarget::NewDesk => {
                                if mesas::create() {
                                    load_desks();
                                    load_desk_walls();
                                    st.desks.len().checked_sub(1)
                                } else {
                                    None
                                }
                            }
                            DropTarget::Desk(i) if i < st.desks.len() => Some(i),
                            _ => None,
                        };
                        if let Some(dest_idx) = dest_opt {
                            if dest_idx != src_desk && mesas::move_window(h, dest_idx) {
                                log!("mission control: \"{}\" levada da mesa {} para a mesa {}", title, src_desk + 1, dest_idx + 1);
                                if let Some(dwin) = st.desk_wins.get_mut(dw_idx) {
                                    dwin.desk_idx = dest_idx;
                                }
                                if dest_idx == st.cur {
                                    let dr = floating_drag_rect(st.drag_pos, frame, k);
                                    let drop_px = rf(dr.left * k, dr.top * k, dr.right * k, dr.bottom * k);
                                    refresh_after_move_into_cur(h, drop_px);
                                } else if src_desk == st.cur {
                                    if let Some(wi) = st.wins.iter().position(|w| w.h == h) {
                                        let mut w = st.wins.remove(wi);
                                        unregister(&mut w);
                                        free_snap(&mut w);
                                    }
                                    st.hover = -1;
                                    if !st.wins.is_empty() {
                                        retarget(st.bar_to);
                                    } else {
                                        paint();
                                    }
                                    crate::sombras::workspace_changed();
                                } else {
                                    crate::sombras::workspace_changed();
                                    paint();
                                }
                                return LRESULT(0);
                            }
                        }
                    }
                    paint();
                    return LRESULT(0);
                }
            }
            st.drag = -1;
            st.drop_target = DropTarget::None;
            let d = pt(p.x / k, p.y / k);
            if !bar() {
                // Exposé do app: só janelas
                let hit = hit_window(p);
                close(if hit >= 0 { st.wins[hit as usize].h } else { HWND::default() });
                return LRESULT(0);
            }
            let pr = plus_box_rect(k, bar_now());
            if d.x >= pr.left - 6.0 && d.x <= pr.right + 6.0 && d.y >= pr.top - 6.0 && d.y <= pr.bottom + 6.0 {
                // nova mesa: como no Mac, cria e continua aqui
                if mesas::create() {
                    load_desks();
                    load_desk_walls();
                    collect_desk_wins();
                    paint();
                } else {
                    close(HWND::default());
                    win_ctrl(VIRTUAL_KEY(b'D' as u16));
                }
                return LRESULT(0);
            }
            if bar_now() >= 0.5 && st.desks.len() > 1 {
                // X: fecha a Mesa; as janelas dela vão para a vizinha
                for i in 0..st.desks.len() {
                    if over_close(i, d, k) && i as i32 == st.hover_desk {
                        let cur = i == st.cur;
                        if cur {
                            mesa::pause_reveal_for_slide();
                            MC_BLOCKING_REVEAL.store(true, std::sync::atomic::Ordering::Release);
                            st.closing_for_switch = true;
                            crate::sombras::prepare_workspace_switch();
                        }
                        if mesas::remove(i) {
                            log!("mission control: mesa {} fechada", i + 1);
                            if cur {
                                close(HWND::default());
                                return LRESULT(0);
                            }
                            load_desks();
                            load_desk_walls();
                            collect_desk_wins();
                            st.hover_desk = -1;
                            st.hover_x = false;
                            paint();
                        } else {
                            // sem a interface interna: vai até a mesa e fecha com Win+Ctrl+F4
                            let delta = i as i32 - st.cur as i32;
                            mesa::pause_reveal_for_slide();
                            MC_BLOCKING_REVEAL.store(true, std::sync::atomic::Ordering::Release);
                            st.closing_for_switch = true;
                            crate::sombras::prepare_workspace_switch();
                            close(HWND::default());
                            for _ in 0..delta.abs() {
                                win_ctrl(if delta > 0 { VK_RIGHT } else { VK_LEFT });
                            }
                            win_ctrl(VK_F4);
                        }
                        return LRESULT(0);
                    }
                }
            }
            if p.y < bar_height_px(bar_now()) {
                // trocar de mesa
                for i in 0..st.desks.len() {
                    let mut r = if bar_now() < 0.5 { desk_label_rect(i, k) } else { desk_thumb_rect(i, k) };
                    r.bottom += if bar_now() >= 0.5 { 30.0 } else { 0.0 };
                    if d.x >= r.left && d.x < r.right && d.y >= r.top && d.y < r.bottom {
                        let delta = i as i32 - st.cur as i32;
                        close_and_switch_desk(i, delta);
                        return LRESULT(0);
                    }
                }
                return LRESULT(0);
            }
            let hit = hit_window(p);
            close(if hit >= 0 { st.wins[hit as usize].h } else { HWND::default() }); // clicar no vazio volta para a mesa
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            close(HWND::default());
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if w_.0 as u16 == VK_ESCAPE.0 {
                close(HWND::default());
            }
            if w_.0 as u16 == VK_RETURN.0 && st.hover >= 0 {
                close(st.wins[st.hover as usize].h);
            }
                        // setas e Tab movem a seleção entre as janelas (o hover do mouse é o mesmo estado)
            let k = w_.0 as u16;
            let dir: Option<(f32, f32)> = if k == VK_LEFT.0 { Some((-1.0, 0.0)) } else if k == VK_RIGHT.0 { Some((1.0, 0.0)) } else if k == VK_UP.0 { Some((0.0, -1.0)) } else if k == VK_DOWN.0 { Some((0.0, 1.0)) } else { None };
            if st.closing || st.comp_anim || st.wins.is_empty() {
                return LRESULT(0);
            }
            let n = st.wins.len() as i32;
            let mut novo = st.hover;
            if k == VK_TAB.0 {
                let back = GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000 != 0;
                novo = if st.hover < 0 { if back { n - 1 } else { 0 } } else { (st.hover + if back { n - 1 } else { 1 }) % n };
            } else if let Some((dx, dy)) = dir {
                if st.hover < 0 {
                    novo = 0;
                } else {
                    let c = current(&st.wins[st.hover as usize]);
                    let (cx, cy) = ((c.left + c.right) / 2.0, (c.top + c.bottom) / 2.0);
                    let mut melhor = f32::MAX;
                    for (i, w) in st.wins.iter().enumerate() {
                        if i as i32 == st.hover {
                            continue;
                        }
                        let r = current(w);
                        let (ox, oy) = ((r.left + r.right) / 2.0 - cx, (r.top + r.bottom) / 2.0 - cy);
                        let (along, across) = if dx != 0.0 { (ox * dx, oy.abs()) } else { (oy * dy, ox.abs()) };
                        if along <= 1.0 {
                            continue;
                        }
                        let d = along + across * 2.0;
                        if d < melhor {
                            melhor = d;
                            novo = i as i32;
                        }
                    }
                }
            }
            if novo != st.hover {
                st.hover = novo;
                paint();
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            let in_ws_grace = st.ws_switch_grace.is_some_and(|at| at.elapsed().as_millis() < 300);
            if (w_.0 & 0xFFFF) as u32 == WA_INACTIVE && st.open && !st.closing && !st.scrub_active && !in_ws_grace {
                close(HWND::default());
            }
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_ACTIVATE as isize),
        _ => DefWindowProcW(h, m, w_, l),
    }
}
/// o monitor de onde o Mission Control foi chamado (o do ponteiro, como no Mac), com o primário de reserva
fn primary_mon() -> RECT {
    unsafe {
        let mut p = POINT::default();
        let hm = if GetCursorPos(&mut p).is_ok() {
            MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST)
        } else {
            MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY)
        };
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(hm, &mut mi);
        mi.rcMonitor
    }
}
/// antes da primeira abertura (o Shell já pronto e parado): o fundo do compositor (o papel de parede no tamanho da tela)
/// e o das miniaturas das Mesas. Antes, a primeira abertura lia e desenhava tudo na hora.
pub fn warm() {
    let st = s();
    if st.open || st.wnd.0.is_null() {
        return;
    }
    st.mon = primary_mon();
    load_desks();
    load_desk_walls();
    let path = current_desk_wall_path();
    let t0 = anim::now();
    if shell::setting("mc_motor", "composicao") == "composicao" && comp_init() {
        let p = path.clone();
        std::thread::spawn(move || {
            // ler e decodificar o arquivo fora da interface; desenhar na superfície, nela
            unsafe {
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
            }
            let ci = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            let t1 = anim::now();
            let img = if p.is_empty() { None } else { ui::load_png(&p) };
            if ci.is_ok() {
                unsafe { CoUninitialize() };
            }
            unsafe {
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_END);
            }
            if img.is_some() {
                *WALL_PX.lock().unwrap() = (p.clone(), img);
            }
            let lido = anim::now() - t1;
            shell::na_interface(Box::new(move || {
                if s().open {
                    return;
                }
                let t2 = anim::now();
                comp_wall(&p);
                *WALL_PX.lock().unwrap() = (String::new(), None); // já pronto: solta
                log!("mission control: papel de parede lido em {:.0} ms (fora da interface), desenhado em {:.1} ms", lido, anim::now() - t2);
            }));
        });
    }
    log!("mission control: preparado antes de abrir em {:.1} ms", anim::now() - t0);
}
fn formats() {
    let st = s();
    let td = ui::format(15.0, DWRITE_FONT_WEIGHT_MEDIUM, false, DWRITE_TEXT_ALIGNMENT_CENTER);
    let tt = ui::format(13.0, DWRITE_FONT_WEIGHT_MEDIUM, false, DWRITE_TEXT_ALIGNMENT_CENTER);
    unsafe {
        let _ = td.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        let _ = tt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        // títulos longos são cortados (uma linha só)
        let trim = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
        let _ = comum::cjk::quebrar(&tt, DWRITE_WORD_WRAPPING_NO_WRAP);
        let _ = tt.SetTrimming(&trim, None);
    }
    st.tf_desk = Some(td);
    st.tf_title = Some(tt);
}
pub fn create(hi: HINSTANCE) -> bool {
    let st = s();
    unsafe {
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hi, lpszClassName: w!("ShellMissionControl"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() });
        // WS_EX_TRANSPARENT (sem WS_EX_LAYERED o clique continua chegando): apps feitos com Chromium param de desenhar
        // quando se acham cobertos; janelas "transparentes" não contam como cobertura, e as miniaturas continuam vivas
        st.wnd = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP | WS_EX_TRANSPARENT, w!("ShellMissionControl"), w!("Mission Control"), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        if st.wnd.0.is_null() {
            return false;
        }
        apps::ours().push(st.wnd);
        st.s.hwnd = st.wnd;
        ui::gpu_soltar_escondida(&mut st.s as *mut _); // escondido há 2 min: solta os buffers da tela cheia
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(x_proc), hInstance: hi, lpszClassName: w!("ShellMissionControlFechar"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() });
        st.x_wnd = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED, w!("ShellMissionControlFechar"), w!(""), WS_POPUP, 0, 0, 1, 1, st.wnd, None, hi, None).unwrap_or_default();
    }
    formats();
    true
}
fn next_desk_index(cur: usize, dir: i32, len: usize) -> Option<usize> {
    if len < 2 || dir == 0 {
        return None;
    }
    if dir < 0 {
        cur.checked_sub(1)
    } else {
        (cur + 1 < len).then_some(cur + 1)
    }
}

fn apply_desk_switch_visuals(dir: i32) {
    let st = s();
    if !st.open || st.closing || !bar() {
        return;
    }
    st.ws_switch_grace = Some(std::time::Instant::now());
    comp_stop();
    for f in st.fly.drain(..) {
        unsafe {
            let _ = DwmUnregisterThumbnail(f.th);
        }
    }
    st.hover = -1;
    st.hover_desk = -1;
    st.hover_desk_win = None;
    st.drag = -1;
    st.drag_desk_win = None;
    st.dragging = false;
    st.drop_target = DropTarget::None;
    st.x_for = HWND::default();
    st.x_hot = false;
    if !st.x_wnd.0.is_null() {
        unsafe {
            let _ = ShowWindow(st.x_wnd, SW_HIDE);
        }
    }
    let path = current_desk_wall_path();
    if st.comp {
        comp_wall(&path);
        if let Some(cd) = &st.cd {
            unsafe {
                let _ = cd.Commit();
            }
        }
    } else {
        ensure_wall_cached(st, &path);
    }
    load_desk_walls();
    collect();
    collect_desk_wins();
    layout(st.bar_to);
    let slide_dx = if anim::workspace_anims() && dir != 0 {
        (dir as f32) * ww() * 0.18
    } else {
        0.0
    };
    for w in st.wins.iter_mut() {
        if slide_dx != 0.0 {
            w.from = rf(w.to.left + slide_dx, w.to.top, w.to.right + slide_dx, w.to.bottom);
        } else {
            w.from = w.to;
        }
    }
    st.bar_from = st.bar_to;
    st.anim_at = anim::now();
    paint();
    ui::frame_clock(st.wnd, WM_MC_FRAME, true);
    unsafe {
        let _ = SetForegroundWindow(st.wnd);
        let _ = SetFocus(st.wnd);
        let _ = SetTimer(st.wnd, T_WS_SETTLE, 65, None);
    }
    dock::raise();
}

fn close_and_switch_desk(target_idx: usize, delta: i32) {
    let st = s();
    if !st.open || st.closing {
        return;
    }
    if delta == 0 {
        close(HWND::default());
        return;
    }
    mesa::pause_reveal_for_slide();
    MC_BLOCKING_REVEAL.store(true, std::sync::atomic::Ordering::Release);
    st.closing_for_switch = true;
    crate::sombras::prepare_workspace_switch();
    close(HWND::default());
    if !mesas::switch(target_idx) {
        // direto para a mesa (sem passar pelas do meio); sem a interface, pelas setas
        for _ in 0..delta.abs() {
            win_ctrl(if delta > 0 { VK_RIGHT } else { VK_LEFT });
        }
    }
}

pub fn switch_desk_delta(dir: i32) {
    let st = s();
    if !st.open || st.closing || !bar() || st.desks.len() < 2 {
        return;
    }
    let Some(target) = next_desk_index(st.cur, dir, st.desks.len()) else {
        return;
    };
    st.ws_switch_grace = Some(std::time::Instant::now());
    if mesas::switch(target) {
        load_desks();
        if target < st.desks.len() {
            st.cur = target;
        }
        st.pending_ws_dir = 0;
        apply_desk_switch_visuals(dir);
    } else {
        st.pending_ws_dir = dir;
        win_ctrl(if dir > 0 { VK_RIGHT } else { VK_LEFT });
    }
}

pub fn on_workspace_changed() {
    let st = s();
    if !st.open || st.closing || !bar() {
        return;
    }
    let prev_cur = st.cur;
    let prev_id = st.desks.get(prev_cur).map(|d| d.raw_id);
    load_desks();
    let new_id = st.desks.get(st.cur).map(|d| d.raw_id);
    if new_id == prev_id && st.cur == prev_cur {
        return;
    }
    let pending = std::mem::take(&mut st.pending_ws_dir);
    let dir = if pending != 0 {
        pending
    } else if st.cur > prev_cur {
        1
    } else {
        -1
    };
    apply_desk_switch_visuals(dir);
}

pub fn is_open() -> bool {
    MC_OPEN.load(std::sync::atomic::Ordering::Acquire)
}
pub fn is_blocking_reveal() -> bool {
    MC_BLOCKING_REVEAL.load(std::sync::atomic::Ordering::Acquire)
}
pub fn toggle_front_app() {
    unsafe {
        let fg = GetForegroundWindow();
        let root = if fg.0.is_null() { HWND::default() } else { GetAncestor(fg, GA_ROOTOWNER) };
        if apps::refresh() {
            dock::update();
        }
        if !root.0.is_null() && !apps::is_shell_window(root) {
            if let Some(ap) = apps::of_window(root) {
                toggle_app(&apps::expose_id_of(&ap.id, &ap.exe), &ap.name.clone());
            }
        }
    }
}
pub fn scrub_begin(app_expose: bool) {
    let st = s();
    if st.open {
        if st.closing {
            finish();
        } else {
            comp_stop();
            st.comp = false;
            ensure_wall_cached(st, &wallpaper_path());
            st.scrub_active = true;
            st.scrub_raw = 1.0;
            st.scrub_p = 1.0;
            st.scrub_vel = 0.0;
            st.scrub_settle_target = None;
            paint();
            return;
        }
    }
    if app_expose {
        unsafe {
            let fg = GetForegroundWindow();
            let root = if fg.0.is_null() { HWND::default() } else { GetAncestor(fg, GA_ROOTOWNER) };
            if !root.0.is_null() && !apps::is_shell_window(root) {
                if let Some(ap) = apps::of_window(root) {
                    st.app_id = apps::expose_id_of(&ap.id, &ap.exe);
                    st.app_name = ap.name.clone();
                } else {
                    return;
                }
            } else {
                return;
            }
        }
    } else {
        st.app_id.clear();
    }
    st.app_next = false;
    st.mon = primary_mon();
    sync_gpu_gen(st);
    load_desks();
    let path = current_desk_wall_path();
    ensure_wall_cached(st, &path);
    load_desk_walls();
    unsafe {
        let _ = SetWindowPos(st.wnd, HWND_TOPMOST, st.mon.left, st.mon.top, ww() as i32, hh() as i32, SWP_NOACTIVATE);
    }
    collect();
    collect_desk_wins();
    for i in 0..st.wins.len() {
        st.wins[i].from = frame_f(&st.wins[i]);
    }
    st.bar_from = 0.0;
    st.bar_to = 0.0;
    layout(0.0);
    st.comp = false;
    if st.cd.is_some() && st.cwins.is_some() {
        comp_reset(1.0);
    }
    st.open = true;
    st.closing = false;
    st.closing_for_switch = false;
    MC_BLOCKING_REVEAL.store(false, std::sync::atomic::Ordering::Release);
    MC_OPEN.store(true, std::sync::atomic::Ordering::Release);
    st.hover = -1;
    L_DOWN.store(false, std::sync::atomic::Ordering::Relaxed);
    st.pick = HWND::default();
    st.hover_desk = -1;
    st.hover_x = false;
    st.scrub_active = true;
    st.scrub_raw = 0.0;
    st.scrub_p = 0.0;
    st.scrub_vel = 0.0;
    st.scrub_settle_target = None;
    st.open_at = anim::now();
    st.anim_at = st.open_at;
    paint();
    unsafe {
        let _ = ShowWindow(st.wnd, SW_SHOW);
        let _ = SetForegroundWindow(st.wnd);
        let _ = SetFocus(st.wnd);
    }
    dock::raise();
}
pub fn scrub_update(delta_norm: f32) {
    let st = s();
    if !st.scrub_active || !st.open || st.closing {
        return;
    }
    st.scrub_raw = (st.scrub_raw + delta_norm).clamp(0.0, 2.2);
    st.scrub_p = rubber_band(st.scrub_raw);
    paint();
}
pub fn scrub_end(vel_norm_per_sec: f32) {
    let st = s();
    if !st.scrub_active || !st.open || st.closing {
        return;
    }
    st.scrub_active = false;
    let target = if settle_should_open(st.scrub_p, vel_norm_per_sec) { 1.0 } else { 0.0 };
    st.scrub_vel = vel_norm_per_sec.clamp(-8.0, 8.0);
    st.scrub_settle_target = Some(target);
    st.scrub_last_ms = anim::now();
    ui::frame_clock(st.wnd, WM_MC_FRAME, true);
}
pub fn toggle_app(app_id: &str, app_name: &str) {
    let st = s();
    if st.open && !st.closing {
        let same = st.app_id == app_id;
        close(HWND::default());
        if same {
            return;
        }
        finish();
    }
    st.app_id = app_id.to_string();
    st.app_name = app_name.to_string();
    st.app_next = true; // esta abertura é do app; a próxima (Win+Tab) volta a ser o Mission Control
    toggle();
}
/// o botão esquerdo desceu nesta janela (um "subir" vindo de fora não é clique, issue #99)
static L_DOWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static MC_OPEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static MC_BLOCKING_REVEAL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn toggle() {
    let _m = crate::desempenho::Abrir::new("missioncontrol");
    let st = s();
    if st.open {
        if !st.closing {
            close(HWND::default());
            return;
        }
        finish(); // Tab de novo enquanto fecha (Win seguro): abre outra vez na hora
    }
    if !st.app_next {
        st.app_id.clear();
    }
    st.app_next = false;
    st.mon = primary_mon();
    sync_gpu_gen(st);
    // papel de parede (o Mission Control mostra a mesa vazia por trás das janelas)
    load_desks();
    let path = current_desk_wall_path();
    load_desk_walls();
    unsafe {
        let _ = SetWindowPos(st.wnd, HWND_TOPMOST, st.mon.left, st.mon.top, ww() as i32, hh() as i32, SWP_NOACTIVATE);
    }
    collect();
    collect_desk_wins();
    // PR #355: com cartões (ou no Exposé do app) fica o desenho comum, sem o compositor
    let tem_cartoes = st.wins.iter().any(|w| w.placeholder);
    st.comp = !tem_cartoes && !app_expose() && shell::setting("mc_motor", "composicao") == "composicao" && comp_init();
    if !st.comp {
        ensure_wall_cached(st, &path);
    }
    for i in 0..st.wins.len() {
        st.wins[i].from = frame_f(&st.wins[i]);
    }
    st.bar_from = 0.0;
    st.bar_to = 0.0;
    layout(0.0);
    st.open = true;
    st.closing = false;
    st.closing_for_switch = false;
    MC_BLOCKING_REVEAL.store(false, std::sync::atomic::Ordering::Release);
    crate::ilha::set_overview(true);
    crate::menubar::set_overview(unsafe { MonitorFromRect(&st.mon, MONITOR_DEFAULTTONEAREST) });
    MC_OPEN.store(true, std::sync::atomic::Ordering::Release);
    st.hover = -1;
    L_DOWN.store(false, std::sync::atomic::Ordering::Relaxed);
    st.pick = HWND::default();
    st.hover_desk = -1;
    st.hover_x = false;
    st.anim_at = anim::now();
    st.open_at = st.anim_at;
    st.dur_ms = if liquid::on() { 300.0 } else { 550f32.min(anim::spring_duration(RESPONSE, DAMPING) * 1000.0) };
    st.comp_anim = false;
    if st.comp {
        let t0 = anim::now();
        comp_wall(&path);
        st.comp = snap_all();
        if !st.comp {
            for w in st.wins.iter_mut() {
                free_snap(w);
            }
            unsafe {
                if let Some(f) = &st.wall_fx {
                    let _ = f.SetOpacity2(1.0);
                }
                if let Some(cd) = &st.cd {
                    let _ = cd.Commit();
                }
            }
            ensure_wall_cached(st, &path);
        }
        log!("mission control: preparo do compositor {:.1} ms", anim::now() - t0);
    }
    paint(); // primeiro quadro pronto antes de aparecer: as miniaturas cobrem as janelas no mesmo lugar
    if st.comp {
        st.anim_at = anim::now();
        st.open_at = st.anim_at;
        comp_animate();
        paint(); // as fotos no lugar das miniaturas vivas
    }
    unsafe {
        let _ = ShowWindow(st.wnd, SW_SHOW);
        let _ = SetForegroundWindow(st.wnd);
        let _ = SetFocus(st.wnd);
    }
    dock::raise();
    if !st.comp {
        ui::frame_clock(st.wnd, WM_MC_FRAME, true);
    }
    log!("mission control: {} janelas, {} mesas", st.wins.len(), st.desks.len());
}
/// modo foto: o fundo escurecido e a barra de Mesas (fina, ou aberta com `aberta`), sem janelas (não fotografa as do
/// usuário). As Mesas são lidas do registro (só leitura).
pub fn foto(tela_w: f32, tela_h: f32, aberta: bool) {
    let st = s();
    let k = ui::foto_scale();
    st.foto_k = k;
    sync_gpu_gen(st);
    st.mon = RECT { left: 0, top: 0, right: (tela_w * k) as i32, bottom: (tela_h * k) as i32 };
    formats();
    load_desks();
    let path = current_desk_wall_path();
    st.wall = load_wall_bitmap(&path);
    st.desk_walls.clear();
    for d in &st.desks {
        if !d.wall_path.is_empty() && !st.desk_walls.contains_key(&d.wall_key) {
            if let Some(bm) = load_wall_bitmap(&d.wall_path) {
                st.desk_walls.insert(d.wall_key.clone(), bm);
            }
        }
    }
    st.comp = false;
    if st.cd.is_some() && st.cwins.is_some() {
        comp_reset(1.0);
    }
    st.open = true;
    st.closing = false;
    st.closing_for_switch = false;
    MC_BLOCKING_REVEAL.store(false, std::sync::atomic::Ordering::Release);
    MC_OPEN.store(true, std::sync::atomic::Ordering::Release);
    st.open_at = anim::now() - 2000.0;
    st.anim_at = st.open_at;
    st.dur_ms = 450.0;
    st.bar_from = if aberta { 1.0 } else { 0.0 };
    st.bar_to = st.bar_from;
    st.hover_desk = if aberta && st.desks.len() > 1 { 0 } else { -1 };
    st.s.foto_pos = (0.0, 0.0);
    paint();
    st.open = false;
    st.wall = None;
    st.wall_bmp_key.clear();
    st.desk_walls.clear();
}
/// modo foto --medir: só repinta (o estado do foto() continua)
pub fn foto_repinta() {
    paint();
}

#[cfg(test)]
mod missioncontrol_tests {
    use super::*;

    #[test]
    fn guid_from_reg_bytes_matches_espacos_guid_string() {
        let raw = [
            0x02, 0xA5, 0x4A, 0x1E, 0x84, 0xDB, 0xBD, 0x4F,
            0xB3, 0x7D, 0x14, 0xC9, 0xDB, 0x2E, 0x4A, 0x7D,
        ];
        let g = guid_from_reg_bytes(&raw);
        assert_eq!(g.data1, 0x1E4A_A502);
        assert_eq!(g.data2, 0xDB84);
        assert_eq!(g.data3, 0x4FBD);
        assert_eq!(g.data4, [0xB3, 0x7D, 0x14, 0xC9, 0xDB, 0x2E, 0x4A, 0x7D]);
        let formatted = format!(
            "{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
            g.data1, g.data2, g.data3, g.data4[0], g.data4[1], g.data4[2], g.data4[3], g.data4[4], g.data4[5], g.data4[6], g.data4[7]
        );
        assert_eq!(formatted, espacos::guid_string(&raw));
    }

    #[test]
    fn desk_win_thumb_rect_scales_and_clips_to_desk_bounds() {
        let desk_r = rf(100.0, 26.0, 280.0, 127.25);
        let mon = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        let inside = RECT { left: 480, top: 270, right: 1440, bottom: 810 };
        let r = desk_win_thumb_rect(desk_r, inside, mon).unwrap();
        assert!((r.left - 145.0).abs() < 0.1);
        assert!((r.right - 235.0).abs() < 0.1);
        assert!((r.top - (26.0 + 101.25 * 0.25)).abs() < 0.2);

        let partial = RECT { left: -200, top: 0, right: 960, bottom: 1080 };
        let rp = desk_win_thumb_rect(desk_r, partial, mon).unwrap();
        assert_eq!(rp.left, 100.0);
        assert!((rp.right - 190.0).abs() < 0.1);

        let outside = RECT { left: 2000, top: 0, right: 2500, bottom: 500 };
        assert!(desk_win_thumb_rect(desk_r, outside, mon).is_none());
    }

    #[test]
    fn resolve_desk_drop_target_covers_desks_plus_canvas_and_empty_bar() {
        let desks = vec![rf(100.0, 26.0, 280.0, 127.0), rf(304.0, 26.0, 484.0, 127.0)];
        let plus_r = rf(1840.0, 56.0, 1884.0, 100.0);
        assert_eq!(resolve_desk_drop_target(pt(1860.0, 75.0), 190.0, &desks, plus_r, 0), DropTarget::NewDesk);
        assert_eq!(resolve_desk_drop_target(pt(350.0, 80.0), 190.0, &desks, plus_r, 0), DropTarget::Desk(1));
        assert_eq!(resolve_desk_drop_target(pt(600.0, 500.0), 190.0, &desks, plus_r, 0), DropTarget::Desk(0));
        assert_eq!(resolve_desk_drop_target(pt(20.0, 80.0), 190.0, &desks, plus_r, 0), DropTarget::None);
    }

    #[test]
    fn wall_cache_key_normalizes_case_and_slashes() {
        assert_eq!(
            wall_cache_key("  C:/Users/Test/Wall.png "),
            wall_cache_key("c:\\users\\test\\wall.png")
        );
    }

    #[test]
    fn next_desk_index_respects_bounds_and_direction() {
        assert_eq!(next_desk_index(0, -1, 3), None);
        assert_eq!(next_desk_index(0, 1, 3), Some(1));
        assert_eq!(next_desk_index(1, -1, 3), Some(0));
        assert_eq!(next_desk_index(1, 1, 3), Some(2));
        assert_eq!(next_desk_index(2, 1, 3), None);
        assert_eq!(next_desk_index(0, 1, 1), None);
        assert_eq!(next_desk_index(1, 0, 3), None);
    }

    #[test]
    fn desk_switch_close_progress_is_monotonic_and_finishes_within_short_duration() {
        assert_eq!(desk_switch_close_progress(0.0, 160.0, true), 1.0);
        let p0 = desk_switch_close_progress(0.0, 160.0, false);
        let p_mid = desk_switch_close_progress(0.08, 160.0, false);
        let p_end = desk_switch_close_progress(0.16, 160.0, false);
        assert_eq!(p0, 0.0);
        assert!(p_mid > p0 && p_mid < 1.0);
        assert_eq!(p_end, 1.0);
        assert_eq!(desk_switch_close_progress(0.30, 160.0, false), 1.0);
    }
}
