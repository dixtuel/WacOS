//! O que o Ajustes do Sistema do macOS 15/26/27 tem e o nosso ainda não tinha, feito com o equivalente do Windows
//! (levantamento em docs\ajustes-windows-inventario.md, seção "Do Mac"):
//!  - Som > Efeitos Sonoros: som de alerta (os sons do Mac de sons\mac no evento de alerta do Windows), volume de
//!    alerta (a sessão "Sons do Sistema"), som ao ligar, sons da interface e o estalo ao mudar o volume (do WacOS);
//!  - Tela Bloqueada no layout do Mac: desligar a tela na bateria e na tomada, exigir senha ao acordar (CONSOLELOCK),
//!    mensagem na tela bloqueada, o que a janela de início de sessão mostra e os botões de desligar nela;
//!  - Game Center: Barra de Jogo, Modo de Jogo, capturas e controles de jogo;
//!  - Geral: AirDrop e Continuidade (Compartilhamento por Proximidade), Compartilhamento (nome do computador, Área de
//!    Trabalho Remota), Preenchimento Automático e Senhas, Time Machine;
//!  - Usuários e Grupos com o tipo de cada conta;
//!  - Experimental: as janelas do Windows trocadas pelas do Mac (alertas, Executar, Win+X, Win+P, Propriedades...).
#![allow(dead_code)]

use std::rc::Rc;

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::System::Registry::*;
use comum::*;

use crate::modelo::*;
use crate::paginas::*;
use crate::w_comum as wc;
use crate::{rebuild, set_setting, setting};

fn flag_ajuste(label: &str, k: &'static str, def: &'static str, detail: &str) -> Row {
    toggle(label, move || setting(k, def) == "1", move |on| set_setting(k, if on { "1" } else { "0" }), detail)
}
/// liga/desliga um DWORD do HKLM: pergunta antes (administrador) e grava pelo PowerShell elevado
fn hklm_dword(key: &str, name: &str, v: u32) -> String {
    format!("New-Item -Force -Path 'HKLM:\\{key}' -ErrorAction SilentlyContinue | Out-Null; Set-ItemProperty -Path 'HKLM:\\{key}' -Name '{name}' -Type DWord -Value {v}")
}
fn admin_toggle(label: &str, key: &'static str, name: &'static str, def: u32, liga: u32, detail: &str) -> Row {
    toggle(label, move || wc::dword_or(HKEY_LOCAL_MACHINE, key, name, def) == liga, move |on| {
        if !wc::confirma("Mudar para todos os usuários?", "Esta opção vale para todas as contas deste computador e precisa de permissão de administrador.") {
            rebuild();
            return;
        }
        wc::admin_ps(&hklm_dword(key, name, if on { liga } else { 1 - liga.min(1) }));
    }, detail)
}

