//! Fixas: a barra de menus, o Dock, a mesa e os widgets nunca ficam minimizados. Outro programa pode mandar
//! minimizar todas as janelas (Win+M, "minimizar tudo", ferramentas de automação que escondem o que não é delas
//! antes de tirar uma foto da tela) e o Windows minimiza também as do Shell: a tela ficava só com o papel de parede e
//! os retângulos "Mesa" e "Barra de menus" no rodapé, e o Dock voltava sem os ícones. Aqui, cada janela de superfície
//! do Shell (deste processo, sem barra de título) que for minimizada volta na hora sem pegar o foco, e o Dock se
//! refaz em seguida.

use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::System::Threading::GetCurrentProcessId;
use comum::windows::Win32::UI::Accessibility::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;

use comum::Global;

use crate::{dock, log};

static HOOK: Global<isize> = Global::new(0);
static TIMER: Global<usize> = Global::new(0);

fn superficie(h: HWND) -> bool {
    unsafe {
        if !IsWindow(h).as_bool() || GetAncestor(h, GA_ROOT) != h {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if pid != GetCurrentProcessId() {
            return false;
        }
        let st = GetWindowLongW(h, GWL_STYLE) as u32;
        st & WS_POPUP.0 != 0 && st & WS_CAPTION.0 != WS_CAPTION.0
    }
}

unsafe extern "system" fn voltar(h: HWND, conta: LPARAM) -> BOOL {
    if IsIconic(h).as_bool() && superficie(h) {
        let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        *(conta.0 as *mut i32) += 1;
    }
    TRUE
}

/// as que o Windows minimizou junto, numa leva só; devolve quantas voltaram
fn varrer() -> i32 {
    let mut n = 0i32;
    unsafe {
        let _ = EnumWindows(Some(voltar), LPARAM(&mut n as *mut i32 as isize));
    }
    n
}

unsafe extern "system" fn refazer(_: HWND, _: u32, id: usize, _: u32) {
    if id != 0 {
        let _ = KillTimer(None, id);
    }
    *TIMER.get() = 0;
    let n = varrer();
    dock::reload_settings();
    dock::icons_changed();
    crate::principal::apply_work_area();
    log!("fixas: superfícies do Shell restauradas depois de minimizar ({n} na varredura)");
}

unsafe extern "system" fn on_minimize(_: HWINEVENTHOOK, ev: u32, h: HWND, obj: i32, _: i32, _: u32, _: u32) {
    if ev != EVENT_SYSTEM_MINIMIZESTART || obj != OBJID_WINDOW.0 || !superficie(h) {
        return;
    }
    let _ = ShowWindowAsync(h, SW_SHOWNOACTIVATE);
    let t = TIMER.get();
    if *t != 0 {
        let _ = KillTimer(None, *t);
    }
    *t = SetTimer(None, 0, 150, Some(refazer));
}

pub fn start() {
    if *HOOK.get() != 0 {
        return;
    }
    unsafe {
        let ev = SetWinEventHook(EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZESTART, None, Some(on_minimize), GetCurrentProcessId(), 0, WINEVENT_OUTOFCONTEXT);
        *HOOK.get() = ev.0 as isize;
    }
    if varrer() > 0 {
        unsafe { refazer(HWND::default(), 0, 0, 0) };
    }
}
