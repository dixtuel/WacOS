//! O painel do Tempo da barra de menus (barra_clima=1), como o do macOS: clicar no item do tempo abre, logo abaixo
//! dele, um painel de vidro com a cidade e o símbolo da condição, a temperatura de agora grande, a condição e a
//! máxima/mínima do dia, a linha de aviso (só tempestade: o Open-Meteo não tem alertas), as próximas 5 horas (hora,
//! símbolo, chance de chuva quando há, temperatura) e "Abrir o Tempo", que abre o app Tempo como o clique fazia antes.
//! Os dados são os do widget Tempo (widgets.rs, Open-Meteo, a mesma requisição). O vidro, a abertura e o fechamento
//! (perde o foco, Esc, clique de novo no item) são os do menu Som (som.rs).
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

use crate::{anim, apps, backdrop, liquid, menubar, shell, ui, widgets};

// medidas (pt) tiradas do print do Mac: 330 de largura, a cidade a 20, a temperatura grande a 50, separadores finos
const LARG: f32 = 330.0;
const PAD: f32 = 14.0;
const TOPO_H: f32 = 78.0; // cidade + temperatura
const AVISO_H: f32 = 30.0;
const HORAS_H: f32 = 86.0;
const BOTAO_H: f32 = 33.0;
const N_HORAS: usize = 5;
const WM_CB_FRAME: u32 = WM_APP + 90;

#[derive(Clone, Copy, PartialEq)]
enum Alvo {
    Topo,
    Abrir,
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
    dados: Option<widgets::TempoPainel>,
}
static SS: Global<Option<S>> = Global::new(None);
fn s() -> &'static mut S {
    SS.get().get_or_insert_with(S::default)
}