// ================= Som > Efeitos Sonoros
const SONS: [&str; 14] = ["Basso", "Blow", "Bottle", "Frog", "Funk", "Glass", "Hero", "Morse", "Ping", "Pop", "Purr", "Sosumi", "Submarine", "Tink"];
/// os eventos do Windows que tocam o "som de alerta" (MessageBeep e as caixas de mensagem)
const EVENTOS: [&str; 5] = [".Default", "SystemAsterisk", "SystemExclamation", "SystemHand", "SystemQuestion"];
const EV: &str = "AppEvents\\Schemes\\Apps\\.Default";
fn pasta_sons() -> std::path::PathBuf {
    let bin = std::path::PathBuf::from(bin_dir());
    let p = bin.parent().map(|x| x.join("sons").join("mac")).unwrap_or_default();
    if p.exists() {
        return p;
    }
    // compilado (target\release): os sons do pacote em dist
    bin.ancestors().map(|a| a.join("dist").join("WacOS-Rust").join("sons").join("mac")).find(|x| x.exists()).unwrap_or(p)
}
fn alerta_atual() -> i32 {
    let v = wc::sz(HKEY_CURRENT_USER, &format!("{EV}\\.Default\\.Current"), "").unwrap_or_default().to_lowercase();
    SONS.iter().position(|s| v.ends_with(&format!("\\{}.wav", s.to_lowercase()))).map(|i| i as i32 + 1).unwrap_or(0)
}
fn toca(arquivo: &str) {
    use comum::windows::Win32::Media::Audio::*;
    let w_ = wz(arquivo);
    unsafe {
        let _ = PlaySoundW(pc(&w_), None, SND_FILENAME | SND_ASYNC | SND_NODEFAULT);
    }
}
fn set_alerta(i: i32) {
    for ev in EVENTOS {
        let k = format!("{EV}\\{ev}");
        let arq = if i <= 0 {
            // o padrão do Windows fica na subchave .Default de cada evento
            wc::sz(HKEY_CURRENT_USER, &format!("{k}\\.Default"), "").unwrap_or_default()
        } else {
            pasta_sons().join(format!("{}.wav", SONS[(i - 1) as usize])).to_string_lossy().to_string()
        };
        unsafe {
            let (kw, vw) = (wz(&format!("{k}\\.Current")), wz(&arq));
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, pc(&kw), PCWSTR::null(), REG_EXPAND_SZ.0, Some(vw.as_ptr() as *const _), (vw.len() * 2) as u32);
        }
    }
    let atual = wc::sz(HKEY_CURRENT_USER, &format!("{EV}\\.Default\\.Current"), "").unwrap_or_default();
    if !atual.is_empty() {
        toca(&atual);
    }
}
const BOOT: &str = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Authentication\\LogonUI\\BootAnimation";
pub fn efeitos_sonoros() -> Group {
    let mut opts = vec![tr("Padrão do Windows")];
    opts.extend(SONS.iter().map(|s| s.to_string()));
    let mut alerta = popup_v("Som de alerta", opts, alerta_atual, |i| {
        set_alerta(i);
        rebuild();
    });
    alerta.literal_value = true;
    let mut rows = vec![alerta];
    // o volume de alerta do Mac é o da sessão "Sons do Sistema" do mixer
    if let Some(s) = crate::w_som::sessoes().into_iter().find(|s| s.sistema) {
        let (k1, k2) = (s.chave.clone(), s.chave.clone());
        rows.push(slider("Volume de alerta", 0.0, 1.0, move || crate::w_som::volume(&k1), move |v| crate::w_som::set_volume(&k2, v), &g1(0xE993), &g1(0xE995)));
    }
    rows.push(admin_toggle("Tocar som ao ligar", BOOT, "DisableStartupSound", 1, 0, ""));
    rows.push(flag_ajuste("Tocar efeitos sonoros da interface", "sons_interface", "1", "Lixeira, captura de tela, arrastar do Dock e outros sons do WacOS"));
    rows.push(flag_ajuste("Tocar som ao mudar o volume", "som_volume_feedback", "1", ""));
    rows.push(button("Sons de cada evento do Windows", "Abrir no Windows…", || {
        shell_open("control.exe", Some("mmsys.cpl,,2"));
    }, ""));
    g(rows, "Efeitos Sonoros", "")
}

