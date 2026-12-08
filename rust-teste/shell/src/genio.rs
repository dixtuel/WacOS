//! genio.cpp: o efeito gênio do Mac ao minimizar (e ao contrário ao restaurar pelo Dock). A janela é fatiada em faixas
//! horizontais; juntas desenham o funil: o pé estreita em direção ao lugar no Dock e a janela escorre funil abaixo (as
//! faixas de baixo chegam primeiro). Antes de minimizar, o Windows pergunta à "barra de tarefas" para onde a janela vai
//! (HSHELL_GETMINRECT, com a janela ainda na tela): o gênio começa nessa hora.
//! Dois motores: o do compositor (padrão, genio_motor=composicao): uma foto da janela (miniatura do DWM numa janela nossa,
//! PrintWindow) vira superfícies do DirectComposition em vários níveis de detalhe, cada faixa um trapézio exato com o
//! caminho entregue de uma vez ao compositor (o DWM anima na GPU, sem passar pela thread do Shell); e o antigo, quadro a
//! quadro, com uma miniatura viva do DWM por faixa (se o do compositor falhar).
//! Efeito escala (minimizar_efeito=escala, como "Minimizar janelas usando: Efeito escala" do Mac): o mesmo caminho, só
//! que as faixas não se deformam: a janela inteira encolhe, sem distorcer, até o lugar no Dock e some aos poucos.
#![allow(dead_code)]

use std::collections::HashMap;

use comum::windows::core::*;
use comum::windows::Foundation::Numerics::Matrix4x4;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::Common::*;
use comum::windows::Win32::Graphics::Direct3D11::*;
use comum::windows::Win32::Graphics::DirectComposition::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Dxgi::Common::*;
use comum::windows::Win32::Graphics::Dxgi::IDXGIDevice;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
use comum::windows::Win32::System::SystemInformation::GetTickCount;
use comum::windows::Win32::UI::Accessibility::*;
use comum::windows::Win32::UI::HiDpi::GetDpiForWindow;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::{anim, apps, dock, liquid, log, mesa, revelar, shell, ui};

const MAX_STRIPS: i32 = 120; // uma faixa a cada ~5 px de janela: a curva do funil sem degraus
const DURATION: f32 = 0.58; // s, com a curva padrão do Mac (era 0,42: rápido demais)
const WM_GN_FRAME: u32 = WM_APP + 90;
const WM_GN_MEDIA: u32 = WM_APP + 91;
const MAX_LEVELS: usize = 6;
const T_BACK: usize = 1;
const T_END: usize = 2;
const T_SETTLE: usize = 3;
const PW_RENDERFULLCONTENT: u32 = 2;

#[derive(Default)]
struct Anim {
    target: HWND,
    /// tela: a janela (parte visível) e o lugar no Dock
    win: RECT,
    slot: RECT,
    /// parte da janela usada (sem a borda invisível)
    src: RECT,
    inset: i32,
    maxed: bool,
    /// true: do Dock para a tela
    restore: bool,
    t0: f64,
    n: i32,
    strips: Vec<isize>,
    /// restaurar: a janela de verdade já voltou (atrás da camada)
    real_back: bool,
    replica: Vec<isize>,
    /// restaurar: esperando a janela redesenhar antes de tirar a camada
    settle_at: f64,
    /// Efeito escala em vez do gênio (minimizar_efeito=escala)
    escala: bool,
    /// s: DURATION vezes a velocidade das animações (anim_velocidade), fixa durante a animação
    dur: f32,
}
#[derive(Clone, Copy)]
struct Lembrada {
    normal: RECT,
    vis: RECT,
    src: RECT,
    inset: i32,
}
#[derive(Default)]
struct Strip {
    v: Option<IDCompositionVisual2>,
    v2: Option<IDCompositionVisual2>,
    level: usize,
}
/// as cópias feitas na thread: os níveis menores (metade da largura de cada anterior) e as de linhas em média
struct Medias {
    gen: u32,
    n: usize,
    px: Vec<Vec<u32>>,
    w: Vec<i32>,
    h: Vec<i32>,
    strips: Vec<i32>,
}
#[derive(Default)]
struct Comp {
    ctx: Option<ID3D11DeviceContext>,
    dev: Option<IDCompositionDesktopDevice>,
    target: Option<IDCompositionTarget>,
    root: Option<IDCompositionVisual2>,
    fx: Option<IDCompositionEffectGroup>,
    surf: Vec<Option<IDCompositionSurface>>,
    avg: Vec<Option<IDCompositionSurface>>,
    level: Vec<Option<IDCompositionVisual2>>,
    levels: usize,
    wnd: HWND,
    cap: HWND,
    cap_th: isize,
    ok: bool,
    tried: bool,
    active: bool,
    strips: Vec<Strip>,
    gen: u32,
}
#[derive(Default)]
struct S {
    ov: HWND,
    ov_rect: RECT,
    a: Anim,
    running: bool,
    hook: HWINEVENTHOOK,
    prev_anim: bool,
    changed_anim: bool,
    lembradas: HashMap<isize, Lembrada>,
    pause_until: u32,
    c: Comp,
}
static SS: Global<Option<S>> = Global::new(None);
fn s() -> &'static mut S {
    SS.get().get_or_insert_with(|| S { prev_anim: true, ..Default::default() })
}
fn c() -> &'static mut Comp {
    &mut s().c
}
fn clamp01(x: f32) -> f32 {
    x.clamp(0.0, 1.0)
}
fn smooth(e0: f32, e1: f32, x: f32) -> f32 {
    let t = clamp01((x - e0) / (e1 - e0));
    t * t * (3.0 - 2.0 * t)
}
/// restaurar: a janela de verdade volta escondida atrás da camada (o app tem tempo de redesenhar)
fn real_back() {
    let st = s();
    if st.a.real_back || !unsafe { IsWindow(st.a.target).as_bool() } {
        return;
    }
    st.a.real_back = true;
    shell::restaurar(st.a.target);
    shell::traz_pra_frente(st.a.target);
    unsafe {
        let _ = SetForegroundWindow(st.a.target);
        // Issues #142 e #143: o app só refazia o quadro (cantos arredondados, botões do semáforo, barra de rolagem do
        // Chromium) depois que a camada saía, e isso aparecia como um estalo. Força o quadro e o conteúdo a se refazerem
        // já, ainda escondidos (de outro processo: sem esperar a resposta, senão um app travado travava o Shell junto; ele
        // refaz no tempo dele, ainda dentro dos 320 ms em que a camada fica por cima)
        let _ = SetWindowPos(st.a.target, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED | SWP_ASYNCWINDOWPOS);
        let _ = comum::windows::Win32::Graphics::Gdi::RedrawWindow(st.a.target, None, None, comum::windows::Win32::Graphics::Gdi::RDW_INVALIDATE | comum::windows::Win32::Graphics::Gdi::RDW_FRAME | comum::windows::Win32::Graphics::Gdi::RDW_ALLCHILDREN);
        let _ = SetWindowPos(st.ov, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); // a camada continua por cima
    }
    dock::raise();
}
fn finish() {
    let st = s();
    for t in st.a.strips.drain(..).chain(st.a.replica.drain(..)) {
        if t != 0 {
            unsafe {
                let _ = DwmUnregisterThumbnail(t);
            }
        }
    }
    unsafe {
        let _ = ShowWindow(st.ov, SW_HIDE);
    }
    ui::frame_clock(st.ov, WM_GN_FRAME, false);
    st.running = false;
    end_common();
}
/// o fim das duas versões: a janela volta (restaurar sem ter voltado) e o Dock se atualiza
fn end_common() {
    let st = s();
    let h = st.a.target;
    let (restore, rb) = (st.a.restore, st.a.real_back);
    st.a.target = HWND::default();
    if restore && unsafe { IsWindow(h).as_bool() } && !rb {
        shell::restaurar(h);
        unsafe {
            let _ = SetForegroundWindow(h);
        }
    }
    apps::refresh();
    dock::update(); // a miniatura entra (ou sai) do Dock só agora
}
/// opacidade da janela inteira no instante p: some de todo ao entrar no Dock (issue #16); a escala some mais cedo
fn fade_of(p: f32) -> f32 {
    if s().a.escala {
        1.0 - smooth(0.55, 1.0, p)
    } else {
        1.0 - smooth(0.75, 1.0, p)
    }
}
/// Efeito escala: o retângulo da janela no instante p, do lugar dela até o lugar no Dock (no tamanho que cabe nele, sem
/// distorcer), com o centro e o tamanho andando juntos
fn scale_rect(p: f32) -> (f32, f32, f32, f32) {
    let a = &s().a;
    let (w_, sl) = (a.win, a.slot);
    let (ww, wh) = ((w_.right - w_.left).max(1) as f32, (w_.bottom - w_.top).max(1) as f32);
    let (sw, sh) = ((sl.right - sl.left).max(1) as f32, (sl.bottom - sl.top).max(1) as f32);
    let k = (sw / ww).min(sh / wh);
    let (tw, th) = (ww * k, wh * k);
    let (tx, ty) = ((sl.left + sl.right) as f32 / 2.0 - tw / 2.0, (sl.top + sl.bottom) as f32 / 2.0 - th / 2.0);
    let l = w_.left as f32 + (tx - w_.left as f32) * p;
    let t = w_.top as f32 + (ty - w_.top as f32) * p;
    (l, t, ww + (tw - ww) * p, wh + (th - wh) * p)
}
/// onde fica a faixa [v0, v1] da janela (v = 0 no alto, 1 no pé) no instante p (0 = janela na tela, 1 = no Dock)
fn strip_at(p: f32, v0: f32, v1: f32) -> (f32, f32, f32, f32) {
    let a = &s().a;
    if a.escala {
        let (l, t, w_, h) = scale_rect(p);
        return (l, l + w_, t + v0 * h, t + v1 * h);
    }
    let (w_, sl) = (a.win, a.slot);
    let (wh, sh) = ((w_.bottom - w_.top) as f32, (sl.bottom - sl.top) as f32);
    let down = sl.top as f32 - w_.top as f32;
    let funnel = smooth(0.0, 0.35, p);
    let ypos = |v: f32| {
        let k = smooth(0.05 + (1.0 - v) * 0.35, 1.0, p);
        w_.top as f32 + v * wh + ((sl.top as f32 + v * sh) - (w_.top as f32 + v * wh)) * k
    };
    let (ya, yb) = (ypos(v0), ypos(v1));
    let ym = (ya + yb) / 2.0;
    let cc = if down > 1.0 { smooth(w_.top as f32, sl.top as f32, ym) } else { 1.0 };
    let k = cc * funnel;
    (w_.left as f32 + (sl.left - w_.left) as f32 * k, w_.right as f32 + (sl.right - w_.right) as f32 * k, ya, yb)
}

