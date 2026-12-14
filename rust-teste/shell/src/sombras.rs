//! sombras.cpp + comum/sombra.h: a sombra do Mac nas janelas que a WacOSWindow.dll não trata (Chrome, Discord, VS Code,
//! apps da loja...): o Shell põe uma janela de sombra (em camadas, transparente para cliques) logo abaixo de cada uma e a
//! move junto (eventos do Windows). O desfoque gaussiano de um retângulo é o produto de dois perfis 1D (função erro),
//! então o bitmap sai rápido mesmo redimensionando. As janelas tratadas pela DLL têm a própria sombra.
#![allow(dead_code)]

use std::collections::HashMap;

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::UI::Accessibility::*;
use comum::windows::Win32::UI::HiDpi::GetDpiForWindow;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::{apps, jogo, liquid, mesa, shell, ui};

unsafe extern "system" fn sombra_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_NCHITTEST {
        return LRESULT(HTTRANSPARENT as isize);
    }
    DefWindowProcW(h, m, w_, l)
}

/// erf (Abramowitz-Stegun 7.1.26, erro < 1,5e-7): a std do Rust não tem
fn erf(x: f32) -> f32 {
    let s = x.signum();
    let x = x.abs() as f64;
    let t = 1.0 / (1.0 + 0.3275911 * x);
    let y = 1.0 - (((((1.061405429 * t - 1.453152027) * t) + 1.421413741) * t - 0.284496736) * t + 0.254829592) * t * (-x * x).exp();
    s * y as f32
}