// ================= Tela Bloqueada (layout do macOS 27)
const SUB_VIDEO: GUID = GUID::from_u128(0x7516b95f_f776_4464_8c53_06167f40cc99);
const VIDEOIDLE: GUID = GUID::from_u128(0x3c0bc021_c8a8_4e07_a973_6b14cbcb2b7e);
const SUB_NONE: GUID = GUID::from_u128(0xfea3413e_7e05_4911_9a71_700331f1c294);
const CONSOLELOCK: GUID = GUID::from_u128(0x0e796bdb_100d_47d6_a2d5_f7d2daa51f51);
const POL: &str = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Policies\\System";
fn tela_off(label: &str, bateria: bool) -> Row {
    popup_v(label, minute_labels("Após "), move || {
        let s = crate::w_energia::le(&SUB_VIDEO, &VIDEOIDLE).map(|(a, d)| if bateria { d } else { a }).unwrap_or(0);
        minute_index((s / 60) as i32)
    }, move |i| {
        crate::w_energia::grava(&SUB_VIDEO, &VIDEOIDLE, bateria, (MINUTES[i.clamp(0, MINUTES.len() as i32 - 1) as usize] * 60) as u32);
        rebuild();
    })
}
fn exige_senha() -> bool {
    crate::w_energia::le(&SUB_NONE, &CONSOLELOCK).map(|(a, d)| a != 0 || d != 0).unwrap_or(true)
}
/// grava direto; devolve false se o Windows não deixou (o CONSOLELOCK do plano costuma pedir administrador)
fn set_exige_senha_direto(on: bool) -> bool {
    crate::w_energia::grava(&SUB_NONE, &CONSOLELOCK, false, on as u32);
    crate::w_energia::grava(&SUB_NONE, &CONSOLELOCK, true, on as u32);
    // o protetor de tela também pede a senha (como no Mac: "depois que o protetor começar ou a tela desligar")
    wc::set_sz(HKEY_CURRENT_USER, "Control Panel\\Desktop", "ScreenSaverIsSecure", if on { "1" } else { "0" });
    exige_senha() == on
}
fn set_exige_senha(on: bool) {
    if set_exige_senha_direto(on) {
        return;
    }
    if wc::confirma("Mudar a senha ao acordar?", "O Windows pede permissão de administrador para mudar isto.") {
        let v = on as u32;
        wc::admin_ps(&format!("powercfg /SETACVALUEINDEX SCHEME_CURRENT SUB_NONE CONSOLELOCK {v}; powercfg /SETDCVALUEINDEX SCHEME_CURRENT SUB_NONE CONSOLELOCK {v}; powercfg /SETACTIVE SCHEME_CURRENT"));
    }
}
fn mensagem() -> String {
    wc::sz(HKEY_LOCAL_MACHINE, POL, "legalnoticetext").unwrap_or_default()
}
const FONTES_BLOQ: [&str; 9] = ["", "SF Pro Display", "SF Pro Rounded", "Segoe UI", "Arial", "Bahnschrift", "Georgia", "Cambria", "Times New Roman"];
fn escolhe_imagem() -> Option<String> {
    use comum::windows::Win32::System::Com::*;
    use comum::windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use comum::windows::Win32::UI::Shell::*;
    unsafe {
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let (n, f) = (wz(&tr("Imagens")), wz("*.jpg;*.jpeg;*.png;*.bmp;*.heic;*.webp"));
        let _ = d.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: pc(&n), pszSpec: pc(&f) }]);
        d.Show(crate::window()).ok()?;
        let p = d.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = from_w(p.as_wide());
        CoTaskMemFree(Some(p.0 as *const std::ffi::c_void));
        Some(s)
    }
}
/// o visual da tela de bloqueio do WacOS (ajustes bloqueio_*, lidos pelo bloqueio.rs do Shell)
fn visual_wacos() -> Vec<Row> {
    let fundo = setting("bloqueio_fundo", "");
    let mut f = button("Imagem de fundo", if fundo.is_empty() { "Escolher…" } else { "Trocar…" }, || {
        if let Some(c) = escolhe_imagem() {
            set_setting("bloqueio_fundo", &c);
            rebuild();
        }
    }, if fundo.is_empty() { "Usa o papel de parede da mesa" } else { "" });
    if !fundo.is_empty() {
        f.detail = fundo.rsplit('\\').next().unwrap_or("").to_string();
        f.literal_value = true;
    }
    let mut rows = vec![
        popup("Estilo", &["macOS 26", "Clássico"], || (setting("bloqueio_estilo", "serifa") == "classico") as i32, |i| {
            set_setting("bloqueio_estilo", if i == 1 { "classico" } else { "serifa" });
        }),
        popup("Fonte do relógio e da data", &["Automática (New York ou Georgia)", "SF Pro Display", "SF Pro Rounded", "Segoe UI", "Arial", "Bahnschrift", "Georgia", "Cambria", "Times New Roman"], || {
            let a = setting("bloqueio_fonte", "");
            FONTES_BLOQ.iter().position(|x| *x == a).unwrap_or(0) as i32
        }, |i| set_setting("bloqueio_fonte", FONTES_BLOQ[i.clamp(0, FONTES_BLOQ.len() as i32 - 1) as usize])),
        f,
    ];
    if !fundo.is_empty() {
        rows.push(button("Voltar ao papel de parede da mesa", "Restaurar", || {
            set_setting("bloqueio_fundo", "");
            rebuild();
        }, ""));
    }
    rows.push(flag_ajuste("Desfocar o papel de parede", "bloqueio_desfoque", "0", "Fundo borrado, como no Mac quando o papel de parede é movimentado"));
    rows.push(flag_ajuste("Mostrar a bateria sob o relógio", "bloqueio_bateria", "1", "Só aparece em computador com bateria"));
    rows.push(button("Prévia ao vivo", "Abrir prévia", || {
        let exe = std::path::Path::new(&bin_dir()).join("WacOSShell.exe");
        shell_open(&exe.to_string_lossy(), Some("--previa-bloqueio"));
    }, "Mostra a tela de bloqueio sem bloquear nem sair da sessão; Esc fecha"));
    rows
}
pub fn tela_bloqueada() -> Page {
    let mut p = Page::default();
    let bateria = crate::sistema::has_battery().is_some();
    let mut topo = vec![];
    if bateria {
        topo.push(tela_off("Desligar a tela na bateria quando inativo", true));
        topo.push(tela_off("Desligar a tela no adaptador de energia quando inativo", false));
    } else {
        topo.push(tela_off("Desligar a tela quando inativo", false));
    }
    topo.push(popup("Exigir senha depois que o protetor de tela começar ou a tela desligar", &["Imediatamente", "Nunca"], || if exige_senha() { 0 } else { 1 }, |i| {
        if i == 1 && !wc::confirma("Não exigir a senha?", "Qualquer pessoa perto do computador poderá usá-lo quando ele acordar.") {
            rebuild();
            return;
        }
        set_exige_senha(i == 0);
        rebuild();
    }));
    p.groups.push(g0(topo));
    p.groups.push(g(visual_wacos(), "Visual da Tela Bloqueada do WacOS", "Vale na prévia e na tela bloqueada do WacOS. A prévia abre ao vivo, sem bloquear nem sair da sessão (Esc fecha)."));
    let msg = mensagem();
    let tem_msg = !msg.is_empty();
    let mut m = button("Mostrar mensagem quando bloqueado", "Definir…", move || {
        let atual = mensagem();
        crate::ask_text(&tr("Mensagem na tela bloqueada"), &tr("Aparece antes de entrar na sessão. Deixe em branco para tirar."), "OK", false, Rc::new(|t: String| {
            if !wc::confirma("Mudar para todos os usuários?", "Esta opção vale para todas as contas deste computador e precisa de permissão de administrador.") {
                return;
            }
            let t = t.trim().replace('\'', "''");
            let titulo = if t.is_empty() { String::new() } else { tr("Mensagem") };
            wc::admin_ps(&format!("Set-ItemProperty -Path 'HKLM:\\{POL}' -Name legalnoticecaption -Value '{}'; Set-ItemProperty -Path 'HKLM:\\{POL}' -Name legalnoticetext -Value '{t}'", titulo.replace('\'', "''")));
        }), &atual);
    }, &msg);
    m.literal_value = tem_msg;
    p.groups.push(g0(vec![
        m,
        admin_toggle("Mostrar o nome e a foto do usuário", POL, "DontDisplayLastUserName", 0, 0, "Desligado, a janela de início de sessão pede o nome e a senha"),
    ]));
    p.groups.push(g(vec![
        admin_toggle("Mostrar os botões Repousar, Reiniciar e Desligar", POL, "ShutdownWithoutLogon", 1, 1, ""),
    ], "Na Tela de Início de Sessão", ""));
    p.groups.push(g(vec![
        toggle("Bloqueio dinâmico", || wc::dword_or(HKEY_CURRENT_USER, "Software\\Microsoft\\Windows NT\\CurrentVersion\\Winlogon", "EnableGoodbye", 0) != 0, |on| {
            wc::set_dword(HKEY_CURRENT_USER, "Software\\Microsoft\\Windows NT\\CurrentVersion\\Winlogon", "EnableGoodbye", on as u32);
        }, "Bloqueia o computador quando o celular emparelhado por Bluetooth se afasta"),
        wc::so_windows("Imagem e status na tela de bloqueio do Windows", "ms-settings:lockscreen", ""),
    ], "Do Windows", ""));
    p
}

