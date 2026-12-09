use std::ffi::c_void;
use std::time::{Duration, Instant};

use windows::core::{GUID, PCWSTR, PWSTR};
use windows::Win32::Devices::Bluetooth::*;
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Devices::Properties::*;
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::DeviceIoControl;

use crate::{from_w, pc, wz};

const KSCATEGORY_AUDIO: GUID = GUID::from_u128(0x6994AD04_93EF_11D0_A3CC_00A0C9223196);
const KSPROPSETID_BT_AUDIO: GUID = GUID::from_u128(0x7FA06C40_B8F6_4C7E_8556_E8C33A12E54D);
const KSPROPERTY_ONESHOT_RECONNECT: u32 = 0;
const KSPROPERTY_ONESHOT_DISCONNECT: u32 = 1;
const KSPROPERTY_TYPE_GET: u32 = 1;
const IOCTL_KS_PROPERTY: u32 = 0x002F_0003;
const DEVPKEY_CONTAINER_ID: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID::from_u128(0x8C7ED206_3F8A_4827_B3AB_AE9E1FAEFC6C),
    pid: 2,
};

#[repr(C)]
#[derive(Clone, Copy)]
struct KsProperty {
    set: GUID,
    id: u32,
    flags: u32,
}

pub fn format_mac(address: u64) -> String {
    format!("{:012X}", address & 0xFFFF_FFFF_FFFF)
}

fn path_contains_mac(path: &str, mac: &str) -> bool {
    !mac.is_empty() && path.to_ascii_uppercase().contains(&mac.to_ascii_uppercase())
}

fn device_container_id(h: HDEVINFO, dd: &SP_DEVINFO_DATA) -> Option<[u8; 16]> {
    let mut pt = DEVPROPTYPE(0);
    let mut buf = [0u8; 16];
    let mut req = 0u32;
    let ok = unsafe {
        SetupDiGetDevicePropertyW(
            h,
            dd,
            &DEVPKEY_CONTAINER_ID,
            &mut pt,
            Some(&mut buf),
            Some(&mut req),
            0,
        )
    };
    if ok.is_ok() && req == 16 && buf.iter().any(|&b| b != 0) {
        Some(buf)
    } else {
        None
    }
}

fn find_bt_container_id(mac: &str) -> Option<[u8; 16]> {
    let dev_tag = format!("DEV_{mac}");
    for enumerator in ["BTHENUM", "BTHLE"] {
        let ew = wz(enumerator);
        let Ok(h) = (unsafe { SetupDiGetClassDevsW(None, pc(&ew), None, DIGCF_ALLCLASSES) }) else {
            continue;
        };
        let mut i = 0u32;
        let mut found = None;
        loop {
            let mut dd = SP_DEVINFO_DATA {
                cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32,
                ..Default::default()
            };
            if unsafe { SetupDiEnumDeviceInfo(h, i, &mut dd) }.is_err() {
                break;
            }
            i += 1;
            let mut id_buf = [0u16; 512];
            if unsafe { SetupDiGetDeviceInstanceIdW(h, &dd, Some(&mut id_buf), None) }.is_ok() {
                let id = from_w(&id_buf).to_ascii_uppercase();
                if id.contains(&dev_tag) || id.contains(mac) {
                    if let Some(cid) = device_container_id(h, &dd) {
                        found = Some(cid);
                        break;
                    }
                }
            }
        }
        let _ = unsafe { SetupDiDestroyDeviceInfoList(h) };
        if found.is_some() {
            return found;
        }
    }
    None
}

fn audio_filter_paths(address: u64) -> Vec<String> {
    if address == 0 {
        return Vec::new();
    }
    let mac = format_mac(address);
    let target_cid = find_bt_container_id(&mac);
    let Ok(h) = (unsafe {
        SetupDiGetClassDevsW(Some(&KSCATEGORY_AUDIO), PCWSTR::null(), None, DIGCF_PRESENT | DIGCF_DEVICEINTERFACE)
    }) else {
        return Vec::new();
    };
    let mut paths = Vec::new();
    let mut i = 0u32;
    loop {
        let mut did = SP_DEVICE_INTERFACE_DATA {
            cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
            ..Default::default()
        };
        if unsafe { SetupDiEnumDeviceInterfaces(h, None, &KSCATEGORY_AUDIO, i, &mut did) }.is_err() {
            break;
        }
        i += 1;
        let mut req = 0u32;
        let _ = unsafe { SetupDiGetDeviceInterfaceDetailW(h, &did, None, 0, Some(&mut req), None) };
        if req as usize <= std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() {
            continue;
        }
        let mut raw = vec![0u64; (req as usize).div_ceil(8)];
        let detail = raw.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
        let mut dd = SP_DEVINFO_DATA {
            cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32,
            ..Default::default()
        };
        unsafe {
            (*detail).cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            if SetupDiGetDeviceInterfaceDetailW(h, &did, Some(detail), req, None, Some(&mut dd)).is_err() {
                continue;
            }
            let path = PWSTR(std::ptr::addr_of_mut!((*detail).DevicePath) as *mut u16).to_string().unwrap_or_default();
            let matches = match target_cid {
                Some(cid) => device_container_id(h, &dd) == Some(cid) || path_contains_mac(&path, &mac),
                None => path_contains_mac(&path, &mac),
            };
            if matches && !path.is_empty() && !paths.contains(&path) {
                paths.push(path);
            }
        }
    }
    let _ = unsafe { SetupDiDestroyDeviceInfoList(h) };
    paths
}