// ================= cores (as do menu Som, para ficar igual aos outros painéis da barra)
struct Pal {
    tint: Cor,
    text: Cor,
    text2: Cor,
    sep: Cor,
    hover: Cor,
    chuva: Cor,
}
fn colors() -> Pal {
    if ui::dark() {
        return Pal { tint: crate::som::colors().tint, text: col(1.0, 1.0, 1.0, 0.95), text2: col(1.0, 1.0, 1.0, 0.62), sep: col(1.0, 1.0, 1.0, 0.20), hover: col(1.0, 1.0, 1.0, 0.10), chuva: col(0.66, 0.78, 0.90, 0.95) };
    }
    Pal {
        tint: crate::som::colors().tint,
        text: col(0.0, 0.0, 0.0, 0.86),
        text2: col(0.0, 0.0, 0.0, 0.50),
        sep: col(0.0, 0.0, 0.0, 0.10),
        hover: col(0.0, 0.0, 0.0, 0.07),
        chuva: col(0.0, 0.47, 0.90, 1.0),
    }
}
fn raio() -> f32 {
    crate::som::menu_r()
}
fn altura() -> f32 {
    let aviso = s().dados.as_ref().is_some_and(|d| d.tempestade);
    TOPO_H + if aviso { AVISO_H } else { 0.0 } + HORAS_H + BOTAO_H
}
/// os símbolos do tempo no painel: coloridos como no macOS (sol amarelo, gotas azuis) ou na cor do texto, à
/// escolha do usuário nos Ajustes (clima_painel_cor, pedido de 07/12/2026)
unsafe fn icone(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, code: i32, dia: bool, cx: f32, cy: f32, t: f32, ink: Cor) {
    if shell::setting("clima_painel_cor", "1") == "0" {
        widgets::icone_clima(dc, br, code, dia, cx, cy, t, ink);
    } else {
        widgets::icone_clima_cor(dc, br, code, dia, cx, cy, t, ink);
    }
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
/// exclamationmark.triangle: o triângulo de cantos arredondados em traço e o "!" dentro, na cor do texto
unsafe fn triangulo_aviso(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, cx: f32, cy: f32, t: f32, c: Cor) {
    let Ok(p) = ui::d2d().CreatePathGeometry() else { return };
    let Ok(sk) = p.Open() else { return };
    let (h, r) = (t * 0.88, t / 2.0);
    sk.BeginFigure(pt(cx, cy - h / 2.0), D2D1_FIGURE_BEGIN_HOLLOW);
    sk.AddLines(&[pt(cx + r, cy + h / 2.0), pt(cx - r, cy + h / 2.0)]);
    sk.EndFigure(D2D1_FIGURE_END_CLOSED);
    let _ = sk.Close();
    br.SetColor(&c);
    let Ok(st) = ui::d2d().CreateStrokeStyle(&D2D1_STROKE_STYLE_PROPERTIES { lineJoin: D2D1_LINE_JOIN_ROUND, ..Default::default() }, None) else { return };
    dc.DrawGeometry(&p, br, t * 0.11, &st);
    let lw = t * 0.11;
    dc.FillRoundedRectangle(&rr(rf(cx - lw / 2.0, cy - h * 0.14, cx + lw / 2.0, cy + h * 0.18), lw / 2.0, lw / 2.0), br);
    dc.FillEllipse(&ell(pt(cx, cy + h * 0.33), lw * 0.62, lw * 0.62), br);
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
        // borda dos menus do Sequoia: escura por fora, clara por dentro
        br.SetColor(&if dark { col(0.0, 0.0, 0.0, 0.45) } else { col(0.0, 0.0, 0.0, 0.12) });
        dc.DrawRoundedRectangle(&rr(rf(0.5, 0.5, mw - 0.5, h - 0.5), r, r), &br, 1.0, None);
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.14) } else { col(1.0, 1.0, 1.0, 0.5) });
        dc.DrawRoundedRectangle(&rr(rf(1.5, 1.5, mw - 1.5, h - 1.5), r - 1.0, r - 1.0), &br, 1.0, None);
    }
    st.hits.clear();
    let px = 1.0 / sc();
    let sep = |y: f32| {
        br.SetColor(&p.sep);
        dc.FillRectangle(&rf(10.0, y, mw - 10.0, y + px), &br);
    };
    let Some(d) = st.dados.as_ref() else {
        dc.PopLayer();
        return;
    };
    let left = DWRITE_TEXT_ALIGNMENT_LEADING;
    let right = DWRITE_TEXT_ALIGNMENT_TRAILING;
    let center = DWRITE_TEXT_ALIGNMENT_CENTER;
    // 1ª linha: a cidade em negrito; o símbolo da condição à direita
    text(dc, &br, &d.cidade, rf(PAD, 9.0, mw - 60.0, 29.0), &ui::format(13.0, DWRITE_FONT_WEIGHT_BOLD, false, left), p.text);
    icone(dc, &br, d.code, d.dia, mw - PAD - 13.0, 22.0, 24.0, p.text);
    // 2ª linha: a temperatura grande e fina; à direita a condição e a máxima/mínima
    text(dc, &br, &d.temp, rf(PAD - 1.0, 30.0, 170.0, 72.0), &ui::format(34.0, DWRITE_FONT_WEIGHT_LIGHT, false, left), p.text);
    text(dc, &br, &d.condicao, rf(140.0, 37.0, mw - PAD, 54.0), &ui::format(13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, false, right), p.text);
    text(dc, &br, &d.maxmin, rf(140.0, 54.0, mw - PAD, 71.0), &ui::format(13.0, DWRITE_FONT_WEIGHT_MEDIUM, false, right), p.text);
    st.hits.push((Alvo::Topo, rf(0.0, 0.0, mw, TOPO_H)));
    let mut y = TOPO_H;
    sep(y);
    if d.tempestade {
        // a linha do aviso: só tempestade (WMO 95-99), o Open-Meteo não manda alertas
        triangulo_aviso(dc, &br, PAD + 8.0, y + AVISO_H / 2.0, 14.0, p.text);
        text(dc, &br, &widgets::condicao_clima(95, true), rf(PAD + 24.0, y, mw - PAD, y + AVISO_H), &ui::format(13.0, DWRITE_FONT_WEIGHT_MEDIUM, false, left), p.text);
        y += AVISO_H;
        sep(y);
    }
    // as próximas horas: hora, símbolo, chance de chuva (só quando há) e a temperatura
    let pitch = (mw - 2.0 * PAD) / N_HORAS as f32;
    let (tf_h, tf_c, tf_t) = (ui::format(13.0, DWRITE_FONT_WEIGHT_BOLD, false, center), ui::format(11.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, false, center), ui::format(14.0, DWRITE_FONT_WEIGHT_BOLD, false, center));
    for (i, hr) in d.horas.iter().enumerate() {
        let cx = PAD + pitch * (i as f32 + 0.5);
        let col_ = rf(cx - pitch / 2.0, 0.0, cx + pitch / 2.0, 0.0);
        text(dc, &br, &hr.rotulo, rf(col_.left, y + 7.0, col_.right, y + 22.0), &tf_h, p.text);
        icone(dc, &br, hr.code, hr.dia, cx, y + 36.0, 21.0, p.text);
        if hr.chuva > 0 {
            text(dc, &br, &format!("{}%", hr.chuva), rf(col_.left, y + 49.0, col_.right, y + 61.0), &tf_c, p.chuva);
        }
        text(dc, &br, &hr.temp, rf(col_.left, y + 62.0, col_.right, y + 80.0), &tf_t, p.text);
    }
    st.hits.push((Alvo::Topo, rf(0.0, y, mw, y + HORAS_H)));
    y += HORAS_H;
    sep(y);
    // "Abrir o Tempo": abre o app, como o clique no item fazia antes
    let bt = rf(5.0, y + 5.0, mw - 5.0, y + 28.0);
    if st.hover == Some(Alvo::Abrir) {
        br.SetColor(&p.hover);
        dc.FillRoundedRectangle(&rr(bt, 6.0, 6.0), &br);
    }
    text(dc, &br, &tr("Abrir o Tempo"), rf(PAD, bt.top, mw - PAD, bt.bottom), &ui::format(13.0, DWRITE_FONT_WEIGHT_MEDIUM, false, left), p.text);
    st.hits.push((Alvo::Abrir, bt));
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
    ui::frame_clock(st.wnd, WM_CB_FRAME, false);
    unsafe {
        let _ = ShowWindow(st.wnd, SW_HIDE);
        let _ = ShowWindow(st.back, SW_HIDE);
    }
    // apaga a imagem velha enquanto a janela está escondida: ela guardava o painel inteiro e o vidro com opacidade
    // total, e o DWM podia mostrá-los por um quadro na próxima abertura (o painel "abre, fecha e abre de novo")
    ui::gpu_limpa(&mut st.s);
    backdrop::fade(st.back, 0.0, 1.0, 0.0, 0.0);
    menubar::sound_changed(false); // redesenha a barra: o destaque do item sai
}
/// abre o app Tempo (o que o clique no item fazia antes do painel)
pub fn abrir_app() {
    let app = format!("{}\\{}", shell::dir(), comum::nomes::EXE_WEATHER);
    if std::path::Path::new(&app).exists() {
        shell::abrir(Some("open"), &app, "", &shell::dir(), SW_SHOWNORMAL);
    }
}
fn alvo_em(x: f32, y: f32) -> Option<Alvo> {
    s().hits.iter().rev().find(|(_, r)| in_rect(r, x, y)).map(|h| h.0)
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
        WM_CB_FRAME => {
            ui::frame_ack(h, WM_CB_FRAME);
            paint();
            if anim::panel_in(anim::now() - st.open_at).done {
                ui::frame_clock(h, WM_CB_FRAME, false);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            // como no Mac: o painel todo abre o Tempo
            if alvo_em(px, py).is_some() {
                fechar();
                abrir_app();
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut t);
            let hv = alvo_em(px, py).filter(|a| *a == Alvo::Abrir);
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
            } else if vk == VK_RETURN {
                fechar();
                abrir_app();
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
/// a janela do painel na frente e o vidro do Shell atrás (como o menu Som)
pub fn create(hi: HINSTANCE) -> bool {
    let st = s();
    unsafe {
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hi, lpszClassName: w!("ShellClimaPainel"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(back_proc), hInstance: hi, lpszClassName: w!("ShellClimaFundo"), ..Default::default() });
        st.wnd = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP, w!("ShellClimaPainel"), w!("Tempo"), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        st.back = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_NOREDIRECTIONBITMAP, w!("ShellClimaFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        if st.wnd.0.is_null() || st.back.0.is_null() {
            return false;
        }
        st.glass = backdrop::attach(st.back);
        let mut corner: u32 = 1;
        if !st.glass {
            // sem a Composição: acrílico do Windows com o canto do DWM
            let _ = DestroyWindow(st.back);
            st.back = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT, w!("ShellClimaFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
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
/// clique no item do tempo (`item`: onde ele está na tela): abre ou fecha o painel
pub fn toggle(item: RECT) {
    let st = s();
    if st.open {
        fechar();
        return;
    }
    if unsafe { GetTickCount() }.wrapping_sub(st.closed_at) < 300 {
        return; // o clique no item acabou de fechar o painel (perdeu o foco)
    }
    st.dados = widgets::tempo_painel(N_HORAS);
    if st.wnd.0.is_null() || st.dados.is_none() {
        abrir_app(); // sem a janela ou sem o tempo ainda: como antes, abre o app
        return;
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
        y = mi.rcMonitor.top.max(item.top - h - (6.0 * k).round() as i32); // abre para cima
    }
    // como no menu Som e no painel de Wi-Fi: desenha o primeiro quadro antes de mostrar, senão a imagem da última
    // abertura pisca inteira antes da animação (parece abrir, fechar e abrir de novo)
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
    ui::frame_clock(st.wnd, WM_CB_FRAME, true);
    menubar::sound_changed(false); // redesenha a barra: o destaque do item
}
