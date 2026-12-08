//! Privacidade e Segurança: as permissões do Windows (Privacidade e segurança > Permissões de apps) na forma do Mac:
//! cada recurso abre uma lista de apps com a chave de cada um. Tudo vem do CapabilityAccessManager\ConsentStore:
//! HKLM (o dispositivo inteiro, pede administrador), HKCU (este usuário), HKCU\<recurso>\<pacote> (cada app da Store)
//! e HKCU\<recurso>\NonPackaged (os programas comuns, que o Windows só deixa ligar ou desligar juntos).
#![allow(dead_code)]

use std::rc::Rc;

use comum::windows::Win32::System::Registry::*;
use comum::*;

use crate::modelo::*;
use crate::paginas::*;
use crate::w_comum as wc;
use crate::{push, rebuild};

const CS: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore";

/// (chave do ConsentStore, nome no Mac, ícone, cor, ms-settings)
pub const RECURSOS: &[(&str, &str, u16, u32, &str)] = &[
    ("location", "Serviços de Localização", 0xE707, C_BLUE, "privacy-location"),
    ("webcam", "Câmera", 0xE722, C_GRAY, "privacy-webcam"),
    ("microphone", "Microfone", 0xE720, C_ORANGE, "privacy-microphone"),
    ("userNotificationListener", "Notificações", 0xEA8F, C_RED, "privacy-notifications"),
    ("userAccountInformation", "Informações da Conta", 0xE77B, C_GRAY, "privacy-accountinfo"),
    ("contacts", "Contatos", 0xE77B, C_GRAY, "privacy-contacts"),
    ("appointments", "Calendários", 0xE787, C_RED, "privacy-calendar"),
    ("phoneCall", "Chamadas", 0xE717, C_GREEN, "privacy-phonecalls"),
    ("phoneCallHistory", "Histórico de Chamadas", 0xE717, C_GREEN, "privacy-callhistory"),
    ("email", "E-mail", 0xE715, C_BLUE, "privacy-email"),
    ("chat", "Mensagens", 0xE8BD, C_GREEN, "privacy-messaging"),
    ("radios", "Rádios", 0xE701, C_BLUE, "privacy-radios"),
    ("bluetoothSync", "Outros Dispositivos", 0xE702, C_BLUE, "privacy-customdevices"),
    ("documentsLibrary", "Documentos", 0xE8A5, C_BLUE, "privacy-documents"),
    ("picturesLibrary", "Fotos", 0xE8B9, C_PINK, "privacy-pictures"),
    ("videosLibrary", "Vídeos", 0xE714, C_INDIGO, "privacy-videos"),
    ("musicLibrary", "Música", 0xE8D6, C_RED, "privacy-musiclibrary"),
    ("broadFileSystemAccess", "Acesso Total ao Disco", 0xEDA2, C_GRAY, "privacy-broadfilesystemaccess"),
    ("graphicsCaptureProgrammatic", "Gravação de Tela", 0xE7F4, C_GRAY, "privacy-graphicscaptureprogrammatic"),
    ("activity", "Movimento", 0xE805, C_ORANGE, "privacy-motion"),
];

fn val(root: HKEY, key: &str) -> Option<bool> {
    wc::sz(root, key, "Value").map(|v| !v.eq_ignore_ascii_case("Deny"))
}
fn set_val(key: &str, on: bool) {
    wc::set_sz(HKEY_CURRENT_USER, key, "Value", if on { "Allow" } else { "Deny" });
}
/// o nome de um pacote da Store (família) para mostrar
fn nome_pacote(pfn: &str) -> String {
    if let Some(n) = wc::nome_aumid(&format!("{pfn}!App")) {
        return n;
    }
    let base = pfn.split('_').next().unwrap_or(pfn);
    let base = base.rsplit('.').next().unwrap_or(base);
    // "WindowsCamera" → "Windows Camera"
    let mut s = String::new();
    for (i, ch) in base.chars().enumerate() {
        if i > 0 && ch.is_uppercase() && !s.ends_with(' ') {
            s.push(' ');
        }
        s.push(ch);
    }
    s
}
fn nome_caminho(p: &str) -> String {
    let caminho = p.replace('#', "\\");
    if std::path::Path::new(&caminho).exists() {
        wc::nome_exe(&caminho)
    } else {
        std::path::Path::new(&caminho).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or(caminho)
    }
}