// ---------------------------------------------------------------- motor novo: o compositor anima
fn comp_init(hi: HINSTANCE) -> bool {
    let cm = c();
    if cm.tried {
        return cm.ok;
    }
    cm.tried = true;
    // o mesmo dispositivo da GPU do resto do Shell, não um só para o gênio
    let Some(d3d) = ui::d3d() else { return false };
    unsafe {
        cm.ctx = d3d.GetImmediateContext().ok();
        let dev: Result<IDCompositionDesktopDevice> = d3d.cast::<IDXGIDevice>().and_then(|dx| DCompositionCreateDevice3(&dx));
        let dev = match dev {
            Ok(d) => d,
            Err(e) => {
                log!("gênio (compositor): sem dispositivo ({:08X})", e.code().0 as u32);
                return false;
            }
        };
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(comp_proc), hInstance: hi, lpszClassName: w!("ShellGenioComposicao"), ..Default::default() });
        let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP | WS_EX_TRANSPARENT;
        cm.wnd = CreateWindowExW(ex, w!("ShellGenioComposicao"), w!(""), WS_POPUP, 0, 0, 1, 1, None, None, hi, None).unwrap_or_default();
        cm.cap = CreateWindowExW(ex, w!("ShellGenioComposicao"), w!(""), WS_POPUP, 0, 0, 1, 1, None, None, hi, None).unwrap_or_default();
        if cm.wnd.0.is_null() || cm.cap.0.is_null() {
            return false;
        }
        apps::ours().push(cm.wnd);
        apps::ours().push(cm.cap);
        let Ok(target) = dev.CreateTargetForHwnd(cm.wnd, true) else { return false };
        let Ok(root) = dev.CreateVisual() else { return false };
        let root: IDCompositionVisual2 = root.cast().unwrap();
        cm.fx = dev.CreateEffectGroup().ok();
        if let Some(fx) = &cm.fx {
            let _ = root.SetEffect(fx);
        }
        let _ = root.SetBitmapInterpolationMode(DCOMPOSITION_BITMAP_INTERPOLATION_MODE_LINEAR);
        // borda suave: o contorno do funil sai suavizado; cada faixa desce 1 linha por baixo da seguinte (sem fresta)
        let _ = root.SetBorderMode(DCOMPOSITION_BORDER_MODE_SOFT);
        let _ = target.SetRoot(&root);
        let _ = dev.Commit();
        cm.surf = vec![None; MAX_LEVELS];
        cm.avg = vec![None; MAX_LEVELS];
        cm.level = vec![None; MAX_LEVELS];
        cm.dev = Some(dev);
        cm.target = Some(target);
        cm.root = Some(root);
    }
    cm.ok = true;
    log!("gênio (compositor): pronto");
    true
}
/// curva suave pelos pontos (Hermite com as inclinações de Catmull-Rom): o compositor interpola sozinho
fn curve(v: &[f32], dur: f32) -> Option<IDCompositionAnimation> {
    let dev = c().dev.as_ref()?;
    unsafe {
        let an = dev.CreateAnimation().ok()?;
        let k_ = v.len();
        let dt = dur / (k_ - 1) as f32;
        let slope = |k: usize| {
            if k == 0 {
                (v[1] - v[0]) / dt
            } else if k == k_ - 1 {
                (v[k_ - 1] - v[k_ - 2]) / dt
            } else {
                (v[k + 1] - v[k - 1]) / (2.0 * dt)
            }
        };
        for k in 0..k_ - 1 {
            let (p0, p1, m0, m1) = (v[k], v[k + 1], slope(k), slope(k + 1));
            let d = (p1 - p0) / dt;
            let _ = an.AddCubic(k as f64 * dt as f64, p0, m0, (3.0 * d - 2.0 * m0 - m1) / dt, (m0 + m1 - 2.0 * d) / (dt * dt));
        }
        let _ = an.End(dur as f64, v[k_ - 1]);
        Some(an)
    }
}
fn hide_cap() {
    let cm = c();
    if cm.cap_th != 0 {
        unsafe {
            let _ = DwmUnregisterThumbnail(cm.cap_th);
        }
        cm.cap_th = 0;
    }
    unsafe {
        let _ = ShowWindow(cm.cap, SW_HIDE);
    }
}
fn clear() {
    let cm = c();
    for st in cm.strips.drain(..) {
        if let Some(l) = &cm.level[st.level] {
            unsafe {
                if let Some(v) = &st.v {
                    let _ = l.RemoveVisual(v);
                }
                if let Some(v) = &st.v2 {
                    let _ = l.RemoveVisual(v);
                }
            }
        }
    }
    cm.gen = cm.gen.wrapping_add(1);
    for k in 0..MAX_LEVELS {
        if let (Some(l), Some(root)) = (cm.level[k].take(), &cm.root) {
            unsafe {
                let _ = root.RemoveVisual(&l);
            }
        }
        cm.surf[k] = None;
        cm.avg[k] = None;
    }
    cm.levels = 0;
    if let Some(d) = &cm.dev {
        unsafe {
            let _ = d.Commit();
        }
    }
    hide_cap();
}
fn finish_comp() {
    let cm = c();
    unsafe {
        let _ = KillTimer(cm.wnd, T_BACK);
        let _ = KillTimer(cm.wnd, T_END);
        let _ = KillTimer(cm.wnd, T_SETTLE);
    }
    clear();
    unsafe {
        let _ = ShowWindow(c().wnd, SW_HIDE);
    }
    c().active = false;
    s().running = false;
    end_common();
}
fn upload(px: &[u32], w_: i32, hh: i32) -> Option<IDCompositionSurface> {
    let cm = c();
    let dev = cm.dev.as_ref()?;
    let ctx = cm.ctx.as_ref()?;
    unsafe {
        let surf = dev.CreateSurface(w_ as u32, hh as u32, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_ALPHA_MODE_PREMULTIPLIED).ok()?;
        let mut off = POINT::default();
        let tex: ID3D11Texture2D = surf.BeginDraw(None, &mut off).ok()?;
        let bx = D3D11_BOX { left: off.x as u32, top: off.y as u32, front: 0, right: (off.x + w_) as u32, bottom: (off.y + hh) as u32, back: 1 };
        ctx.UpdateSubresource(&tex, 0, Some(&bx), px.as_ptr() as *const _, (w_ * 4) as u32, 0);
        drop(tex);
        surf.EndDraw().ok()?;
        Some(surf)
    }
}
/// metade da largura: cada pixel é a média dos 2 vizinhos (cores pré-multiplicadas: vale para o alfa também)
fn half(inp: &[u32], w_: i32, h: i32) -> (Vec<u32>, i32, i32) {
    let ow = ((w_ + 1) / 2).max(1);
    let mut out = vec![0u32; (ow * h) as usize];
    for y in 0..h as usize {
        let row = &inp[y * w_ as usize..];
        for x in 0..ow as usize {
            let (a, b) = (row[2 * x], row[(2 * x + 1).min(w_ as usize - 1)]);
            out[y * ow as usize + x] = (a | b) - (((a ^ b) & 0xFEFE_FEFE) >> 1); // média byte a byte
        }
    }
    (out, ow, h)
}
/// cópia em que as linhas de cada uma das n faixas viram a média delas
fn row_avg(inp: &[u32], w_: i32, h: i32, n: i32) -> Vec<u32> {
    let (w_, h) = (w_ as usize, h as usize);
    let mut out = vec![0u32; w_ * h];
    let mut acc = vec![0u32; w_ * 4];
    let mut y0 = 0usize;
    for i in 0..n {
        if y0 >= h {
            break;
        }
        let y1 = if i + 1 < n { h.min(((i + 1) as f32 * h as f32 / n as f32 + 0.5).floor() as usize) } else { h };
        if y1 <= y0 {
            continue;
        }
        acc.iter_mut().for_each(|a| *a = 0);
        for y in y0..y1 {
            for x in 0..w_ {
                let c_ = inp[y * w_ + x];
                acc[x * 4] += c_ & 255;
                acc[x * 4 + 1] += (c_ >> 8) & 255;
                acc[x * 4 + 2] += (c_ >> 16) & 255;
                acc[x * 4 + 3] += c_ >> 24;
            }
        }
        let cnt = (y1 - y0) as u32;
        let hf = cnt / 2;
        for x in 0..w_ {
            out[y0 * w_ + x] = (acc[x * 4] + hf) / cnt | ((acc[x * 4 + 1] + hf) / cnt) << 8 | ((acc[x * 4 + 2] + hf) / cnt) << 16 | ((acc[x * 4 + 3] + hf) / cnt) << 24;
        }
        for y in y0 + 1..y1 {
            out.copy_within(y0 * w_..y0 * w_ + w_, y * w_);
        }
        y0 = y1;
    }
    out
}
unsafe extern "system" fn canto_cb(w_: HWND, l: LPARAM) -> BOOL {
    let b = &mut *(l.0 as *mut (HWND, bool));
    if GetWindow(w_, GW_OWNER).unwrap_or_default() != b.0 {
        return TRUE;
    }
    let mut cl = [0u16; 32];
    let n = GetClassNameW(w_, &mut cl);
    if String::from_utf16_lossy(&cl[..n.max(0) as usize]) == "MacJanelaCanto" {
        b.1 = true;
        return FALSE;
    }
    TRUE
}
/// a foto da janela (miniatura do DWM numa janela nossa). show: a janela da foto aparece no lugar da janela (ao
/// minimizar, cobre o instante em que ela já sumiu e o compositor ainda não entrou)
fn snap(h: HWND, show: bool) -> Option<(Vec<u32>, i32, i32)> {
    let st = s();
    if c().cap_th != 0 {
        hide_cap();
    }
    let cap = c().cap;
    unsafe {
        let th = DwmRegisterThumbnail(cap, h).ok()?;
        c().cap_th = th;
        if let Ok(sz) = DwmQueryThumbnailSourceSize(th) {
            let ins = st.a.inset;
            if sz.cx > 2 * ins && sz.cy > 2 * ins {
                st.a.src = RECT { left: ins, top: if st.a.maxed { ins } else { 0 }, right: sz.cx - ins, bottom: sz.cy - ins };
            }
        }
        let (w_, hh) = (st.a.src.right - st.a.src.left, st.a.src.bottom - st.a.src.top);
        if !(4..=16384).contains(&w_) || !(4..=16384).contains(&hh) {
            hide_cap();
            return None;
        }
        let cloak: i32 = if show { 0 } else { 1 };
        let _ = DwmSetWindowAttribute(cap, DWMWA_CLOAK, &cloak as *const _ as *const _, 4);
        // cantos arredondados também na foto (sem isto os cantos "ficavam pontudos" no começo do gênio: issue #28)
        let corner: u32 = if st.a.maxed { 1 } else { 2 };
        let _ = DwmSetWindowAttribute(cap, DWMWINDOWATTRIBUTE(33), &corner as *const _ as *const _, 4);
        let _ = SetWindowPos(cap, HWND_TOPMOST, st.a.win.left, st.a.win.top, w_, hh, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        let tp = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_RECTSOURCE | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY,
            rcSource: st.a.src,
            rcDestination: RECT { left: 0, top: 0, right: w_, bottom: hh },
            fVisible: true.into(),
            opacity: 255,
            fSourceClientAreaOnly: false.into(),
            ..Default::default()
        };
        let _ = DwmUpdateThumbnailProperties(th, &tp);
        if show {
            dock::raise();
        }
        let sdc = GetDC(None);
        let mdc = CreateCompatibleDC(sdc);
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w_, biHeight: -hh, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
        let mut bits = std::ptr::null_mut();
        let mut got = None;
        if let Ok(bm) = CreateDIBSection(sdc, &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
            let old = SelectObject(mdc, bm);
            let p = std::slice::from_raw_parts(bits as *const u32, (w_ * hh) as usize);
            for tries in 0..2 {
                if tries > 0 {
                    let _ = DwmFlush();
                }
                if !PrintWindow(cap, mdc, PRINT_WINDOW_FLAGS(PW_RENDERFULLCONTENT)).as_bool() {
                    continue;
                }
                let _ = GdiFlush();
                let any = (0..hh as usize).step_by(7).any(|y| (0..w_ as usize).step_by(7).any(|x| p[y * w_ as usize + x] & 0xFF_FFFF != 0));
                if any {
                    got = Some(p.to_vec());
                    break;
                }
            }
            SelectObject(mdc, old);
            let _ = DeleteObject(bm);
        }
        let _ = DeleteDC(mdc);
        ReleaseDC(None, sdc);
        let Some(mut px) = got else {
            hide_cap();
            return None;
        };
        // opaca, com os cantos arredondados das janelas do Windows 11 (maximizada não tem)
        let mut dpi = GetDpiForWindow(h);
        if dpi == 0 {
            dpi = 96;
        }
        let mut r = if st.a.maxed { 0.0 } else { 8.0 * dpi as f32 / 96.0 };
        // issue #56: janela com as "capas" de canto do Mac (MacJanelaCanto): canto de 12 pt (16 no Tahoe)
        if !st.a.maxed {
            let mut b = (h, false);
            let _ = EnumWindows(Some(canto_cb), LPARAM(&mut b as *mut _ as isize));
            if b.1 {
                r = (if liquid::on() { 16.0 } else { 12.0 }) * dpi as f32 / 96.0;
            }
        }
        px.iter_mut().for_each(|c_| *c_ |= 0xFF00_0000);
        // Discord (Mahdi, Ren, Giloca): os apps do WacOS no Tahoe/Golden Gate têm canto contínuo de 26 pt (16 no Golden
        // Gate e no Notas), transparente fora da curva; com o recorte de 8 px do Windows a foto ficava com os cantos
        // quadrados (e escuros) ao minimizar, fechar e restaurar. Nesses, o recorte segue o mesmo squircle
        if !st.a.maxed && liquid::on() {
            let mut pid = 0u32;
            GetWindowThreadProcessId(h, Some(&mut pid));
            let exe = apps::exe_of_pid(pid).to_lowercase();
            let nome = exe.rsplit('\\').next().unwrap_or("").to_string();
            if nome.starts_with("wacos") && !nome.contains("shell") {
                let pt_ = if nome.contains("notes") || nome.contains("notas") || liquid::golden() { 16.0 } else { 26.0 };
                let rq = pt_ * dpi as f32 / 96.0;
                let sq = comum::squircle::perfil_sq(rq);
                let p_ = sq.p.ceil() as i32;
                let (wu, hu) = (w_ as usize, hh as usize);
                for y in 0..p_.min(hh / 2) {
                    for x in 0..p_.min(w_ / 2) {
                        let a = ((y as f32 + 0.5) - sq.y_at(x as f32 + 0.5) + 0.5).clamp(0.0, 1.0);
                        if a >= 1.0 {
                            continue;
                        }
                        let fade = |c_: &mut u32| {
                            let b = ((*c_ & 0xFF) as f32 * a) as u32;
                            let g = (((*c_ >> 8) & 0xFF) as f32 * a) as u32;
                            let rch = (((*c_ >> 16) & 0xFF) as f32 * a) as u32;
                            *c_ = ((255.0 * a) as u32) << 24 | rch << 16 | g << 8 | b;
                        };
                        let (x, y) = (x as usize, y as usize);
                        fade(&mut px[y * wu + x]);
                        fade(&mut px[y * wu + (wu - 1 - x)]);
                        fade(&mut px[(hu - 1 - y) * wu + x]);
                        fade(&mut px[(hu - 1 - y) * wu + (wu - 1 - x)]);
                    }
                }
                r = 0.0;
            }
        }
        if r > 0.0 {
            let rr = r.ceil() as i32;
            let (wu, hu) = (w_ as usize, hh as usize);
            for y in 0..rr.min(hh) {
                for x in 0..rr.min(w_) {
                    let (dx, dy) = (r - (x as f32 + 0.5), r - (y as f32 + 0.5));
                    let a = (r + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0);
                    if a >= 1.0 {
                        continue;
                    }
                    let fade = |c_: &mut u32| {
                        let b = ((*c_ & 0xFF) as f32 * a) as u32;
                        let g = (((*c_ >> 8) & 0xFF) as f32 * a) as u32;
                        let rch = (((*c_ >> 16) & 0xFF) as f32 * a) as u32;
                        *c_ = ((255.0 * a) as u32) << 24 | rch << 16 | g << 8 | b;
                    };
                    let (x, y) = (x as usize, y as usize);
                    fade(&mut px[y * wu + x]);
                    fade(&mut px[y * wu + (wu - 1 - x)]);
                    fade(&mut px[(hu - 1 - y) * wu + x]);
                    fade(&mut px[(hu - 1 - y) * wu + (wu - 1 - x)]);
                }
            }
        }
        if !show {
            hide_cap();
        }
        Some((px, w_, hh))
    }
}
/// o visual de referência do AddVisual (a interface base)
fn vis1(v: &Option<IDCompositionVisual2>) -> Option<IDCompositionVisual> {
    v.as_ref().and_then(|x| x.cast().ok())
}
fn mat4(m11: f32, m21: f32, m41: f32, m22: f32, m24: f32, m42: f32, m44: f32) -> Matrix4x4 {
    Matrix4x4 { M11: m11, M12: 0.0, M13: 0.0, M14: 0.0, M21: m21, M22: m22, M23: 0.0, M24: m24, M31: 0.0, M32: 0.0, M33: 1.0, M34: 0.0, M41: m41, M42: m42, M43: 0.0, M44: m44 }
}
/// true: o compositor está animando (o motor antigo não roda)
fn comp_start(h: HWND) -> bool {
    if !c().ok {
        return false;
    }
    let st = s();
    let t0 = anim::now();
    let Some((px, sw, sh)) = snap(h, !st.a.restore) else {
        log!("gênio (compositor): sem foto da janela; motor antigo");
        return false;
    };
    let t_snap = anim::now() - t0;
    // faixas de ~6 px de janela no nível 0 (em trapézio a borda é uma linha quebrada sem degraus); cada nível menor só
    // aparece com a janela já estreita e baixa no funil, com menos faixas
    let n0 = ((st.a.win.bottom - st.a.win.top) / 6).clamp(24, 110);
    let strips_of = |lvl: usize| if lvl == 0 { n0 } else { 10.max((n0 as f32 * 0.55f32.powi(lvl as i32)).round() as i32) };
    let cm = c();
    cm.gen = cm.gen.wrapping_add(1);
    // só o nível 0 (a foto inteira) sobe agora; os menores e as médias são feitos na thread
    let Some(s0) = upload(&px, sw, sh) else {
        log!("gênio (compositor): superfície falhou; motor antigo");
        clear();
        return false;
    };
    cm.surf[0] = Some(s0);
    let mut md = Medias { gen: cm.gen, n: 0, px: vec![Vec::new(); MAX_LEVELS], w: vec![0; MAX_LEVELS], h: vec![0; MAX_LEVELS], strips: vec![0; MAX_LEVELS] };
    let mut dims = [(0i32, 0i32); MAX_LEVELS];
    let mut lw = sw;
    cm.levels = 0;
    while cm.levels < MAX_LEVELS {
        let k = cm.levels;
        dims[k] = (lw, sh);
        md.w[k] = lw;
        md.h[k] = sh;
        md.strips[k] = strips_of(k);
        cm.levels += 1;
        if lw < 24 {
            break;
        }
        lw = ((lw + 1) / 2).max(1); // as medidas de half
    }
    md.px[0] = px;
    md.n = cm.levels;
    let (dev, root) = (cm.dev.clone().unwrap(), cm.root.clone().unwrap());
    unsafe {
        // grupos de cada nível: o de baixo (o menor) primeiro, cada um por cima do anterior
        for k in (0..cm.levels).rev() {
            let Ok(v) = dev.CreateVisual() else {
                clear();
                return false;
            };
            let v: IDCompositionVisual2 = v.cast().unwrap();
            let refv = if k + 1 < cm.levels { cm.level[k + 1].clone() } else { None };
            let _ = root.AddVisual(&v, true, vis1(&refv).as_ref());
            cm.level[k] = Some(v);
        }
        let ovr = st.ov_rect;
        let _ = SetWindowPos(cm.wnd, HWND_TOPMOST, ovr.left, ovr.top, ovr.right - ovr.left, ovr.bottom - ovr.top, SWP_NOACTIVATE);
    }
    let d = st.a.dur;
    const K: usize = 20; // pontos por curva (Hermite entre eles)
    let mut total = 0;
    let restore = st.a.restore;
    let ovr = st.ov_rect;
    for lvl in 0..cm.levels {
        let n = strips_of(lvl);
        let mut prev: Option<IDCompositionVisual2> = None; // cada faixa entra por baixo da anterior
        let (lw2, lh2) = (dims[lvl].0 as f32, dims[lvl].1 as f32);
        for i in 0..n {
            let (v0, v1) = (i as f32 / n as f32, (i + 1) as f32 / n as f32);
            let (top, bot) = (v0 * lh2, v1 * lh2);
            let bh = bot - top;
            unsafe {
                let Ok(v) = dev.CreateVisual() else {
                    clear();
                    return false;
                };
                let v: IDCompositionVisual2 = v.cast().unwrap();
                if let Some(sf) = &c().surf[lvl] {
                    let _ = v.SetContent(sf);
                }
                // 1 linha por baixo da seguinte (as bordas batem; mais que isso a perspectiva pode virar do avesso)
                let clip = D2D_RECT_F { left: 0.0, top, right: lw2, bottom: if i + 1 < n { lh2.min(bot + 1.0) } else { bot } };
                let _ = v.SetClip2(&clip);
                // cada faixa vira um trapézio exato: em cima de L0 a R0 (altura ya), embaixo de L1 a R1 (yb), as mesmas
                // bordas das vizinhas: uma perspectiva só na altura
                let mut m = [[0f32; K]; 7];
                let (mut op, mut op2) = ([0f32; K], [0f32; K]);
                let (mut fades, mut fades2, mut low) = (false, false, false);
                for k in 0..K {
                    let t = k as f32 / (K - 1) as f32;
                    let pp = if restore { 1.0 - anim::ease(t) } else { anim::ease(t) };
                    let (mut l0, mut r0, ya, _) = strip_at(pp, v0, v0);
                    let (mut l1, mut r1, yb, _) = strip_at(pp, v1, v1);
                    l0 -= ovr.left as f32;
                    r0 -= ovr.left as f32;
                    l1 -= ovr.left as f32;
                    r1 -= ovr.left as f32;
                    let (ya, yb) = (ya - ovr.top as f32, yb - ovr.top as f32);
                    let w1 = (r1 - l1).max(0.05);
                    let w0 = (r0 - l0).max(0.3 * w1);
                    let hh = (w0 - w1) / w1;
                    let (a, b, e) = (w0, l1 - l0 + hh * l1, yb - ya + hh * yb);
                    m[0][k] = a / lw2;
                    m[1][k] = b / bh;
                    m[2][k] = l0 - b * top / bh;
                    m[3][k] = e / bh;
                    m[4][k] = hh / bh;
                    m[5][k] = ya - e * top / bh;
                    m[6][k] = 1.0 - hh * top / bh;
                    let sxk = (w0 + w1) / 2.0 / lw2;
                    let syk = ((yb - ya) / bh).max(0.0);
                    // escala deste nível na tela: abaixo de ~0,5 o filtro do compositor pula pixels; o nível menor assume
                    op2[k] = if lvl + 1 < c().levels { smooth(0.5, 0.65, sxk) } else { 1.0 };
                    op[k] = op2[k] * smooth(0.3, 0.5, syk); // some quando a faixa fica baixa (a média por baixo assume)
                    fades2 |= op2[k] < 0.999;
                    fades |= op[k] < 0.999;
                    low |= syk < 0.5;
                }
                let (Ok(m3), Ok(fx)) = (dev.CreateMatrixTransform3D(), dev.CreateEffectGroup()) else {
                    clear();
                    return false;
                };
                let _ = m3.SetMatrix(&mat4(m[0][0], m[1][0], m[2][0], m[3][0], m[4][0], m[5][0], m[6][0]));
                let rc = [(0, 0), (1, 0), (3, 0), (1, 1), (1, 3), (3, 1), (3, 3)];
                for j in 0..7 {
                    if let Some(an) = curve(&m[j], d) {
                        let _ = m3.SetMatrixElement(rc[j].0, rc[j].1, &an);
                    }
                }
                // a transformação 3D direto na faixa (IDCompositionVisual3); pelo grupo de efeitos a faixa sumia
                let set3d = |vis: &IDCompositionVisual2| vis.cast::<IDCompositionVisual3>().map(|v3| v3.SetTransform(&m3).is_ok()).unwrap_or(false);
                if !set3d(&v) {
                    clear();
                    return false;
                }
                if fades {
                    if let Some(ao) = curve(&op, d) {
                        let _ = fx.SetOpacity(&ao);
                    }
                }
                let _ = v.SetEffect(&fx);
                let lvlv = c().level[lvl].clone().unwrap();
                let mut st_ = Strip { v: Some(v.clone()), v2: None, level: lvl };
                // a mesma faixa na cópia de linhas em média, logo por baixo (mesmo recorte e mesmo movimento)
                let v2 = if low { dev.CreateVisual().ok().map(|x| x.cast::<IDCompositionVisual2>().unwrap()) } else { None };
                if let Some(v2) = v2 {
                    if let Some(av) = &c().avg[lvl] {
                        let _ = v2.SetContent(av);
                    }
                    let _ = v2.SetClip2(&clip);
                    if let Ok(fx2) = dev.CreateEffectGroup() {
                        set3d(&v2);
                        if fades2 {
                            if let Some(ao) = curve(&op2, d) {
                                let _ = fx2.SetOpacity(&ao);
                            }
                        }
                        let _ = v2.SetEffect(&fx2);
                    }
                    let _ = lvlv.AddVisual(&v2, false, vis1(&prev).as_ref());
                    let _ = lvlv.AddVisual(&v, true, &v2);
                    prev = Some(v2.clone());
                    st_.v2 = Some(v2);
                } else {
                    let _ = lvlv.AddVisual(&v, false, vis1(&prev).as_ref());
                    prev = Some(v);
                }
                c().strips.push(st_);
                total += 1;
            }
        }
    }
    let t_strips = anim::now() - t0;
    if let Some(fx) = &c().fx {
        // some de todo ao entrar no Dock (e aparece do nada ao sair dele): issue #16
        let op: Vec<f32> = (0..K)
            .map(|k| {
                let t = k as f32 / (K - 1) as f32;
                let pp = if restore { 1.0 - anim::ease(t) } else { anim::ease(t) };
                fade_of(pp)
            })
            .collect();
        if let Some(ao) = curve(&op, d) {
            unsafe {
                let _ = fx.SetOpacity(&ao);
            }
        }
    }
    st.running = true;
    c().active = true;
    st.a.t0 = anim::now();
    unsafe {
        let _ = dev.Commit();
    }
    // as cópias em média e os níveis menores, fora desta thread (o preparo todo levava 115 ms: issue #29)
    let wnd = c().wnd.0 as isize;
    std::thread::spawn(move || {
        let mut job = md;
        for k in 1..job.n {
            let (p, w_, _) = half(&job.px[k - 1], job.w[k - 1], job.h[k - 1]);
            job.px[k] = p;
            job.w[k] = w_;
        }
        let niveis = Box::new(Medias { gen: job.gen, n: job.n, px: job.px.clone(), w: job.w.clone(), h: job.h.clone(), strips: job.strips.clone() });
        post_medias(wnd, 1, niveis);
        for k in 0..job.n {
            job.px[k] = row_avg(&job.px[k], job.w[k], job.h[k], job.strips[k]);
        }
        post_medias(wnd, 0, Box::new(job));
    });
    unsafe {
        let _ = SetWindowPos(c().wnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW); // por cima da foto
    }
    dock::raise();
    if !restore {
        unsafe {
            let _ = DwmFlush();
        }
        hide_cap(); // o compositor já está na tela: a foto parada sai
    }
    // restaurar: a janela de verdade só volta no fim, por baixo do último quadro (nada cobre o resto da tela)
    unsafe {
        SetTimer(c().wnd, T_END, (d * 1000.0).round() as u32 + 20, None);
    }
    log!("gênio (compositor): {total} faixas em {} níveis, foto {sw}x{sh} em {t_snap:.1} ms, faixas até {t_strips:.1} ms, preparo {:.1} ms; o resto é com o DWM", c().levels, anim::now() - t0);
    dock::update();
    true
}
fn post_medias(wnd: isize, w_: usize, m: Box<Medias>) {
    let p = Box::into_raw(m);
    unsafe {
        if PostMessageW(HWND(wnd as *mut _), WM_GN_MEDIA, WPARAM(w_), LPARAM(p as isize)).is_err() {
            drop(Box::from_raw(p));
        }
    }
}
unsafe extern "system" fn comp_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    let cm = c();
    if m == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    if m == WM_TIMER && h == cm.wnd {
        match w_.0 {
            T_BACK => {
                let _ = KillTimer(h, T_BACK);
                real_back();
                let _ = SetWindowPos(cm.wnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                dock::raise();
            }
            T_END => {
                let _ = KillTimer(h, T_END);
                if s().a.restore {
                    // o último quadro fica enquanto a janela redesenha
                    real_back();
                    let _ = SetWindowPos(cm.wnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                    SetTimer(h, T_SETTLE, 320, None);
                } else {
                    finish_comp();
                }
            }
            T_SETTLE => finish_comp(),
            _ => {}
        }
        return LRESULT(0);
    }
    if m == WM_GN_MEDIA && h == cm.wnd {
        // as cópias chegaram da thread: sobem para a placa e entram por baixo
        let md = Box::from_raw(l.0 as *mut Medias);
        if md.gen != cm.gen || !cm.active {
            return LRESULT(0);
        }
        if w_.0 == 1 {
            // os níveis menores
            for k in 1..md.n.min(cm.levels) {
                if cm.surf[k].is_none() {
                    cm.surf[k] = upload(&md.px[k], md.w[k], md.h[k]);
                }
            }
            for st in &cm.strips {
                if st.level > 0 {
                    if let (Some(v), Some(sf)) = (&st.v, &cm.surf[st.level]) {
                        let _ = v.SetContent(sf);
                    }
                }
            }
        } else {
            for k in 0..md.n.min(cm.levels) {
                if cm.avg[k].is_none() {
                    cm.avg[k] = upload(&md.px[k], md.w[k], md.h[k]);
                }
            }
            for st in &cm.strips {
                if let (Some(v2), Some(av)) = (&st.v2, &cm.avg[st.level]) {
                    let _ = v2.SetContent(av);
                }
            }
        }
        if let Some(d) = &cm.dev {
            let _ = d.Commit();
        }
        log!("gênio (compositor): {} na tela {:.0} ms depois do começo", if w_.0 == 1 { "níveis menores" } else { "médias" }, anim::now() - s().a.t0);
        return LRESULT(0);
    }
    DefWindowProcW(h, m, w_, l)
}
// ---------------------------------------------------------------- motor antigo: uma faixa de cada vez, quadro a quadro
fn frame() {
    let st = s();
    if st.a.settle_at > 0.0 {
        if anim::now() - st.a.settle_at > 260.0 {
            finish(); // a janela já redesenhou atrás
        }
        return;
    }
    let t = (((anim::now() - st.a.t0) / 1000.0) as f32 / st.a.dur.max(0.05)).min(1.0);
    let p = if st.a.restore { 1.0 - anim::ease(t) } else { anim::ease(t) }; // 0 = janela na tela, 1 = no Dock
    if st.a.restore && t >= 0.4 {
        real_back(); // volta cedo, escondida: tem tempo de redesenhar
    }
    let n = st.a.n;
    let shs = st.a.src.bottom - st.a.src.top;
    let ovr = st.ov_rect;
    for i in 0..n {
        let (v0, v1) = (i as f32 / n as f32, (i + 1) as f32 / n as f32);
        let (l, r, ya, yb) = strip_at(p, v0, v1);
        let tp = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_RECTSOURCE | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY,
            rcSource: RECT { left: st.a.src.left, top: st.a.src.top + (v0 * shs as f32).round() as i32, right: st.a.src.right, bottom: st.a.src.top + (v1 * shs as f32).round() as i32 },
            rcDestination: RECT { left: l.round() as i32 - ovr.left, top: ya.floor() as i32 - ovr.top, right: r.round() as i32 - ovr.left, bottom: yb.ceil() as i32 - ovr.top },
            fVisible: (yb - ya >= 0.2 && r - l >= 1.0).into(),
            opacity: (255.0 * fade_of(p)).round() as u8, // some de todo ao entrar no Dock
            fSourceClientAreaOnly: false.into(),
            ..Default::default()
        };
        if let Some(&th) = st.a.strips.get(i as usize).filter(|t| **t != 0) {
            unsafe {
                let _ = DwmUpdateThumbnailProperties(th, &tp);
            }
        }
    }
    if t >= 1.0 {
        if st.a.restore {
            real_back();
            st.a.settle_at = anim::now(); // o último quadro fica até a janela redesenhar
        } else {
            finish();
        }
    }
}
unsafe extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    if m == WM_GN_FRAME {
        ui::frame_ack(h, WM_GN_FRAME);
        if s().running {
            frame();
        }
        return LRESULT(0);
    }
    DefWindowProcW(h, m, w_, l)
}
fn mon_info(m: HMONITOR) -> MONITORINFO {
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let _ = GetMonitorInfoW(m, &mut mi);
    }
    mi
}
fn muldiv(a: i32, b: u32, c_: i32) -> i32 {
    (a as i64 * b as i64 / c_ as i64) as i32
}
/// retângulo visível da janela na tela, mesmo minimizada. Encaixada (meia tela) ou ajustada, a posição "normal" do
/// Windows é a de antes do encaixe: vale a lembrada de quando ela minimizou (issue #8 e #16)
fn window_area(h: HWND) -> Option<(RECT, RECT)> {
    let st = s();
    unsafe {
        let mut wp = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        GetWindowPlacement(h, &mut wp).ok()?;
        let mi = mon_info(MonitorFromRect(&wp.rcNormalPosition, MONITOR_DEFAULTTONEAREST));
        let (dx, dy) = (mi.rcWork.left - mi.rcMonitor.left, mi.rcWork.top - mi.rcMonitor.top);
        let full = RECT { left: wp.rcNormalPosition.left + dx, top: wp.rcNormalPosition.top + dy, right: wp.rcNormalPosition.right + dx, bottom: wp.rcNormalPosition.bottom + dy };
        let maxed = wp.flags.0 & WPF_RESTORETOMAXIMIZED.0 != 0;
        let mut dpi = GetDpiForWindow(h);
        if dpi == 0 {
            dpi = 96;
        }
        let border = if maxed { 0 } else { muldiv(7, dpi, 96) }; // a borda invisível das janelas normais
        let mut vis = if maxed { mi.rcWork } else { RECT { left: full.left + border, top: full.top, right: full.right - border, bottom: full.bottom - border } };
        // a miniatura tem o tamanho da janela inteira: a fonte é a parte visível dela
        let m8 = muldiv(8, dpi, 96);
        let fw = if maxed { mi.rcWork.right - mi.rcWork.left + 2 * m8 } else { full.right - full.left };
        let fh = if maxed { mi.rcWork.bottom - mi.rcWork.top + 2 * m8 } else { full.bottom - full.top };
        let mut inset = if maxed { m8 } else { border };
        let mut src = RECT { left: inset, top: if maxed { inset } else { 0 }, right: fw - inset, bottom: fh - inset };
        // ainda na tela (pergunta do Windows antes de minimizar): o lugar de verdade manda
        let mut wr = RECT::default();
        let mut fb = RECT::default();
        if !maxed
            && !IsIconic(h).as_bool()
            && IsWindowVisible(h).as_bool()
            && GetWindowRect(h, &mut wr).is_ok()
            && DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut fb as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32).is_ok()
            && fb.right > fb.left
            && fb.bottom > fb.top
            && fb.left >= wr.left
            && fb.top >= wr.top
        {
            vis = fb;
            inset = fb.left - wr.left;
            src = RECT { left: inset, top: fb.top - wr.top, right: (wr.right - wr.left) - (wr.right - fb.right), bottom: (wr.bottom - wr.top) - (wr.bottom - fb.bottom) };
            if st.lembradas.len() > 128 {
                st.lembradas.clear();
            }
            st.lembradas.insert(h.0 as isize, Lembrada { normal: wp.rcNormalPosition, vis, src, inset });
        } else if !maxed && IsIconic(h).as_bool() {
            if let Some(l) = st.lembradas.get(&(h.0 as isize)).filter(|l| l.normal == wp.rcNormalPosition) {
                if vis != l.vis {
                    log!("gênio: volta para onde a janela estava ({},{} {}x{}), não para a posição normal", l.vis.left, l.vis.top, l.vis.right - l.vis.left, l.vis.bottom - l.vis.top);
                }
                vis = l.vis;
                src = l.src;
                inset = l.inset;
            }
        }
        st.a.inset = inset;
        st.a.maxed = maxed;
        (vis.right > vis.left && vis.bottom > vis.top).then_some((vis, src))
    }
}
fn thumb_props(src: RECT, dst: RECT) -> DWM_THUMBNAIL_PROPERTIES {
    DWM_THUMBNAIL_PROPERTIES {
        dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_RECTSOURCE | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY,
        rcSource: src,
        rcDestination: dst,
        fVisible: true.into(),
        opacity: 255,
        fSourceClientAreaOnly: false.into(),
        ..Default::default()
    }
}
/// cópia viva da tela por baixo do gênio: a mesa e as janelas visíveis (de baixo para cima), menos a que anima
fn build_replica(except: HWND) {
    let st = s();
    let (mut desk, mut wins) = (Vec::new(), Vec::new());
    unsafe {
        let mut w_ = GetTopWindow(None).unwrap_or_default();
        while !w_.0.is_null() {
            let next = GetWindow(w_, GW_HWNDNEXT).unwrap_or_default();
            if w_ != except && w_ != st.ov && IsWindowVisible(w_).as_bool() && !IsIconic(w_).as_bool() {
                let mut cl = [0u16; 32];
                let n = GetClassNameW(w_, &mut cl);
                let cls = String::from_utf16_lossy(&cl[..n.max(0) as usize]);
                let mut cloaked = 0u32;
                let _ = DwmGetWindowAttribute(w_, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
                let mut r = RECT::default();
                let _ = GetWindowRect(w_, &mut r);
                let on = r.left < st.ov_rect.right && r.right > st.ov_rect.left && r.top < st.ov_rect.bottom && r.bottom > st.ov_rect.top;
                if mesa::is_desk_class(&cls) {
                    desk.push(w_);
                } else if !apps::is_shell_window(w_) && cloaked == 0 && on {
                    wins.push(w_); // Dock e barra de menus ficam de verdade, por cima
                }
            }
            w_ = next;
        }
        for &w_ in desk.iter().rev().chain(wins.iter().rev()) {
            let Ok(th) = DwmRegisterThumbnail(st.ov, w_) else { continue };
            let mut wr = RECT::default();
            let _ = GetWindowRect(w_, &mut wr);
            let mut vis = wr;
            let _ = DwmGetWindowAttribute(w_, DWMWA_EXTENDED_FRAME_BOUNDS, &mut vis as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32); // sem a borda invisível
            let o = st.ov_rect;
            let p = thumb_props(RECT { left: vis.left - wr.left, top: vis.top - wr.top, right: vis.right - wr.left, bottom: vis.bottom - wr.top }, RECT { left: vis.left - o.left, top: vis.top - o.top, right: vis.right - o.left, bottom: vis.bottom - o.top });
            let _ = DwmUpdateThumbnailProperties(th, &p);
            st.a.replica.push(th);
        }
    }
}
fn start(h: HWND, slot: RECT, restore: bool) {
    let st = s();
    if st.running {
        // uma de cada vez
        if c().active {
            finish_comp();
        } else {
            finish();
        }
    }
    let area = window_area(h);
    let Some((vis, src)) = area.filter(|_| slot.right > slot.left) else {
        if restore {
            shell::restaurar(h);
            unsafe {
                let _ = SetForegroundWindow(h);
            }
        }
        return;
    };
    st.ov_rect = mon_info(unsafe { MonitorFromRect(&vis, MONITOR_DEFAULTTONEAREST) }).rcMonitor;
    {
        // issue #336: janela no segundo monitor e o Dock no principal: a camada do gênio cobria só o monitor da
        // janela, e a animação sumia no meio do caminho. Agora cobre os dois monitores.
        let ms = mon_info(unsafe { MonitorFromRect(&slot, MONITOR_DEFAULTTONEAREST) }).rcMonitor;
        let o = st.ov_rect;
        st.ov_rect = RECT { left: o.left.min(ms.left), top: o.top.min(ms.top), right: o.right.max(ms.right), bottom: o.bottom.max(ms.bottom) };
    }
    let (inset, maxed) = (st.a.inset, st.a.maxed); // calculados pelo window_area
    let escala = shell::setting("minimizar_efeito", "genio") == "escala";
    st.a = Anim { target: h, win: vis, slot, src, restore, inset, maxed, escala, dur: DURATION * anim::velocidade(), n: ((vis.bottom - vis.top) / 5).clamp(24, MAX_STRIPS), ..Default::default() };
    if shell::setting("genio_motor", "composicao") == "composicao" && comp_start(h) {
        return;
    }
    let o = st.ov_rect;
    unsafe {
        let _ = SetWindowPos(st.ov, HWND_TOPMOST, o.left, o.top, o.right - o.left, o.bottom - o.top, SWP_NOACTIVATE);
        let mut whole = 0isize;
        if !restore && IsIconic(h).as_bool() {
            // já sumiu (sem a pergunta do Windows): a janela inteira na hora
            if let Ok(th) = DwmRegisterThumbnail(st.ov, h) {
                whole = th;
                let _ = DwmUpdateThumbnailProperties(th, &thumb_props(src, RECT { left: vis.left - o.left, top: vis.top - o.top, right: vis.right - o.left, bottom: vis.bottom - o.top }));
                let _ = ShowWindow(st.ov, SW_SHOWNOACTIVATE);
                dock::raise();
            }
        }
        for _ in 0..st.a.n {
            st.a.strips.push(DwmRegisterThumbnail(st.ov, h).unwrap_or(0));
        }
        if let Some(&t0) = st.a.strips.first().filter(|t| **t != 0) {
            // o tamanho de verdade da miniatura manda no recorte
            if let Ok(sz) = DwmQueryThumbnailSourceSize(t0) {
                let ins = st.a.inset;
                if sz.cx > 2 * ins && sz.cy > 2 * ins {
                    st.a.src = RECT { left: ins, top: if st.a.maxed { ins } else { 0 }, right: sz.cx - ins, bottom: sz.cy - ins };
                }
            }
        }
        st.running = true;
        st.a.t0 = anim::now();
        frame();
        let _ = ShowWindow(st.ov, SW_SHOWNOACTIVATE);
        if whole != 0 {
            let _ = DwmFlush();
            let _ = DwmUnregisterThumbnail(whole); // as faixas já estão no lugar
        }
    }
    dock::raise(); // o Dock por cima: a janela entra nele
    ui::frame_clock(st.ov, WM_GN_FRAME, true);
    dock::update(); // o Dock já abre (ou fecha) o espaço, aos poucos
}
fn wanted(h: HWND) -> bool {
    unsafe {
        if h.0.is_null() || apps::is_shell_window(h) || GetAncestor(h, GA_ROOT) != h || crate::janelas::fora_de_tudo(h) {
            return false;
        }
        let st = WINDOW_STYLE(GetWindowLongW(h, GWL_STYLE) as u32);
        let ex = WINDOW_EX_STYLE(GetWindowLongW(h, GWL_EXSTYLE) as u32);
        // janelas de moldura própria (Chromium maximizado, ChatGPT, Spotify...) vêm sem WS_CAPTION: o gênio as recusava e
        // elas sumiam sem animação. Quem tem o botão de minimizar também vale (como no #494 da edição C++)
        !ex.contains(WS_EX_TOOLWINDOW) && st.0 & (WS_CAPTION.0 | WS_MINIMIZEBOX.0) != 0
    }
}
fn paused() -> bool {
    (s().pause_until.wrapping_sub(unsafe { GetTickCount() }) as i32) > 0
}
unsafe extern "system" fn on_minimize(_: HWINEVENTHOOK, ev: u32, h: HWND, obj: i32, _: i32, _: u32, _: u32) {
    if obj != OBJID_WINDOW.0 || ev != EVENT_SYSTEM_MINIMIZESTART || !wanted(h) {
        return;
    }
    let oculta = apps::is_hidden(h);
    if revelar::owns(h) || (oculta && !apps::oculta_com_genio(h)) || paused() {
        return; // Ocultar: só a da frente vai pelo gênio; Win+D: sem o gênio
    }
    let st = s();
    if st.running && st.a.target == h {
        log!("gênio: aviso de minimizou {:.1} ms depois do começo", anim::now() - st.a.t0);
        return; // já começou pela pergunta do Windows
    }
    let slot = if oculta { dock::app_icon_target(h) } else { dock::minimize_target(h) };
    if slot.right > slot.left {
        start(h, slot, false);
    }
}
// O valor salvo do usuário. O que está em vigor pode ser o que um Shell fechado à força (ou que caiu) deixou:
// a animação do Windows ficava desligada até sair da conta, mesmo com o gênio desligado (#449).
fn min_animate_salvo() -> Option<bool> {
    use comum::windows::Win32::System::Registry::*;
    let mut b = [0u16; 8];
    let mut n = (b.len() * 2) as u32;
    unsafe {
        RegGetValueW(HKEY_CURRENT_USER, w!("Control Panel\\Desktop\\WindowMetrics"), w!("MinAnimate"), RRF_RT_REG_SZ, None, Some(b.as_mut_ptr() as *mut _), Some(&mut n)).ok().ok()?;
    }
    let t = String::from_utf16_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(0)]);
    Some(t.trim().parse::<i32>().unwrap_or(0) != 0)
}
// o gênio liga e desliga pelo Ajustes na hora, sem reiniciar o Shell (#404, #448)
static LIGADO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static COMP_INICIADO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Reduzir movimento: sem o gênio (a janela minimiza e volta como no Windows, sem deformar e deslizar até o Dock)
fn ligado() -> bool {
    LIGADO.load(std::sync::atomic::Ordering::Relaxed) && !anim::reduce_motion()
}
pub fn create(hi: HINSTANCE) -> bool {
    if LIGADO.load(std::sync::atomic::Ordering::Relaxed) {
        return true;
    }
    let salvo = min_animate_salvo();
    if shell::setting("genio", "1") != "1" {
        let mut ai = ANIMATIONINFO { cbSize: std::mem::size_of::<ANIMATIONINFO>() as u32, iMinAnimate: 0 };
        unsafe {
            if salvo == Some(true) && SystemParametersInfoW(SPI_GETANIMATION, ai.cbSize, Some(&mut ai as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)).is_ok() && ai.iMinAnimate == 0 {
                ai.iMinAnimate = 1;
                let _ = SystemParametersInfoW(SPI_SETANIMATION, ai.cbSize, Some(&mut ai as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
                log!("gênio: desligado; a animação de minimizar do Windows tinha ficado desligada e voltou");
            }
        }
        return true;
    }
    let st = s();
    unsafe {
        if st.ov.0.is_null() {
            // ligado de novo pelo Ajustes: a mesma janela
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hi, lpszClassName: w!("ShellGenio"), ..Default::default() });
            st.ov = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP | WS_EX_TRANSPARENT, w!("ShellGenio"), w!(""), WS_POPUP, 0, 0, 1, 1, None, None, hi, None).unwrap_or_default();
            if st.ov.0.is_null() {
                return true;
            }
            apps::ours().push(st.ov);
        }
        // a animação de minimizar do Windows sai de cena enquanto o Shell roda (só nesta sessão, sem gravar)
        let mut ai = ANIMATIONINFO { cbSize: std::mem::size_of::<ANIMATIONINFO>() as u32, iMinAnimate: 0 };
        if SystemParametersInfoW(SPI_GETANIMATION, ai.cbSize, Some(&mut ai as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)).is_ok() {
            st.prev_anim = salvo.unwrap_or(ai.iMinAnimate != 0);
            if ai.iMinAnimate != 0 {
                ai.iMinAnimate = 0;
                let _ = SystemParametersInfoW(SPI_SETANIMATION, ai.cbSize, Some(&mut ai as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
            }
            st.changed_anim = st.prev_anim; // ao sair devolve a do usuário, mesmo que um Shell anterior a tenha deixado desligada
        }
        if !COMP_INICIADO.load(std::sync::atomic::Ordering::Relaxed) && shell::setting("genio_motor", "composicao") == "composicao" {
            comp_init(hi);
            COMP_INICIADO.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        LIGADO.store(true, std::sync::atomic::Ordering::Relaxed);
        st.hook = SetWinEventHook(EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZESTART, None, Some(on_minimize), 0, 0, WINEVENT_OUTOFCONTEXT | shell::sem_proprio());
    }
    log!("gênio: ligado (animação do Windows {})", if st.changed_anim { "desligada nesta sessão" } else { "já estava desligada" });
    true
}
pub fn stop() {
    LIGADO.store(false, std::sync::atomic::Ordering::Relaxed);
    let st = s();
    unsafe {
        if !st.hook.is_invalid() {
            let _ = UnhookWinEvent(st.hook);
            st.hook = HWINEVENTHOOK::default();
        }
    }
    if st.running {
        if c().active {
            finish_comp();
        } else {
            finish();
        }
    }
    if st.changed_anim {
        // devolve a animação do Windows
        let mut ai = ANIMATIONINFO { cbSize: std::mem::size_of::<ANIMATIONINFO>() as u32, iMinAnimate: st.prev_anim as i32 };
        unsafe {
            let _ = SystemParametersInfoW(SPI_SETANIMATION, ai.cbSize, Some(&mut ai as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        }
        st.changed_anim = false;
    }
}
/// rede de segurança (GitHub PR #67, Badalemo): se o fim do gênio (T_END/T_SETTLE) não chegou muito depois da hora,
/// termina aqui. Chamado pelo Dock a cada quadro; sem isto um timer perdido deixa o Dock animando para sempre.
/// Porte: o limite usa a duração real (`a.dur`, já com a Velocidade das animações), não a constante
pub fn vigia() {
    let (cm, st) = (c(), s());
    if !cm.active || !st.running {
        return;
    }
    let limite = (st.a.dur as f64) * 1000.0 + 20.0 + 320.0 + 1500.0;
    let passou = anim::now() - st.a.t0;
    if passou > limite {
        log!("gênio (compositor): fim atrasado ({:.0} ms), terminando", passou);
        finish_comp(); // end_common devolve a janela se for restaurar
    }
}
pub fn busy(h: HWND) -> bool {
    s().running && s().a.target == h
}
/// Win+D: sem gênio por `ms`
pub fn pause(ms: u32) {
    s().pause_until = unsafe { GetTickCount() }.wrapping_add(ms);
}
/// HSHELL_GETMINRECT: o Windows vai minimizar `h` (ela ainda está na tela). Começa o gênio agora e responde com o lugar
/// no Dock. false: não é uma janela nossa de animar
pub fn on_min_rect(h: HWND, out: &mut RECT) -> bool {
    let st = s();
    if st.ov.0.is_null() || !ligado() || !wanted(h) || revelar::owns(h) || unsafe { IsIconic(h).as_bool() } || paused() {
        return false;
    }
    if st.running && st.a.target == h {
        *out = st.a.slot;
        return true;
    }
    // oculta pelo clique no ícone do Dock: entra no ícone do app pelo gênio (issue #29); só a da frente
    let oculta = apps::is_hidden(h);
    if oculta && !apps::oculta_com_genio(h) {
        return false;
    }
    let slot = if oculta { dock::app_icon_target(h) } else { dock::minimize_target(h) };
    if slot.right <= slot.left {
        return false;
    }
    let t0 = anim::now();
    start(h, slot, false);
    log!("gênio: pergunta do Windows, preparo {:.1} ms, {} faixas", anim::now() - t0, s().a.n);
    *out = slot;
    true
}
/// 0 parado, 1 minimizando, 2 restaurando
pub fn phase(h: HWND) -> i32 {
    let st = s();
    if st.running && st.a.target == h {
        if st.a.restore {
            2
        } else {
            1
        }
    } else {
        0
    }
}
/// clique na miniatura do Dock: a janela sai do lugar dela (tela) e volta pelo funil
pub fn restore(h: HWND, from_slot: RECT) -> bool {
    if s().ov.0.is_null() || !ligado() {
        return false;
    }
    start(h, from_slot, true);
    true
}