// ================= Game Center (Jogos)
const GB: &str = "Software\\Microsoft\\GameBar";
const DVR: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\GameDVR";
fn hkcu_flag(label: &str, key: &'static str, name: &'static str, def: u32, detail: &str) -> Row {
    toggle(label, move || wc::dword_or(HKEY_CURRENT_USER, key, name, def) != 0, move |on| {
        wc::set_dword(HKEY_CURRENT_USER, key, name, on as u32);
    }, detail)
}
pub fn jogos() -> Page {
    let mut p = Page::default();
    p.groups.push(g(vec![
        hkcu_flag("Modo de Jogo", GB, "AutoGameModeEnabled", 1, "O Windows dá prioridade ao jogo e segura as atualizações enquanto você joga"),
        hkcu_flag("Abrir a Barra de Jogo com o botão do controle", GB, "UseNexusForGameBarEnabled", 1, ""),
        button("Controles de Jogo", "Abrir…", || {
            shell_open("control.exe", Some("joy.cpl"));
        }, "Testar e calibrar controles"),
    ], "Jogos", ""));
    p.groups.push(g(vec![
        toggle("Capturas da Barra de Jogo", || wc::dword_or(HKEY_CURRENT_USER, DVR, "AppCaptureEnabled", 1) != 0, |on| {
            wc::set_dword(HKEY_CURRENT_USER, DVR, "AppCaptureEnabled", on as u32);
            wc::set_dword(HKEY_CURRENT_USER, "System\\GameConfigStore", "GameDVR_Enabled", on as u32);
            rebuild();
        }, "Gravar a tela e tirar fotos dos jogos pelo Win+G"),
        hkcu_flag("Gravar o que aconteceu", DVR, "HistoricalCaptureEnabled", 0, "Guarda os últimos minutos do jogo para salvar depois"),
        hkcu_flag("Gravar o áudio junto", DVR, "AudioCaptureEnabled", 1, ""),
        button("Pasta das capturas", "Mostrar", || {
            let v = crate::sistema::known_folder(&comum::windows::Win32::UI::Shell::FOLDERID_Videos).unwrap_or_default();
            let c = std::path::Path::new(&v).join("Captures");
            let _ = std::fs::create_dir_all(&c);
            shell_open(&c.to_string_lossy(), None);
        }, ""),
    ], "Capturas", ""));
    p.groups.push(g0(vec![
        uri("Barra de Jogo", "ms-settings:gaming-gamebar", 0xE7FC, C_GREEN),
        wc::so_windows("Mais opções de captura", "ms-settings:gaming-gamedvr", "Qualidade, quadros por segundo e duração"),
    ]));
    p
}

