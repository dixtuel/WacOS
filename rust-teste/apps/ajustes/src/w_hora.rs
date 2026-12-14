//! Geral > Data e Hora e Geral > Idioma e Região (Hora e idioma do Windows) e as fontes de entrada do Teclado.
//! Fuso: tzutil (o privilégio de fuso já vem com o usuário comum); hora e fuso automáticos são serviços do Windows
//! (HKLM, pedem administrador e confirmação); formatos: SetLocaleInfo; região: SetUserGeoName.
#![allow(dead_code)]

use std::ffi::c_void;

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Globalization::*;
use comum::windows::Win32::System::Registry::*;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::modelo::*;
use crate::paginas::*;
use crate::rebuild;
use crate::w_comum as wc;

// ---- fuso horário
const TZ: &str = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Time Zones";
fn mui(root: HKEY, key: &str, name: &str) -> Option<String> {
    unsafe {
        let mut h = HKEY::default();
        let k = wz(key);
        if RegOpenKeyExW(root, pc(&k), 0, KEY_READ, &mut h).is_err() {
            return None;
        }
        let mut b = [0u16; 260];
        let n = wz(name);
        let r = RegLoadMUIStringW(h, pc(&n), PWSTR(b.as_mut_ptr()), (b.len() * 2) as u32, None, 0, PCWSTR::null());
        let _ = RegCloseKey(h);
        if r.is_ok() {
            Some(from_w(&b))
        } else {
            None
        }
    }
}
/// (chave, nome) de todos os fusos, na ordem do deslocamento (como o Windows mostra)
pub fn fusos() -> Vec<(String, String)> {
    let mut v: Vec<(String, String, i32)> = Vec::new();
    for k in wc::subkeys(HKEY_LOCAL_MACHINE, TZ) {
        let p = format!("{TZ}\\{k}");
        let nome = mui(HKEY_LOCAL_MACHINE, &p, "MUI_Display").or_else(|| wc::sz(HKEY_LOCAL_MACHINE, &p, "Display")).unwrap_or_else(|| k.clone());
        let bias = wc::binary(HKEY_LOCAL_MACHINE, &p, "TZI").filter(|b| b.len() >= 4).map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]])).unwrap_or(0);
        v.push((k, nome, bias));
    }
    v.sort_by(|a, b| b.2.cmp(&a.2).then(a.1.cmp(&b.1)));
    v.into_iter().map(|(a, b, _)| (a, b)).collect()
}
pub fn fuso_atual() -> String {
    use comum::windows::Win32::System::Time::*;
    let mut d = DYNAMIC_TIME_ZONE_INFORMATION::default();
    unsafe {
        GetDynamicTimeZoneInformation(&mut d);
    }
    from_w(&d.TimeZoneKeyName)
}
fn set_fuso(chave: &str) {
    let c = chave.to_string();
    std::thread::spawn(move || {
        crate::paginas::run_hidden(&format!("tzutil.exe /s \"{c}\""), 10000);
        rebuild();
    });
}
fn fuso_auto() -> bool {
    wc::dword_or(HKEY_LOCAL_MACHINE, "SYSTEM\\CurrentControlSet\\Services\\tzautoupdate", "Start", 4) == 3
}
fn hora_auto() -> bool {
    wc::sz(HKEY_LOCAL_MACHINE, "SYSTEM\\CurrentControlSet\\Services\\W32Time\\Parameters", "Type").map(|t| !t.eq_ignore_ascii_case("NoSync")).unwrap_or(true)
}