/// a página de um recurso: a chave geral, os apps da Store um por um e os programas que já usaram
pub fn recurso(i: usize) -> Page {
    let (cap, nome, ic, cor, ms) = RECURSOS[i];
    let mut p = Page::default();
    let base = format!("{CS}\\{cap}");
    let dispositivo = val(HKEY_LOCAL_MACHINE, &base).unwrap_or(true);
    let mut top = vec![];
    let b2 = base.clone();
    let mut t = toggle(nome, move || val(HKEY_CURRENT_USER, &b2).unwrap_or(true), {
        let b3 = base.clone();
        move |on| {
            set_val(&b3, on);
            rebuild();
        }
    }, "Permitir que os aplicativos usem este recurso.");
    t.icon = ic;
    t.icon_color = cor;
    t.enabled = dispositivo;
    top.push(t);
    let capn = cap.to_string();
    top.push(toggle("Neste dispositivo", move || val(HKEY_LOCAL_MACHINE, &format!("{CS}\\{capn}")).unwrap_or(true), move |on| {
        if !wc::confirma("Mudar para todos os usuários?", "Esta opção vale para todas as contas deste computador e precisa de permissão de administrador.") {
            rebuild();
            return;
        }
        wc::admin_ps(&format!("New-Item -Force -Path 'HKLM:\\{CS}\\{cap}' | Out-Null; Set-ItemProperty -Path 'HKLM:\\{CS}\\{cap}' -Name Value -Value '{}'", if on { "Allow" } else { "Deny" }));
    }, "Desligado, nenhum usuário nem aplicativo deste computador pode usar."));
    p.groups.push(g0(top));
    if !dispositivo {
        return p;
    }
    // apps da Store
    let mut loja = g(vec![], "Aplicativos", "");
    for k in wc::subkeys(HKEY_CURRENT_USER, &base) {
        if k == "NonPackaged" {
            continue;
        }
        let kp = format!("{base}\\{k}");
        if wc::sz(HKEY_CURRENT_USER, &kp, "Value").is_none() {
            continue;
        }
        let (k1, k2) = (kp.clone(), kp.clone());
        let mut r = toggle(&nome_pacote(&k), move || val(HKEY_CURRENT_USER, &k1).unwrap_or(true), move |on| set_val(&k2, on), "");
        r.literal_value = true;
        loja.rows.push(r);
    }
    loja.rows.sort_by_key(|r| r.label.to_lowercase());
    if !loja.rows.is_empty() {
        p.groups.push(loja);
    }
    // programas comuns
    let np = format!("{base}\\NonPackaged");
    let mut prog = g(vec![], "Programas", "O Windows deixa ligar ou desligar os programas comuns só todos juntos.");
    let (n1, n2) = (np.clone(), np.clone());
    prog.rows.push(toggle("Permitir que os programas usem", move || val(HKEY_CURRENT_USER, &n1).unwrap_or(true), move |on| set_val(&n2, on), ""));
    let mut usados: Vec<(String, bool)> = Vec::new();
    for k in wc::subkeys(HKEY_CURRENT_USER, &np) {
        let kp = format!("{np}\\{k}");
        let agora = wc::binary(HKEY_CURRENT_USER, &kp, "LastUsedTimeStop").map(|b| b.iter().all(|x| *x == 0)).unwrap_or(false)
            || crate::w_comum::dword(HKEY_CURRENT_USER, &kp, "LastUsedTimeStop") == Some(0);
        let n = nome_caminho(&k);
        if !usados.iter().any(|(x, _)| *x == n) {
            usados.push((n, agora));
        }
    }
    usados.sort_by_key(|(n, _)| n.to_lowercase());
    for (n, agora) in usados.into_iter().take(40) {
        let mut r = value_s(&n, if agora { "Usando agora" } else { "Já usou" });
        r.icon = 0xE7AC;
        r.icon_color = C_GRAY;
        prog.rows.push(r);
    }
    p.groups.push(prog);
    p.groups.push(g0(vec![wc::so_windows("Mais opções do Windows", &format!("ms-settings:{ms}"), "")]));
    p
}