// ================= Geral > AirDrop e Continuidade
const CDP: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\CDP";
pub fn airdrop() -> Page {
    let mut p = Page::default();
    p.groups.push(g(vec![
        popup("AirDrop", &["Ninguém", "Só os meus dispositivos", "Todos por perto"], || wc::dword_or(HKEY_CURRENT_USER, CDP, "NearShareChannelUserAuthzPolicy", 0).min(2) as i32, |i| {
            wc::set_dword(HKEY_CURRENT_USER, CDP, "NearShareChannelUserAuthzPolicy", i.clamp(0, 2) as u32);
        }),
        note("No Windows, o AirDrop é o Compartilhamento por Proximidade: manda arquivos e links por Bluetooth e Wi‑Fi para outros PCs."),
        wc::so_windows("Onde salvar os arquivos recebidos", "ms-settings:crossdevice", ""),
    ], "AirDrop", ""));
    p.groups.push(g(vec![
        toggle("Continuar entre dispositivos", || wc::dword_or(HKEY_CURRENT_USER, CDP, "CdpSessionUserAuthzPolicy", 1) != 0, |on| {
            wc::set_dword(HKEY_CURRENT_USER, CDP, "CdpSessionUserAuthzPolicy", on as u32);
        }, "Como o Handoff: apps e sites abertos num dispositivo continuam no outro"),
        wc::so_windows("Celular", "ms-settings:mobile-devices", "Mensagens, chamadas e fotos do celular no computador (Phone Link)"),
    ], "Continuidade", ""));
    p
}

