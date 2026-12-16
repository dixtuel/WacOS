//! O menu do Foco da barra de menus (barra_foco), como o do macOS: o título "Foco" em negrito, a linha do Não Perturbe
//! com o círculo da lua (cinza desligado, índigo ligado) e, embaixo, alinhados com o nome, "Por 1 hora" e "Até esta
//! noite"; depois um separador e "Ajustes de Foco…". As medidas saíram de um print do Mac. O vidro, a abertura e o
//! fechamento (perde o foco, Esc, clique de novo no item) são os do painel do Tempo (clima_barra.rs).
#![allow(dead_code)]

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::Common::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST, PAINTSTRUCT};
use comum::windows::Win32::System::SystemInformation::GetTickCount;
use comum::windows::Win32::UI::Controls::WM_MOUSELEAVE;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::{anim, apps, backdrop, central, liquid, menubar, shell, ui};

// medidas (pt) do print do Mac: margem de 13 à esquerda (título, separadores e o círculo), o texto das linhas a 47
const LARG: f32 = 295.0;
const M: f32 = 13.0;
const TXT: f32 = 47.0;
const TITULO_H: f32 = 36.0; // o título "Foco"
const DND_H: f32 = 44.0; // a linha do círculo
const LINHA_H: f32 = 25.0; // "Por 1 hora", "Até esta noite"
const SEP_GAP: f32 = 7.0; // de cada lado de um separador
const AJ_H: f32 = 28.0; // "Ajustes de Foco…"
const FUNDO: f32 = 5.0;
const R_CIRC: f32 = 11.0;
const INDIGO: Cor = Cor { r: 0.37, g: 0.36, b: 0.90, a: 1.0 };
const WM_FB_FRAME: u32 = WM_APP + 94;

#[derive(Clone, Copy, PartialEq)]
enum Alvo {
    Dnd,
    Hora,
    Noite,
    Ajustes,
}
#[derive(Default)]
struct S {
    wnd: HWND,
    back: HWND,
    s: ui::GpuSurface,
    glass: bool,
    open: bool,
    open_at: f64,
    closed_at: u32,
    hover: Option<Alvo>,
    hits: Vec<(Alvo, RectF)>,
}
static SS: Global<Option<S>> = Global::new(None);
fn s() -> &'static mut S {
    SS.get().get_or_insert_with(S::default)
}