macro_rules! paginas_recurso {
    ($($f:ident = $i:expr),*) => { $(pub fn $f() -> Page { recurso($i) })* };
}
paginas_recurso!(r0 = 0, r1 = 1, r2 = 2, r3 = 3, r4 = 4, r5 = 5, r6 = 6, r7 = 7, r8 = 8, r9 = 9, r10 = 10, r11 = 11, r12 = 12, r13 = 13, r14 = 14, r15 = 15, r16 = 16, r17 = 17, r18 = 18, r19 = 19);
pub const FNS: [fn() -> Page; 20] = [r0, r1, r2, r3, r4, r5, r6, r7, r8, r9, r10, r11, r12, r13, r14, r15, r16, r17, r18, r19];

/// abre a página do recurso (ex.: "webcam")
pub fn abre(cap: &str) -> bool {
    match RECURSOS.iter().position(|r| r.0 == cap) {
        Some(i) => {
            crate::paginas::push_page(RECURSOS[i].1, FNS[i]);
            true
        }
        None => false,
    }
}
fn estado(i: usize) -> String {
    let base = format!("{CS}\\{}", RECURSOS[i].0);
    let on = val(HKEY_LOCAL_MACHINE, &base).unwrap_or(true) && val(HKEY_CURRENT_USER, &base).unwrap_or(true);
    tr(if on { "Ligado" } else { "Desligado" })
}
fn reg_flag(label: &str, root: HKEY, key: &'static str, name: &'static str, def: u32, inv: bool, detail: &str) -> Row {
    toggle(label, move || (wc::dword_or(root, key, name, def) != 0) != inv, move |on| {
        wc::set_dword(root, key, name, (on != inv) as u32);
    }, detail)
}

