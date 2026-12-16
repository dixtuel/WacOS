//! O mapa dos links ms-settings: (e dos ids de --pagina=) para a página equivalente do nosso Ajustes, com a subpágina
//! quando houver. Vale para `WacOSSettings.exe ms-settings:...`, para o Shell (Win+I, links do Spotlight, da Central
//! e da barra de menus) e para o Configurações do Windows que o Shell troca pelo nosso quando o ajuste
//! "ajustes_no_lugar_windows" está ligado. O prefixo mais longo ganha; o que não está aqui abre em Geral.
#![allow(dead_code)]

use crate::modelo::Page;
use crate::paginas::push_page;

#[derive(Clone, Copy)]
pub enum Sub {
    Nada,
    Pagina(&'static str, fn() -> Page),
    Privacidade(&'static str),
    Armazenamento,
    Instalados,
    HistoricoWU,
    OpcoesWU,
    OpcionaisWU,
}
use Sub::*;

fn sobre() -> Page {
    crate::paginas::sobre()
}
fn inicio() -> Page {
    crate::paginas::inicio()
}

/// (prefixo do link ou id, painel da barra lateral, subpágina)
pub fn tabela() -> Vec<(&'static str, &'static str, Sub)> {
    let apps = Pagina("Aplicativos", crate::w_apps::pagina);
    let wu = Pagina("Atualização de Software", crate::paginas::atualizacao);
    let hora = Pagina("Data e Hora", crate::w_hora::data_hora);
    let idioma = Pagina("Idioma e Região", crate::w_hora::idioma_regiao);
    let proxy = Pagina("Proxies", crate::w_rede::proxies);
    vec![
        // ids próprios (--pagina=)
        ("apps", "geral", apps),
        ("aplicativos", "geral", apps),
        ("instalados", "geral", Instalados),
        ("windowsupdate", "geral", wu),
        ("datahora", "geral", hora),
        ("idiomaregiao", "geral", idioma),
        ("proxies", "rede", proxy),
        ("sobre", "geral", Pagina("Sobre", sobre)),
        ("camera", "privacidade", Privacidade("webcam")),
        ("microfone", "privacidade", Privacidade("microphone")),
        ("localizacao", "privacidade", Privacidade("location")),
        ("historicowu", "geral", HistoricoWU),
        ("opcoeswu", "geral", OpcoesWU),
        ("opcionaiswu", "geral", OpcionaisWU),
        ("airdrop", "geral", Pagina("AirDrop e Continuidade", crate::w_mac::airdrop)),
        ("compartilhamento", "geral", Pagina("Compartilhamento", crate::w_mac::compartilhamento)),
        ("senhas", "geral", Pagina("Preenchimento Automático e Senhas", crate::w_mac::senhas)),
        ("graficos", "telas", Pagina("Gráficos", crate::w_tela::graficos)),
        ("redesconhecidas", "wifi", Pagina("Redes Conhecidas", crate::w_rede::redes_conhecidas)),
        // Sistema
        ("ms-settings:display", "telas", Nada),
        ("ms-settings:screenrotation", "telas", Nada),
        ("ms-settings:nightlight", "telas", Nada),
        ("ms-settings:display-advancedgraphics", "telas", Pagina("Gráficos", crate::w_tela::graficos)),
        ("ms-settings:project", "telas", Nada),
        ("ms-settings:sound", "som", Nada),
        ("ms-settings:apps-volume", "som", Nada),
        ("ms-settings:notifications", "notificacoes", Nada),
        ("ms-settings:quiethours", "foco", Nada),
        ("ms-settings:quietmoments", "foco", Nada),
        ("ms-settings:focus", "foco", Nada),
        ("ms-settings:powersleep", "energia", Nada),
        ("ms-settings:batterysaver", "energia", Nada),
        ("ms-settings:energyrecommendations", "energia", Nada),
        ("ms-settings:storage", "geral", Armazenamento),
        ("ms-settings:disksandvolumes", "geral", Armazenamento),
        ("ms-settings:savelocations", "geral", Armazenamento),
        ("ms-settings:multitasking", "dock", Nada),
        ("ms-settings:clipboard", "teclado", Nada),
        ("ms-settings:about", "geral", Pagina("Sobre", sobre)),
        ("ms-settings:crossdevice", "geral", Pagina("AirDrop e Continuidade", crate::w_mac::airdrop)),
        ("ms-settings:nearbysharing", "geral", Pagina("AirDrop e Continuidade", crate::w_mac::airdrop)),
        ("ms-settings:sharedexperiences", "geral", Pagina("Compartilhamento", crate::w_mac::compartilhamento)),
        ("ms-settings:savedpasskeys", "geral", Pagina("Preenchimento Automático e Senhas", crate::w_mac::senhas)),
        ("ms-settings:remotedesktop", "geral", Pagina("Compartilhamento", crate::w_mac::compartilhamento)),
        ("ms-settings:troubleshoot", "geral", Nada),
        ("ms-settings:recovery", "geral", Nada),
        ("ms-settings:activation", "geral", Pagina("Sobre", sobre)),
        ("ms-settings:optionalfeatures", "geral", apps),
        // Bluetooth e dispositivos
        ("ms-settings:bluetooth", "bluetooth", Nada),
        ("ms-settings:connecteddevices", "bluetooth", Nada),
        ("ms-settings:devices", "bluetooth", Nada),
        ("ms-settings:camera", "bluetooth", Nada),
        ("ms-settings:pen", "bluetooth", Nada),
        ("ms-settings:autoplay", "bluetooth", Nada),
        ("ms-settings:usb", "bluetooth", Nada),
        ("ms-settings:mobile-devices", "bluetooth", Nada),
        ("ms-settings:printers", "impressoras", Nada),
        ("ms-settings:mousetouchpad", "mouse", Nada),
        ("ms-settings:devices-touchpad", "trackpad", Nada),
        ("ms-settings:typing", "teclado", Nada),
        ("ms-settings:devicestyping", "teclado", Nada),
        // Rede e internet
        ("ms-settings:network", "rede", Nada),
        ("ms-settings:network-wifi", "wifi", Nada),
        ("ms-settings:network-wifisettings", "wifi", Nada),
        ("ms-settings:availablenetworks", "wifi", Nada),
        ("ms-settings:network-proxy", "rede", proxy),
        // Personalização
        ("ms-settings:personalization", "fundo", Nada),
        ("ms-settings:personalization-background", "fundo", Nada),
        ("ms-settings:personalization-colors", "aparencia", Nada),
        ("ms-settings:colors", "aparencia", Nada),
        ("ms-settings:themes", "aparencia", Nada),
        ("ms-settings:fonts", "aparencia", Nada),
        ("ms-settings:lockscreen", "bloqueio", Nada),
        ("ms-settings:personalization-start", "dock", Nada),
        ("ms-settings:taskbar", "dock", Nada),
        ("ms-settings:personalization-textinput", "teclado", Nada),
        ("ms-settings:personalization-touchkeyboard", "teclado", Nada),
        ("ms-settings:deviceusage", "geral", Nada),
        // Aplicativos
        ("ms-settings:appsfeatures", "geral", Instalados),
        ("ms-settings:installed-apps", "geral", Instalados),
        ("ms-settings:defaultapps", "geral", apps),
        ("ms-settings:appsforwebsites", "geral", apps),
        ("ms-settings:maps", "geral", apps),
        ("ms-settings:videoplayback", "geral", apps),
        ("ms-settings:startupapps", "geral", Pagina("Itens de Início", inicio)),
        // Contas
        ("ms-settings:yourinfo", "conta", Nada),
        ("ms-settings:accounts", "conta", Nada),
        ("ms-settings:emailandaccounts", "contas", Nada),
        ("ms-settings:workplace", "contas", Nada),
        ("ms-settings:signinoptions", "senha", Nada),
        ("ms-settings:otherusers", "usuarios", Nada),
        ("ms-settings:family-group", "tempo", Nada),
        ("ms-settings:backup", "nuvem", Nada),
        ("ms-settings:sync", "nuvem", Nada),
        // Hora e idioma
        ("ms-settings:dateandtime", "geral", hora),
        ("ms-settings:regionlanguage", "geral", idioma),
        ("ms-settings:regionformatting", "geral", idioma),
        ("ms-settings:region", "geral", idioma),
        ("ms-settings:keyboard", "teclado", Nada),
        ("ms-settings:speech", "inteligencia", Nada),
        // Jogos
        ("ms-settings:gaming", "jogos", Nada),
        ("ms-settings:quietmomentsgame", "jogos", Nada),
        // Acessibilidade
        ("ms-settings:easeofaccess", "acessibilidade", Nada),
        ("ms-settings:accessibility", "acessibilidade", Nada),
        // Privacidade e segurança
        ("ms-settings:privacy", "privacidade", Nada),
        ("ms-settings:privacy-location", "privacidade", Privacidade("location")),
        ("ms-settings:privacy-webcam", "privacidade", Privacidade("webcam")),
        ("ms-settings:privacy-microphone", "privacidade", Privacidade("microphone")),
        ("ms-settings:privacy-notifications", "privacidade", Privacidade("userNotificationListener")),
        ("ms-settings:privacy-accountinfo", "privacidade", Privacidade("userAccountInformation")),
        ("ms-settings:privacy-contacts", "privacidade", Privacidade("contacts")),
        ("ms-settings:privacy-calendar", "privacidade", Privacidade("appointments")),
        ("ms-settings:privacy-phonecalls", "privacidade", Privacidade("phoneCall")),
        ("ms-settings:privacy-callhistory", "privacidade", Privacidade("phoneCallHistory")),
        ("ms-settings:privacy-email", "privacidade", Privacidade("email")),
        ("ms-settings:privacy-messaging", "privacidade", Privacidade("chat")),
        ("ms-settings:privacy-radios", "privacidade", Privacidade("radios")),
        ("ms-settings:privacy-customdevices", "privacidade", Privacidade("bluetoothSync")),
        ("ms-settings:privacy-documents", "privacidade", Privacidade("documentsLibrary")),
        ("ms-settings:privacy-pictures", "privacidade", Privacidade("picturesLibrary")),
        ("ms-settings:privacy-videos", "privacidade", Privacidade("videosLibrary")),
        ("ms-settings:privacy-musiclibrary", "privacidade", Privacidade("musicLibrary")),
        ("ms-settings:privacy-broadfilesystemaccess", "privacidade", Privacidade("broadFileSystemAccess")),
        ("ms-settings:privacy-graphicscaptureprogrammatic", "privacidade", Privacidade("graphicsCaptureProgrammatic")),
        ("ms-settings:privacy-motion", "privacidade", Privacidade("activity")),
        ("ms-settings:findmydevice", "privacidade", Nada),
        ("ms-settings:developers", "privacidade", Nada),
        ("ms-settings:deviceencryption", "privacidade", Nada),
        ("ms-settings:windowsdefender", "privacidade", Nada),
        // Pesquisa
        ("ms-settings:search", "spotlight", Nada),
        ("ms-settings:cortana", "spotlight", Nada),
        // Windows Update
        ("ms-settings:windowsupdate", "geral", wu),
        ("ms-settings:windowsupdate-history", "geral", HistoricoWU),
        ("ms-settings:windowsinsider", "geral", wu),
        ("ms-settings:windowsupdate-options", "geral", OpcoesWU),
        ("ms-settings:windowsupdate-activehours", "geral", OpcoesWU),
        ("ms-settings:delivery-optimization", "geral", OpcoesWU),
        ("ms-settings:windowsupdate-optionalupdates", "geral", OpcionaisWU),
    ]
}
/// (painel, subpágina) de um link ou id; None = não é nosso
pub fn resolve(id: &str) -> Option<(&'static str, Sub)> {
    let id = id.trim().to_lowercase();
    let id = id.split(['?', '#']).next().unwrap_or("").to_string();
    let t = tabela();
    let melhor = t.iter().filter(|(p, _, _)| if p.starts_with("ms-settings:") { id.starts_with(p) } else { id == *p }).max_by_key(|(p, _, _)| p.len());
    match melhor {
        Some((_, lado, sub)) => Some((lado, *sub)),
        None if id.starts_with("ms-settings:") => Some(("geral", Nada)),
        None => None,
    }
}
/// o painel da barra lateral (para sidebar_index_for)
pub fn lado(id: &str) -> Option<&'static str> {
    resolve(id).map(|x| x.0)
}
/// abre a subpágina, depois de o painel já estar escolhido
pub fn abre_sub(id: &str) -> bool {
    let Some((_, sub)) = resolve(id) else { return false };
    match sub {
        Nada => return false,
        Pagina(t, f) => push_page(t, f),
        Privacidade(cap) => return crate::w_priv::abre(cap),
        Armazenamento => crate::storage::open(),
        Instalados => {
            push_page("Aplicativos", crate::w_apps::pagina);
            push_page("Aplicativos Instalados", crate::w_apps::instalados);
        }
        OpcoesWU | OpcionaisWU => {
            push_page("Atualização de Software", crate::paginas::atualizacao);
            push_page("Opções Avançadas", crate::w_update::opcoes);
            if matches!(sub, OpcionaisWU) {
                push_page("Atualizações opcionais", crate::w_update::opcionais);
            }
        }
        HistoricoWU => {
            push_page("Atualização de Software", crate::paginas::atualizacao);
            push_page("Histórico de Atualizações", crate::w_update::historico);
        }
    }
    true
}
/// escolhe o painel e abre a subpágina; false se não for um id conhecido
pub fn abrir(id: &str) -> bool {
    let Some((lado, _)) = resolve(id) else { return false };
    crate::select_side_id(lado);
    abre_sub(id);
    true
}
