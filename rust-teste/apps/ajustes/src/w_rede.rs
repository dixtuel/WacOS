//! Rede e Bluetooth: o que vinha de Rede e internet e Bluetooth e dispositivos do Windows. Detalhes do adaptador
//! (GetAdaptersAddresses), proxy (Internet Settings do usuário, avisado pelo InternetSetOption do wininet),
//! esquecer um dispositivo Bluetooth (BluetoothRemoveDevice) e a Reprodução Automática. O que pode deixar o PC sem
//! internet pergunta antes, com "Não" como padrão.
#![allow(dead_code)]

use std::ffi::c_void;

use comum::windows::core::*;
use comum::windows::Win32::Devices::Bluetooth::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::NetworkManagement::IpHelper::*;
use comum::windows::Win32::NetworkManagement::WiFi::*;
use comum::windows::Win32::Networking::WinSock::*;
use comum::windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use comum::windows::Win32::System::Registry::HKEY_CURRENT_USER;
use comum::*;

use crate::modelo::*;
use crate::paginas::*;
use crate::w_comum as wc;
use crate::{open_uri, rebuild};

#[derive(Clone, Default)]
pub struct Detalhe {
    pub nome: String,
    pub descricao: String,
    pub up: bool,
    pub wifi: bool,
    pub ipv4: Vec<String>,
    pub ipv6: Vec<String>,
    pub gateway: Vec<String>,
    pub dns: Vec<String>,
    pub mac: String,
    pub velocidade: u64,
    pub dhcp: bool,
}
unsafe fn sockaddr_txt(sa: *const SOCKADDR) -> Option<String> {
    if sa.is_null() {
        return None;
    }
    if (*sa).sa_family == AF_INET {
        let b = (*(sa as *const SOCKADDR_IN)).sin_addr.S_un.S_un_b;
        return Some(format!("{}.{}.{}.{}", b.s_b1, b.s_b2, b.s_b3, b.s_b4));
    }
    if (*sa).sa_family == AF_INET6 {
        let a = (*(sa as *const SOCKADDR_IN6)).sin6_addr.u.Word;
        let s: Vec<String> = a.iter().map(|w| format!("{:x}", u16::from_be(*w))).collect();
        return Some(s.join(":"));
    }
    None
}
pub fn detalhe_de(nome: &str) -> Option<Detalhe> {
    let mut sz = 64u32 * 1024;
    let mut buf = vec![0u8; sz as usize];
    let fl = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_INCLUDE_GATEWAYS;
    unsafe {
        let mut e = GetAdaptersAddresses(AF_UNSPEC.0 as u32, fl, None, Some(buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH), &mut sz);
        if e == ERROR_BUFFER_OVERFLOW.0 {
            buf = vec![0u8; sz as usize];
            e = GetAdaptersAddresses(AF_UNSPEC.0 as u32, fl, None, Some(buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH), &mut sz);
        }
        if e != 0 {
            return None;
        }
        let mut a = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
        while !a.is_null() {
            let ad = &*a;
            a = ad.Next;
            let fname = if ad.FriendlyName.is_null() { String::new() } else { ad.FriendlyName.to_string().unwrap_or_default() };
            if fname != nome {
                continue;
            }
            let mut d = Detalhe { nome: fname, ..Default::default() };
            d.descricao = if ad.Description.is_null() { String::new() } else { ad.Description.to_string().unwrap_or_default() };
            d.up = ad.OperStatus == comum::windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
            d.wifi = ad.IfType == 71;
            d.dhcp = ad.Anonymous2.Flags & 0x4 != 0; // IP_ADAPTER_DHCP_ENABLED
            d.velocidade = ad.TransmitLinkSpeed;
            d.mac = ad.PhysicalAddress[..ad.PhysicalAddressLength.min(8) as usize].iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":");
            let mut u = ad.FirstUnicastAddress;
            while !u.is_null() {
                if let Some(t) = sockaddr_txt((*u).Address.lpSockaddr) {
                    if t.contains(':') {
                        if !t.starts_with("fe80") {
                            d.ipv6.push(t);
                        }
                    } else {
                        d.ipv4.push(t);
                    }
                }
                u = (*u).Next;
            }
            let mut gw = ad.FirstGatewayAddress;
            while !gw.is_null() {
                if let Some(t) = sockaddr_txt((*gw).Address.lpSockaddr) {
                    d.gateway.push(t);
                }
                gw = (*gw).Next;
            }
            let mut dn = ad.FirstDnsServerAddress;
            while !dn.is_null() {
                if let Some(t) = sockaddr_txt((*dn).Address.lpSockaddr) {
                    if !t.starts_with("fec0") {
                        d.dns.push(t);
                    }
                }
                dn = (*dn).Next;
            }
            return Some(d);
        }
    }
    None
}
fn velocidade(bps: u64) -> String {
    if bps == 0 || bps == u64::MAX {
        return String::new();
    }
    if bps >= 1_000_000_000 {
        format!("{:.1} Gbps", bps as f64 / 1e9)
    } else {
        format!("{} Mbps", bps / 1_000_000)
    }
}
/// a página de um adaptador (no lugar da curta de antes)
pub fn detalhe(nome: &str) -> Page {
    let mut p = Page::default();
    let Some(d) = detalhe_de(nome) else {
        p.groups.push(g0(vec![note("Adaptador não encontrado.")]));
        return p;
    };
    let mut rows = vec![
        value_s("Status", if d.up { "Conectado" } else { "Não conectado" }),
        value_s("Tipo", if d.wifi { "Wi\u{2011}Fi" } else { "Ethernet" }),
        value_s("Configurar IPv4", if d.dhcp { "Usando DHCP" } else { "Manualmente" }),
    ];
    let mut lit = |l: &str, v: String| {
        if !v.is_empty() {
            let mut r = value_s(l, &v);
            r.literal_value = true;
            rows.push(r);
        }
    };
    lit("Endereço IP", d.ipv4.join(", "));
    lit("Endereço IPv6", d.ipv6.first().cloned().unwrap_or_default());
    lit("Roteador", d.gateway.join(", "));
    lit("Servidores DNS", d.dns.join(", "));
    lit("Endereço MAC", d.mac.clone());
    lit("Velocidade", velocidade(d.velocidade));
    lit("Hardware", d.descricao.clone());
    p.groups.push(g0(rows));
    p.groups.push(g(vec![
        wc::so_windows("IP, DNS e conexão limitada", if d.wifi { "ms-settings:network-wifi" } else { "ms-settings:network-ethernet" }, "Endereço manual, DNS criptografado e conexão limitada (pede administrador)"),
    ], "", ""));
    p
}