/// a página Privacidade e Segurança inteira (no lugar dos links para o Windows)
pub fn pagina() -> Page {
    let mut p = Page::default();
    let mut perm = g(vec![], "Privacidade", "");
    for (i, (_, nome, ic, cor, _)) in RECURSOS.iter().enumerate() {
        let f = FNS[i];
        let nome2 = *nome;
        perm.rows.push(link_v(nome, move || crate::paginas::push_page(nome2, f), *ic, *cor, move || estado(i)));
    }
    p.groups.push(perm);
    const ADV: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\AdvertisingInfo";
    const PRIV: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Privacy";
    const EXPL: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced";
    const CDM: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\ContentDeliveryManager";
    p.groups.push(g(vec![
        reg_flag("Anúncios personalizados", HKEY_CURRENT_USER, ADV, "Enabled", 1, false, "Os apps usam o identificador de publicidade para mostrar anúncios do seu interesse"),
        reg_flag("Conteúdo local dos sites pelo idioma", HKEY_CURRENT_USER, "Control Panel\\International\\User Profile", "HttpAcceptLanguageOptOut", 0, true, "Os sites veem a sua lista de idiomas"),
        reg_flag("Melhorar o Início e a busca com os apps abertos", HKEY_CURRENT_USER, EXPL, "Start_TrackProgs", 1, false, ""),
        reg_flag("Sugestões no Configurações", HKEY_CURRENT_USER, CDM, "SubscribedContent-338393Enabled", 1, false, ""),
        reg_flag("Experiências personalizadas", HKEY_CURRENT_USER, PRIV, "TailoredExperiencesWithDiagnosticDataEnabled", 1, false, "Dicas e ofertas da Microsoft a partir dos dados de diagnóstico"),
    ], "Análise e Publicidade", ""));
    // Pesquisa (Privacidade e segurança > Permissões da pesquisa) e fala/escrita (Fala, Personalização de escrita)
    const SS: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\SearchSettings";
    const IP: &str = "Software\\Microsoft\\InputPersonalization";
    p.groups.push(g(vec![
        popup("SafeSearch", &["Desligado", "Moderado", "Rigoroso"], || wc::dword_or(HKEY_CURRENT_USER, SS, "SafeSearchMode", 1).min(2) as i32, |i| {
            wc::set_dword(HKEY_CURRENT_USER, SS, "SafeSearchMode", i.clamp(0, 2) as u32);
        }),
        reg_flag("Pesquisar na conta Microsoft", HKEY_CURRENT_USER, SS, "IsMSACloudSearchEnabled", 1, false, "A pesquisa do Windows mostra resultados do OneDrive, do Outlook e do Bing"),
        reg_flag("Pesquisar na conta de trabalho ou escola", HKEY_CURRENT_USER, SS, "IsAADCloudSearchEnabled", 1, false, ""),
        reg_flag("Histórico de pesquisa neste dispositivo", HKEY_CURRENT_USER, SS, "IsDeviceSearchHistoryEnabled", 1, false, ""),
        reg_flag("Destaques da pesquisa", HKEY_CURRENT_USER, SS, "IsDynamicSearchBoxEnabled", 1, false, "Datas e conteúdo do dia na caixa de pesquisa do Windows"),
        reg_flag("Reconhecimento de fala online", HKEY_CURRENT_USER, "Software\\Microsoft\\Speech_OneCore\\Settings\\OnlineSpeechPrivacy", "HasAccepted", 0, false, "O ditado e os apps da Microsoft usam o reconhecimento de fala na nuvem"),
        toggle("Dicionário pessoal de escrita", || wc::dword_or(HKEY_CURRENT_USER, IP, "RestrictImplicitTextCollection", 1) == 0, |on| {
            let r = (!on) as u32;
            wc::set_dword(HKEY_CURRENT_USER, IP, "RestrictImplicitTextCollection", r);
            wc::set_dword(HKEY_CURRENT_USER, IP, "RestrictImplicitInkCollection", r);
            wc::set_dword(HKEY_CURRENT_USER, "Software\\Microsoft\\InputPersonalization\\TrainedDataStore", "HarvestContacts", on as u32);
            wc::set_dword(HKEY_CURRENT_USER, "Software\\Microsoft\\Personalization\\Settings", "AcceptedPrivacyPolicy", on as u32);
        }, "O Windows aprende as suas palavras para sugerir e reconhecer melhor o que você digita e escreve à mão"),
    ], "Pesquisa e Fala", ""));
    p.groups.push(g(vec![
        wc::so_windows("Dados de Diagnóstico", "ms-settings:privacy-feedback", "O que o Windows envia para a Microsoft"),
        wc::so_windows("Histórico de Atividades", "ms-settings:privacy-activityhistory", ""),
        wc::so_windows("Ativação por Voz", "ms-settings:privacy-voiceactivation", ""),
    ], "Do Windows", ""));
    p.groups.push(g(vec![
        uri("Segurança do Windows", "windowsdefender:", 0xE83D, C_BLUE),
        wc::so_windows("Encontrar Meu Dispositivo", "ms-settings:findmydevice", ""),
        wc::so_windows("Criptografia do Dispositivo", "ms-settings:deviceencryption", "BitLocker"),
        wc::so_windows("Para Desenvolvedores", "ms-settings:developers", "Modo de desenvolvedor, sudo e o Terminal"),
    ], "Segurança", ""));
    let _ = Rc::new(push);
    p
}