// ================= Geral > Compartilhamento
fn nome_pc() -> String {
    crate::sistema::about().computer.clone()
}
fn area_remota_disponivel() -> bool {
    let ed = wc::sz(HKEY_LOCAL_MACHINE, "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion", "EditionID").unwrap_or_default().to_lowercase();
    !ed.starts_with("core")
}
const TS: &str = "SYSTEM\\CurrentControlSet\\Control\\Terminal Server";
pub fn compartilhamento() -> Page {
    let mut p = Page::default();
    let nome = nome_pc();
    let mut n = button("Nome do computador", "Editar…", move || {
        let atual = nome_pc();
        crate::ask_text(&tr("Nome do computador"), &tr("Até 15 letras, números e hífens. Vale depois de reiniciar."), "OK", false, Rc::new(|t: String| {
            let t: String = t.trim().chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(15).collect();
            if t.is_empty() || !wc::confirma("Renomear o computador?", "Precisa de permissão de administrador. O nome novo aparece na rede depois de reiniciar.") {
                return;
            }
            wc::admin_ps(&format!("Rename-Computer -NewName '{t}' -Force"));
        }), &atual);
    }, &nome);
    n.literal_value = true;
    let mut rows = vec![n];
    if area_remota_disponivel() {
        rows.push(toggle("Área de Trabalho Remota", || wc::dword_or(HKEY_LOCAL_MACHINE, TS, "fDenyTSConnections", 1) == 0, |on| {
            if !wc::confirma("Mudar a Área de Trabalho Remota?", "Ligada, outros computadores da rede podem entrar neste com a sua senha. Precisa de permissão de administrador.") {
                rebuild();
                return;
            }
            // o grupo de regras do firewall pelo id (o nome muda com o idioma)
            wc::admin_ps(&format!("Set-ItemProperty -Path 'HKLM:\\{TS}' -Name fDenyTSConnections -Value {}; {}-NetFirewallRule -Group '@FirewallAPI.dll,-28752' -ErrorAction SilentlyContinue", if on { 0 } else { 1 }, if on { "Enable" } else { "Disable" }));
        }, "Como o Compartilhamento de Tela e o Acesso Remoto do Mac"));
    }
    rows.push(button("Compartilhamento de Arquivos e Impressoras", "Abrir no Windows…", || {
        shell_open("control.exe", Some("/name Microsoft.NetworkAndSharingCenter /page Advanced"));
    }, "Pastas compartilhadas e descoberta de rede"));
    rows.push(wc::so_windows("Experiências Compartilhadas", "ms-settings:sharedexperiences", ""));
    p.groups.push(g0(rows));
    p
}

// ================= Geral > Preenchimento Automático e Senhas
pub fn senhas() -> Page {
    let mut p = Page::default();
    p.groups.push(g0(vec![
        button("Senhas salvas", "Abrir…", || {
            shell_open("control.exe", Some("/name Microsoft.CredentialManager"));
        }, "As senhas de sites e redes que o Windows guarda (Gerenciador de Credenciais)"),
        wc::so_windows("Chaves-senha", "ms-settings:savedpasskeys", "As chaves de acesso dos sites"),
        wc::so_windows("Windows Hello e Senha", "ms-settings:signinoptions", ""),
    ]));
    p
}

// ================= Usuários e Grupos: o tipo de cada conta
pub fn tipo_conta(nome: &str) -> String {
    use comum::windows::Win32::NetworkManagement::NetManagement::*;
    if crate::modo_foto() {
        return tr("Administrador"); // o perfil de exemplo ("Alex") das fotos
    }
    unsafe {
        let n = wz(nome);
        let mut buf: *mut u8 = std::ptr::null_mut();
        if NetUserGetInfo(PCWSTR::null(), pc(&n), 1, &mut buf) != 0 || buf.is_null() {
            return String::new();
        }
        let priv_ = (*(buf as *const USER_INFO_1)).usri1_priv;
        let _ = NetApiBufferFree(Some(buf as *const _));
        tr(if priv_ == USER_PRIV_ADMIN { "Administrador" } else if priv_ == USER_PRIV_GUEST { "Convidado" } else { "Padrão" })
    }
}