// ---- proxy
const IS: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings";
fn avisa_proxy() {
    unsafe {
        let Ok(m) = LoadLibraryW(w!("wininet.dll")) else { return };
        if let Some(f) = GetProcAddress(m, s!("InternetSetOptionW")) {
            let set: unsafe extern "system" fn(*mut c_void, u32, *mut c_void, u32) -> BOOL = std::mem::transmute(f);
            let _ = set(std::ptr::null_mut(), 39, std::ptr::null_mut(), 0); // INTERNET_OPTION_SETTINGS_CHANGED
            let _ = set(std::ptr::null_mut(), 37, std::ptr::null_mut(), 0); // INTERNET_OPTION_REFRESH
        }
    }
}
fn proxy_on() -> bool {
    wc::dword_or(HKEY_CURRENT_USER, IS, "ProxyEnable", 0) != 0
}
pub fn proxies() -> Page {
    let mut p = Page::default();
    p.groups.push(g0(vec![
        toggle("Proxy da web (HTTP e HTTPS)", proxy_on, |on| {
            if on && wc::sz(HKEY_CURRENT_USER, IS, "ProxyServer").unwrap_or_default().is_empty() {
                rebuild();
                return;
            }
            if !wc::confirma("Mudar o proxy?", "Com um proxy errado, os apps e o navegador ficam sem internet. Você pode voltar aqui e desligar.") {
                rebuild();
                return;
            }
            wc::set_dword(HKEY_CURRENT_USER, IS, "ProxyEnable", on as u32);
            avisa_proxy();
            rebuild();
        }, ""),
        button("Servidor do proxy", "Editar…", || {
            let atual = wc::sz(HKEY_CURRENT_USER, IS, "ProxyServer").unwrap_or_default();
            crate::ask_text(&tr("Servidor do proxy"), &tr("Endereço e porta, por exemplo 192.168.0.10:8080"), "OK", false, std::rc::Rc::new(|t: String| {
                let t = t.trim().to_string();
                if !wc::confirma("Mudar o proxy?", "Com um proxy errado, os apps e o navegador ficam sem internet. Você pode voltar aqui e desligar.") {
                    return;
                }
                wc::set_sz(HKEY_CURRENT_USER, IS, "ProxyServer", &t);
                avisa_proxy();
                rebuild();
            }), &atual);
        }, &wc::sz(HKEY_CURRENT_USER, IS, "ProxyServer").unwrap_or_default()),
        { let mut r = value_s("Não usar o proxy para", &wc::sz(HKEY_CURRENT_USER, IS, "ProxyOverride").unwrap_or_default()); r.literal_value = true; r },
        { let mut r = value_s("Configuração automática (PAC)", &wc::sz(HKEY_CURRENT_USER, IS, "AutoConfigURL").unwrap_or_default()); r.literal_value = true; r },
    ]));
    p.groups.push(g0(vec![wc::so_windows("Detectar automaticamente e script de configuração", "ms-settings:network-proxy", "")]));
    p
}
/// o grupo novo da página Rede
pub fn grupo_rede() -> Group {
    g(vec![
        link_v("Proxies", || crate::paginas::push_page("Proxies", proxies), 0xE774, C_GRAY, || ligado(proxy_on())),
        wc::so_windows("Modo Avião", "ms-settings:network-airplanemode", ""),
        wc::so_windows("Compartilhamento de Internet", "ms-settings:network-mobilehotspot", "Hotspot móvel"),
        wc::so_windows("Uso de Dados", "ms-settings:datausage", ""),
        wc::so_windows("Discagem e Celular", "ms-settings:network-cellular", ""),
        wc::so_windows("Configurações de Rede Avançadas", "ms-settings:network-advancedsettings", "Adaptadores, compartilhamento e redefinição de rede (pedem administrador)"),
    ], "Mais", "")
}
fn ligado(on: bool) -> String {
    wc::ligado(on)
}

