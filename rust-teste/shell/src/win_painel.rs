//! A tecla Windows com um painel do Shell em foco (Central de Controle, painel do Tempo da barra...).
//!
//! Pedido de 07/12/2026: com uma janela do Shell na frente o gancho do teclado não vê as teclas, e o Win abria o
//! Iniciar do Windows e o Win+Shift+S a captura do Windows. O painel chama `tecla` no WM_KEYDOWN: o gancho fica
//! sabendo do Win (principal::win_na_janela) e a frente passa para a janela de trás, para as próximas teclas
//! passarem pelo gancho, com o painel ainda visível. Win sozinho → o painel fecha (o gancho faz a ação do Win);
//! Win+Shift+S/3/4 → a Captura do WacOS pega o painel aberto e, quando ela termina, o foco volta para ele.
//! Enquanto `segurando()`, o painel não fecha por perder o foco. A Central de Notificações tem a mesma lógica própria.
use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::sync::Mutex;

use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::System::SystemInformation::GetTickCount;
use comum::windows::Win32::System::Threading::GetCurrentProcessId;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;

use crate::shell;

const T_WIN: usize = 0x5750;
static EST: AtomicU32 = AtomicU32::new(0); // 0 nada; 1 Win apertado; 2 soltou; 3 a captura está na frente
static COMBO: AtomicU32 = AtomicU32::new(0);
static T: AtomicU32 = AtomicU32::new(0);
static ALVO: AtomicIsize = AtomicIsize::new(0);
static DONO: AtomicIsize = AtomicIsize::new(0);
static FECHA: Mutex<Option<fn()>> = Mutex::new(None);

fn desce(v: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(v.0 as i32) as u16 & 0x8000 != 0 }
}
/// a frente vai para a 1ª janela de verdade de outro programa (de cima para baixo); sem nenhuma, a área de trabalho
unsafe fn janela_de_tras() -> HWND {
    let eu = GetCurrentProcessId();
    let mut h = GetTopWindow(None).unwrap_or_default();
    while !h.0.is_null() {
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        let mut cloak = 0u32;
        let _ = comum::windows::Win32::Graphics::Dwm::DwmGetWindowAttribute(h, comum::windows::Win32::Graphics::Dwm::DWMWA_CLOAKED, &mut cloak as *mut _ as *mut c_void, 4);
        if pid != eu && IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool() && cloak == 0 && ex & WS_EX_TOOLWINDOW.0 == 0 && GetWindow(h, GW_OWNER).unwrap_or_default().0.is_null() {
            return h;
        }
        h = GetWindow(h, GW_HWNDNEXT).unwrap_or_default();
    }
    GetShellWindow()
}
/// no WM_KEYDOWN/WM_SYSKEYDOWN do painel: true se era o Win e foi tratado (o painel só devolve 0)
pub fn tecla(h: HWND, vk: u16, fecha: fn()) -> bool {
    if !crate::principal::win_na_janela(vk) {
        return false;
    }
    unsafe {
        let alvo = janela_de_tras();
        ALVO.store(alvo.0 as isize, Ordering::Relaxed);
        DONO.store(h.0 as isize, Ordering::Relaxed);
        *FECHA.lock().unwrap() = Some(fecha);
        COMBO.store(0, Ordering::Relaxed);
        EST.store(1, Ordering::Relaxed);
        let _ = SetForegroundWindow(alvo);
        SetTimer(h, T_WIN, 40, None);
    }
    true
}
/// o painel não fecha por perder o foco enquanto isto for true
pub fn segurando() -> bool {
    EST.load(Ordering::Relaxed) != 0
}
fn fim(h: HWND, volta: bool) {
    EST.store(0, Ordering::Relaxed);
    unsafe {
        let _ = KillTimer(h, T_WIN);
        if volta && IsWindowVisible(h).as_bool() {
            let _ = SetForegroundWindow(h);
            let _ = SetFocus(h);
        }
    }
}
/// no WM_TIMER do painel: true se o temporizador era o daqui
pub fn timer(h: HWND, id: usize) -> bool {
    if id != T_WIN {
        return false;
    }
    if DONO.load(Ordering::Relaxed) != h.0 as isize || !unsafe { IsWindowVisible(h) }.as_bool() {
        fim(h, false);
        return true;
    }
    let agora = unsafe { GetTickCount() };
    let f = unsafe { GetForegroundWindow() };
    let cls = shell::class_name(f);
    match EST.load(Ordering::Relaxed) {
        1 => {
            if desce(VK_SHIFT) || desce(VK_CONTROL) || desce(VK_MENU) {
                COMBO.store(1, Ordering::Relaxed);
            }
            if !desce(VK_LWIN) && !desce(VK_RWIN) {
                EST.store(2, Ordering::Relaxed);
                T.store(agora, Ordering::Relaxed);
            }
        }
        2 => {
            let dt = agora.wrapping_sub(T.load(Ordering::Relaxed));
            if cls.contains("Captura") {
                EST.store(3, Ordering::Relaxed);
            } else if f == h {
                fim(h, false);
            } else if COMBO.load(Ordering::Relaxed) == 0 {
                // Win sozinho: o gancho faz a ação do Win; o painel sai
                fim(h, false);
                if let Some(fecha) = *FECHA.lock().unwrap() {
                    fecha();
                }
            } else if f.0 as isize != ALVO.load(Ordering::Relaxed) && dt > 300 {
                // outro atalho do Win abriu outro programa: o painel sai, como perdendo o foco
                fim(h, false);
                if let Some(fecha) = *FECHA.lock().unwrap() {
                    fecha();
                }
            } else if dt > 2500 {
                fim(h, true);
            }
        }
        _ => {
            if !cls.contains("Captura") {
                // a captura terminou: o foco volta para o painel se ninguém mais pegou a frente
                let mut pid = 0;
                unsafe { GetWindowThreadProcessId(f, Some(&mut pid)) };
                let volta = f.0 as isize == ALVO.load(Ordering::Relaxed) || pid == unsafe { GetCurrentProcessId() } || f.0.is_null();
                fim(h, volta);
                if !volta {
                    if let Some(fecha) = *FECHA.lock().unwrap() {
                        fecha();
                    }
                }
            }
        }
    }
    true
}