struct Sombra {
    wnd: HWND,
    owner: HWND,
    mem: HDC,
    dib: HBITMAP,
    bits: *mut u32,
    last: SIZE,
    last_active: bool,
    /// Tahoe: medidas do macOS 26 (guia macOS26-Theme-Reference, seções 51 e 61; blur CSS = 2σ)
    tahoe: bool,
    dark: bool,
    last_tahoe: bool,
    last_dark: bool,
    /// o bitmap atual já foi entregue ao DWM: sem mudança, a sombra só anda
    sent: bool,
}
impl Sombra {
    fn create(owner: HWND) -> Option<Sombra> {
        unsafe {
            let inst = shell::inst();
            let mut wc = WNDCLASSEXW { cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, ..Default::default() };
            if GetClassInfoExW(inst, w!("ShellSombra"), &mut wc).is_err() {
                RegisterClassExW(&WNDCLASSEXW { cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(sombra_proc), hInstance: inst, lpszClassName: w!("ShellSombra"), ..Default::default() });
            }
            let wnd = CreateWindowExW(WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("ShellSombra"), w!(""), WS_POPUP, 0, 0, 1, 1, None, None, inst, None).ok()?;
            Some(Sombra { wnd, owner, mem: HDC::default(), dib: HBITMAP::default(), bits: std::ptr::null_mut(), last: SIZE::default(), last_active: true, tahoe: false, dark: true, last_tahoe: false, last_dark: true, sent: false })
        }
    }
    unsafe fn rebuild(&mut self, w_: i32, h: i32, win: RECT, scale: f32, active: bool) {
        if !self.dib.is_invalid() {
            let _ = DeleteObject(self.dib);
            self.dib = HBITMAP::default();
        }
        if self.mem.is_invalid() {
            self.mem = CreateCompatibleDC(None);
        }
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w_, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let Ok(dib) = CreateDIBSection(None, &bi, DIB_RGB_COLORS, &mut bits, None, 0) else { return };
        self.dib = dib;
        self.bits = bits as *mut u32;
        SelectObject(self.mem, dib);
        // ativa: mais escura e maior, caindo para baixo (como no Mac); inativa: mais suave (mais forte que a medida: sumia
        // em papel de parede escuro)
        let (mut sigma, mut amount, mut dy) = if active { (20.0 * scale, 0.50, 16.0 * scale) } else { (16.0 * scale, 0.42, 12.0 * scale) };
        if self.tahoe {
            let d = self.dark;
            (sigma, amount, dy) = if active {
                ((if d { 19.5 } else { 20.0 }) * scale, if d { 0.69 } else { 0.43 }, (if d { 18.0 } else { 17.0 }) * scale)
            } else {
                ((if d { 16.0 } else { 15.0 }) * scale, if d { 0.62 } else { 0.42 }, (if d { 12.0 } else { 10.0 }) * scale)
            };
        }
        let (l, r, t, b) = (win.left as f32, win.right as f32, win.top as f32 + dy, win.bottom as f32 + dy);
        let k = 1.0 / (sigma * std::f32::consts::SQRT_2);
        let ax: Vec<f32> = (0..w_).map(|x| 0.5 * (erf((x as f32 + 0.5 - l) * k) - erf((x as f32 + 0.5 - r) * k))).collect();
        let ay: Vec<f32> = (0..h).map(|y| 0.5 * (erf((y as f32 + 0.5 - t) * k) - erf((y as f32 + 0.5 - b) * k))).collect();
        let px = std::slice::from_raw_parts_mut(self.bits, (w_ * h) as usize);
        for y in 0..h {
            let row_inside = y >= win.top + 12 && y < win.bottom - 12;
            for x in 0..w_ {
                let i = (y * w_ + x) as usize;
                if row_inside && x >= win.left + 12 && x < win.right - 12 {
                    px[i] = 0; // embaixo da janela: nada
                    continue;
                }
                let a = amount * ax[x as usize] * ay[y as usize];
                px[i] = ((a.min(1.0) * 255.0).round() as u32) << 24; // preto pré-multiplicado
            }
        }
    }
    /// chamar quando a dona mudar de lugar, tamanho, ordem ou estado (ativa/inativa)
    unsafe fn update(&mut self, active: bool) {
        if self.wnd.0.is_null() {
            return;
        }
        let o = self.owner;
        if !IsWindow(o).as_bool() || !IsWindowVisible(o).as_bool() || IsIconic(o).as_bool() || IsZoomed(o).as_bool() {
            let _ = ShowWindow(self.wnd, SW_HIDE);
            return;
        }
        // retângulo visível (sem a borda invisível de redimensionar)
        let mut vis = RECT::default();
        if DwmGetWindowAttribute(o, DWMWA_EXTENDED_FRAME_BOUNDS, &mut vis as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32).is_err() {
            let _ = GetWindowRect(o, &mut vis);
        }
        // em tela cheia (cobre o monitor) não há sombra
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetMonitorInfoW(MonitorFromWindow(o, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() && vis.left <= mi.rcMonitor.left && vis.top <= mi.rcMonitor.top && vis.right >= mi.rcMonitor.right && vis.bottom >= mi.rcMonitor.bottom {
            let _ = ShowWindow(self.wnd, SW_HIDE);
            return;
        }
        let mut scale = GetDpiForWindow(o) as f32 / 96.0;
        if scale <= 0.0 {
            scale = 1.0;
        }
        let (m, mb) = ((64.0 * scale) as i32, (90.0 * scale) as i32);
        let r = RECT { left: vis.left - m, top: vis.top - m, right: vis.right + m, bottom: vis.bottom + mb };
        let size = SIZE { cx: r.right - r.left, cy: r.bottom - r.top };
        if size.cx <= 0 || size.cy <= 0 || size.cx > 16384 || size.cy > 16384 {
            return;
        }
        if size.cx != self.last.cx || size.cy != self.last.cy || active != self.last_active || self.tahoe != self.last_tahoe || (self.tahoe && self.dark != self.last_dark) || self.dib.is_invalid() {
            self.last_tahoe = self.tahoe;
            self.last_dark = self.dark;
            self.sent = false;
            let win = RECT { left: m, top: m, right: m + (vis.right - vis.left), bottom: m + (vis.bottom - vis.top) };
            self.rebuild(size.cx, size.cy, win, scale, active);
            self.last = size;
            self.last_active = active;
        }
        if self.dib.is_invalid() {
            return;
        }
        let pos = POINT { x: r.left, y: r.top };
        let zero = POINT::default();
        let bf = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
        // sem mudança de tamanho/estado: só a posição (o bitmap inteiro de uma janela grande tem ~20 MB)
        if self.sent {
            let _ = UpdateLayeredWindow(self.wnd, None, Some(&pos), None, None, None, COLORREF(0), None, UPDATE_LAYERED_WINDOW_FLAGS(0));
        } else {
            self.sent = UpdateLayeredWindow(self.wnd, None, Some(&pos), Some(&size), self.mem, Some(&zero), COLORREF(0), Some(&bf), ULW_ALPHA).is_ok();
        }
        let _ = SetWindowPos(self.wnd, o, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW); // logo abaixo da dona
    }
    fn destroy(&mut self) {
        unsafe {
            if !self.wnd.0.is_null() {
                let _ = DestroyWindow(self.wnd);
            }
            if !self.dib.is_invalid() {
                let _ = DeleteObject(self.dib);
            }
            if !self.mem.is_invalid() {
                let _ = DeleteDC(self.mem);
            }
        }
        self.wnd = HWND::default();
        self.dib = HBITMAP::default();
        self.mem = HDC::default();
        self.last = SIZE::default();
        self.sent = false;
    }
}

struct S {
    sombras: HashMap<isize, Sombra>,
    hooks: [HWINEVENTHOOK; 3],
}
static SS: Global<Option<S>> = Global::new(None);
fn s() -> &'static mut S {
    SS.get().get_or_insert_with(|| S { sombras: HashMap::new(), hooks: [HWINEVENTHOOK::default(); 3] })
}

const FORA: [&str; 9] = ["Shell_TrayWnd", "ArquivosJanela", "AjustesJanela", "MonitorAtividadeJanela", "TerminalMacJanela", "CalculadoraJanela", "NotasJanela", "NotasRapidaJanela", "MacJanelaBarra"];
// issue #136: jogos que mexem na própria janela (Rhythm Doctor, Windowkill) deixavam a sombra para trás: no Modo Jogo o
// gancho de posição sai, e ela parava de seguir. Janela de jogo não ganha a sombra do Shell (as mesmas regras da DLL das
// barras: classe de motor de jogo ou programa de jogo). O programa é conferido uma vez por processo.
fn de_jogo(h: HWND, cls: &str) -> bool {
    if crate::jogos::classe_de_jogo(cls) {
        return true;
    }
    static CACHE: Global<Option<HashMap<u32, bool>>> = Global::new(None);
    let cache = CACHE.get().get_or_insert_with(HashMap::new);
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    if let Some(&j) = cache.get(&pid) {
        return j;
    }
    let mut jogo = false;
    unsafe {
        use comum::windows::Win32::System::Threading::*;
        if let Ok(ph) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            let mut p = [0u16; 260];
            let mut n = p.len() as u32;
            if QueryFullProcessImageNameW(ph, PROCESS_NAME_WIN32, PWSTR(p.as_mut_ptr()), &mut n).is_ok() {
                jogo = crate::jogos::programa_de_jogo(&String::from_utf16_lossy(&p[..n as usize]));
            }
            let _ = CloseHandle(ph);
        }
    }
    if cache.len() > 500 {
        cache.clear();
    }
    cache.insert(pid, jogo);
    jogo
}
fn eligible(h: HWND) -> bool {
    unsafe {
        if !IsWindow(h).as_bool() || GetAncestor(h, GA_ROOT) != h || !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() || IsZoomed(h).as_bool() {
            return false;
        }
        if apps::is_shell_window(h) || !GetPropW(h, w!("MacJanela")).is_invalid() {
            return false; // nossas e as da DLL (têm sombra própria)
        }
        if crate::janelas::fora_de_tudo(h) {
            return false;
        }
        let st = WINDOW_STYLE(GetWindowLongW(h, GWL_STYLE) as u32);
        let ex = WINDOW_EX_STYLE(GetWindowLongW(h, GWL_EXSTYLE) as u32);
        if ex.contains(WS_EX_TOOLWINDOW) || ex.contains(WS_EX_LAYERED) || ex.contains(WS_EX_TRANSPARENT) {
            return false;
        }
        if !st.contains(WS_THICKFRAME) && !st.contains(WS_CAPTION) {
            return false; // só janelas "de verdade"
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
        if cloaked != 0 || GetWindowTextLengthW(h) == 0 {
            return false;
        }
        let mut cls = [0u16; 64];
        let n = GetClassNameW(h, &mut cls);
        let cls = String::from_utf16_lossy(&cls[..n.max(0) as usize]);
        if mesa::is_desk_class(&cls) || FORA.contains(&cls.as_str()) || de_jogo(h, &cls) {
            return false;
        }
        let mut r = RECT::default();
        let _ = GetWindowRect(h, &mut r);
        r.right - r.left >= 200 && r.bottom - r.top >= 120
    }
}
fn active(h: HWND) -> bool {
    unsafe {
        let f = GetForegroundWindow();
        !f.0.is_null() && GetAncestor(f, GA_ROOTOWNER) == GetAncestor(h, GA_ROOTOWNER)
    }
}
fn handle(h: HWND) {
    let st = s();
    let key = h.0 as isize;
    if !eligible(h) {
        if let Some(mut x) = st.sombras.remove(&key) {
            x.destroy();
        }
        return;
    }
    if !st.sombras.contains_key(&key) {
        let Some(x) = Sombra::create(h) else { return };
        st.sombras.insert(key, x);
    }
    let x = st.sombras.get_mut(&key).unwrap();
    x.tahoe = liquid::on(); // Tahoe: sombra medida no macOS 26
    x.dark = ui::dark();
    unsafe { x.update(active(h)) };
}
fn update_all() {
    let st = s();
    st.sombras.retain(|&k, x| {
        let h = HWND(k as *mut _);
        if !eligible(h) {
            x.destroy();
            return false;
        }
        x.tahoe = liquid::on();
        x.dark = ui::dark();
        unsafe { x.update(active(h)) };
        true
    });
}
unsafe extern "system" fn on_event(_: HWINEVENTHOOK, ev: u32, h: HWND, obj: i32, child: i32, _: u32, _: u32) {
    if obj != OBJID_WINDOW.0 || child != CHILDID_SELF as i32 || h.0.is_null() {
        return;
    }
    if ev == EVENT_SYSTEM_FOREGROUND {
        handle(h);
        update_all(); // ativa/inativa e a ordem mudaram
        return;
    }
    if ev == EVENT_OBJECT_DESTROY {
        if let Some(mut x) = s().sombras.remove(&(h.0 as isize)) {
            x.destroy();
        }
        return;
    }
    if GetAncestor(h, GA_ROOT) != h {
        return;
    }
    handle(h);
}
unsafe extern "system" fn enum_cb(h: HWND, _: LPARAM) -> BOOL {
    handle(h);
    TRUE
}
pub fn start() {
    if shell::setting("sombras_mac", "1") != "1" {
        return;
    }
    let st = s();
    let f = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
    unsafe {
        st.hooks[0] = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(on_event), 0, 0, f);
        st.hooks[1] = SetWinEventHook(EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND, None, Some(on_event), 0, 0, f);
        st.hooks[2] = SetWinEventHook(EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, None, Some(on_event), 0, 0, f); // destruir, mostrar, esconder
    }
    jogo::gancho_posicao(on_event, f); // sai no modo jogo (jogo.rs)
    unsafe {
        let _ = EnumWindows(Some(enum_cb), LPARAM(0));
    }
}
/// o gancho de posição voltou (o jogo saiu da frente): as sombras vão para onde as janelas estão agora
pub fn refresca() {
    if s().hooks[0].is_invalid() {
        return; // sombras desligadas
    }
    update_all();
}
pub fn stop() {
    let st = s();
    for hk in st.hooks.iter_mut() {
        if !hk.is_invalid() {
            unsafe {
                let _ = UnhookWinEvent(*hk);
            }
            *hk = HWINEVENTHOOK::default();
        }
    }
    jogo::soltar_posicao(on_event);
    for x in st.sombras.values_mut() {
        x.destroy();
    }
    st.sombras.clear();
}
