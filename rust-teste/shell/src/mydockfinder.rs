//! Integração com as janelas públicas do MyDockFinder. O Launchpad dele usa uma janela de ferramenta,
//! que o detector genérico de tela cheia ignora.

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::UI::Accessibility::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;

use crate::{bloqueio, ilha, shell};

pub fn running() -> bool {
    unsafe { FindWindowW(w!("MyDockAPP"), None).is_ok() }
}

pub fn launchpad_on(mon: HMONITOR) -> Option<HWND> {
    unsafe {
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(mon, &mut mi).as_bool() {
            return None;
        }
        let mut h = HWND::default();
        while let Ok(next) = FindWindowExW(None, h, w!("MyDockLaunchpad"), None) {
            h = next;
            if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() {
                continue;
            }
            let mut r = RECT::default();
            let mut overlap = RECT::default();
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut _, 4);
            if cloaked == 0
                && GetWindowRect(h, &mut r).is_ok() && IntersectRect(&mut overlap, &r, &mi.rcMonitor).as_bool()
            {
                return Some(h);
            }
        }
        None
    }
}

unsafe extern "system" fn launchpad_changed(_: HWINEVENTHOOK, _: u32, h: HWND, obj: i32, child: i32, _: u32, _: u32) {
    if obj == OBJID_WINDOW.0 && child == CHILDID_SELF as i32 && shell::class_name(h) == "MyDockLaunchpad" {
        ilha::set_fullscreen(bloqueio::active());
    }
}

pub fn start() {
    unsafe {
        SetWinEventHook(EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, None, Some(launchpad_changed), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
    }
}
