//! O painel da Bateria da barra de menus, como o do macOS: clicar no item da bateria abre, logo abaixo dele, um
//! painel de vidro com "Bateria" e a porcentagem, a fonte de energia e "Ajustes de Bateria…". Antes era um menu comum
//! (ctxmenu), que abria sem a animação e com outra cara que a dos painéis do Wi-Fi e do Som. O vidro, a abertura e o
//! fechamento (perde o foco, Esc, clique de novo no item) são os do painel do Tempo (clima_barra.rs).

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST, PAINTSTRUCT};
use comum::windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use comum::windows::Win32::System::SystemInformation::GetTickCount;
use comum::windows::Win32::UI::Controls::WM_MOUSELEAVE;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::{anim, apps, backdrop, liquid, menubar, shell, ui};

// medidas (pt) iguais às do painel do Wi-Fi: o título a 10, o rodapé de 34 com o item de ajustes
const PAD: f32 = 14.0;
const TOPO_H: f32 = 56.0; // título + fonte de energia
const RODAPE_H: f32 = 34.0;
const WM_BAT_FRAME: u32 = WM_APP + 94;

#[derive(Default)]
struct S {
    wnd: HWND,
    back: HWND,
    s: ui::GpuSurface,
    glass: bool,
    open: bool,
    open_at: f64,
    closed_at: u32,
    hover: bool,
    ajustes: RectF,
    pct: i32,
    carregador: bool,
}
static SS: Global<Option<S>> = Global::new(None);
fn s() -> &'static mut S {
    SS.get().get_or_insert_with(S::default)
}

// ================= cores (as do painel do Wi-Fi, para o fundo ficar igual)
struct Pal {
    tint: Cor,
    text: Cor,
    text2: Cor,
    sep: Cor,
    hover: Cor,
}
fn colors() -> Pal {
    if ui::dark() {
        return Pal { tint: col(0.13, 0.13, 0.14, 0.62), text: col(1.0, 1.0, 1.0, 0.92), text2: col(1.0, 1.0, 1.0, 0.50), sep: col(1.0, 1.0, 1.0, 0.12), hover: col(1.0, 1.0, 1.0, 0.10) };
    }
    Pal {
        tint: if liquid::on() { col(1.0, 1.0, 1.0, 0.62) } else { col(0.97, 0.97, 0.98, 0.66) },
        text: col(0.0, 0.0, 0.0, 0.86),
        text2: col(0.0, 0.0, 0.0, 0.48),
        sep: col(0.0, 0.0, 0.0, 0.10),
        hover: col(0.0, 0.0, 0.0, 0.07),
    }
}
fn raio() -> f32 {
    if liquid::on() {
        14.0
    } else {
        12.0
    }
}
/// a largura do painel do Wi-Fi, para os dois ficarem iguais
fn larg() -> f32 {
    if liquid::on() {
        308.0
    } else {
        320.0
    }
}
fn altura() -> f32 {
    TOPO_H + RODAPE_H
}
fn sc() -> f32 {
    ui::scale(s().wnd)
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
    let (mw, h, r) = (larg(), altura(), raio());
    let p = colors();
    let dark = ui::dark();
    let Ok(br) = dc.CreateSolidColorBrush(&p.text, None) else { return };
    let rt: ID2D1RenderTarget = dc.cast().unwrap();
    let all = rf(0.0, 0.0, mw, h);
    layer(dc, fade);
    if !st.glass {
        br.SetColor(&if dark { col(0.17, 0.17, 0.18, 0.85) } else { col(0.965, 0.965, 0.965, 0.85) });
        dc.FillRoundedRectangle(&rr(all, r, r), &br);
    }
    if liquid::on() {
        liquid::rim0(&rt, all, r, dark);
    } else {
        // borda dos menus do Sequoia: escura por fora, clara por dentro
        br.SetColor(&if dark { col(0.0, 0.0, 0.0, 0.45) } else { col(0.0, 0.0, 0.0, 0.12) });
        dc.DrawRoundedRectangle(&rr(rf(0.5, 0.5, mw - 0.5, h - 0.5), r, r), &br, 1.0, None);
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.14) } else { col(1.0, 1.0, 1.0, 0.5) });
        dc.DrawRoundedRectangle(&rr(rf(1.5, 1.5, mw - 1.5, h - 1.5), r - 1.0, r - 1.0), &br, 1.0, None);
    }
    let left = DWRITE_TEXT_ALIGNMENT_LEADING;
    // 1ª linha: "Bateria" em negrito e a porcentagem à direita, em cinza (como no Mac)
    text(dc, &br, &tr("Bateria"), rf(PAD, 10.0, mw - 70.0, 32.0), &ui::format(13.5, DWRITE_FONT_WEIGHT_BOLD, false, left), p.text);
    text(dc, &br, &format!("{}%", st.pct), rf(mw - 90.0, 10.0, mw - PAD, 32.0), &ui::format(13.0, DWRITE_FONT_WEIGHT_NORMAL, false, DWRITE_TEXT_ALIGNMENT_TRAILING), p.text2);
    // 2ª linha: a fonte de energia
    let fonte = tr(if st.carregador { "Fonte de Energia: Carregador" } else { "Fonte de Energia: Bateria" });
    text(dc, &br, &fonte, rf(PAD, 32.0, mw - PAD, 50.0), &ui::format(13.0, DWRITE_FONT_WEIGHT_NORMAL, false, left), p.text2);
    // rodapé: Ajustes de Bateria…
    let y = TOPO_H;
    br.SetColor(&p.sep);
    dc.FillRectangle(&rf(10.0, y, mw - 10.0, y + 1.0 / sc()), &br);
    st.ajustes = rf(5.0, y + 4.0, mw - 5.0, h - 4.0);
    if st.hover {
        br.SetColor(&p.hover);
        dc.FillRoundedRectangle(&rr(st.ajustes, 6.0, 6.0), &br);
    }
    text(dc, &br, &tr("Ajustes de Bateria…"), rf(PAD, st.ajustes.top, mw - PAD, st.ajustes.bottom), &ui::format(13.0, DWRITE_FONT_WEIGHT_NORMAL, false, left), p.text);
    dc.PopLayer();
}
fn paint() {
    let st = s();
    if !st.open {
        return;
    }
    let k = sc();
    let (wpx, hpx) = ((larg() * k).round() as i32, (altura() * k).round() as i32);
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
    st.hover = false;
    ui::frame_clock(st.wnd, WM_BAT_FRAME, false);
    unsafe {
        let _ = ShowWindow(st.wnd, SW_HIDE);
        let _ = ShowWindow(st.back, SW_HIDE);
    }
    menubar::sound_changed(false); // redesenha a barra: o destaque do item sai
}
fn abrir_ajustes() {
    fechar();
    shell::open_settings("energia");
}

