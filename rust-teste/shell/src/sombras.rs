//! sombras.cpp + comum/sombra.h: a sombra do Mac nas janelas que a WacOSWindow.dll não trata (Chrome, Discord, VS Code,
//! apps da loja...): o Shell põe uma janela de sombra (em camadas, transparente para cliques) logo abaixo de cada uma e a
//! move junto (eventos do Windows). O desfoque gaussiano de um retângulo é o produto de dois perfis 1D (função erro),
//! então o bitmap sai rápido mesmo redimensionando. As janelas tratadas pela DLL têm a própria sombra.
#![allow(dead_code)]

use std::collections::HashMap;
use std::time::{Duration, Instant};

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use comum::windows::Win32::System::Threading::GetCurrentProcessId;
use comum::windows::Win32::UI::Accessibility::*;
use comum::windows::Win32::UI::HiDpi::GetDpiForWindow;
use comum::windows::Win32::UI::Shell::{IVirtualDesktopManager, VirtualDesktopManager};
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
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(o, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
        if !IsWindow(o).as_bool() || !IsWindowVisible(o).as_bool() || IsIconic(o).as_bool() || IsZoomed(o).as_bool() || cloaked != 0 {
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
    hooks: [HWINEVENTHOOK; 4],
    vdm: Option<IVirtualDesktopManager>,
    enum_active_guid: Option<GUID>,
    hidden_ext_sombras: HashMap<isize, isize>,
    switching_until: Option<Instant>,
    resync_timer: usize,
}
static SS: Global<Option<S>> = Global::new(None);
fn s() -> &'static mut S {
    SS.get().get_or_insert_with(|| S {
        sombras: HashMap::new(),
        hooks: [HWINEVENTHOOK::default(); 4],
        vdm: None,
        enum_active_guid: None,
        hidden_ext_sombras: HashMap::new(),
        switching_until: None,
        resync_timer: 0,
    })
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
fn ensure_vdm(st: &mut S) {
    if st.vdm.is_none() {
        st.vdm = unsafe { CoCreateInstance(&VirtualDesktopManager, None, CLSCTX_ALL).ok() };
    }
}

fn guid_from_bytes(b: [u8; 16]) -> GUID {
    GUID::from_values(
        u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        u16::from_le_bytes([b[4], b[5]]),
        u16::from_le_bytes([b[6], b[7]]),
        [b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]],
    )
}

fn window_on_active_desktop(win_guid: Option<GUID>, active_guid: Option<GUID>, vdm_on_cur: Option<bool>) -> Option<bool> {
    if let (Some(g), Some(cur)) = (win_guid.filter(|g| *g != GUID::zeroed()), active_guid) {
        return Some(g == cur);
    }
    vdm_on_cur
}

fn is_on_current_desktop(vdm: Option<&IVirtualDesktopManager>, active_guid: Option<GUID>, h: HWND) -> Option<bool> {
    let vdm = vdm?;
    let win_guid = unsafe { vdm.GetWindowDesktopId(h).ok() };
    let vdm_on_cur = if win_guid.filter(|g| *g != GUID::zeroed()).is_some() && active_guid.is_some() {
        None
    } else {
        unsafe { vdm.IsWindowOnCurrentVirtualDesktop(h).ok() }.map(|b| b.as_bool())
    };
    window_on_active_desktop(win_guid, active_guid, vdm_on_cur)
}

fn eligible_on_desktop(h: HWND, vdm: Option<&IVirtualDesktopManager>, active_guid: Option<GUID>) -> bool {
    eligible(h) && should_keep_shadow_on_switch(true, is_on_current_desktop(vdm, active_guid, h))
}

fn external_shadow_class(cls: &[u16]) -> Option<&'static str> {
    ["ArquivosSombra", "MacJanelaSombra"]
        .into_iter()
        .find(|name| cls.iter().copied().eq(name.encode_utf16()))
}

unsafe fn class_name_of(h: HWND) -> Option<&'static str> {
    let mut cls = [0u16; 64];
    let n = GetClassNameW(h, &mut cls);
    external_shadow_class(&cls[..n.max(0) as usize])
}

fn active(h: HWND) -> bool {
    unsafe {
        let f = GetForegroundWindow();
        !f.0.is_null() && GetAncestor(f, GA_ROOTOWNER) == GetAncestor(h, GA_ROOTOWNER)
    }
}