struct Pal {
    tint: Cor,
    text: Cor,
    text2: Cor,
    sep: Cor,
    hover: Cor,
    circ: Cor,
}
fn colors() -> Pal {
    if ui::dark() {
        return Pal { tint: crate::som::colors().tint, text: col(1.0, 1.0, 1.0, 0.95), text2: col(1.0, 1.0, 1.0, 0.55), sep: col(1.0, 1.0, 1.0, 0.20), hover: col(1.0, 1.0, 1.0, 0.10), circ: col(1.0, 1.0, 1.0, 0.16) };
    }
    Pal { tint: crate::som::colors().tint, text: col(0.0, 0.0, 0.0, 0.86), text2: col(0.0, 0.0, 0.0, 0.50), sep: col(0.0, 0.0, 0.0, 0.10), hover: col(0.0, 0.0, 0.0, 0.07), circ: col(0.0, 0.0, 0.0, 0.09) }
}
fn raio() -> f32 {
    crate::som::menu_r()
}
fn altura() -> f32 {
    TITULO_H + 1.0 + SEP_GAP + DND_H + 2.0 * LINHA_H + SEP_GAP + 1.0 + SEP_GAP + AJ_H + FUNDO
}
fn sc() -> f32 {
    ui::scale(s().wnd)
}
fn agora() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}
unsafe fn text(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, t: &str, r: RectF, tf: &IDWriteTextFormat, c: Cor) {
    br.SetColor(&c);
    dc.DrawText(&w(t), tf, &r, br, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
}
fn layer(dc: &ID2D1DeviceContext, op: f32) {
    let lp = D2D1_LAYER_PARAMETERS1 { contentBounds: rf(-1e7, -1e7, 1e7, 1e7), geometricMask: std::mem::ManuallyDrop::new(None), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, maskTransform: mat::ident(), opacity: op, opacityBrush: std::mem::ManuallyDrop::new(None), layerOptions: D2D1_LAYER_OPTIONS1_NONE };
    unsafe { dc.PushLayer(&lp, None) };
}

unsafe fn paint_on(dc: &ID2D1DeviceContext, fade: f32) {
    let st = s();
    let (mw, h, r) = (LARG, altura(), raio());
    let p = colors();
    let dark = ui::dark();
    let Ok(br) = dc.CreateSolidColorBrush(&p.text, None) else { return };
    let rt: ID2D1RenderTarget = dc.cast().unwrap();
    let all = rf(0.0, 0.0, mw, h);
    layer(dc, fade);
    if !st.glass {
        br.SetColor(&if dark { col(0.17, 0.17, 0.18, 0.80) } else { col(0.965, 0.965, 0.965, 0.80) });
        dc.FillRoundedRectangle(&rr(all, r, r), &br);
    }
    if liquid::on() {
        liquid::rim0(&rt, all, r, dark);
    } else {
        br.SetColor(&if dark { col(0.0, 0.0, 0.0, 0.45) } else { col(0.0, 0.0, 0.0, 0.12) });
        dc.DrawRoundedRectangle(&rr(rf(0.5, 0.5, mw - 0.5, h - 0.5), r, r), &br, 1.0, None);
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.14) } else { col(1.0, 1.0, 1.0, 0.5) });
        dc.DrawRoundedRectangle(&rr(rf(1.5, 1.5, mw - 1.5, h - 1.5), r - 1.0, r - 1.0), &br, 1.0, None);
    }
    st.hits.clear();
    let px = 1.0 / sc();
    let sep = |y: f32| {
        br.SetColor(&p.sep);
        dc.FillRectangle(&rf(M, y, mw - M, y + px), &br);
    };
    let left = DWRITE_TEXT_ALIGNMENT_LEADING;
    let tf_tit = ui::format(13.0, DWRITE_FONT_WEIGHT_BOLD, false, left);
    let tf = ui::format(13.0, DWRITE_FONT_WEIGHT_NORMAL, false, left);
    let tf_sub = ui::format(11.0, DWRITE_FONT_WEIGHT_REGULAR, false, left);
    // o realce das linhas: a faixa arredondada de ponta a ponta, 5 pt para dentro (como nos menus da barra)
    let mut realce = |a: Alvo, top: f32, bottom: f32| {
        let rc = rf(5.0, top, mw - 5.0, bottom);
        st.hits.push((a, rc));
        if st.hover == Some(a) {
            br.SetColor(&p.hover);
            dc.FillRoundedRectangle(&rr(rc, 6.0, 6.0), &br);
        }
    };
    // o título
    text(dc, &br, &tr("Foco"), rf(M, 0.0, mw - M, TITULO_H), &tf_tit, p.text);
    let mut y = TITULO_H;
    sep(y);
    y += 1.0 + SEP_GAP;
    // o Não Perturbe: o círculo (índigo com a lua branca quando ligado) e o nome; com hora para acabar, ela embaixo
    let on = central::foco_ligado();
    let ate: u64 = shell::setting("foco_ate", "0").parse().unwrap_or(0);
    realce(Alvo::Dnd, y, y + DND_H);
    let (cx, cy) = (M + R_CIRC, y + DND_H / 2.0);
    br.SetColor(&if on { INDIGO } else { p.circ });
    dc.FillEllipse(&ell(pt(cx, cy), R_CIRC, R_CIRC), &br);
    br.SetColor(&if on { col(1.0, 1.0, 1.0, 1.0) } else { p.text });
    let bb: ID2D1Brush = br.cast().unwrap();
    let _ = comum::simbolo::draw(&rt, "moon.fill", rf(cx - 6.5, cy - 6.5, cx + 6.5, cy + 6.5), &bb);
    if on && ate > 0 {
        text(dc, &br, &tr("Não Perturbe"), rf(TXT, cy - 16.0, mw - M, cy + 1.0), &tf, p.text);
        text(dc, &br, &format!("{} {}", tr("Até"), menubar::foco_hora(ate)), rf(TXT, cy + 1.0, mw - M, cy + 15.0), &tf_sub, p.text2);
    } else {
        text(dc, &br, &tr("Não Perturbe"), rf(TXT, y, mw - M, y + DND_H), &tf, p.text);
    }
    y += DND_H;
    // as durações, alinhadas com o nome
    let (_, manha) = menubar::foco_fim_noite();
    for (a, t) in [(Alvo::Hora, "Por 1 hora"), (Alvo::Noite, if manha { "Até amanhã de manhã" } else { "Até esta noite" })] {
        realce(a, y, y + LINHA_H);
        text(dc, &br, &tr(t), rf(TXT, y, mw - M, y + LINHA_H), &tf, p.text);
        y += LINHA_H;
    }
    y += SEP_GAP;
    sep(y);
    y += 1.0 + SEP_GAP;
    realce(Alvo::Ajustes, y, y + AJ_H);
    text(dc, &br, &tr("Ajustes de Foco…"), rf(M, y, mw - M, y + AJ_H), &tf, p.text);
    dc.PopLayer();
}
fn paint() {
    let st = s();
    if !st.open {
        return;
    }
    let k = sc();
    let (wpx, hpx) = ((LARG * k).round() as i32, (altura() * k).round() as i32);
    let mo = anim::panel_in(anim::now() - st.open_at);
    let Some(dc) = ui::gpu_begin(&mut st.s, wpx, hpx, k) else { return };
    unsafe { paint_on(&dc, mo.fade) };
    ui::gpu_end(&mut st.s);
    ui::gpu_scale(&st.s, mo.scale, wpx as f32 / 2.0, 0.0);
    if st.glass {
        let tint = colors().tint;
        if liquid::on() && backdrop::real() {
            backdrop::set_pieces(st.back, wpx as f32, hpx as f32, &[backdrop::Piece { r: rf(0.0, 0.0, wpx as f32, hpx as f32), radius: raio() * k, ..Default::default() }], tint, 16.0);
        } else {
            backdrop::set(st.back, wpx as f32, hpx as f32, raio() * k, tint);
        }
        backdrop::fade(st.back, mo.fade, mo.scale, wpx as f32 / 2.0, 0.0);
    }
}
fn fechar() {
    let st = s();
    if !st.open {
        return;
    }
    st.open = false;
    st.closed_at = unsafe { GetTickCount() };
    st.hover = None;
    ui::frame_clock(st.wnd, WM_FB_FRAME, false);
    unsafe {
        let _ = ShowWindow(st.wnd, SW_HIDE);
        let _ = ShowWindow(st.back, SW_HIDE);
    }
    ui::gpu_limpa(&mut st.s);
    backdrop::fade(st.back, 0.0, 1.0, 0.0, 0.0);
    menubar::sound_changed(false); // redesenha a barra: o destaque do item sai
}
fn alvo_em(x: f32, y: f32) -> Option<Alvo> {
    s().hits.iter().rev().find(|(_, r)| in_rect(r, x, y)).map(|h| h.0)
}
/// o clique numa linha: o Não Perturbe liga/desliga sem prazo (o menu fica aberto, como no Mac); as durações ligam
/// até a hora e fecham; os Ajustes abrem a página do Foco
fn escolhe(a: Alvo) {
    match a {
        Alvo::Dnd => {
            shell::set_setting("foco_ate", "0");
            central::foco_definir(!central::foco_ligado());
            paint();
        }
        Alvo::Hora | Alvo::Noite => {
            let ate = if a == Alvo::Hora { agora() + 3600 } else { menubar::foco_fim_noite().0 };
            shell::set_setting("foco_ate", &ate.to_string());
            central::foco_definir(true);
            fechar();
        }
        Alvo::Ajustes => {
            fechar();
            shell::open_settings("foco");
        }
    }
    menubar::sound_changed(false);
}