// ---- Bluetooth
pub fn esquecer_bt(nome: &str) -> bool {
    unsafe {
        let sp = BLUETOOTH_DEVICE_SEARCH_PARAMS { dwSize: std::mem::size_of::<BLUETOOTH_DEVICE_SEARCH_PARAMS>() as u32, fReturnAuthenticated: TRUE, fReturnRemembered: TRUE, fReturnConnected: TRUE, ..Default::default() };
        let mut di = BLUETOOTH_DEVICE_INFO { dwSize: std::mem::size_of::<BLUETOOTH_DEVICE_INFO>() as u32, ..Default::default() };
        let Ok(f) = BluetoothFindFirstDevice(&sp, &mut di) else { return false };
        let mut ok = false;
        loop {
            if from_w(&di.szName) == nome {
                ok = BluetoothRemoveDevice(&di.Address) == 0;
                break;
            }
            di.dwSize = std::mem::size_of::<BLUETOOTH_DEVICE_INFO>() as u32;
            if BluetoothFindNextDevice(f, &mut di).is_err() {
                break;
            }
        }
        let _ = BluetoothFindDeviceClose(f);
        ok
    }
}
/// a página de um dispositivo (o (i) do Mac)
pub fn bt_detalhe(nome: String, address: u64, conectado: bool) -> Page {
    let busy = address != 0 && crate::sistema::bt_busy() == address;
    let atual = comum::btaudio::is_connected(address).unwrap_or(conectado);
    let mut p = Page::default();
    let mut n = value_s("Nome", &nome);
    n.literal_value = true;
    p.groups.push(g0(vec![
        n,
        value_s("Status", if busy { "…" } else if atual { "Conectado" } else { "Não Conectado" }),
    ]));
    let mut acoes = Vec::new();
    if comum::btaudio::has_audio_filters(address) {
        let alvo = !atual;
        let rotulo = if busy { "…" } else if atual { "Desconectar" } else { "Conectar" };
        acoes.push(button("Bluetooth", rotulo, move || {
            crate::sistema::bt_toggle_audio(address, alvo);
        }, ""));
    }
    let n2 = nome.clone();
    acoes.push(button("Esquecer este dispositivo", "Esquecer…", move || {
        if !wc::confirma("Esquecer este dispositivo?", "Para usar de novo, será preciso emparelhar outra vez. Se for o teclado ou o mouse que você está usando, eles param de funcionar.") {
            return;
        }
        esquecer_bt(&n2);
        crate::go_back();
        rebuild();
    }, ""));
    acoes.push(wc::so_windows("Mais opções", "ms-settings:bluetooth", ""));
    p.groups.push(g0(acoes));
    p
}
const AP: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\AutoplayHandlers";
/// o grupo novo da página Bluetooth
pub fn grupo_bt() -> Group {
    g(vec![
        toggle("Reprodução Automática", || wc::dword_or(HKEY_CURRENT_USER, AP, "DisableAutoplay", 0) == 0, |on| {
            wc::set_dword(HKEY_CURRENT_USER, AP, "DisableAutoplay", (!on) as u32);
        }, "Perguntar o que fazer ao conectar pen drives, cartões de memória e celulares"),
        wc::so_windows("Câmeras", "ms-settings:camera", ""),
        wc::so_windows("Caneta e Windows Ink", "ms-settings:pen", ""),
        wc::so_windows("Celular", "ms-settings:mobile-devices", "Phone Link"),
        wc::so_windows("USB", "ms-settings:usb", ""),
        wc::so_windows("Todos os dispositivos", "ms-settings:connecteddevices", ""),
    ], "Outros Dispositivos", "")
}
#[allow(unused)]
fn _uso() {
    open_uri("");
}