// ---- formatos (LOCALE_USER_DEFAULT)
pub fn loc(t: u32) -> String {
    let mut b = [0u16; 128];
    unsafe {
        GetLocaleInfoEx(PCWSTR::null(), t, Some(&mut b));
    }
    from_w(&b)
}
pub fn set_loc(t: u32, v: &str) {
    let w_ = wz(v);
    unsafe {
        let _ = SetLocaleInfoW(LOCALE_USER_DEFAULT, t, pc(&w_));
        let intl = wz("intl");
        let _ = SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(intl.as_ptr() as isize), SMTO_ABORTIFHUNG, 500, None);
    }
}
pub fn h24() -> bool {
    loc(LOCALE_SSHORTTIME).contains('H')
}
pub fn set_h24(on: bool) {
    for t in [LOCALE_SSHORTTIME, LOCALE_STIMEFORMAT] {
        let f = loc(t);
        let n = if on {
            f.replace("tt", "").replace('h', "H").trim().to_string()
        } else if f.contains('H') {
            format!("{} tt", f.replace("HH", "h").replace('H', "h").trim())
        } else {
            f
        };
        set_loc(t, &n);
    }
}
fn nome_local(tag: &str) -> String {
    let mut b = [0u16; 128];
    let t = wz(tag);
    unsafe {
        GetLocaleInfoEx(pc(&t), LOCALE_SLOCALIZEDDISPLAYNAME, Some(&mut b));
    }
    let s = from_w(&b);
    if s.is_empty() {
        tag.to_string()
    } else {
        s
    }
}
fn idioma_tela() -> String {
    unsafe {
        let (mut n, mut cc) = (0u32, 0u32);
        if GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut n, PWSTR::null(), &mut cc).is_err() || cc == 0 {
            return String::new();
        }
        let mut b = vec![0u16; cc as usize];
        if GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut n, PWSTR(b.as_mut_ptr()), &mut cc).is_err() {
            return String::new();
        }
        nome_local(&from_w(&b))
    }
}
static GEOS: Global<Vec<(String, String)>> = Global::new(Vec::new());
unsafe extern "system" fn geo_cb(nome: PCWSTR, _: LPARAM) -> BOOL {
    let n = nome.to_string().unwrap_or_default();
    let mut b = [0u16; 128];
    GetGeoInfoEx(nome, GEO_FRIENDLYNAME, Some(&mut b));
    let f = from_w(&b);
    if n.len() == 2 && !f.is_empty() {
        GEOS.get().push((n, f));
    }
    TRUE
}
fn regioes() -> Vec<(String, String)> {
    if GEOS.get().is_empty() {
        unsafe {
            let _ = EnumSystemGeoNames(16 /* GEOCLASS_NATION */, Some(geo_cb), LPARAM(0));
        }
        GEOS.get().sort_by(|a, b| a.1.cmp(&b.1));
    }
    GEOS.get().clone()
}
fn regiao_atual() -> String {
    let mut b = [0u16; 16];
    unsafe {
        GetUserDefaultGeoName(&mut b);
    }
    from_w(&b)
}

pub fn data_hora() -> Page {
    use comum::windows::Win32::System::Time::*;
    let mut p = Page::default();
    p.groups.push(g0(vec![value("Data e hora", || unsafe {
        let st = comum::windows::Win32::System::SystemInformation::GetLocalTime();
        let (mut d, mut t) = ([0u16; 64], [0u16; 32]);
        GetDateFormatEx(PCWSTR::null(), DATE_LONGDATE, Some(&st), PCWSTR::null(), Some(&mut d), PCWSTR::null());
        GetTimeFormatEx(PCWSTR::null(), TIME_NOSECONDS, Some(&st), PCWSTR::null(), Some(&mut t));
        format!("{}, {}", from_w(&d), from_w(&t))
    })]));
    let _ = TIME_ZONE_ID_INVALID;
    p.groups.push(g0(vec![
        toggle("Ajustar a hora automaticamente", hora_auto, |on| {
            if !wc::confirma("Mudar a hora automática?", "O Windows pede permissão de administrador para mudar a sincronização da hora.") {
                rebuild();
                return;
            }
            wc::admin_ps(&format!("Set-ItemProperty -Path 'HKLM:\\SYSTEM\\CurrentControlSet\\Services\\W32Time\\Parameters' -Name Type -Value '{}'; Restart-Service w32time -ErrorAction SilentlyContinue; w32tm /resync /nowait | Out-Null", if on { "NTP" } else { "NoSync" }));
        }, "Usa o servidor de hora da internet (time.windows.com)"),
        toggle("Ajustar o fuso horário automaticamente", fuso_auto, |on| {
            if !wc::confirma("Mudar o fuso automático?", "O Windows pede permissão de administrador para ligar ou desligar o fuso automático (usa a localização).") {
                rebuild();
                return;
            }
            wc::admin_ps(&format!("Set-ItemProperty -Path 'HKLM:\\SYSTEM\\CurrentControlSet\\Services\\tzautoupdate' -Name Start -Value {}", if on { 3 } else { 4 }));
        }, ""),
    ]));
    let lista = fusos();
    let nomes: Vec<String> = lista.iter().map(|x| x.1.clone()).collect();
    let (l1, l2) = (lista.clone(), lista.clone());
    let mut fz = popup_v("Fuso horário", nomes, move || {
        let a = fuso_atual();
        l1.iter().position(|x| x.0 == a).map(|x| x as i32).unwrap_or(-1)
    }, move |i| {
        if let Some((k, _)) = l2.get(i.max(0) as usize) {
            set_fuso(k);
        }
    });
    fz.enabled = !fuso_auto();
    fz.literal_value = true;
    p.groups.push(g0(vec![
        fz,
        toggle("Usar o formato de 24 horas", h24, |on| {
            set_h24(on);
            rebuild();
        }, ""),
        button("Sincronizar o relógio agora", "Sincronizar", || {
            if wc::confirma("Sincronizar o relógio?", "O Windows pede permissão de administrador para sincronizar com o servidor de hora.") {
                wc::admin_ps("Start-Service w32time -ErrorAction SilentlyContinue; w32tm /resync /force | Out-Null");
            }
        }, ""),
    ]));
    p.groups.push(g0(vec![wc::so_windows("Mais opções de data e hora", "ms-settings:dateandtime", "Calendários adicionais e relógios de outros fusos")]));
    p
}