// ================= Experimental: as janelas do Windows no visual do Mac (outras sessões fizeram, sem opção aqui)
pub fn janelas_windows_mac() -> Group {
    g(vec![
        flag_ajuste("Alertas", "alertas_mac", "1", "As caixas de mensagem dos programas no alerta do Mac"),
        flag_ajuste("Copiar e mover arquivos", "progresso_mac", "1", "A janela de progresso do Windows na do Finder"),
        flag_ajuste("Substituir ou pular arquivos", "conflito_mac", "0", "A pergunta de arquivo repetido no alerta do Mac"),
        flag_ajuste("Desligar (Alt+F4 na mesa)", "desligar_mac", "0", ""),
        flag_ajuste("Executar (Win+R)", "executar_mac", "0", ""),
        flag_ajuste("Win+X", "winx_mac", "0", "O menu de links rápidos no menu do Mac"),
        flag_ajuste("Projetar (Win+P)", "projetar_mac", "0", ""),
        flag_ajuste("Propriedades dos arquivos", "propriedades_mac", "0", "Abre o Obter Informações do Finder"),
        flag_ajuste("Cores", "cores_mac", "0", "O Painel de Cores do Mac no lugar da janela Cor"),
        flag_ajuste("Fontes", "fontes_mac", "0", "O Painel de Fontes do Mac no lugar da janela Fonte"),
    ], "Janelas do Windows no visual do Mac", "Ficam de fora no tema Leopard.")
}

// ================= Geral: as linhas novas
pub fn linhas_geral() -> Vec<Row> {
    vec![
        link("AirDrop e Continuidade", || push_page("AirDrop e Continuidade", airdrop), 0xE72D, C_BLUE),
        link("Preenchimento Automático e Senhas", || push_page("Preenchimento Automático e Senhas", senhas), 0xE8D7, C_GRAY),
        link("Compartilhamento", || push_page("Compartilhamento", compartilhamento), 0xE72D, C_GRAY),
        link("Time Machine", || {
            let exe = format!("{}\\{}", bin_dir(), comum::nomes::EXE_TIMEMACHINE);
            shell_open(&exe, None);
        }, 0xE81C, C_GREEN),
    ]
}
#[allow(unused)]
fn _uso() {
    let _ = HWND::default();
}

