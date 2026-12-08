//! Notificações: o que vinha de Sistema > Notificações do Windows. Cada app tem a chave
//! HKCU\...\Notifications\Settings\<AUMID> (Enabled=0 desliga); as opções gerais ficam em valores NOC_GLOBAL_* e
//! nas dicas do ContentDeliveryManager.
#![allow(dead_code)]

use std::sync::Mutex;

use comum::windows::Win32::System::Registry::HKEY_CURRENT_USER;
use comum::*;

use crate::modelo::*;
use crate::paginas::*;
use crate::rebuild;
use crate::w_comum as wc;

const NS: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Notifications\\Settings";
const CDM: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\ContentDeliveryManager";

/// AUMID → nome (lido numa thread: o shell:AppsFolder de cada app leva alguns milissegundos)
static APPS: Mutex<Option<Vec<(String, String)>>> = Mutex::new(None);
static LENDO: Mutex<bool> = Mutex::new(false);

fn nome_sistema(aumid: &str) -> Option<&'static str> {
    const M: &[(&str, &str)] = &[
        ("Windows.SystemToast.SecurityAndMaintenance", "Segurança e Manutenção"),
        ("Windows.SystemToast.WindowsUpdate", "Windows Update"),
        ("Windows.SystemToast.BackgroundAccess", "Bateria e apps em segundo plano"),
        ("Windows.SystemToast.AutoPlay", "Reprodução Automática"),
        ("Windows.SystemToast.BthQuickPair", "Bluetooth"),
        ("Windows.SystemToast.Print.Notification", "Impressão"),
        ("Windows.SystemToast.Suggested", "Sugestões"),
        ("Windows.SystemToast.StartupApp", "Aplicativos de inicialização"),
        ("Windows.SystemToast.HelloFace", "Windows Hello"),
        ("Windows.Defender.SecurityCenter", "Segurança do Windows"),
    ];
    M.iter().find(|(k, _)| *k == aumid).map(|(_, v)| *v)
}
fn le_agora() -> Vec<(String, String)> {
    let mut r: Vec<(String, String)> = Vec::new();
    for k in wc::subkeys(HKEY_CURRENT_USER, NS) {
        let nome = match nome_sistema(&k) {
            Some(n) => tr(n),
            None => {
                if k.starts_with("Windows.SystemToast.") || k.starts_with("Microsoft.Windows.") && !k.contains('!') {
                    continue;
                }
                match wc::nome_aumid(&k) {
                    Some(n) => n,
                    None => continue,
                }
            }
        };
        if r.iter().any(|(_, n)| *n == nome) {
            continue;
        }
        r.push((k, nome));
    }
    r.sort_by_key(|(_, n)| n.to_lowercase());
    r
}
fn apps() -> Option<Vec<(String, String)>> {
    if let Some(l) = APPS.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        return Some(l.clone());
    }
    if crate::modo_foto() {
        return Some(le_agora().into_iter().take(8).collect());
    }
    let mut lendo = LENDO.lock().unwrap_or_else(|e| e.into_inner());
    if !*lendo {
        *lendo = true;
        std::thread::spawn(|| {
            unsafe {
                let _ = comum::windows::Win32::System::Com::CoInitializeEx(None, comum::windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
            }
            let l = le_agora();
            *APPS.lock().unwrap_or_else(|e| e.into_inner()) = Some(l);
            rebuild();
        });
    }
    None
}
fn reg_flag(label: &str, key: &'static str, name: &'static str, def: u32, detail: &str) -> Row {
    toggle(label, move || wc::dword_or(HKEY_CURRENT_USER, key, name, def) != 0, move |on| {
        wc::set_dword(HKEY_CURRENT_USER, key, name, on as u32);
    }, detail)
}
/// "Banners, Central" / "Desligado", embaixo do nome na lista
fn resumo(aumid: &str) -> String {
    let k = format!("{NS}\\{aumid}");
    if wc::dword_or(HKEY_CURRENT_USER, &k, "Enabled", 1) == 0 {
        return tr("Desligado");
    }
    let mut v = Vec::new();
    if wc::dword_or(HKEY_CURRENT_USER, &k, "ShowBanner", 1) != 0 {
        v.push(tr("Banners"));
    }
    if wc::dword_or(HKEY_CURRENT_USER, &k, "ShowInActionCenter", 1) != 0 {
        v.push(tr("Central"));
    }
    if v.is_empty() {
        tr("Ligado")
    } else {
        v.join(", ")
    }
}
/// a página de um app: permitir, banners, mostrar na Central e prioridade (Rank 0/99/1000 do Windows)
fn app(aumid: String) -> Page {
    let mut p = Page::default();
    let k = format!("{NS}\\{aumid}");
    let flag = |label: &str, nome: &'static str, detail: &str| {
        let (k1, k2) = (k.clone(), k.clone());
        toggle(label, move || wc::dword_or(HKEY_CURRENT_USER, &k1, nome, 1) != 0, move |on| {
            wc::set_dword(HKEY_CURRENT_USER, &k2, nome, on as u32);
            crate::rebuild();
        }, detail)
    };
    let ligado = wc::dword_or(HKEY_CURRENT_USER, &k, "Enabled", 1) != 0;
    p.groups.push(g0(vec![flag("Permitir notificações", "Enabled", "")]));
    if ligado {
        let (k1, k2) = (k.clone(), k.clone());
        const RANK: [u32; 3] = [0, 99, 1000];
        p.groups.push(g0(vec![
            flag("Mostrar banners", "ShowBanner", "Os avisos aparecem no canto da tela"),
            flag("Mostrar na Central de Notificações", "ShowInActionCenter", ""),
            popup("Prioridade", &["Normal", "Alta", "Máxima"], move || {
                let r = wc::dword_or(HKEY_CURRENT_USER, &k1, "Rank", 0);
                RANK.iter().position(|x| *x == r).unwrap_or(0) as i32
            }, move |i| {
                wc::set_dword(HKEY_CURRENT_USER, &k2, "Rank", RANK[i.clamp(0, 2) as usize]);
            }),
        ]));
    }
    p.groups.push(g0(vec![wc::so_windows("Som e mais", "ms-settings:notifications", "O som de cada app e mostrar o conteúdo na tela bloqueada")]));
    p
}
/// os grupos novos da página Notificações
pub fn grupos() -> Vec<Group> {
    let mut gs = Vec::new();
    gs.push(g(vec![
        reg_flag("Mostrar notificações na tela bloqueada", NS, "NOC_GLOBAL_SETTING_ALLOW_TOASTS_ABOVE_LOCK", 1, ""),
        reg_flag("Permitir que as notificações toquem sons", NS, "NOC_GLOBAL_SETTING_ALLOW_NOTIFICATION_SOUND", 1, ""),
        wc::so_windows("Não Incomodar automático", "ms-settings:notifications", "Horários e situações em que o Não Incomodar liga sozinho"),
    ], "", ""));
    let mut gr = g(vec![], "Notificações dos Aplicativos", "");
    match apps() {
        None => gr.rows.push(note("Lendo os aplicativos…")),
        Some(l) => {
            // como no Mac: a lista diz o estado e cada app abre a página dele
            for (aumid, nome) in l {
                let (a1, a2, n2) = (aumid.clone(), aumid.clone(), nome.clone());
                let mut r = link_v(&nome, move || {
                    let (a, n) = (a2.clone(), n2.clone());
                    crate::push(&n.clone(), std::rc::Rc::new(move || app(a.clone())));
                }, 0, 0, move || resumo(&a1));
                r.literal_value = true;
                gr.rows.push(r);
            }
            if gr.rows.is_empty() {
                gr.rows.push(note("Nenhum aplicativo enviou notificações ainda."));
            }
        }
    }
    gs.push(gr);
    gs.push(g(vec![
        reg_flag("Mostrar a experiência de boas-vindas do Windows", CDM, "SubscribedContent-310093Enabled", 1, "Depois de atualizações e ao entrar, para mostrar novidades"),
        reg_flag("Sugerir maneiras de configurar o dispositivo", "Software\\Microsoft\\Windows\\CurrentVersion\\UserProfileEngagement", "ScoobeSystemSettingEnabled", 1, ""),
        reg_flag("Dicas e sugestões ao usar o Windows", CDM, "SubscribedContent-338389Enabled", 1, ""),
    ], "Dicas do Windows", ""));
    gs
}
