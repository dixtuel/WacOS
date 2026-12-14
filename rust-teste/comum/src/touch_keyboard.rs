//! Windows Touch Keyboard (`TabTip.exe` / `ITipInvocation`) integration.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use windows::core::{w, GUID, PCWSTR};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{GetDesktopWindow, SW_SHOWNORMAL};

use crate::{pc, wz};

const CLSID_UI_HOST_NO_LAUNCH: GUID = GUID::from_u128(0x4ce576fa_83dc_4f88_951c_9d0782b4e376);
const TABTIP_REL_PATH: &str = r"microsoft shared\ink\TabTip.exe";
const DEFAULT_COMMON_FILES: &str = r"C:\Program Files\Common Files";

mod tip {
    #![allow(non_snake_case)]
    use windows::core::HRESULT;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{
        CoCreateInstance, CLSCTX_INPROC_HANDLER, CLSCTX_LOCAL_SERVER,
    };

    #[windows_core::interface("37c994e7-432b-4834-a2f7-dce1f13b834b")]
    unsafe trait ITipInvocation: windows_core::IUnknown {
        fn Toggle(&self, hwnd: HWND) -> HRESULT;
    }

    pub unsafe fn invoke(clsid: &windows::core::GUID, hwnd: HWND) -> windows::core::Result<()> {
        let tip: ITipInvocation = CoCreateInstance(
            clsid,
            None,
            CLSCTX_INPROC_HANDLER | CLSCTX_LOCAL_SERVER,
        )?;
        tip.Toggle(hwnd).ok()
    }
}

fn tabtip_candidates_from(roots: &[Option<OsString>]) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    for root in roots.iter().flatten() {
        if root.is_empty() {
            continue;
        }
        let candidate = Path::new(root).join(TABTIP_REL_PATH);
        if !paths.contains(&candidate) {
            paths.push(candidate);
        }
    }
    let fallback = Path::new(DEFAULT_COMMON_FILES).join(TABTIP_REL_PATH);
    if !paths.contains(&fallback) {
        paths.push(fallback);
    }
    paths
}

/// Returns the path to Windows' native `TabTip.exe` if present on this system.
pub fn tabtip_path() -> Option<PathBuf> {
    let roots = [
        std::env::var_os("CommonProgramFiles"),
        std::env::var_os("CommonProgramW6432"),
    ];
    tabtip_candidates_from(&roots)
        .into_iter()
        .find(|p| p.is_file())
}

/// Returns `true` when the Windows Touch Keyboard binary is available.
pub fn available() -> bool {
    tabtip_path().is_some()
}

fn toggle_via_com() -> bool {
    unsafe {
        let co = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let res = tip::invoke(&CLSID_UI_HOST_NO_LAUNCH, GetDesktopWindow());
        if co.is_ok() {
            CoUninitialize();
        }
        res.is_ok()
    }
}

fn launch_tabtip() -> bool {
    let Some(path) = tabtip_path() else {
        return false;
    };
    let wide = wz(&path.to_string_lossy());
    let ret = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            pc(&wide),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    ret.0 as isize > 32
}

/// Toggles the Windows Touch Keyboard via `ITipInvocation`, falling back to `TabTip.exe`.
pub fn toggle() -> bool {
    if toggle_via_com() {
        return true;
    }
    launch_tabtip()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidates_deduplicate_and_include_fallback() {
        let roots = [
            Some(OsString::from(r"C:\Program Files\Common Files")),
            Some(OsString::from(r"C:\Program Files\Common Files")),
            Some(OsString::new()),
            Some(OsString::from(r"D:\CustomCommon")),
        ];
        let candidates = tabtip_candidates_from(&roots);
        assert_eq!(candidates.len(), 2);
        assert_eq!(
            candidates[0],
            PathBuf::from(r"C:\Program Files\Common Files\microsoft shared\ink\TabTip.exe")
        );
        assert_eq!(
            candidates[1],
            PathBuf::from(r"D:\CustomCommon\microsoft shared\ink\TabTip.exe")
        );
    }

    #[test]
    fn clsid_matches_ui_host_no_launch() {
        assert_eq!(
            CLSID_UI_HOST_NO_LAUNCH,
            GUID::from_values(
                0x4ce576fa,
                0x83dc,
                0x4f88,
                [0x95, 0x1c, 0x9d, 0x07, 0x82, 0xb4, 0xe3, 0x76],
            )
        );
    }
}