unsafe extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    let st = s();
    let k = ui::scale(h);
    let (px, py) = (get_x_lparam(l) as f32 / k, get_y_lparam(l) as f32 / k);
    match m {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(h, &mut ps);
            let _ = EndPaint(h, &ps);
            paint();
            LRESULT(0)
        }
        WM_FB_FRAME => {
            ui::frame_ack(h, WM_FB_FRAME);
            paint();
            if anim::panel_in(anim::now() - st.open_at).done {
                ui::frame_clock(h, WM_FB_FRAME, false);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if let Some(a) = alvo_em(px, py) {
                escolhe(a);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut t);
            let hv = alvo_em(px, py);
            if hv != st.hover {
                st.hover = hv;
                paint();
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if st.hover.is_some() {
                st.hover = None;
                paint();
            }
            LRESULT(0)
        }
        WM_TIMER => {
            let _ = crate::win_painel::timer(h, w_.0);
            LRESULT(0)
        }
        WM_SYSKEYDOWN if crate::win_painel::tecla(h, w_.0 as u16, fechar) => LRESULT(0),
        WM_KEYDOWN => {
            let vk = VIRTUAL_KEY(w_.0 as u16);
            if crate::win_painel::tecla(h, vk.0, fechar) {
                // a tecla Windows: o gancho fica sabendo e a frente sai do painel (ver win_painel)
            } else if vk == VK_ESCAPE {
                fechar();
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if loword(w_.0) == WA_INACTIVE && !crate::win_painel::segurando() {
                fechar();
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(h, m, w_, l),
    }
}
unsafe extern "system" fn back_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    DefWindowProcW(h, m, w_, l)
}

// ================= API
/// a janela do menu na frente e o vidro do Shell atrás (como o painel do Tempo)
pub fn create(hi: HINSTANCE) -> bool {
    let st = s();
    unsafe {
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hi, lpszClassName: w!("ShellFocoPainel"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(back_proc), hInstance: hi, lpszClassName: w!("ShellFocoFundo"), ..Default::default() });
        st.wnd = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP, w!("ShellFocoPainel"), w!("Foco"), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        st.back = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_NOREDIRECTIONBITMAP, w!("ShellFocoFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        if st.wnd.0.is_null() || st.back.0.is_null() {
            return false;
        }
        st.glass = backdrop::attach(st.back);
        let mut corner: u32 = 1;
        if !st.glass {
            let _ = DestroyWindow(st.back);
            st.back = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT, w!("ShellFocoFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
            corner = 2;
            ui::acrylic(st.back, if ui::dark() { 0x6020_1E1E } else { 0x70F4_F4F4 });
        }
        let c1: u32 = 1;
        let none: u32 = 0xFFFF_FFFE;
        let _ = DwmSetWindowAttribute(st.back, DWMWINDOWATTRIBUTE(33), &corner as *const _ as *const _, 4);
        let _ = DwmSetWindowAttribute(st.wnd, DWMWINDOWATTRIBUTE(33), &c1 as *const _ as *const _, 4);
        let _ = DwmSetWindowAttribute(st.back, DWMWINDOWATTRIBUTE(34), &none as *const _ as *const _, 4);
        let _ = DwmSetWindowAttribute(st.wnd, DWMWINDOWATTRIBUTE(34), &none as *const _ as *const _, 4);
    }
    st.s.hwnd = st.wnd;
    apps::ours().push(st.wnd);
    apps::ours().push(st.back);
    true
}
pub fn is_open() -> bool {
    s().open
}
/// clique no item do Foco (`item`: onde ele está na tela): abre ou fecha o menu
pub fn toggle(item: RECT) {
    let st = s();
    if st.open {
        fechar();
        return;
    }
    if unsafe { GetTickCount() }.wrapping_sub(st.closed_at) < 300 || st.wnd.0.is_null() {
        return; // o clique no item acabou de fechar o menu (perdeu o foco)
    }
    st.open = true;
    st.open_at = anim::now();
    st.hover = None;
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let _ = GetMonitorInfoW(MonitorFromPoint(POINT { x: item.left, y: item.bottom }, MONITOR_DEFAULTTONEAREST), &mut mi);
    }
    let k = ui::scale_mon(unsafe { MonitorFromPoint(POINT { x: item.left, y: item.bottom }, MONITOR_DEFAULTTONEAREST) });
    let (w_, h) = ((LARG * k).round() as i32, (altura() * k).round() as i32);
    let x = item.left.min(mi.rcMonitor.right - w_ - (5.0 * k) as i32).max(mi.rcMonitor.left + (5.0 * k) as i32);
    let mut y = item.bottom + ((if liquid::on() { 3.0 } else { 1.0 }) * k).round() as i32;
    if menubar::embaixo() {
        y = mi.rcMonitor.top.max(item.top - h - (6.0 * k).round() as i32);
    }
    unsafe {
        let _ = SetWindowPos(st.back, HWND_TOPMOST, x, y, w_, h, SWP_NOACTIVATE);
        let _ = SetWindowPos(st.wnd, HWND_TOPMOST, x, y, w_, h, SWP_NOACTIVATE);
    }
    paint();
    unsafe {
        let _ = SetWindowPos(st.back, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        let _ = SetWindowPos(st.wnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
        let _ = SetForegroundWindow(st.wnd);
        let _ = SetFocus(st.wnd);
    }
    ui::frame_clock(st.wnd, WM_FB_FRAME, true);
    menubar::sound_changed(false);
}
