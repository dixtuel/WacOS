//! comum/dica.h: a dica (tooltip) do Mac ao parar o mouse num botão: um balão claro (escuro no tema escuro) de cantos
//! 5, texto de 11,5 e sombra curta, logo abaixo do ponteiro, depois de ~0,7 s parado (ou na hora, passando de um botão
//! a outro com a dica já aberta). Janela em camadas própria (WacOSDica), sem foco e sem receber o mouse.
//!   no WM_MOUSEMOVE: dica::quer(hwnd, &tr("Fechar"), escuro)   (texto vazio = nenhum botão sob o mouse)
//!   no WM_MOUSELEAVE / clique / fechar: dica::esconde()

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::Common::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use comum::windows::Win32::UI::HiDpi::GetDpiForWindow;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::ui;

const TIMER: usize = 0x51D1;

#[derive(Default)]
struct Estado {
    dono: HWND,
    wnd: HWND,
    quer: String,
    mostra: String,
    escuro: bool,
    tf: Option<IDWriteTextFormat>,
}
static S: Global<Option<Estado>> = Global::new(None);
fn s() -> &'static mut Estado {
    S.get().get_or_insert_with(Estado::default)
}
pub fn esconde() {
    let st = s();
    unsafe {
        if !st.dono.0.is_null() {
            let _ = KillTimer(st.dono, TIMER);
        }
        st.quer.clear();
        st.mostra.clear();
        if !st.wnd.0.is_null() {
            let _ = ShowWindow(st.wnd, SW_HIDE);
        }
    }
}
fn fonte() -> Option<IDWriteTextFormat> {
    let st = s();
    if st.tf.is_none() {
        // a família do Shell (SF Pro Text, Inter ou Segoe UI, a que existir)
        if let Some(tf) = cjk::format(ui::dw(), &ui::family(), DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, 11.5, "") {
            unsafe {
                let _ = comum::cjk::quebrar(&tf, DWRITE_WORD_WRAPPING_NO_WRAP);
                let _ = tf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            }
            st.tf = Some(tf);
        }
    }
    st.tf.clone()
}
unsafe extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    if m == WM_NCHITTEST {
        return LRESULT(HTTRANSPARENT as isize);
    }
    DefWindowProcW(h, m, w_, l)
}
fn mostra() {
    let st = s();
    if st.quer.is_empty() {
        return;
    }
    let Some(tf) = fonte() else { return };
    unsafe {
        if st.wnd.0.is_null() {
            let Ok(hi) = GetModuleHandleW(None) else { return };
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hi.into(), lpszClassName: w!("WacOSDica"), ..Default::default() });
            st.wnd = CreateWindowExW(WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_TOPMOST, w!("WacOSDica"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
            if st.wnd.0.is_null() {
                return;
            }
        }
        let mut cur = POINT::default();
        let _ = GetCursorPos(&mut cur);
        let mon = MonitorFromPoint(cur, MONITOR_DEFAULTTONEAREST);
        let dpi = if st.dono.0.is_null() { 96 } else { GetDpiForWindow(st.dono) };
        let sc = if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 };
        // largura do texto
        let mut tw = 60.0;
        if let Ok(lay) = ui::dw().CreateTextLayout(&w(&st.quer), &tf, 2000.0, 40.0) {
            let mut tm = DWRITE_TEXT_METRICS::default();
            let _ = lay.GetMetrics(&mut tm);
            tw = tm.widthIncludingTrailingWhitespace;
        }
        const SOM: f32 = 5.0; // margem da sombra
        let (ww, hh) = (tw.ceil() + 14.0 + 2.0 * SOM, 19.0 + 2.0 * SOM);
        let (wpx, hpx) = ((ww * sc).round() as i32, (hh * sc).round() as i32);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let mut x = cur.x - ((SOM + 4.0) * sc).round() as i32;
        let mut y = cur.y + (20.0 * sc).round() as i32 - (SOM * sc).round() as i32;
        x = x.clamp(mi.rcWork.left, (mi.rcWork.right - wpx).max(mi.rcWork.left));
        if y + hpx > mi.rcWork.bottom {
            y = cur.y - hpx - (4.0 * sc).round() as i32; // sem lugar embaixo: em cima do ponteiro
        }
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(screen);
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: wpx, biHeight: -hpx, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let Ok(bmp) = CreateDIBSection(mem, &bi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(mem);
            ReleaseDC(None, screen);
            return;
        };
        let old = SelectObject(mem, bmp);
        let props = D2D1_RENDER_TARGET_PROPERTIES { r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT, pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0 * sc, dpiY: 96.0 * sc, ..Default::default() };
        if let Ok(rt) = ui::d2d().CreateDCRenderTarget(&props) {
            let rb = RECT { left: 0, top: 0, right: wpx, bottom: hpx };
            if rt.BindDC(mem, &rb).is_ok() {
                rt.BeginDraw();
                rt.Clear(Some(&col(0.0, 0.0, 0.0, 0.0)));
                if let Ok(b) = rt.CreateSolidColorBrush(&col(0.0, 0.0, 0.0, 0.05), None) {
                    let r = rf(SOM, SOM, ww - SOM, hh - SOM);
                    for k in (1..=4).rev() {
                        // sombra curta, mais forte embaixo
                        let k = k as f32;
                        b.SetColor(&col(0.0, 0.0, 0.0, if st.escuro { 0.10 } else { 0.05 }));
                        rt.FillRoundedRectangle(&rr(rf(r.left - k * 0.6, r.top - k * 0.3, r.right + k * 0.6, r.bottom + k * 0.9), 5.0 + k * 0.6, 5.0 + k * 0.6), &b);
                    }
                    b.SetColor(&if st.escuro { col(0.17, 0.17, 0.18, 0.98) } else { col(0.965, 0.965, 0.965, 0.98) });
                    rt.FillRoundedRectangle(&rr(r, 5.0, 5.0), &b);
                    b.SetColor(&if st.escuro { col(1.0, 1.0, 1.0, 0.16) } else { col(0.0, 0.0, 0.0, 0.14) });
                    rt.DrawRoundedRectangle(&rr(rf(r.left + 0.25, r.top + 0.25, r.right - 0.25, r.bottom - 0.25), 4.75, 4.75), &b, 0.5, None);
                    b.SetColor(&if st.escuro { col(1.0, 1.0, 1.0, 0.92) } else { col(0.0, 0.0, 0.0, 0.86) });
                    rt.DrawText(&w(&st.quer), &tf, &rf(r.left + 7.0, r.top, r.right, r.bottom), &b, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
                }
                let _ = rt.EndDraw(None, None);
            }
        }
        let (dst, src, sz) = (POINT { x, y }, POINT { x: 0, y: 0 }, SIZE { cx: wpx, cy: hpx });
        let bf = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: 1 };
        let _ = UpdateLayeredWindow(st.wnd, screen, Some(&dst), Some(&sz), mem, Some(&src), COLORREF(0), Some(&bf), ULW_ALPHA);
        SelectObject(mem, old);
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        let _ = SetWindowPos(st.wnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
    st.mostra = st.quer.clone();
}
unsafe extern "system" fn tempo(h: HWND, _: u32, id: usize, _: u32) {
    let _ = KillTimer(h, id);
    mostra();
}
/// o botão sob o mouse mudou (ou continua o mesmo: não faz nada). Texto vazio esconde.
pub fn quer(dono: HWND, texto: &str, escuro: bool) {
    let st = s();
    if texto == st.quer && dono == st.dono {
        return;
    }
    let aberta = !st.mostra.is_empty();
    esconde();
    st.dono = dono;
    st.quer = texto.to_string();
    st.escuro = escuro;
    if texto.is_empty() || dono.0.is_null() {
        return;
    }
    unsafe {
        SetTimer(dono, TIMER, if aberta { 30 } else { 700 }, Some(tempo)); // já tinha dica aberta: a do vizinho na hora
    }
}