pub fn has_audio_filters(address: u64) -> bool {
    !audio_filter_paths(address).is_empty()
}

pub fn set_connected(address: u64, connect: bool) -> bool {
    let paths = audio_filter_paths(address);
    if paths.is_empty() {
        return false;
    }
    let prop = KsProperty {
        set: KSPROPSETID_BT_AUDIO,
        id: if connect { KSPROPERTY_ONESHOT_RECONNECT } else { KSPROPERTY_ONESHOT_DISCONNECT },
        flags: KSPROPERTY_TYPE_GET,
    };
    let mut any_ok = false;
    for path in paths {
        let pw = wz(&path);
        let Ok(fh) = (unsafe {
            CreateFileW(
                pc(&pw),
                (GENERIC_READ | GENERIC_WRITE).0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            )
        }) else {
            continue;
        };
        if fh.is_invalid() {
            continue;
        }
        let mut ret = 0u32;
        let ok = unsafe {
            DeviceIoControl(
                fh,
                IOCTL_KS_PROPERTY,
                Some(&prop as *const KsProperty as *const c_void),
                std::mem::size_of::<KsProperty>() as u32,
                None,
                0,
                Some(&mut ret),
                None,
            )
            .is_ok()
        };
        let _ = unsafe { CloseHandle(fh) };
        if ok {
            any_ok = true;
        }
    }
    any_ok
}

pub fn is_connected(address: u64) -> Option<bool> {
    if address == 0 {
        return None;
    }
    unsafe {
        let sp = BLUETOOTH_DEVICE_SEARCH_PARAMS {
            dwSize: std::mem::size_of::<BLUETOOTH_DEVICE_SEARCH_PARAMS>() as u32,
            fReturnAuthenticated: TRUE,
            fReturnRemembered: TRUE,
            fReturnConnected: TRUE,
            ..Default::default()
        };
        let mut di = BLUETOOTH_DEVICE_INFO {
            dwSize: std::mem::size_of::<BLUETOOTH_DEVICE_INFO>() as u32,
            ..Default::default()
        };
        let Ok(f) = BluetoothFindFirstDevice(&sp, &mut di) else {
            return None;
        };
        let mut out = None;
        loop {
            if di.Address.Anonymous.ullLong == address {
                out = Some(di.fConnected.as_bool());
                break;
            }
            di.dwSize = std::mem::size_of::<BLUETOOTH_DEVICE_INFO>() as u32;
            if BluetoothFindNextDevice(f, &mut di).is_err() {
                break;
            }
        }
        let _ = BluetoothFindDeviceClose(f);
        out
    }
}

pub fn toggle_and_wait(address: u64, connect: bool, timeout_ms: u64) -> bool {
    if !set_connected(address, connect) {
        return false;
    }
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    while Instant::now() < deadline {
        if is_connected(address) == Some(connect) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    is_connected(address) == Some(connect)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_48bit_bluetooth_address() {
        assert_eq!(format_mac(0x0000_1122_3344_5566), "112233445566");
        assert_eq!(format_mac(0x0000_0001_0203_0405), "000102030405");
    }

    #[test]
    fn matches_mac_case_insensitively_in_device_path() {
        let p = r"\\?\bthenum#{0000110b-0000-1000-8000-00805f9b34fb}_vid&00010000_pid&0001#7&00000000&0&112233445566_c00000000#{6994ad04-93ef-11d0-a3cc-00a0c9223196}\src";
        assert!(path_contains_mac(p, "112233445566"));
        assert!(!path_contains_mac(p, "AABBCCDDEEFF"));
    }

    #[test]
    fn ks_property_struct_matches_win32_layout() {
        assert_eq!(std::mem::size_of::<KsProperty>(), 24);
    }

    #[test]
    #[ignore]
    fn live_toggle_device_from_env_mac() {
        let mac = std::env::var("WACOS_TEST_BT_MAC").expect("WACOS_TEST_BT_MAC");
        let clean: String = mac.chars().filter(|c| c.is_ascii_hexdigit()).collect();
        let addr = u64::from_str_radix(&clean, 16).expect("valid 48-bit hex MAC");
        assert!(has_audio_filters(addr), "no KS audio filters found for {clean}");
        let initial = is_connected(addr).expect("paired device not found");
        let target = !initial;
        assert!(toggle_and_wait(addr, target, 8000), "failed to transition to connected={target}");
        assert_eq!(is_connected(addr), Some(target));
        assert!(toggle_and_wait(addr, initial, 8000), "failed to restore connected={initial}");
        assert_eq!(is_connected(addr), Some(initial));
    }
}