/// releitura da energia com o painel aberto (o win_painel usa outros números)
const TIMER_LEITURA: usize = 0x4241;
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
        WM_BAT_FRAME => {
            ui::frame_ack(h, WM_BAT_FRAME);
            paint();
            if anim::panel_in(anim::now() - st.open_at).done {
                ui::frame_clock(h, WM_BAT_FRAME, false);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if in_rect(&st.ajustes, px, py) {
                abrir_ajustes();
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut t);
            let hv = in_rect(&st.ajustes, px, py);
            if hv != st.hover {
                st.hover = hv;
                paint();
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if st.hover {
                st.hover = false;
                paint();
            }
            LRESULT(0)
        }
        WM_TIMER if w_.0 == TIMER_LEITURA => {
            // aberto: o carregador ligado/desligado e a porcentagem mudam na hora (issue #558), não só na próxima abertura
            if !st.open {
                let _ = KillTimer(h, TIMER_LEITURA);
            } else {
                let mut ps = SYSTEM_POWER_STATUS::default();
                if GetSystemPowerStatus(&mut ps).is_ok() {
                    let (pct, car) = ((ps.BatteryLifePercent as i32).min(100), ps.ACLineStatus == 1);
                    if pct != st.pct || car != st.carregador {
                        st.pct = pct;
                        st.carregador = car;
                        paint();
                    }
                }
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
            } else if vk == VK_RETURN {
                abrir_ajustes();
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
/// a janela do painel na frente e o vidro do Shell atrás (como o painel do Tempo)
pub fn create(hi: HINSTANCE) -> bool {
    let st = s();
    unsafe {
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hi, lpszClassName: w!("ShellBateriaPainel"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(back_proc), hInstance: hi, lpszClassName: w!("ShellBateriaFundo"), ..Default::default() });
        st.wnd = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP, w!("ShellBateriaPainel"), w!("Bateria"), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        st.back = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_NOREDIRECTIONBITMAP, w!("ShellBateriaFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        if st.wnd.0.is_null() || st.back.0.is_null() {
            return false;
        }
        st.glass = backdrop::attach(st.back);
        let mut corner: u32 = 1;
        if !st.glass {
            // sem a Composição: acrílico do Windows com o canto do DWM
            let _ = DestroyWindow(st.back);
            st.back = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT, w!("ShellBateriaFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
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
/// clique no item da bateria (`item`: onde ele está na tela): abre ou fecha o painel
pub fn toggle(item: RECT) {
    let st = s();
    if st.open {
        fechar();
        return;
    }
    if unsafe { GetTickCount() }.wrapping_sub(st.closed_at) < 300 {
        return; // o clique no item acabou de fechar o painel (perdeu o foco)
    }
    if st.wnd.0.is_null() {
        shell::open_settings("energia"); // sem a janela: direto os ajustes
        return;
    }
    // a bateria de agora (a mesma leitura da barra)
    let mut ps = SYSTEM_POWER_STATUS::default();
    unsafe {
        if GetSystemPowerStatus(&mut ps).is_ok() {
            st.pct = (ps.BatteryLifePercent as i32).min(100);
            st.carregador = ps.ACLineStatus == 1;
        }
    }
    st.open = true;
    st.open_at = anim::now();
    st.hover = false;
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let _ = GetMonitorInfoW(MonitorFromPoint(POINT { x: item.left, y: item.bottom }, MONITOR_DEFAULTTONEAREST), &mut mi);
    }
    let k = ui::scale_mon(unsafe { MonitorFromPoint(POINT { x: item.left, y: item.bottom }, MONITOR_DEFAULTTONEAREST) });
    let (w_, h) = ((larg() * k).round() as i32, (altura() * k).round() as i32);
    let x = item.left.min(mi.rcMonitor.right - w_ - (5.0 * k) as i32).max(mi.rcMonitor.left + (5.0 * k) as i32);
    let mut y = item.bottom + ((if liquid::on() { 3.0 } else { 1.0 }) * k).round() as i32;
    if menubar::embaixo() {
        y = mi.rcMonitor.top.max(item.top - h - (6.0 * k).round() as i32); // abre para cima
    }
    // posicionar sem mostrar -> desenhar -> mostrar, como no painel do Wi-Fi: mostrada antes de desenhar, a janela
    // escondida mostrava por um instante a imagem da última abertura (o painel inteiro) e só depois a animação começava
    // do pequeno; parecia que o painel abria, fechava e abria de novo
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
    ui::frame_clock(st.wnd, WM_BAT_FRAME, true);
    unsafe {
        SetTimer(st.wnd, TIMER_LEITURA, 1000, None);
    }
    menubar::sound_changed(false); // redesenha a barra: o destaque do item
}