pub fn idioma_regiao() -> Page {
    let mut p = Page::default();
    let tela = idioma_tela();
    p.groups.push(g(vec![
        { let mut r = value_s("Idioma de exibição do Windows", &tela); r.literal_value = true; r },
        wc::so_windows("Idiomas preferidos", "ms-settings:regionlanguage", "Adicionar idiomas e trocar o idioma de exibição do Windows (pode pedir para sair da sessão)"),
    ], "Idioma do Windows", "O idioma do WacOS fica em Geral."));
    let regs = regioes();
    let (r1, r2) = (regs.clone(), regs.clone());
    let mut reg = popup_v("Região", regs.iter().map(|x| x.1.clone()).collect(), move || {
        let a = regiao_atual();
        r1.iter().position(|x| x.0 == a).map(|x| x as i32).unwrap_or(-1)
    }, move |i| {
        if let Some((n, _)) = r2.get(i.max(0) as usize) {
            let w_ = wz(n);
            unsafe {
                let _ = SetUserGeoName(pc(&w_));
            }
        }
        rebuild();
    });
    reg.literal_value = true;
    const DIAS: [&str; 7] = ["Segunda-feira", "Terça-feira", "Quarta-feira", "Quinta-feira", "Sexta-feira", "Sábado", "Domingo"];
    let datas = ["dd/MM/yyyy", "d/M/yyyy", "MM/dd/yyyy", "M/d/yyyy", "yyyy-MM-dd", "dd.MM.yyyy", "dd-MM-yyyy"];
    let mut dopts: Vec<String> = datas.iter().map(|s| s.to_string()).collect();
    let atual = loc(LOCALE_SSHORTDATE);
    if !dopts.contains(&atual) {
        dopts.insert(0, atual);
    }
    let d2 = dopts.clone();
    let exemplo = |f: &str| -> String {
        let mut b = [0u16; 64];
        let fw = wz(f);
        unsafe {
            GetDateFormatEx(PCWSTR::null(), ENUM_DATE_FORMATS_FLAGS(0), None, pc(&fw), Some(&mut b), PCWSTR::null());
        }
        format!("{}  ({f})", from_w(&b))
    };
    let mut fd = popup_v("Formato de data", dopts.iter().map(|f| exemplo(f)).collect(), move || {
        let a = loc(LOCALE_SSHORTDATE);
        d2.iter().position(|x| *x == a).map(|x| x as i32).unwrap_or(0)
    }, move |i| {
        if let Some(f) = dopts.get(i.max(0) as usize) {
            set_loc(LOCALE_SSHORTDATE, f);
        }
        rebuild();
    });
    fd.literal_value = true;
    let mut formato = value_s("Formato regional", &nome_local(&loc(LOCALE_SNAME)));
    formato.literal_value = true;
    p.groups.push(g(vec![
        reg,
        formato,
        popup("Primeiro dia da semana", &DIAS, || loc(LOCALE_IFIRSTDAYOFWEEK).trim().parse().unwrap_or(6), |i| {
            set_loc(LOCALE_IFIRSTDAYOFWEEK, &i.clamp(0, 6).to_string());
            rebuild();
        }),
        fd,
        popup("Sistema de medidas", &["Métrico", "Americano"], || (loc(LOCALE_IMEASURE).trim() == "1") as i32, |i| {
            set_loc(LOCALE_IMEASURE, if i == 1 { "1" } else { "0" });
            rebuild();
        }),
        wc::so_windows("Mais formatos", "ms-settings:regionformatting", "Número, moeda e o formato regional inteiro"),
    ], "Região", ""));
    p
}