fn handle_with_desktop(h: HWND, active_guid: Option<GUID>) {
    let st = s();
    let key = h.0 as isize;
    if !eligible(h) {
        if let Some(mut x) = st.sombras.remove(&key) {
            x.destroy();
        }
        return;
    }
    ensure_vdm(st);
    if !should_keep_shadow_on_switch(true, is_on_current_desktop(st.vdm.as_ref(), active_guid, h)) {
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

fn handle(h: HWND) {
    if !eligible(h) {
        if let Some(mut x) = s().sombras.remove(&(h.0 as isize)) {
            x.destroy();
        }
        return;
    }
    let active_guid = crate::espacos::active_id().map(guid_from_bytes);
    handle_with_desktop(h, active_guid);
}

fn update_all() {
    let st = s();
    if st.sombras.is_empty() {
        return;
    }
    let active_guid = crate::espacos::active_id().map(guid_from_bytes);
    ensure_vdm(st);
    let vdm = st.vdm.as_ref();
    st.sombras.retain(|&k, x| {
        let h = HWND(k as *mut _);
        if !eligible_on_desktop(h, vdm, active_guid) {
            x.destroy();
            return false;
        }
        x.tahoe = liquid::on();
        x.dark = ui::dark();
        unsafe { x.update(active(h)) };
        true
    });
}

struct ExtShadowScan {
    only_visible: bool,
    out: Vec<(HWND, &'static str)>,
}

unsafe extern "system" fn collect_ext_shadow_cb(h: HWND, l: LPARAM) -> BOOL {
    let scan = &mut *(l.0 as *mut ExtShadowScan);
    if scan.only_visible && !IsWindowVisible(h).as_bool() {
        return TRUE;
    }
    let ex = WINDOW_EX_STYLE(GetWindowLongW(h, GWL_EXSTYLE) as u32);
    if !ex.contains(WS_EX_TOOLWINDOW | WS_EX_LAYERED) {
        return TRUE;
    }
    if let Some(cls) = class_name_of(h) {
        scan.out.push((h, cls));
    }
    TRUE
}

unsafe fn collect_external_shadows(only_visible: bool) -> Vec<(HWND, &'static str)> {
    let mut scan = ExtShadowScan { only_visible, out: Vec::new() };
    let _ = EnumWindows(Some(collect_ext_shadow_cb), LPARAM(&mut scan as *mut _ as isize));
    scan.out
}

struct OwnerCandidateScan {
    shadow_wnd: HWND,
    target_pid: u32,
    target_tid: u32,
    sx: i64,
    sy: i64,
    best_same_tid: Option<(i64, HWND)>,
    best_any_tid: Option<(i64, HWND)>,
}

unsafe extern "system" fn find_owner_cb(w: HWND, l: LPARAM) -> BOOL {
    let cx = &mut *(l.0 as *mut OwnerCandidateScan);
    if w == cx.shadow_wnd || !IsWindowVisible(w).as_bool() || GetAncestor(w, GA_ROOT) != w {
        return TRUE;
    }
    let mut pid = 0u32;
    let tid = GetWindowThreadProcessId(w, Some(&mut pid));
    if pid != cx.target_pid {
        return TRUE;
    }
    let ex = WINDOW_EX_STYLE(GetWindowLongW(w, GWL_EXSTYLE) as u32);
    if ex.contains(WS_EX_TOOLWINDOW) {
        return TRUE;
    }
    let mut r = RECT::default();
    if GetWindowRect(w, &mut r).is_err() {
        return TRUE;
    }
    let dx = ((r.left as i64 + r.right as i64) / 2) - cx.sx;
    let dy = ((r.top as i64 + r.bottom as i64) / 2) - cx.sy;
    let dist = dx * dx + dy * dy;
    let slot = if tid == cx.target_tid { &mut cx.best_same_tid } else { &mut cx.best_any_tid };
    if slot.is_none_or(|(best, _)| dist < best) {
        *slot = Some((dist, w));
    }
    TRUE
}

unsafe fn resolve_external_shadow_owner(shadow_wnd: HWND, cls: &str, cached: &HashMap<isize, isize>) -> Option<HWND> {
    let prop = HWND(GetPropW(shadow_wnd, w!("MacSombraDono")).0);
    if !prop.0.is_null() && IsWindow(prop).as_bool() {
        return Some(prop);
    }
    let own = GetWindow(shadow_wnd, GW_OWNER).unwrap_or_default();
    if !own.0.is_null() && IsWindow(own).as_bool() {
        return Some(own);
    }
    if let Some(&c) = cached.get(&(shadow_wnd.0 as isize)) {
        let ch = HWND(c as *mut _);
        if !ch.0.is_null() && IsWindow(ch).as_bool() {
            return Some(ch);
        }
    }
    if cls != "ArquivosSombra" {
        return None;
    }
    let mut pid = 0u32;
    let tid = GetWindowThreadProcessId(shadow_wnd, Some(&mut pid));
    if pid == 0 || pid == GetCurrentProcessId() {
        return None;
    }
    let prev = GetWindow(shadow_wnd, GW_HWNDPREV).unwrap_or_default();
    if !prev.0.is_null() && IsWindow(prev).as_bool() && IsWindowVisible(prev).as_bool() {
        let mut prev_pid = 0u32;
        GetWindowThreadProcessId(prev, Some(&mut prev_pid));
        let ex = WINDOW_EX_STYLE(GetWindowLongW(prev, GWL_EXSTYLE) as u32);
        if prev_pid == pid && GetAncestor(prev, GA_ROOT) == prev && !ex.contains(WS_EX_TOOLWINDOW) {
            return Some(prev);
        }
    }
    let mut sr = RECT::default();
    if GetWindowRect(shadow_wnd, &mut sr).is_err() {
        return None;
    }
    let mut scan = OwnerCandidateScan {
        shadow_wnd,
        target_pid: pid,
        target_tid: tid,
        sx: (sr.left as i64 + sr.right as i64) / 2,
        sy: (sr.top as i64 + sr.bottom as i64) / 2,
        best_same_tid: None,
        best_any_tid: None,
    };
    let _ = EnumWindows(Some(find_owner_cb), LPARAM(&mut scan as *mut _ as isize));
    scan.best_same_tid.or(scan.best_any_tid).map(|(_, w)| w)
}

unsafe fn owner_should_have_ext_shadow(owner: HWND, vdm: Option<&IVirtualDesktopManager>, active_guid: Option<GUID>) -> bool {
    if !IsWindow(owner).as_bool() || !IsWindowVisible(owner).as_bool() || IsIconic(owner).as_bool() || IsZoomed(owner).as_bool() {
        return false;
    }
    let mut cloaked = 0u32;
    let _ = DwmGetWindowAttribute(owner, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
    if cloaked != 0 {
        return false;
    }
    let mut vis = RECT::default();
    if DwmGetWindowAttribute(owner, DWMWA_EXTENDED_FRAME_BOUNDS, &mut vis as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32).is_err() {
        let _ = GetWindowRect(owner, &mut vis);
    }
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    if GetMonitorInfoW(MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool()
        && vis.left <= mi.rcMonitor.left
        && vis.top <= mi.rcMonitor.top
        && vis.right >= mi.rcMonitor.right
        && vis.bottom >= mi.rcMonitor.bottom
    {
        return false;
    }
    is_on_current_desktop(vdm, active_guid, owner) != Some(false)
}

unsafe fn sync_external_shadows(st: &mut S, active_guid: Option<GUID>) {
    st.hidden_ext_sombras.retain(|&sw, &mut ow| {
        IsWindow(HWND(sw as *mut _)).as_bool() && IsWindow(HWND(ow as *mut _)).as_bool()
    });
    for (w, cls) in collect_external_shadows(false) {
        let Some(owner) = resolve_external_shadow_owner(w, &cls, &st.hidden_ext_sombras) else { continue };
        let key = w.0 as isize;
        if !owner_should_have_ext_shadow(owner, st.vdm.as_ref(), active_guid) {
            if IsWindowVisible(w).as_bool() {
                let _ = ShowWindowAsync(w, SW_HIDE);
                st.hidden_ext_sombras.insert(key, owner.0 as isize);
            }
        } else if st.hidden_ext_sombras.remove(&key).is_some() && !IsWindowVisible(w).as_bool() {
            let _ = SetWindowPos(w, owner, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_ASYNCWINDOWPOS);
        }
    }
}

unsafe fn hide_external_shadow_for_owner(st: &mut S, owner: HWND) {
    if !IsWindow(owner).as_bool() || GetAncestor(owner, GA_ROOT) != owner {
        return;
    }
    for (w, cls) in collect_external_shadows(true) {
        if resolve_external_shadow_owner(w, &cls, &st.hidden_ext_sombras) == Some(owner) {
            let _ = ShowWindowAsync(w, SW_HIDE);
            st.hidden_ext_sombras.insert(w.0 as isize, owner.0 as isize);
        }
    }
}

unsafe fn restore_external_shadow_for_owner(st: &mut S, owner: HWND, active_guid: Option<GUID>) {
    if !owner_should_have_ext_shadow(owner, st.vdm.as_ref(), active_guid) {
        return;
    }
    let owner_key = owner.0 as isize;
    let to_restore: Vec<HWND> = st
        .hidden_ext_sombras
        .iter()
        .filter_map(|(&sw, &ow)| (ow == owner_key).then_some(HWND(sw as *mut _)))
        .collect();
    for w in to_restore {
        st.hidden_ext_sombras.remove(&(w.0 as isize));
        if IsWindow(w).as_bool() && !IsWindowVisible(w).as_bool() {
            let _ = SetWindowPos(w, owner, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_ASYNCWINDOWPOS);
        }
    }
}

unsafe extern "system" fn on_event(_: HWINEVENTHOOK, ev: u32, h: HWND, obj: i32, child: i32, _: u32, _: u32) {
    if obj != OBJID_WINDOW.0 || child != CHILDID_SELF as i32 || h.0.is_null() {
        return;
    }
    if ev == EVENT_SYSTEM_FOREGROUND {
        if s().switching_until.is_some_and(|u| Instant::now() < u) {
            return;
        }
        handle(h);
        update_all(); // ativa/inativa e a ordem mudaram
        return;
    }
    if ev == EVENT_OBJECT_DESTROY {
        let st = s();
        if let Some(mut x) = st.sombras.remove(&(h.0 as isize)) {
            x.destroy();
        }
        let hi = h.0 as isize;
        st.hidden_ext_sombras.retain(|&sw, &mut ow| sw != hi && ow != hi);
        return;
    }
    if ev == EVENT_OBJECT_CLOAKED {
        let st = s();
        if let Some(mut x) = st.sombras.remove(&(h.0 as isize)) {
            x.destroy();
        }
        hide_external_shadow_for_owner(st, h);
        return;
    }
    if s().switching_until.is_some_and(|u| Instant::now() < u) {
        return;
    }
    if ev == EVENT_OBJECT_UNCLOAKED && s().hidden_ext_sombras.values().any(|&ow| ow == h.0 as isize) {
        let active_guid = crate::espacos::active_id().map(guid_from_bytes);
        let st = s();
        ensure_vdm(st);
        restore_external_shadow_for_owner(st, h, active_guid);
    }
    if GetAncestor(h, GA_ROOT) != h {
        return;
    }
    handle(h);
}
unsafe extern "system" fn enum_cb(h: HWND, _: LPARAM) -> BOOL {
    let active_guid = s().enum_active_guid;
    handle_with_desktop(h, active_guid);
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
        st.hooks[3] = SetWinEventHook(EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED, None, Some(on_event), 0, 0, f);
    }
    jogo::gancho_posicao(on_event, f); // sai no modo jogo (jogo.rs)
    st.enum_active_guid = crate::espacos::active_id().map(guid_from_bytes);
    unsafe {
        let _ = EnumWindows(Some(enum_cb), LPARAM(0));
    }
    s().enum_active_guid = None;
}
fn should_keep_shadow_on_switch(eligible: bool, on_current_desktop: Option<bool>) -> bool {
    eligible && on_current_desktop.unwrap_or(true)
}

unsafe extern "system" fn resync_timer_proc(_: HWND, _: u32, id: usize, _: u32) {
    let st = s();
    let timer_id = if st.resync_timer != 0 { st.resync_timer } else { id };
    if timer_id != 0 {
        let _ = KillTimer(None, timer_id);
    }
    st.resync_timer = 0;
    if st.hooks[0].is_invalid() {
        return;
    }
    sync_workspace_now(false);
}

fn schedule_resync(st: &mut S) {
    unsafe {
        if st.resync_timer != 0 {
            let _ = KillTimer(None, st.resync_timer);
            st.resync_timer = 0;
        }
        st.resync_timer = SetTimer(None, 0, 120, Some(resync_timer_proc));
    }
}

/// Esconde sombras antes da troca de área virtual para evitar rastro visual entre mesas.
pub fn prepare_workspace_switch() {
    let st = s();
    if st.hooks[0].is_invalid() {
        return;
    }
    unsafe {
        for x in st.sombras.values() {
            if !x.wnd.0.is_null() {
                let _ = ShowWindow(x.wnd, SW_HIDE);
            }
        }
        for (w, cls) in collect_external_shadows(true) {
            if let Some(owner) = resolve_external_shadow_owner(w, &cls, &st.hidden_ext_sombras) {
                let _ = ShowWindowAsync(w, SW_HIDE);
                st.hidden_ext_sombras.insert(w.0 as isize, owner.0 as isize);
            }
        }
    }
    st.switching_until = Some(Instant::now() + Duration::from_millis(250));
}

fn sync_workspace_now(arm_followup: bool) {
    let st = s();
    if st.hooks[0].is_invalid() {
        return;
    }
    st.switching_until = None;
    let active_guid = crate::espacos::active_id().map(guid_from_bytes);
    ensure_vdm(st);
    let vdm = st.vdm.as_ref();
    st.sombras.retain(|&k, x| {
        let h = HWND(k as *mut _);
        if !eligible_on_desktop(h, vdm, active_guid) {
            x.destroy();
            return false;
        }
        x.tahoe = liquid::on();
        x.dark = ui::dark();
        unsafe { x.update(active(h)) };
        true
    });
    st.enum_active_guid = active_guid;
    unsafe {
        let _ = EnumWindows(Some(enum_cb), LPARAM(0));
        sync_external_shadows(s(), active_guid);
    }
    s().enum_active_guid = None;
    if arm_followup {
        schedule_resync(s());
    }
}

/// Sincroniza sombras na troca de área virtual: remove sombras de janelas em outra área e restaura as da atual.
pub fn workspace_changed() {
    sync_workspace_now(true);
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
    if st.resync_timer != 0 {
        unsafe {
            let _ = KillTimer(None, st.resync_timer);
        }
        st.resync_timer = 0;
    }
    st.switching_until = None;
    st.enum_active_guid = None;
    st.hidden_ext_sombras.clear();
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
    st.vdm = None;
}

#[cfg(test)]
mod sombras_tests {
    use super::*;

    #[test]
    fn should_keep_shadow_on_switch_filters_other_desktops_and_ineligible() {
        assert!(should_keep_shadow_on_switch(true, Some(true)));
        assert!(!should_keep_shadow_on_switch(true, Some(false)));
        assert!(!should_keep_shadow_on_switch(false, Some(true)));
        assert!(should_keep_shadow_on_switch(true, None));
    }

    #[test]
    fn guid_from_bytes_and_window_on_active_desktop_prefer_guid_match() {
        let bytes = [
            0x78, 0x56, 0x34, 0x12, // Data1 LE
            0xBC, 0x9A, // Data2 LE
            0xF0, 0xDE, // Data3 LE
            0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, // Data4 BE
        ];
        let g1 = guid_from_bytes(bytes);
        assert_eq!(g1, GUID::from_values(0x1234_5678, 0x9ABC, 0xDEF0, [0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88]));
        let g2 = GUID::from_u128(0xAAAA_BBBB_CCCC_DDDD_1111_2222_3333_4444);

        // Even when stale vdm_on_cur says Some(true), mismatched GUIDs reject immediately.
        assert_eq!(window_on_active_desktop(Some(g1), Some(g2), Some(true)), Some(false));
        assert_eq!(window_on_active_desktop(Some(g1), Some(g1), Some(false)), Some(true));
        // Falls back to vdm_on_cur when window GUID is missing/zeroed or active GUID is unknown.
        assert_eq!(window_on_active_desktop(Some(GUID::zeroed()), Some(g1), Some(false)), Some(false));
        assert_eq!(window_on_active_desktop(None, Some(g1), Some(true)), Some(true));
        assert_eq!(window_on_active_desktop(Some(g1), None, Some(false)), Some(false));
    }

    #[test]
    fn is_external_shadow_class_matches_known_shadow_classes_only() {
        for name in ["ArquivosSombra", "MacJanelaSombra"] {
            assert_eq!(external_shadow_class(&name.encode_utf16().collect::<Vec<_>>()), Some(name));
        }
        for name in ["ShellSombra", "AjustesJanela", "ArquivosSombraX", ""] {
            assert_eq!(external_shadow_class(&name.encode_utf16().collect::<Vec<_>>()), None);
        }
        assert_eq!(external_shadow_class(&[0xD800]), None);
    }
}