// ---- Wi-Fi: redes conhecidas (perfis do Native Wifi)
/// (interface, nomes dos perfis) da primeira placa de Wi-Fi
fn perfis() -> Option<(GUID, Vec<String>)> {
    unsafe {
        let (mut ver, mut h) = (0u32, HANDLE::default());
        if WlanOpenHandle(2, None, &mut ver, &mut h) != 0 {
            return None;
        }
        let mut r = None;
        let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        if WlanEnumInterfaces(h, None, &mut list) == 0 && !list.is_null() {
            if (*list).dwNumberOfItems > 0 {
                let g = (*list).InterfaceInfo[0].InterfaceGuid;
                let mut pl: *mut WLAN_PROFILE_INFO_LIST = std::ptr::null_mut();
                let mut nomes = Vec::new();
                if WlanGetProfileList(h, &g, None, &mut pl) == 0 && !pl.is_null() {
                    let n = (*pl).dwNumberOfItems as usize;
                    let base = (*pl).ProfileInfo.as_ptr();
                    for i in 0..n {
                        nomes.push(from_w(&(*base.add(i)).strProfileName));
                    }
                    WlanFreeMemory(pl as *const c_void);
                }
                r = Some((g, nomes));
            }
            WlanFreeMemory(list as *const c_void);
        }
        WlanCloseHandle(h, None);
        r
    }
}
fn esquece_rede(g: GUID, nome: &str) -> bool {
    unsafe {
        let (mut ver, mut h) = (0u32, HANDLE::default());
        if WlanOpenHandle(2, None, &mut ver, &mut h) != 0 {
            return false;
        }
        let n = wz(nome);
        let ok = WlanDeleteProfile(h, &g, pc(&n), None) == 0;
        WlanCloseHandle(h, None);
        ok
    }
}
/// Wi-Fi > Redes Conhecidas: cada rede salva com o "Esquecer…" (o "…" do Mac)
pub fn redes_conhecidas() -> Page {
    let mut p = Page::default();
    let mut gr = g0(vec![]);
    if let Some((g, nomes)) = perfis() {
        let atual = crate::sistema::wifi_current();
        for n in nomes {
            let (n2, atual) = (n.clone(), atual.clone());
            let mut r = button(&n, "Esquecer…", move || {
                let aviso = if n2 == atual { "Você está conectado a esta rede: a conexão cai agora e o computador não volta a entrar nela sozinho." } else { "O computador não vai mais entrar nesta rede sozinho; para voltar, será preciso a senha de novo." };
                if wc::confirma("Esquecer esta rede?", aviso) {
                    esquece_rede(g, &n2);
                    rebuild();
                }
            }, "");
            r.literal_value = true;
            gr.rows.push(r);
        }
    }
    if gr.rows.is_empty() {
        gr.rows.push(note("Nenhuma rede salva."));
    }
    p.groups.push(gr);
    p
}
pub fn linha_redes_conhecidas() -> Row {
    link_v("Redes Conhecidas", || crate::paginas::push_page("Redes Conhecidas", redes_conhecidas), 0xE701, C_BLUE, || perfis().map(|x| x.1.len().to_string()).unwrap_or_default())
}