// ---- Teclado: fontes de entrada
/// (idioma, teclado) de cada layout carregado
pub fn fontes_entrada() -> Vec<(String, String)> {
    let mut r = Vec::new();
    unsafe {
        let n = GetKeyboardLayoutList(None);
        if n <= 0 {
            return r;
        }
        let mut v = vec![HKL::default(); n as usize];
        let n = GetKeyboardLayoutList(Some(&mut v));
        for h in &v[..n.max(0) as usize] {
            let x = h.0 as usize as u64;
            let lang = (x & 0xFFFF) as u32;
            let alto = ((x >> 16) & 0xFFFF) as u32;
            let mut nb = [0u16; 85];
            LCIDToLocaleName(lang, Some(&mut nb), 0);
            let idioma = nome_local(&from_w(&nb));
            const KL: &str = "SYSTEM\\CurrentControlSet\\Control\\Keyboard Layouts";
            let klid = if alto & 0xF000 == 0xF000 {
                let id = format!("{:04x}", alto & 0x0FFF);
                wc::subkeys(HKEY_LOCAL_MACHINE, KL).into_iter().find(|k| wc::sz(HKEY_LOCAL_MACHINE, &format!("{KL}\\{k}"), "Layout Id").map(|v| v.eq_ignore_ascii_case(&id)).unwrap_or(false))
            } else {
                Some(format!("{:08X}", alto))
            };
            let teclado = klid
                .and_then(|k| mui(HKEY_LOCAL_MACHINE, &format!("{KL}\\{k}"), "Layout Display Name").or_else(|| wc::sz(HKEY_LOCAL_MACHINE, &format!("{KL}\\{k}"), "Layout Text")))
                .unwrap_or_default();
            r.push((idioma, teclado));
        }
    }
    r
}
pub fn grupo_teclado() -> Vec<Group> {
    let mut gs = Vec::new();
    let mut gr = g(vec![], "Fontes de Entrada", "");
    for (idioma, teclado) in fontes_entrada() {
        let mut r = value_s(&idioma, &teclado);
        r.icon = 0xE765;
        r.icon_color = C_GRAY;
        r.literal_value = true;
        gr.rows.push(r);
    }
    gr.rows.push(wc::so_windows("Adicionar ou remover", "ms-settings:regionlanguage", "Os teclados ficam dentro de cada idioma"));
    gs.push(gr);
    const TT: &str = "Software\\Microsoft\\TabletTip\\1.7";
    const IS: &str = "Software\\Microsoft\\Input\\Settings";
    let flag = |label: &str, key: &'static str, name: &'static str, def: u32| toggle(label, move || wc::dword_or(HKEY_CURRENT_USER, key, name, def) != 0, move |on| {
        wc::set_dword(HKEY_CURRENT_USER, key, name, on as u32);
    }, "");
    gs.push(g(vec![
        flag("Sugestões de texto ao digitar", IS, "EnableHwkbTextPrediction", 0),
        flag("Corrigir palavras automaticamente", TT, "EnableAutocorrection", 1),
        flag("Destacar palavras com erro", TT, "EnableSpellchecking", 1),
        wc::so_windows("Teclado virtual e mais", "ms-settings:typing", ""),
    ], "Digitação", ""));
    gs.push(g(vec![
        button("Teclado de toque do Windows", "Abrir", || {
            comum::touch_keyboard::toggle();
        }, ""),
        popup(
            "Mostrar o teclado de toque",
            &["Nunca", "Quando nenhum teclado estiver conectado", "Sempre"],
            || match wc::dword_or(HKEY_CURRENT_USER, TT, "TouchKeyboardTapInvoke", 2) {
                0 => 0,
                1 => 2,
                _ => 1,
            },
            |i| {
                let val = match i {
                    0 => 0,
                    2 => 1,
                    _ => 2,
                };
                wc::set_dword(HKEY_CURRENT_USER, TT, "TouchKeyboardTapInvoke", val);
            },
        ),
        wc::so_windows("Ajustes do teclado de toque do Windows…", "ms-settings:personalization-touchkeyboard", ""),
    ], "Teclado de Toque do Windows", "Abre o teclado virtual de toque nativo do Windows na barra de menus, na Central de Controle ou aqui."));
    let _ = std::mem::size_of::<c_void>();
    gs
}
