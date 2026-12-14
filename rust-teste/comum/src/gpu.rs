//! comum/gpu.h: a placa de vídeo que liga o monitor principal (a mesma do DWM). Num notebook híbrido o adaptador
//! "padrão" pode ser a placa dedicada e cada quadro atravessava as duas (issue #33).
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};

/// o adaptador da tela principal, ou None (o padrão do Windows)
pub unsafe fn adaptador_da_tela() -> Option<IDXGIAdapter> {
    #[repr(C)]
    struct AbrirPorNome {
        device_name: [u16; 32],
        h_adapter: u32,
        luid: LUID,
        vid_pn_source_id: u32,
    }
    #[repr(C)]
    struct Fechar {
        h_adapter: u32,
    }
    let gdi = GetModuleHandleW(w!("gdi32.dll")).or_else(|_| LoadLibraryW(w!("gdi32.dll"))).ok()?;
    let abrir: unsafe extern "system" fn(*mut AbrirPorNome) -> i32 = std::mem::transmute(GetProcAddress(gdi, s!("D3DKMTOpenAdapterFromGdiDisplayName"))?);
    let fechar = GetProcAddress(gdi, s!("D3DKMTCloseAdapter"));
    let mut mi = MONITORINFOEXW::default();
    mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if !GetMonitorInfoW(MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY), &mut mi as *mut _ as *mut MONITORINFO).as_bool() {
        return None;
    }
    let mut a = AbrirPorNome { device_name: [0; 32], h_adapter: 0, luid: LUID::default(), vid_pn_source_id: 0 };
    a.device_name.copy_from_slice(&mi.szDevice);
    if abrir(&mut a) != 0 {
        return None; // STATUS_SUCCESS = 0
    }
    if let Some(f) = fechar {
        let f: unsafe extern "system" fn(*mut Fechar) -> i32 = std::mem::transmute(f);
        let mut x = Fechar { h_adapter: a.h_adapter };
        f(&mut x);
    }
    let f4: IDXGIFactory4 = CreateDXGIFactory1().ok()?;
    f4.EnumAdapterByLuid(a.luid).ok()
}
/// Um dispositivo só para o processo inteiro. Cada D3D11CreateDevice reserva ~32 MB de memória do driver (NVIDIA:
/// blocos zerados de 32 MB na memória privada, medidos no Shell em Rust em 27/11/2026), e o Shell criava três (a
/// interface, o vidro real e os menus). Quem cria primeiro registra; os outros pegam o mesmo (protegido para várias
/// threads: a captura de janelas escreve nele de outras threads).
struct Compartilhado(ID3D11Device);
unsafe impl Send for Compartilhado {}
static COMPARTILHADO: std::sync::Mutex<Option<Compartilhado>> = std::sync::Mutex::new(None);
/// o dispositivo já registrado, se houver
pub fn compartilhado() -> Option<ID3D11Device> {
    COMPARTILHADO.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|c| c.0.clone())
}
/// registra o dispositivo do processo (se ainda não houver um) e devolve o que ficou valendo
pub fn compartilhar(d: ID3D11Device) -> ID3D11Device {
    unsafe {
        if let Ok(mt) = d.cast::<ID3D11Multithread>() {
            let _ = mt.SetMultithreadProtected(true);
        }
    }
    let mut g = COMPARTILHADO.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(c) = g.as_ref() {
        return c.0.clone();
    }
    *g = Some(Compartilhado(d.clone()));
    d
}
/// troca o dispositivo do processo por um novo (o registrado caiu: driver reiniciado, placa removida); quem pedir
/// depois recebe o novo
pub fn trocar(d: ID3D11Device) {
    *COMPARTILHADO.lock().unwrap_or_else(|e| e.into_inner()) = Some(Compartilhado(d));
}
/// D3D11CreateDevice na placa da tela (ou no padrão, se não der), com suporte a BGRA; o do processo, se já houver.
/// Se o do processo caiu (driver reiniciado depois de um jogo, troca de placa) e ninguém trocou ainda, um novo
/// fica no lugar: quem refaz o que perdeu (o vidro real) não recebe de volta o dispositivo morto
pub fn criar_na_tela() -> Option<ID3D11Device> {
    if let Some(d) = compartilhado() {
        if unsafe { d.GetDeviceRemovedReason() }.is_ok() {
            return Some(d);
        }
        let n = criar_novo()?;
        unsafe {
            if let Ok(mt) = n.cast::<ID3D11Multithread>() {
                let _ = mt.SetMultithreadProtected(true);
            }
        }
        trocar(n.clone());
        return Some(n);
    }
    criar_novo().map(compartilhar)
}
fn criar_novo() -> Option<ID3D11Device> {
    unsafe {
        let mut d3d: Option<ID3D11Device> = None;
        if let Some(ad) = adaptador_da_tela() {
            if D3D11CreateDevice(&ad, D3D_DRIVER_TYPE_UNKNOWN, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut d3d), None, None).is_ok() {
                return d3d;
            }
        }
        D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut d3d), None, None).ok()?;
        d3d
    }
}