// ================= --teste-ajustes=mac=<arquivo>: muda pelo mesmo código das páginas e devolve o valor lido
/// o valor cru (sem expandir %SystemRoot%) e o tipo, para devolver igual
fn cru(root: HKEY, key: &str, name: &str) -> Option<(Vec<u8>, u32)> {
    let (k, n) = (wz(key), wz(name));
    let np = if name.is_empty() { PCWSTR::null() } else { pc(&n) };
    unsafe {
        let (mut tipo, mut cb) = (REG_VALUE_TYPE::default(), 0u32);
        RegGetValueW(root, pc(&k), np, RRF_RT_ANY | RRF_NOEXPAND, Some(&mut tipo), None, Some(&mut cb)).ok().ok()?;
        let mut b = vec![0u8; cb as usize];
        RegGetValueW(root, pc(&k), np, RRF_RT_ANY | RRF_NOEXPAND, Some(&mut tipo), Some(b.as_mut_ptr() as *mut _), Some(&mut cb)).ok().ok()?;
        b.truncate(cb as usize);
        Some((b, tipo.0))
    }
}
fn devolve(root: HKEY, key: &str, name: &str, v: &Option<(Vec<u8>, u32)>) {
    let (k, n) = (wz(key), wz(name));
    let np = if name.is_empty() { PCWSTR::null() } else { pc(&n) };
    unsafe {
        match v {
            Some((b, t)) => {
                let _ = RegSetKeyValueW(root, pc(&k), np, *t, Some(b.as_ptr() as *const _), b.len() as u32);
            }
            None => {
                let _ = RegDeleteKeyValueW(root, pc(&k), np);
            }
        }
    }
}
pub fn teste(out: &str) -> i32 {
    let mut r = String::new();
    let mut falhas = 0;
    // som de alerta: os 5 eventos
    let antes: Vec<_> = EVENTOS.iter().map(|e| cru(HKEY_CURRENT_USER, &format!("{EV}\\{e}\\.Current"), "")).collect();
    r += &format!("alerta antes: {} ({:?})\n", alerta_atual(), wc::sz(HKEY_CURRENT_USER, &format!("{EV}\\.Default\\.Current"), ""));
    let quer = if alerta_atual() == 6 { 2 } else { 6 };
    set_alerta(quer);
    r += &format!("  mudou para {quer}: leu {}\n", alerta_atual());
    if alerta_atual() != quer {
        falhas += 1;
    }
    for (e, v) in EVENTOS.iter().zip(antes.iter()) {
        devolve(HKEY_CURRENT_USER, &format!("{EV}\\{e}\\.Current"), "", v);
    }
    let iguais = EVENTOS.iter().zip(antes.iter()).all(|(e, v)| cru(HKEY_CURRENT_USER, &format!("{EV}\\{e}\\.Current"), "") == *v);
    r += &format!("  devolvido igual: {iguais}\n");
    if !iguais {
        falhas += 1;
    }
    // exigir senha (CONSOLELOCK na tomada e na bateria) e o ScreenSaverIsSecure
    let cl = crate::w_energia::le(&SUB_NONE, &CONSOLELOCK);
    let ss = cru(HKEY_CURRENT_USER, "Control Panel\\Desktop", "ScreenSaverIsSecure");
    r += &format!("exigir senha antes: {} {cl:?}\n", exige_senha());
    let e0 = exige_senha();
    let direto = set_exige_senha_direto(!e0);
    let cl2 = crate::w_energia::le(&SUB_NONE, &CONSOLELOCK);
    // sem administrador o Windows recusa o CONSOLELOCK: a página então pede a confirmação e grava elevado
    r += &format!("  direto: {} {cl2:?}{}\n", exige_senha(), if direto { "" } else { " (precisa de administrador: a página pede e usa o powercfg elevado)" });
    if let Some((ac, dc)) = cl {
        crate::w_energia::grava(&SUB_NONE, &CONSOLELOCK, false, ac);
        crate::w_energia::grava(&SUB_NONE, &CONSOLELOCK, true, dc);
    }
    devolve(HKEY_CURRENT_USER, "Control Panel\\Desktop", "ScreenSaverIsSecure", &ss);
    let ok = crate::w_energia::le(&SUB_NONE, &CONSOLELOCK) == cl && cru(HKEY_CURRENT_USER, "Control Panel\\Desktop", "ScreenSaverIsSecure") == ss;
    r += &format!("  devolvido igual: {ok}\n");
    if !ok {
        falhas += 1;
    }
    // AirDrop (Compartilhamento por Proximidade)
    let nd = cru(HKEY_CURRENT_USER, CDP, "NearShareChannelUserAuthzPolicy");
    let v0 = wc::dword_or(HKEY_CURRENT_USER, CDP, "NearShareChannelUserAuthzPolicy", 0);
    wc::set_dword(HKEY_CURRENT_USER, CDP, "NearShareChannelUserAuthzPolicy", if v0 == 1 { 2 } else { 1 });
    r += &format!("airdrop antes {v0}, mudou para {}\n", wc::dword_or(HKEY_CURRENT_USER, CDP, "NearShareChannelUserAuthzPolicy", 0));
    devolve(HKEY_CURRENT_USER, CDP, "NearShareChannelUserAuthzPolicy", &nd);
    let ok = cru(HKEY_CURRENT_USER, CDP, "NearShareChannelUserAuthzPolicy") == nd;
    r += &format!("  devolvido igual: {ok}\n");
    if !ok {
        falhas += 1;
    }
    r += &format!("tipo da conta: {}\nsom ao ligar (DisableStartupSound): {:?}\nnome: {}\n", tipo_conta(&crate::sistema::about().user), wc::dword(HKEY_LOCAL_MACHINE, BOOT, "DisableStartupSound"), nome_pc());
    r += &format!("falhas: {falhas}\n");
    let _ = std::fs::write(out, r);
    falhas
}
