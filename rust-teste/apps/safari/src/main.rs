//! Safari do WacOS: um navegador de verdade (motor do WebView2, Chromium) com a interface do Safari novo, em três
//! visuais que seguem o tema dos Ajustes: Sequoia (Safari 18), Tahoe (Safari 26, Liquid Glass) e Golden Gate
//! (macOS 27). A moldura, as abas, a barra lateral, a Página Inicial, a Visão Geral das Abas e os Ajustes são
//! desenhados com Direct2D (comum::app2d); cada aba é um controlador do WebView2 dentro da janela.
//! Dados em %APPDATA%\Shell\Safari (dados.rs); cache e cookies do Chromium em %LOCALAPPDATA%\WacOS\Safari.
//! Teste: WacOSSafari.exe --foto saida.png --estilo sequoia|tahoe|golden --tema claro|escuro [--vista inicio|abas|ajustes|historico|lateral] [url]
#![windows_subsystem = "windows"]

mod chrome;
mod dados;
mod extensoes;
mod padrao;
mod texto;
mod ui;
mod web;

use std::collections::HashMap;

use comum::app2d::{self, *};
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use comum::windows::Win32::UI::Controls::MARGINS;
use comum::windows::Win32::UI::HiDpi::*;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;
use texto::t;
use webview2_com::Microsoft::Web::WebView2::Win32::*;

pub const WM_WEB: u32 = WM_APP + 40;
pub const WM_CMD: u32 = WM_APP + 41;
const WM_FIELDLOST: u32 = WM_APP + 77;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tema {
    Sequoia,
    Tahoe,
    Golden,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Vista {
    Pagina,
    VisaoAbas,
    Ajustes,
    Historico,
    /// Bookmarks > Edit Bookmarks
    Favoritos,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Secao {
    Abas,
    Grupos,
    Favoritos,
    Leitura,
    Historico,
}

#[derive(Default)]
pub struct Aba {
    pub id: u32,
    pub url: String,
    pub titulo: String,
    pub ctl: Option<ICoreWebView2Controller>,
    pub wv: Option<ICoreWebView2>,
    pub criando: bool,
    pub carregando: bool,
    pub voltar: bool,
    pub avancar: bool,
    /// mostrando a Página Inicial (sem página carregada)
    pub inicio: bool,
    pub icone: Option<Vec<u8>>,
    pub miniatura: Option<Vec<u8>>,
    pub cor: Option<Cor>,
    pub zoom: f64,
    pub leitor: bool,
    pub pendente: Option<String>,
    /// tocando som / muda (o alto-falante na aba)
    pub som: bool,
    pub mudo: bool,
    /// aba fixada: só o ícone, à esquerda, abre em toda janela nova
    pub fixada: bool,
}

pub struct Download {
    pub op: Option<ICoreWebView2DownloadOperation>,
    pub caminho: String,
    pub recebido: i64,
    pub total: i64,
    /// 0 baixando, 1 pronto, 2 interrompido
    pub estado: i32,
    pub pausado: bool,
}

#[derive(Default)]
pub struct Busca {
    pub texto: String,
    pub total: i32,
    pub atual: i32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Acao {
    Fechar,
    Minimizar,
    Ampliar,
    Lateral,
    Grupos,
    Voltar,
    Avancar,
    Endereco,
    MenuPagina,
    Recarregar,
    Compartilhar,
    NovaAba,
    VisaoAbas,
    Downloads,
    Aba(usize),
    FecharAba(usize),
    Link(u8, usize),
    Secao(Secao),
    Personalizar,
    BuscaAnterior,
    BuscaProxima,
    BuscaFim,
    BuscaCampo,
    Ajuste(u16),
    Perfil,
    PadraoNavegador,
    LimparHistorico,
    /// a aba dos Ajustes (Geral, Abas, Busca...)
    PainelAjustes(u8),
    /// botão de extensão na barra (índice em a().extensoes)
    Extensao(usize),
    /// faixa da Chrome Web Store: instalar a extensão da página
    InstalarExt,
    Som(usize),
    Sugestao(usize),
    /// uma pasta de favoritos (abre o menu com os itens)
    Pasta(usize),
    /// o campo de busca do Histórico
    BuscaHistorico,
    /// abrir a janela pop-up que foi bloqueada
    AbrirPopup,
    /// trocar para o grupo de abas (índice; usize::MAX = sem grupo)
    Grupo(usize),
    /// Editar Favoritos: (operação, índice) 0 abrir, 1 renomear, 2 mover, 3 apagar, 4 subir
    Fav(u8, usize),
    /// Editar Favoritos: 0 pasta nova, 1 importar HTML, 2 exportar HTML; 10+ renomear pasta, 30+ apagar pasta
    FavGeral(u8),
    Nada,
}

pub struct App {
    pub hwnd: HWND,
    pub tema: Tema,
    pub abas: Vec<Aba>,
    pub atual: usize,
    prox_id: u32,
    pub fechadas: Vec<String>,
    pub ajustes: dados::Ajustes,
    pub privado: bool,
    pub perfil: String,
    pub secao: Secao,
    /// a seção da barra lateral está aberta (clicar nela de novo recolhe)
    pub secao_aberta: bool,
    pub vista: Vista,
    pub busca: Option<Busca>,
    pub hits: Vec<(RectF, Acao)>,
    pub mouse: (f32, f32),
    pub ativo: bool,
    pub luzes: bool,
    pub tf: HashMap<&'static str, IDWriteTextFormat>,
    pub env: Option<ICoreWebView2Environment>,
    pub erro_motor: bool,
    pub downloads: Vec<Download>,
    pub favoritos: Vec<dados::Link>,
    pub leitura: Vec<dados::Link>,
    pub historico: Vec<dados::Link>,
    pub bitmaps: HashMap<(u32, u8), (usize, usize, ID2D1Bitmap)>,
    pub icones_dom: HashMap<String, Vec<u8>>,
    pub rolagem: f32,
    pub rolagem_total: f32,
    pub filtro: String,
    pub hmenu: HMENU,
    pub editando: bool,
    /// tela cheia de verdade (View > Enter Full Screen): a barra some e volta com o mouse no alto
    pub tela_cheia: bool,
    pub barra_revelada: bool,
    /// um vídeo da página pediu tela cheia (e se fomos nós que entramos em tela cheia por ele)
    pub video_cheio: bool,
    pub cheia_pelo_video: bool,
    pub posicao_antes: WINDOWPLACEMENT,
    /// sugestões do campo de endereço e a selecionada (-1: nenhuma)
    pub sugestoes: Vec<ui::Sugestao>,
    pub sug_sel: i32,
    /// arrastando uma aba (índice atual dela)
    pub arrastando: Option<usize>,
    pub fechadas_titulos: Vec<String>,
    /// extensões do perfil (o motor diz quais; o resto vem do manifest)
    pub extensoes: Vec<extensoes::Ext>,
    pub ext_carregadas: bool,
    /// ids da loja sendo baixados e o último erro
    pub instalando: Vec<String>,
    pub aviso_ext: String,
    /// a aba dos Ajustes: 0 Geral, 1 Abas, 2 Busca, 3 Privacidade, 4 Perfis, 5 Extensões, 6 Sincronização, 7 Avançado
    pub painel: u8,
    pub chrome_perfis: Vec<chrome::PerfilChrome>,
    pub aviso_import: String,
    /// até quando (GetTickCount) ignorar abas novas pedidas logo depois de instalar extensões importadas
    pub silencio_ate: u32,
    /// a última janela pop-up bloqueada (o campo mostra o aviso; clicar abre)
    pub popup_bloqueado: String,
    /// o Grupo de Abas desta janela ("" = sem grupo)
    pub grupo: String,
    /// rolagem da barra de abas (muitas abas)
    pub rolagem_abas: f32,
}
static A: Global<Option<App>> = Global::new(None);
pub fn a() -> &'static mut App {
    A.get().as_mut().unwrap()
}
impl App {
    pub fn aba(&self, id: u32) -> Option<&Aba> {
        self.abas.iter().find(|t| t.id == id)
    }
    pub fn aba_mut(&mut self, id: u32) -> Option<&mut Aba> {
        self.abas.iter_mut().find(|t| t.id == id)
    }
    pub fn cur(&mut self) -> &mut Aba {
        let i = self.atual.min(self.abas.len().saturating_sub(1));
        &mut self.abas[i]
    }
    /// o ProfileName do WebView2: cada perfil do Safari tem cookies e dados próprios
    pub fn perfil_motor(&self) -> String {
        let p: String = self.perfil.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        if p.is_empty() {
            "Personal".into()
        } else {
            p
        }
    }
}
pub fn tf(n: &str) -> &'static IDWriteTextFormat {
    &a().tf[n]
}
pub fn escuro() -> bool {
    app2d::dark()
}
pub fn invalidar() {
    app2d::invalidate();
}

// ------------------------------------------------------------------ tema
fn tema_atual() -> Tema {
    let s = semaforo::ler(false);
    if s.liquid && s.aqua {
        Tema::Golden
    } else if s.liquid {
        Tema::Tahoe
    } else {
        Tema::Sequoia
    }
}

// ------------------------------------------------------------------ abas
pub fn nova_aba(url: Option<&str>, ir: bool) -> usize {
    // Ajustes > Geral: janelas e abas novas abrem com a página inicial escolhida
    let home = a().ajustes.homepage.clone();
    let url = if url.is_none() && a().ajustes.abrir_aba == "home" && !home.is_empty() && !app2d::modo_foto() { Some(home.as_str()) } else { url };
    let id = a().prox_id;
    a().prox_id += 1;
    let mut t = Aba { id, inicio: url.is_none(), zoom: a().ajustes.zoom, ..Default::default() };
    if let Some(u) = url {
        t.url = u.to_string();
        t.pendente = Some(u.to_string());
        t.carregando = true;
    }
    let fix = a().abas.iter().take_while(|t| t.fixada).count();
    let i = if a().abas.is_empty() { 0 } else { (a().atual + 1).max(fix) };
    let i = i.min(a().abas.len());
    a().abas.insert(i, t);
    if url.is_some() {
        web::criar(id);
    }
    if ir {
        mostrar_aba(i);
    }
    reconstruir_menu();
    i
}

pub fn mostrar_aba(i: usize) {
    if i >= a().abas.len() {
        return;
    }
    if let Some(t) = a().abas.get(a().atual) {
        if let (Some(wv), false) = (t.wv.clone(), t.inicio) {
            web::capturar(t.id, &wv);
        }
    }
    a().atual = i;
    a().vista = Vista::Pagina;
    a().busca = None;
    posicionar();
    invalidar();
}

pub fn fechar_aba(i: usize) {
    if i >= a().abas.len() {
        return;
    }
    let t = a().abas.remove(i);
    if !t.url.is_empty() && !a().privado {
        a().fechadas.push(t.url.clone());
        a().fechadas_titulos.push(if t.titulo.is_empty() { dados::dominio(&t.url) } else { t.titulo.clone() });
    }
    if t.fixada {
        salvar_fixadas();
    }
    if let Some(c) = &t.ctl {
        web::fechar(c);
    }
    a().bitmaps.retain(|k, _| k.0 != t.id);
    if a().abas.is_empty() {
        unsafe {
            let _ = DestroyWindow(a().hwnd);
        }
        return;
    }
    if a().atual >= i && a().atual > 0 {
        a().atual -= 1;
    }
    mostrar_aba(a().atual.min(a().abas.len() - 1));
    reconstruir_menu();
}

/// abre o endereço (ou a busca) na aba atual
pub fn ir_para(texto: &str) {
    let url = dados::para_url(texto, &a().ajustes.motor);
    if url.is_empty() {
        return;
    }
    let t = a().cur();
    t.inicio = false;
    t.url = url.clone();
    t.carregando = true;
    t.leitor = false;
    if let Some(wv) = t.wv.clone() {
        web::navegar_wv(&wv, &url);
    } else {
        t.pendente = Some(url);
        let id = t.id;
        web::criar(id);
    }
    a().vista = Vista::Pagina;
    posicionar();
    invalidar();
}

/// o retângulo da página (DIP) e as bordas da janela-filha do WebView2
pub fn posicionar() {
    let l = ui::layout();
    let s_ = sc();
    // no modo --foto a janela fica escondida, mas o controlador continua "visível" para o Chromium desenhar a
    // página (a imagem vem do DevTools e é pintada no lugar da janela-filha)
    let mostra_web = a().vista == Vista::Pagina && a().sugestoes.is_empty();
    let atual = a().atual;
    for (i, t) in a().abas.iter().enumerate() {
        let Some(c) = &t.ctl else { continue };
        let vis = (mostra_web && i == atual && !t.inicio) || (app2d::modo_foto() && !t.inicio);
        unsafe {
            if vis {
                // com cantos: a página fica 1 px (2 no escuro) para dentro, deixando o fio da borda da janela à vista
                let k = margem_borda();
                let w = (l.w * s_).round() as i32;
                let hh = (l.h * s_).round() as i32;
                let mut r = RECT {
                    left: (l.pagina.left * s_).round() as i32,
                    top: (l.pagina.top * s_).round() as i32,
                    right: (l.pagina.right * s_).round() as i32,
                    bottom: (l.pagina.bottom * s_).round() as i32,
                };
                r.left = r.left.max(k);
                r.right = r.right.min(w - k);
                r.bottom = r.bottom.min(hh - k);
                let _ = c.SetBounds(r);
            }
            let _ = c.SetIsVisible(vis);
        }
    }
    recortar_paginas();
}

/// quantos px a página fica para dentro da borda da janela (0 ampliada/tela cheia)
fn margem_borda() -> i32 {
    let h = a().hwnd;
    if h.0.is_null() || app2d::modo_foto() || a().tela_cheia || unsafe { IsZoomed(h).as_bool() } {
        0
    } else if escuro() {
        2
    } else {
        1
    }
}

/// as janelas-filhas do WebView2 (a página) ganham o mesmo canto da janela por dentro do fio: sem isso, nos cantos de
/// baixo a página cobria a borda e a curva ficava serrilhada
fn recortar_paginas() {
    let h = a().hwnd;
    if h.0.is_null() || app2d::modo_foto() {
        return;
    }
    let k = margem_borda();
    unsafe {
        let mut wr = RECT::default();
        let _ = GetClientRect(h, &mut wr);
        let raio = ((ui::raio_janela() * sc()).round() as i32 - k).max(0);
        let mut f = GetWindow(h, GW_CHILD).unwrap_or_default();
        while !f.0.is_null() {
            // só as do motor: o campo de endereço também é janela-filha (recortado, ele sumia)
            let mut cls = [0u16; 64];
            let n = GetClassNameW(f, &mut cls);
            if String::from_utf16_lossy(&cls[..n.max(0) as usize]).starts_with("Chrome_WidgetWin") {
                if k == 0 {
                    let _ = SetWindowRgn(f, None, true);
                } else {
                    let mut cr = RECT::default();
                    let _ = GetWindowRect(f, &mut cr);
                    let mut pt0 = POINT { x: cr.left, y: cr.top };
                    let _ = ScreenToClient(h, &mut pt0);
                    let rg = regiao_squircle(wr.right - 2 * k, wr.bottom - 2 * k, raio);
                    let _ = OffsetRgn(rg, k - pt0.x, k - pt0.y);
                    let _ = SetWindowRgn(f, rg, true);
                }
            }
            f = GetWindow(f, GW_HWNDNEXT).unwrap_or_default();
        }
    }
}

// ------------------------------------------------------------------ comandos (menus, atalhos, botões)
pub mod cmd {
    pub const NOVA_JANELA: u16 = 100;
    pub const JANELA_PRIVADA: u16 = 101;
    pub const NOVA_ABA: u16 = 102;
    pub const ABRIR_LOCAL: u16 = 103;
    pub const FECHAR_ABA: u16 = 104;
    pub const FECHAR_JANELA: u16 = 105;
    pub const IMPRIMIR: u16 = 107;
    pub const COMPARTILHAR: u16 = 108;
    pub const REABRIR: u16 = 109;
    pub const ABRIR_ARQUIVO: u16 = 110;
    pub const EXPORTAR_PDF: u16 = 111;
    pub const DESFAZER: u16 = 200;
    pub const REFAZER: u16 = 201;
    pub const RECORTAR: u16 = 202;
    pub const COPIAR: u16 = 203;
    pub const COLAR: u16 = 204;
    pub const TUDO: u16 = 205;
    pub const BUSCAR: u16 = 210;
    pub const BUSCAR_PROX: u16 = 211;
    pub const BUSCAR_ANT: u16 = 212;
    pub const LATERAL: u16 = 301;
    pub const VISAO_ABAS: u16 = 302;
    pub const LEITOR: u16 = 303;
    pub const ZOOM_MAIS: u16 = 304;
    pub const ZOOM_MENOS: u16 = 305;
    pub const ZOOM_REAL: u16 = 306;
    pub const RECARREGAR: u16 = 307;
    pub const PARAR: u16 = 308;
    pub const BARRA_FAVORITOS: u16 = 309;
    pub const SEMPRE_ABAS: u16 = 310;
    pub const TELA_CHEIA: u16 = 311;
    pub const DOWNLOADS: u16 = 312;
    pub const LAYOUT_COMPACTO: u16 = 313;
    pub const CODIGO: u16 = 314;
    pub const VOLTAR: u16 = 401;
    pub const AVANCAR: u16 = 402;
    pub const INICIO: u16 = 403;
    pub const HISTORICO: u16 = 404;
    pub const LIMPAR_HIST: u16 = 405;
    pub const HIST_ITEM: u16 = 420; // 420..449
    pub const ADD_FAVORITO: u16 = 501;
    pub const ADD_LEITURA: u16 = 502;
    pub const VER_FAVORITOS: u16 = 503;
    pub const VER_LEITURA: u16 = 504;
    pub const FAV_ITEM: u16 = 2000; // 2000..2999
    pub const JUNTAR: u16 = 806;
    pub const JANELA_ITEM: u16 = 3000; // 3000..3019
    pub const EDITAR_FAVORITOS: u16 = 505;
    pub const IMPORTAR_HTML: u16 = 506;
    pub const EXPORTAR_HTML: u16 = 507;
    pub const ABA_ANT: u16 = 601;
    pub const ABA_PROX: u16 = 602;
    pub const ABA_N: u16 = 610; // 610..618 (Ctrl+1..9)
    pub const ABA_ITEM: u16 = 630; // 630..699
    pub const AJUDA: u16 = 701;
    pub const AJUSTES: u16 = 702;
    pub const PADRAO: u16 = 703;
    pub const MINIMIZAR: u16 = 801;
    pub const AMPLIAR: u16 = 802;
    pub const FIXAR_ABA: u16 = 803;
    pub const MUDO_ABA: u16 = 804;
    pub const MOVER_ABA: u16 = 805;
    pub const INSPETOR: u16 = 810;
    pub const LIMPAR_CACHE: u16 = 811;
    pub const SESSAO: u16 = 820;
    pub const IMPORTAR_CHROME: u16 = 821;
    pub const SINCRONIZAR: u16 = 822;
    pub const EXTENSOES: u16 = 823;
    pub const FECHADA_ITEM: u16 = 830; // 830..849
}

pub fn ctrl_pressionado() -> bool {
    ctrl()
}
// GetAsyncKeyState: com o foco na página (janela do motor) o estado do teclado desta thread (GetKeyState) não via o
// Ctrl, e os atalhos do Safari não funcionavam com a página em foco
fn tecla(vk: VIRTUAL_KEY) -> bool {
    unsafe { (GetAsyncKeyState(vk.0 as i32) as u16 & 0x8000) != 0 }
}
fn ctrl() -> bool {
    tecla(VK_CONTROL)
}
fn shift() -> bool {
    tecla(VK_SHIFT)
}
fn alt() -> bool {
    tecla(VK_MENU)
}

/// a tecla vira comando (o ⌘ do Mac é o Ctrl aqui)
pub fn atalho(vk: u16) -> Option<u16> {
    use cmd::*;
    let (c, s, al) = (ctrl(), shift(), alt());
    if vk == VK_F5.0 {
        return Some(RECARREGAR);
    }
    if vk == VK_F11.0 {
        return Some(TELA_CHEIA);
    }
    if vk == VK_ESCAPE.0 && a().tela_cheia && !a().video_cheio && a().busca.is_none() && !a().editando {
        return Some(TELA_CHEIA);
    }
    if vk == VK_F6.0 {
        return Some(ABRIR_LOCAL);
    }
    if al && !c && vk == VK_LEFT.0 {
        return Some(VOLTAR);
    }
    if al && !c && vk == VK_RIGHT.0 {
        return Some(AVANCAR);
    }
    if vk == VK_ESCAPE.0 && a().busca.is_some() {
        return Some(BUSCAR);
    }
    if !c {
        return None;
    }
    if vk == VK_TAB.0 {
        return Some(if s { ABA_ANT } else { ABA_PROX });
    }
    Some(match vk as u8 {
        b'T' if s => REABRIR,
        b'T' => NOVA_ABA,
        b'N' if s => JANELA_PRIVADA,
        b'N' => NOVA_JANELA,
        b'W' if s => FECHAR_JANELA,
        b'W' => FECHAR_ABA,
        b'L' if s => LATERAL,
        b'L' if al => DOWNLOADS,
        b'L' => ABRIR_LOCAL,
        b'R' if s => LEITOR,
        b'R' => RECARREGAR,
        b'F' if al => TELA_CHEIA, // ⌃⌘F
        b'F' => BUSCAR,
        b'I' if al => INSPETOR,
        b'E' if al => LIMPAR_CACHE,
        b'M' if !s => MINIMIZAR,
        b'G' if s => BUSCAR_ANT,
        b'G' => BUSCAR_PROX,
        b'Y' => HISTORICO,
        b'D' if s => ADD_LEITURA,
        b'D' => ADD_FAVORITO,
        b'B' if s => BARRA_FAVORITOS,
        b'B' if al && s => VER_FAVORITOS,
        b'B' if al => EDITAR_FAVORITOS,
        b'H' if s => INICIO,
        b'P' => IMPRIMIR,
        b'O' => ABRIR_ARQUIVO,
        b'U' if al => CODIGO,
        b'1'..=b'9' => ABA_N + (vk - b'1' as u16),
        _ => match vk {
            0xDC if s => VISAO_ABAS, // \
            0xDB if s => ABA_ANT,    // [
            0xDD if s => ABA_PROX,   // ]
            0xDB => VOLTAR,
            0xDD => AVANCAR,
            0xBB | 0x6B => ZOOM_MAIS,  // = +
            0xBD | 0x6D => ZOOM_MENOS, // -
            0x30 | 0x60 => ZOOM_REAL,
            0xBC => AJUSTES, // , (o menu Safari > Ajustes… da barra manda Ctrl+,)
            0xBE => PARAR,   // .
            _ => return None,
        },
    })
}

fn wv_atual() -> Option<ICoreWebView2> {
    let t = a().cur();
    if t.inicio {
        None
    } else {
        t.wv.clone()
    }
}

fn exec(js: &str) {
    if let Some(wv) = wv_atual() {
        web::script(&wv, js, |_| {});
    }
}

fn abrir_janela(args: &str) {
    let exe = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    shell_open(&exe, Some(args));
}

pub fn comando(c: u16) {
    use cmd::*;
    let atual = a().atual;
    match c {
        NOVA_JANELA => abrir_janela(&if a().perfil != "Personal" { format!("--perfil \"{}\"", a().perfil) } else { String::new() }),
        JANELA_PRIVADA => abrir_janela("--privado"),
        NOVA_ABA => {
            nova_aba(None, true);
            editar_endereco();
        }
        ABRIR_LOCAL => {
            a().vista = Vista::Pagina;
            posicionar();
            editar_endereco();
        }
        FECHAR_ABA => {
            // como no Safari: ⌘W numa aba fixada não fecha, vai para a primeira aba comum
            if a().abas.get(atual).is_some_and(|t| t.fixada) {
                if let Some(i) = a().abas.iter().position(|t| !t.fixada) {
                    mostrar_aba(i);
                } else {
                    nova_aba(None, true);
                }
            } else {
                fechar_aba(atual);
            }
        }
        EXPORTAR_PDF => {
            let t = a().cur();
            if let Some(wv) = t.wv.clone().filter(|_| !t.inicio) {
                let nome: String = if t.titulo.is_empty() { dados::dominio(&t.url) } else { t.titulo.clone() }.chars().map(|c| if r#"\/:*?"<>|"#.contains(c) { '-' } else { c }).collect();
                if let Some(f) = pick_file(true, &[("PDF", "*.pdf")], Some("pdf"), Some(&format!("{nome}.pdf"))) {
                    web::exportar_pdf(&wv, &f);
                }
            }
        }
        MINIMIZAR => unsafe {
            let _ = ShowWindow(a().hwnd, SW_MINIMIZE);
        },
        AMPLIAR => unsafe {
            let h = a().hwnd;
            if a().tela_cheia {
                tela_cheia(false);
            }
            let _ = ShowWindow(h, if IsZoomed(h).as_bool() { SW_RESTORE } else { SW_MAXIMIZE });
        },
        FIXAR_ABA => fixar_aba(atual),
        MUDO_ABA => alternar_mudo(atual),
        MOVER_ABA => {
            let url = a().cur().url.clone();
            if !url.is_empty() && a().abas.len() > 1 {
                abrir_janela(&format!("\"{url}\""));
                fechar_aba(atual);
            }
        }
        INSPETOR => {
            if let Some(wv) = wv_atual() {
                web::inspetor(&wv);
            }
        }
        LIMPAR_CACHE => web::limpar_cache(),
        IMPORTAR_CHROME | EXTENSOES => {
            a().vista = Vista::Ajustes;
            a().painel = if c == EXTENSOES { 5 } else { 4 };
            a().chrome_perfis = chrome::perfis();
            a().rolagem = 0.0;
            posicionar();
            invalidar();
        }
        SINCRONIZAR => {
            // lê o Chrome numa thread (copiar o History e o SQLite levam tempo); o resultado volta por WM_WEB
            let perfil = dados::perfil_atual();
            std::thread::spawn(move || {
                dados::usar_perfil(&perfil);
                if let Some(r) = chrome::sincronizar() {
                    web::postar(web::Ev::Sincronizado(r.favoritos, r.historico, r.extensoes));
                }
            });
        }
        SESSAO => {
            for u in dados::sessao() {
                nova_aba(Some(&u), true);
            }
            dados::limpar_sessao();
        }
        x if (FECHADA_ITEM..FECHADA_ITEM + 20).contains(&x) => {
            let k = (x - FECHADA_ITEM) as usize;
            let n = a().fechadas.len();
            if k < n {
                let idx = n - 1 - k;
                let u = a().fechadas.remove(idx);
                if idx < a().fechadas_titulos.len() {
                    a().fechadas_titulos.remove(idx);
                }
                nova_aba(Some(&u), true);
                reconstruir_menu();
            }
        }
        FECHAR_JANELA => unsafe {
            let _ = DestroyWindow(a().hwnd);
        },
        IMPRIMIR => exec("window.print()"),
        COMPARTILHAR => ui::menu_compartilhar(),
        REABRIR => {
            if let Some(u) = a().fechadas.pop() {
                a().fechadas_titulos.pop();
                nova_aba(Some(&u), true);
            }
        }
        ABRIR_ARQUIVO => {
            if let Some(f) = pick_file(false, &[("Web", "*.htm;*.html;*.pdf;*.svg;*.txt"), ("*", "*.*")], None, None) {
                ir_para(&f);
            }
        }
        DESFAZER => exec("document.execCommand('undo')"),
        REFAZER => exec("document.execCommand('redo')"),
        RECORTAR => exec("document.execCommand('cut')"),
        COPIAR => exec("document.execCommand('copy')"),
        COLAR => exec("document.execCommand('paste')"),
        TUDO => exec("document.execCommand('selectAll')"),
        BUSCAR => {
            if a().busca.is_some() {
                a().busca = None;
                exec("getSelection().removeAllRanges()");
                field_close();
            } else if wv_atual().is_some() {
                ui::animar("busca", 180);
                a().busca = Some(Busca::default());
                posicionar();
                ui::editar_busca();
            }
            posicionar();
            invalidar();
        }
        BUSCAR_PROX | BUSCAR_ANT => buscar_de_novo(c == BUSCAR_ANT, false),
        LATERAL => {
            ui::animar("lateral", 260);
            a().ajustes.barra_lateral = !a().ajustes.barra_lateral;
            dados::salvar_ajustes(&a().ajustes);
            posicionar();
            invalidar();
        }
        VISAO_ABAS => {
            if a().vista == Vista::VisaoAbas {
                a().vista = Vista::Pagina;
            } else {
                capturar_todas();
                ui::animar("vista", 220);
                a().vista = Vista::VisaoAbas;
                a().rolagem = 0.0;
            }
            posicionar();
            invalidar();
        }
        LEITOR => {
            let esc = escuro();
            let t = a().cur();
            if let Some(wv) = t.wv.clone().filter(|_| !t.inicio) {
                t.leitor = !t.leitor;
                web::leitor(&wv, t.leitor, esc);
                invalidar();
            }
        }
        ZOOM_MAIS | ZOOM_MENOS | ZOOM_REAL => {
            const PASSOS: [f64; 13] = [0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0];
            let t = a().cur();
            let z = t.zoom.max(0.25);
            let n = match c {
                ZOOM_REAL => 1.0,
                ZOOM_MAIS => *PASSOS.iter().find(|p| **p > z + 0.001).unwrap_or(&3.0),
                _ => *PASSOS.iter().rev().find(|p| **p < z - 0.001).unwrap_or(&0.5),
            };
            t.zoom = n;
            if let Some(ctl) = &t.ctl {
                unsafe {
                    let _ = ctl.SetZoomFactor(n);
                }
            }
            // o Safari lembra o zoom de cada site
            let dom = dados::dominio(&t.url);
            if !dom.is_empty() && !a().privado {
                dados::guardar_zoom(&dom, n);
            }
            invalidar();
        }
        RECARREGAR => {
            if let Some(wv) = wv_atual() {
                unsafe {
                    let _ = wv.Reload();
                }
            }
        }
        PARAR => {
            if let Some(wv) = wv_atual() {
                unsafe {
                    let _ = wv.Stop();
                }
            }
        }
        BARRA_FAVORITOS => {
            a().ajustes.barra_favoritos = !a().ajustes.barra_favoritos;
            dados::salvar_ajustes(&a().ajustes);
            posicionar();
            invalidar();
        }
        SEMPRE_ABAS => {
            a().ajustes.sempre_barra_abas = !a().ajustes.sempre_barra_abas;
            dados::salvar_ajustes(&a().ajustes);
            posicionar();
            invalidar();
        }
        LAYOUT_COMPACTO => {
            a().ajustes.layout = if a().ajustes.layout == "compacto" { "separado".into() } else { "compacto".into() };
            dados::salvar_ajustes(&a().ajustes);
            posicionar();
            invalidar();
        }
        TELA_CHEIA => {
            let on = !a().tela_cheia;
            a().cheia_pelo_video = false;
            tela_cheia(on);
        }
        CODIGO => {
            let u = a().cur().url.clone();
            if !u.is_empty() {
                nova_aba(Some(&format!("view-source:{u}")), true);
            }
        }
        DOWNLOADS => ui::menu_downloads(),
        VOLTAR => {
            if let Some(wv) = wv_atual() {
                unsafe {
                    let _ = wv.GoBack();
                }
            }
        }
        AVANCAR => {
            if let Some(wv) = wv_atual() {
                unsafe {
                    let _ = wv.GoForward();
                }
            }
        }
        INICIO => {
            let t = a().cur();
            t.inicio = true;
            t.url.clear();
            t.titulo.clear();
            t.leitor = false;
            a().vista = Vista::Pagina;
            posicionar();
            invalidar();
        }
        HISTORICO => {
            a().historico = dados::historico();
            ui::animar("vista", 200);
            a().vista = if a().vista == Vista::Historico { Vista::Pagina } else { Vista::Historico };
            a().rolagem = 0.0;
            a().filtro.clear();
            posicionar();
            invalidar();
        }
        LIMPAR_HIST => {
            if message_box(&t("Clear all history? This also removes cookies and other website data."), "Safari", MB_OKCANCEL | MB_ICONQUESTION) == IDOK {
                dados::limpar_historico();
                HIST_MENU.get().take();
                web::limpar_dados();
                a().historico.clear();
                reconstruir_menu();
                invalidar();
            }
        }
        x if (HIST_ITEM..HIST_ITEM + 30).contains(&x) => {
            if let Some(l) = hist_menu().get((x - HIST_ITEM) as usize) {
                ir_para(&l.url.clone());
            }
        }
        ADD_FAVORITO => {
            let (tt, u) = (a().cur().titulo.clone(), a().cur().url.clone());
            if !u.is_empty() && !a().favoritos.iter().any(|f| f.url == u) {
                a().favoritos.push(dados::Link { titulo: if tt.is_empty() { dados::dominio(&u) } else { tt }, url: u, quando: 0, ..Default::default() });
                dados::salvar_favoritos(&a().favoritos);
                reconstruir_menu();
                invalidar();
            }
        }
        ADD_LEITURA => {
            let (tt, u) = (a().cur().titulo.clone(), a().cur().url.clone());
            if !u.is_empty() && !a().leitura.iter().any(|f| f.url == u) {
                a().leitura.insert(0, dados::Link { titulo: tt, url: u.clone(), quando: dados::agora(), ..Default::default() });
                dados::salvar_leitura(&a().leitura);
                // Ajustes > Avançado: guarda a página para ler offline
                if a().ajustes.leitura_offline && !a().privado {
                    if let Some(wv) = wv_atual() {
                        let u2 = u.clone();
                        web::guardar_offline(&wv, &u, move |caminho| {
                            if let Some(l) = a().leitura.iter_mut().find(|l| l.url == u2) {
                                l.offline = caminho;
                            }
                            dados::salvar_leitura(&a().leitura);
                        });
                    }
                }
                invalidar();
            }
        }
        VER_FAVORITOS | VER_LEITURA => {
            a().ajustes.barra_lateral = true;
            a().secao = if c == VER_FAVORITOS { Secao::Favoritos } else { Secao::Leitura };
            a().secao_aberta = true;
            posicionar();
            invalidar();
        }
        JUNTAR => juntar_janelas(),
        x if (JANELA_ITEM..JANELA_ITEM + 20).contains(&x) => {
            if let Some((h, _, _)) = outras_janelas().get((x - JANELA_ITEM) as usize) {
                unsafe {
                    if IsIconic(*h).as_bool() {
                        let _ = ShowWindow(*h, SW_RESTORE);
                    }
                    let _ = SetForegroundWindow(*h);
                }
            }
        }
        EDITAR_FAVORITOS => {
            ui::animar("vista", 200);
            a().vista = if a().vista == Vista::Favoritos { Vista::Pagina } else { Vista::Favoritos };
            a().rolagem = 0.0;
            posicionar();
            invalidar();
        }
        IMPORTAR_HTML => {
            if let Some(f) = pick_file(false, &[("HTML", "*.html;*.htm"), ("*", "*.*")], None, None) {
                if let Ok(s) = std::fs::read_to_string(&f) {
                    let n = dados::juntar_favoritos(&dados::importar_html(&s));
                    a().favoritos = dados::favoritos();
                    reconstruir_menu();
                    message_box(&format!("{n} {}", t("bookmarks")), "Safari", MB_OK | MB_ICONINFORMATION);
                    invalidar();
                }
            }
        }
        EXPORTAR_HTML => {
            if let Some(f) = pick_file(true, &[("HTML", "*.html")], Some("html"), Some("Safari Bookmarks.html")) {
                let _ = std::fs::write(&f, dados::exportar_html(&a().favoritos));
            }
        }
        x if (FAV_ITEM..FAV_ITEM + 1000).contains(&x) => {
            if let Some(l) = a().favoritos.get((x - FAV_ITEM) as usize) {
                ir_para(&l.url.clone());
            }
        }
        ABA_ANT | ABA_PROX => {
            let n = a().abas.len();
            let i = if c == ABA_PROX { (atual + 1) % n } else { (atual + n - 1) % n };
            mostrar_aba(i);
        }
        x if (ABA_N..ABA_N + 9).contains(&x) => {
            let k = (x - ABA_N) as usize;
            // Cmd+9 é a última aba, como no Safari
            mostrar_aba(if k == 8 { a().abas.len() - 1 } else { k });
        }
        x if (ABA_ITEM..ABA_ITEM + 70).contains(&x) => mostrar_aba((x - ABA_ITEM) as usize),
        AJUDA => {
            nova_aba(Some("https://support.apple.com/guide/safari/welcome/mac"), true);
        }
        AJUSTES => {
            a().chrome_perfis = chrome::perfis();
            ui::animar("vista", 200);
            a().vista = if a().vista == Vista::Ajustes { Vista::Pagina } else { Vista::Ajustes };
            a().rolagem = 0.0;
            posicionar();
            invalidar();
        }
        PADRAO => padrao::tornar_padrao(),
        x if x == ui::cmd_destaques() => ui::mostrar_destaques(),
        _ => {}
    }
}

/// tela cheia de verdade: a janela cobre o monitor inteiro (por cima da barra de menus e do Dock) e a barra do
/// Safari some; ela volta quando o mouse encosta no alto da tela
pub fn tela_cheia(on: bool) {
    let h = a().hwnd;
    if on == a().tela_cheia {
        return;
    }
    unsafe {
        if on {
            let mut wp = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
            let _ = GetWindowPlacement(h, &mut wp);
            a().posicao_antes = wp;
            a().tela_cheia = true;
            a().barra_revelada = false;
            if IsZoomed(h).as_bool() {
                let _ = ShowWindow(h, SW_RESTORE);
            }
            let st = GetWindowLongW(h, GWL_STYLE) as u32;
            SetWindowLongW(h, GWL_STYLE, (st & !WS_THICKFRAME.0) as i32);
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi);
            let m = mi.rcMonitor;
            let _ = SetWindowPos(h, HWND_TOPMOST, m.left, m.top, m.right - m.left, m.bottom - m.top, SWP_FRAMECHANGED | SWP_SHOWWINDOW);
            SetTimer(h, 4, 120, None);
        } else {
            a().tela_cheia = false;
            a().barra_revelada = false;
            let _ = KillTimer(h, 4);
            let st = GetWindowLongW(h, GWL_STYLE) as u32;
            SetWindowLongW(h, GWL_STYLE, (st | WS_THICKFRAME.0) as i32);
            let _ = SetWindowPos(h, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED);
            let wp = a().posicao_antes;
            if wp.length != 0 {
                let _ = SetWindowPlacement(h, &wp);
            }
        }
    }
    reconstruir_menu();
    aplicar_cantos();
    posicionar();
    invalidar();
}

/// a barra está escondida (tela cheia sem o mouse no alto, ou um vídeo em tela cheia)
pub fn barra_oculta() -> bool {
    a().video_cheio || (a().tela_cheia && !a().barra_revelada && !a().editando && a().busca.is_none())
}

fn vigiar_tela_cheia() {
    if !a().tela_cheia || a().video_cheio {
        return;
    }
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
        let mut r = RECT::default();
        let _ = GetWindowRect(a().hwnd, &mut r);
        let y = (p.y - r.top) as f32 / sc();
        let ativo = GetForegroundWindow() == a().hwnd || GetAncestor(GetForegroundWindow(), GA_ROOT) == a().hwnd;
        let l = ui::layout_cheio();
        let rev = if a().barra_revelada { y < l + 24.0 && y >= -2.0 } else { y <= 2.0 && y >= -2.0 && p.x >= r.left && p.x < r.right };
        let rev = rev && ativo;
        if rev != a().barra_revelada {
            a().barra_revelada = rev;
            posicionar();
            invalidar();
        }
    }
}

/// os cantos da janela como no Mac (canto contínuo): Sequoia 10 pt, Tahoe 26 pt (janela com barra), Golden Gate 16 pt
/// (MEDIDAS.md). O DWM só arredonda 8 px: a janela ganha um recorte (SetWindowRgn, que corta também a página do
/// WebView2) e o fio da borda é desenhado por nós (ui::borda_janela). Ampliada ou em tela cheia: sem recorte.
pub fn aplicar_cantos() {
    let h = a().hwnd;
    if h.0.is_null() || app2d::modo_foto() {
        return;
    }
    unsafe {
        let sem = IsZoomed(h).as_bool() || a().tela_cheia || IsIconic(h).as_bool();
        let mut wr = RECT::default();
        let _ = GetWindowRect(h, &mut wr);
        let (w, hh) = (wr.right - wr.left, wr.bottom - wr.top);
        let chave = if sem { if IsZoomed(h).as_bool() && !a().tela_cheia { (w, hh, -1) } else { (0, 0, 0) } } else { (w, hh, (ui::raio_janela() * sc()).round() as i32) };
        if *CANTOS.get() == chave {
            return;
        }
        *CANTOS.get() = chave;
        if sem {
            if IsZoomed(h).as_bool() && !a().tela_cheia {
                // ampliada: a janela passa da área útil pela moldura; com o vidro (DWM na janela inteira) essa sobra
                // aparecia cinza-clara pela barra de menus e pelo Dock. Recorta exatamente na área do cliente.
                let dpi = GetDpiForWindow(h);
                let pad = GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
                let fx = GetSystemMetricsForDpi(SM_CXFRAME, dpi) + pad;
                let fy = GetSystemMetricsForDpi(SM_CYFRAME, dpi) + pad;
                let _ = SetWindowRgn(h, CreateRectRgn(fx, fy, w - fx, hh - fy), true);
                *CANTOS.get() = (w, hh, -1);
            } else {
                let _ = SetWindowRgn(h, None, true);
            }
            let p = DWMNCRP_USEWINDOWSTYLE;
            let _ = DwmSetWindowAttribute(h, DWMWA_NCRENDERING_POLICY, &p as *const _ as _, 4);
            let c = if a().tela_cheia { DWMWCP_DONOTROUND } else { DWMWCP_ROUND };
            let _ = DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, &c as *const _ as _, 4);
            return;
        }
        // sem o quadro do DWM: senão ele ainda desenha a borda e o fundo do retângulo inteiro por fora do recorte
        let c = DWMWCP_DONOTROUND;
        let _ = DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, &c as *const _ as _, 4);
        let p = DWMNCRP_DISABLED;
        let _ = DwmSetWindowAttribute(h, DWMWA_NCRENDERING_POLICY, &p as *const _ as _, 4);
        let _ = SetWindowRgn(h, regiao_squircle(w, hh, chave.2), true);
    }
}
static CANTOS: Global<(i32, i32, i32)> = Global::new((0, 0, 0));

/// recorte w × h com os quatro cantos contínuos de raio r (px), linha por linha (o CreateRoundRectRgn do Windows é um
/// arco simples e não é simétrico); o pixel entra quando o centro dele está dentro da curva
fn regiao_squircle(w: i32, h: i32, r: i32) -> HRGN {
    let rr = comum::squircle::sq_raio(r as f32, w as f32 / 2.0, h as f32 / 2.0);
    let pf = comum::squircle::perfil_sq(rr);
    let e = if rr > 0.0 { pf.p } else { 0.0 };
    let ei = e.ceil() as i32;
    // quantos pixels ficam de fora no começo da linha (y a partir da borda mais perto)
    let recuo = |yy: i32| -> i32 {
        if rr <= 0.0 || yy as f32 >= e {
            return 0;
        }
        let dy = yy as f32 + 0.5;
        // a curva: na distância dx da borda esquerda ela está na altura y_at(dx); o pixel entra quando dy >= y_at(dx)
        let mut k = 0;
        while k < ei && dy < pf.y_at(k as f32 + 0.5) {
            k += 1;
        }
        k
    };
    let mut rows: Vec<RECT> = Vec::new();
    let mut y = 0;
    while y < h {
        if y >= ei && y < h - ei {
            rows.push(RECT { left: 0, top: y, right: w, bottom: h - ei });
            y = h - ei;
            continue;
        }
        let yy = if y < ei { y } else { h - 1 - y };
        let k = recuo(yy);
        if 2 * k < w {
            rows.push(RECT { left: k, top: y, right: w - k, bottom: y + 1 });
        }
        y += 1;
    }
    let hdr = std::mem::size_of::<RGNDATAHEADER>();
    let n = rows.len() * std::mem::size_of::<RECT>();
    let mut buf = vec![0u8; hdr + n];
    unsafe {
        let rd = buf.as_mut_ptr() as *mut RGNDATAHEADER;
        *rd = RGNDATAHEADER { dwSize: hdr as u32, iType: RDH_RECTANGLES, nCount: rows.len() as u32, nRgnSize: n as u32, rcBound: RECT { left: 0, top: 0, right: w, bottom: h } };
        std::ptr::copy_nonoverlapping(rows.as_ptr() as *const u8, buf.as_mut_ptr().add(hdr), n);
        ExtCreateRegion(None, buf.len() as u32, buf.as_ptr() as *const RGNDATA)
    }
}

// ------------------------------------------------------------------ várias janelas
const WM_JUNTAR: u32 = WM_APP + 60;
const COPIA_JUNTAR: usize = 0x5AF1;
/// COPYDATASTRUCT (o crate não traz o módulo DataExchange)
#[repr(C)]
#[allow(non_snake_case)]
struct COPYDATASTRUCT {
    dwData: usize,
    cbData: u32,
    lpData: *mut core::ffi::c_void,
}
/// um número do perfil (as janelas só se juntam com as do mesmo perfil)
fn marca_perfil() -> isize {
    let mut h: u32 = 2166136261;
    for b in a().perfil.bytes() {
        h = (h ^ b as u32).wrapping_mul(16777619);
    }
    (h & 0x7FFF_FFFF) as isize | if a().privado { 0 } else { 1 << 31 }
}
pub fn marcar_janela() {
    unsafe {
        let p = wz("SafariPerfil");
        let _ = SetPropW(a().hwnd, pc(&p), HANDLE(marca_perfil() as *mut _));
    }
}
/// (janela, título, dá para juntar) das outras janelas do Safari
fn outras_janelas() -> Vec<(HWND, String, bool)> {
    let mut v: Vec<(HWND, String, bool)> = Vec::new();
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        let v = &mut *(l.0 as *mut Vec<(HWND, String, bool)>);
        let mut c = [0u16; 32];
        let n = GetClassNameW(h, &mut c);
        if String::from_utf16_lossy(&c[..n.max(0) as usize]) == "SafariJanela" && h != a().hwnd && IsWindowVisible(h).as_bool() {
            let mut t_ = [0u16; 256];
            let k = GetWindowTextW(h, &mut t_);
            let p = wz("SafariPerfil");
            let marca = GetPropW(h, pc(&p)).0 as isize;
            v.push((h, String::from_utf16_lossy(&t_[..k.max(0) as usize]), marca == marca_perfil() && !a().privado));
        }
        TRUE
    }
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut v as *mut _ as isize));
    }
    v
}
/// Window > Merge All Windows: as outras janelas do mesmo perfil mandam as abas para cá e fecham
fn juntar_janelas() {
    for (h, _, ok) in outras_janelas() {
        if ok {
            unsafe {
                SendMessageW(h, WM_JUNTAR, WPARAM(a().hwnd.0 as usize), LPARAM(0));
            }
        }
    }
}
/// a outra janela pediu: manda os endereços das abas (WM_COPYDATA) e fecha
fn mandar_abas(para: HWND) {
    let urls: Vec<String> = a().abas.iter().filter(|t| !t.inicio && !t.url.is_empty()).map(|t| t.url.clone()).collect();
    let s = urls.join("\n");
    let w_: Vec<u16> = s.encode_utf16().collect();
    let cd = COPYDATASTRUCT { dwData: COPIA_JUNTAR, cbData: (w_.len() * 2) as u32, lpData: w_.as_ptr() as *mut _ };
    unsafe {
        SendMessageW(para, WM_COPYDATA, WPARAM(a().hwnd.0 as usize), LPARAM(&cd as *const _ as isize));
        let _ = PostMessageW(a().hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

// ------------------------------------------------------------------ Grupos de Abas
fn urls_da_janela() -> Vec<String> {
    a().abas.iter().filter(|t| !t.fixada && !t.inicio && !t.url.is_empty()).map(|t| t.url.clone()).collect()
}
/// guarda as abas da janela no grupo atual (ou na lista "sem grupo")
pub fn guardar_grupo_atual() {
    if a().privado {
        return;
    }
    let urls = urls_da_janela();
    if a().grupo.is_empty() {
        dados::salvar_abas_sem_grupo(&urls);
    } else {
        let mut g = dados::grupos();
        if let Some(x) = g.iter_mut().find(|x| x.0 == a().grupo) {
            x.1 = urls;
        }
        dados::salvar_grupos(&g);
    }
}
/// troca o conteúdo da janela pelo grupo k (usize::MAX = sem grupo), como o Safari
pub fn trocar_grupo(k: usize) {
    let grupos = dados::grupos();
    let novo = if k == usize::MAX { String::new() } else { grupos.get(k).map(|g| g.0.clone()).unwrap_or_default() };
    if novo == a().grupo {
        return;
    }
    guardar_grupo_atual();
    let urls = if novo.is_empty() { dados::abas_sem_grupo() } else { grupos.get(k).map(|g| g.1.clone()).unwrap_or_default() };
    // fecha as abas comuns (as fixadas ficam), sem mandar para "fechadas recentemente"
    let fix = a().abas.iter().take_while(|t| t.fixada).count();
    while a().abas.len() > fix {
        let t = a().abas.pop().unwrap();
        if let Some(c) = &t.ctl {
            web::fechar(c);
        }
        a().bitmaps.retain(|kk, _| kk.0 != t.id);
    }
    a().grupo = novo;
    a().atual = fix.saturating_sub(1);
    if urls.is_empty() {
        nova_aba(None, true);
    } else {
        for u in &urls {
            nova_aba(Some(u), false);
            a().atual = a().abas.len() - 1;
        }
        mostrar_aba(fix);
    }
    let titulo = if a().grupo.is_empty() { "Safari".to_string() } else { a().grupo.clone() };
    unsafe {
        let w_ = wz(&titulo);
        let _ = SetWindowTextW(a().hwnd, pc(&w_));
    }
    reconstruir_menu();
    posicionar();
    invalidar();
}

/// o último tema aplicado (visual, grafite, escuro)
static TEMA_VISTO: Global<(Tema, bool, bool)> = Global::new((Tema::Sequoia, false, false));
/// troca o visual na hora quando o WacOS muda de tema (os Ajustes nem sempre avisam as janelas)
fn conferir_tema() {
    let agora = (tema_atual(), semaforo::grafite(), escuro());
    let antes = *TEMA_VISTO.get();
    if agora == antes {
        return;
    }
    *TEMA_VISTO.get() = agora;
    a().tema = agora.0;
    if agora.2 != antes.2 {
        // claro/escuro: a moldura do Windows e as páginas (prefers-color-scheme)
        unsafe {
            let d = BOOL::from(agora.2);
            let _ = DwmSetWindowAttribute(a().hwnd, DWMWINDOWATTRIBUTE(20), &d as *const _ as _, 4);
        }
        web::esquema_de_cor(agora.2);
        a().bitmaps.clear();
    }
    aplicar_cantos();
    ui::vidro_tema();
    ui::vidro_dos_menus();
    reconstruir_menu();
    posicionar();
    invalidar();
}

fn salvar_fixadas() {
    if a().privado {
        return;
    }
    let v: Vec<String> = a().abas.iter().filter(|t| t.fixada && !t.url.is_empty()).map(|t| t.url.clone()).collect();
    dados::salvar_fixadas(&v);
}

/// Window > Pin Tab / Unpin Tab: a aba fixada vai para o bloco da esquerda
pub fn fixar_aba(i: usize) {
    if i >= a().abas.len() || (a().abas[i].inicio && !a().abas[i].fixada) {
        return;
    }
    let id_atual = a().cur().id;
    let mut t = a().abas.remove(i);
    t.fixada = !t.fixada;
    let fix = a().abas.iter().take_while(|t| t.fixada).count();
    a().abas.insert(fix.min(a().abas.len()), t);
    a().atual = a().abas.iter().position(|t| t.id == id_atual).unwrap_or(0);
    salvar_fixadas();
    reconstruir_menu();
    posicionar();
    invalidar();
}

/// deixa a aba muda (ou devolve o som)
pub fn alternar_mudo(i: usize) {
    let Some(t) = a().abas.get_mut(i) else { return };
    t.mudo = !t.mudo;
    if let Some(wv) = t.wv.clone() {
        web::mudo(&wv, t.mudo);
    }
    reconstruir_menu();
    invalidar();
}

/// arrastar a aba muda a ordem (sem trocar fixada com comum)
fn arrastar_aba_para(x: f32, y: f32) {
    let Some(i) = a().arrastando else { return };
    let alvo = a().hits.iter().find_map(|(r, ac)| match ac {
        Acao::Aba(j) if x >= r.left && x < r.right && (y >= r.top - 30.0 && y < r.bottom + 30.0) => Some(*j),
        _ => None,
    });
    let Some(j) = alvo else { return };
    if j == i || j >= a().abas.len() || a().abas[j].fixada != a().abas[i].fixada {
        return;
    }
    let id_atual = a().cur().id;
    let t = a().abas.remove(i);
    a().abas.insert(j, t);
    a().atual = a().abas.iter().position(|t| t.id == id_atual).unwrap_or(0);
    a().arrastando = Some(j);
    if a().abas[j].fixada {
        salvar_fixadas();
    }
    reconstruir_menu();
    invalidar();
}

/// --medir: grava os tempos da abertura em %TEMP%\safari-tempo.log
pub fn medir(etapa: &str) {
    use std::io::Write;
    static INICIO: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let i = INICIO.get_or_init(std::time::Instant::now);
    if tem_arg("--medir") {
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(std::env::temp_dir().join("safari-tempo.log")) {
            let _ = writeln!(f, "{:6} ms  {etapa}", i.elapsed().as_millis());
        }
    }
}

fn teste_log(s: &str) {
    use std::io::Write;
    if tem_arg("--testar-sugestao") {
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(std::env::temp_dir().join("safari-teste.log")) {
            let _ = writeln!(f, "{s}");
        }
    }
}

pub fn tick() -> u32 {
    unsafe { comum::windows::Win32::System::SystemInformation::GetTickCount() }
}

/// o menu do botão direito da página no vidro do WacOS, com os itens do motor (e das extensões)
fn menu_da_pagina(pm: web::PedidoMenu) {
    use comum::ctxmenu::Item;
    let mut cmds: Vec<i32> = Vec::new();
    let develop = a().ajustes.menu_develop;
    fn montar(v: &[web::ItemMotor], cmds: &mut Vec<i32>, develop: bool) -> Vec<Item> {
        let mut out: Vec<Item> = Vec::new();
        for it in v {
            // "Inspecionar" só com os recursos de desenvolvedor ligados (como o Safari)
            if it.nome == "inspectElement" && !develop {
                continue;
            }
            if it.tipo == 3 {
                if out.last().is_some_and(|x| !x.separator) {
                    out.push(Item::sep());
                }
                continue;
            }
            let mut x = if it.tipo == 4 {
                Item::new(it.rotulo.clone(), 0).sub(montar(&it.filhos, cmds, develop))
            } else {
                cmds.push(it.cmd);
                // os nomes e atalhos do Safari para os itens que ele também tem
                let (rot, atalho) = match it.nome.as_str() {
                    "back" => (t("Back"), "Ctrl+[".to_string()),
                    "forward" => (t("Forward"), "Ctrl+]".to_string()),
                    "reload" => (t("Reload Page"), "Ctrl+R".to_string()),
                    "saveAs" => (t("Save Page As…"), "Ctrl+S".to_string()),
                    "print" => (t("Print Page…"), "Ctrl+P".to_string()),
                    "inspectElement" => (t("Inspect Element"), String::new()),
                    "openLinkInNewWindow" => (t("Open Link in New Tab"), String::new()),
                    "copyLinkLocation" => (t("Copy Link"), String::new()),
                    "openImageInNewWindow" => (t("Open Image in New Tab"), String::new()),
                    "copyImage" => (t("Copy Image"), String::new()),
                    "saveImageAs" => (t("Save Image As…"), String::new()),
                    "copy" => (t("Copy"), "Ctrl+C".to_string()),
                    "paste" => (t("Paste"), "Ctrl+V".to_string()),
                    "cut" => (t("Cut"), "Ctrl+X".to_string()),
                    "selectAll" => (t("Select All"), "Ctrl+A".to_string()),
                    _ => (it.rotulo.clone(), it.atalho.replace("Left arrow", "←").replace("Right arrow", "→")),
                };
                // os símbolos do menu (como os do Tahoe), da Segoe Fluent Icons
                let g: u16 = match it.nome.as_str() {
                    "back" => 0xE72B,
                    "forward" => 0xE72A,
                    "reload" => 0xE72C,
                    "saveAs" | "saveImageAs" | "saveLinkAs" => 0xE74E,
                    "print" => 0xE749,
                    "inspectElement" => 0xE943,
                    "openLinkInNewWindow" | "openImageInNewWindow" => 0xE8A7,
                    "copyLinkLocation" => 0xE71B,
                    "copy" | "copyImage" => 0xE8C8,
                    "paste" | "pasteAndMatchStyle" => 0xE77F,
                    "cut" => 0xE8C6,
                    "selectAll" => 0xE8B3,
                    "share" => 0xE72D,
                    "emoji" => 0xE76E,
                    _ => 0,
                };
                Item::new(rot, cmds.len() as i32).disabled(!it.ativo).checked(it.marcado).shortcut(atalho).icon(g)
            };
            // o ícone do item: o do motor ou, nos itens das extensões, o da própria extensão
            let png = it.icone.clone().or_else(|| {
                let r = it.rotulo.to_lowercase();
                a().extensoes.iter().find(|e| !e.nome.is_empty() && (r.contains(&e.nome.to_lowercase()) || e.nome.to_lowercase().contains(&r))).and_then(|e| e.icone.clone())
            });
            if let Some(px) = png.as_ref().and_then(|p| ui::png_bgra(p, 32)) {
                x.img_px = px;
                x.img = 32;
                x.icon = 0;
            }
            out.push(x);
        }
        while out.last().is_some_and(|x| x.separator) {
            out.pop();
        }
        out
    }
    let itens = montar(&pm.itens, &mut cmds, develop);
    if tem_arg("--testar-menu") {
        // teste: grava o menu montado em vez de abrir
        let linhas: Vec<String> = itens.iter().map(|x| if x.separator { "---".into() } else { format!("{} | {} | sub={} | icone={}", x.label, x.shortcut, x.sub.len(), x.img) }).collect();
        let _ = std::fs::write(std::env::temp_dir().join("safari-menu.txt"), linhas.join("\r\n"));
        unsafe {
            let _ = pm.adiar.Complete();
        }
        return;
    }
    let id = if itens.is_empty() { 0 } else { ui::mostrar_menu(POINT { x: pm.x, y: pm.y }, &itens) };
    unsafe {
        if id > 0 {
            if let Some(c) = cmds.get((id - 1) as usize) {
                let _ = pm.args.SetSelectedCommandId(*c);
            }
        }
        let _ = pm.adiar.Complete();
    }
    invalidar();
}

/// "12 bookmarks, 300 history items and 2 extensions imported."
pub fn resumo_import(r: &chrome::Resumo) -> String {
    format!("{} {}, {} {}, {} {}.", r.favoritos, t("bookmarks"), r.historico, t("history items"), r.extensoes, t("extensions"))
}

fn buscar_de_novo(voltar: bool, novo: bool) {
    let Some(b) = &a().busca else { return };
    let termo = b.texto.clone();
    if let Some(wv) = wv_atual() {
        web::buscar(&wv, &termo, voltar, novo);
    }
}
pub fn busca_mudou(texto: String, enter: bool) {
    if let Some(b) = &mut a().busca {
        b.texto = texto;
    }
    buscar_de_novo(shift() && enter, !enter);
    invalidar();
}

fn capturar_todas() {
    for t in &a().abas {
        if let (Some(wv), false) = (&t.wv, t.inicio) {
            web::capturar(t.id, wv);
        }
    }
}

pub fn editar_endereco() {
    a().editando = true;
    invalidar();
    unsafe {
        let _ = UpdateWindow(a().hwnd);
    }
    ui::abrir_campo_endereco();
}

// ------------------------------------------------------------------ menu da barra global (MacJanelaMenu)
fn item(m: HMENU, id: u16, texto: &str, atalho: &str) {
    let s = if atalho.is_empty() { texto.to_string() } else { format!("{texto}\t{atalho}") };
    append_menu(m, MF_STRING, id as usize, &s);
}
fn sep(m: HMENU) {
    unsafe {
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
    }
}
fn sub(bar: HMENU, titulo: &str, f: impl FnOnce(HMENU)) {
    unsafe {
        if let Ok(m) = CreatePopupMenu() {
            f(m);
            let w_ = wz(titulo);
            let _ = AppendMenuW(bar, MF_POPUP, m.0 as usize, pc(&w_));
        }
    }
}
/// os 15 últimos sites do menu History (lidos uma vez; anotar_visita só acrescenta)
static HIST_MENU: Global<Option<Vec<dados::Link>>> = Global::new(None);
fn hist_menu() -> Vec<dados::Link> {
    HIST_MENU
        .get()
        .get_or_insert_with(|| {
            let h = dados::historico();
            let mut vistos = std::collections::HashSet::new();
            h.into_iter().filter(|l| vistos.insert(l.url.clone())).take(15).collect()
        })
        .clone()
}

pub fn reconstruir_menu() {
    use cmd::*;
    unsafe {
        let Ok(bar) = CreateMenu() else { return };
        sub(bar, &t("File"), |m| {
            item(m, NOVA_JANELA, &t("New Window"), "Ctrl+N");
            item(m, JANELA_PRIVADA, &t("New Private Window"), "Ctrl+Shift+N");
            item(m, NOVA_ABA, &t("New Tab"), "Ctrl+T");
            item(m, ABRIR_ARQUIVO, &t("Open File…"), "Ctrl+O");
            item(m, ABRIR_LOCAL, &t("Open Location…"), "Ctrl+L");
            sep(m);
            append_menu(m, MF_STRING | if chrome::instalado() { MF_ENABLED } else { MF_GRAYED }, IMPORTAR_CHROME as usize, &t("Import From Google Chrome…"));
            item(m, IMPORTAR_HTML, &t("Import Bookmarks HTML File…"), "");
            item(m, EXPORTAR_HTML, &t("Export Bookmarks…"), "");
            sep(m);
            item(m, FECHAR_JANELA, &t("Close Window"), "Ctrl+Shift+W");
            item(m, FECHAR_ABA, &t("Close Tab"), "Ctrl+W");
            item(m, REABRIR, &t("Reopen Last Closed Tab"), "Ctrl+Shift+T");
            sep(m);
            item(m, COMPARTILHAR, &t("Share…"), "");
            item(m, EXPORTAR_PDF, &t("Export as PDF…"), "");
            item(m, IMPRIMIR, &t("Print…"), "Ctrl+P");
        });
        sub(bar, &t("Edit"), |m| {
            item(m, DESFAZER, &t("Undo"), "Ctrl+Z");
            item(m, REFAZER, &t("Redo"), "Ctrl+Shift+Z");
            sep(m);
            item(m, RECORTAR, &t("Cut"), "Ctrl+X");
            item(m, COPIAR, &t("Copy"), "Ctrl+C");
            item(m, COLAR, &t("Paste"), "Ctrl+V");
            item(m, TUDO, &t("Select All"), "Ctrl+A");
            sep(m);
            item(m, BUSCAR, &t("Find…"), "Ctrl+F");
            item(m, BUSCAR_PROX, &t("Find Next"), "Ctrl+G");
            item(m, BUSCAR_ANT, &t("Find Previous"), "Ctrl+Shift+G");
        });
        sub(bar, &t("View"), |m| {
            item(m, LAYOUT_COMPACTO, &if a().ajustes.layout == "compacto" { t("Use Separate Tab Layout") } else { t("Use Compact Tab Layout") }, "");
            item(m, SEMPRE_ABAS, &if a().ajustes.sempre_barra_abas { t("Hide Tab Bar") } else { t("Always Show Tab Bar") }, "");
            item(m, BARRA_FAVORITOS, &if a().ajustes.barra_favoritos { t("Hide Favorites Bar") } else { t("Show Favorites Bar") }, "Ctrl+Shift+B");
            item(m, LATERAL, &if a().ajustes.barra_lateral { t("Hide Sidebar") } else { t("Show Sidebar") }, "Ctrl+Shift+L");
            item(m, VISAO_ABAS, &t("Show Tab Overview"), "Ctrl+Shift+\\");
            item(m, DOWNLOADS, &t("Show Downloads"), "Ctrl+Alt+L");
            sep(m);
            item(m, PARAR, &t("Stop"), "Ctrl+.");
            item(m, RECARREGAR, &t("Reload Page"), "Ctrl+R");
            sep(m);
            item(m, LEITOR, &t("Show Reader"), "Ctrl+Shift+R");
            item(m, ZOOM_REAL, &t("Actual Size"), "Ctrl+0");
            item(m, ZOOM_MAIS, &t("Zoom In"), "Ctrl++");
            item(m, ZOOM_MENOS, &t("Zoom Out"), "Ctrl+-");
            sep(m);
            item(m, CODIGO, &t("Show Page Source"), "Ctrl+Alt+U");
            item(m, TELA_CHEIA, &if a().tela_cheia { t("Exit Full Screen") } else { t("Enter Full Screen") }, "Ctrl+Alt+F");
        });
        sub(bar, &t("History"), |m| {
            item(m, VOLTAR, &t("Back"), "Ctrl+[");
            item(m, AVANCAR, &t("Forward"), "Ctrl+]");
            item(m, INICIO, &t("Home"), "Ctrl+Shift+H");
            sep(m);
            item(m, REABRIR, &t("Reopen Last Closed Tab"), "Ctrl+Shift+T");
            if let Ok(rc) = CreatePopupMenu() {
                for (k, tt) in a().fechadas_titulos.iter().rev().take(20).enumerate() {
                    item(rc, FECHADA_ITEM + k as u16, &tt.chars().take(60).collect::<String>().replace('&', "&&"), "");
                }
                let w_ = wz(&t("Recently Closed"));
                let _ = AppendMenuW(m, MF_POPUP | if a().fechadas.is_empty() { MF_GRAYED } else { MF_ENABLED }, rc.0 as usize, pc(&w_));
            }
            append_menu(m, MF_STRING | if a().privado || dados::sessao().is_empty() { MF_GRAYED } else { MF_ENABLED }, SESSAO as usize, &t("Reopen All Windows from Last Session"));
            sep(m);
            let h = hist_menu();
            let mut vistos = std::collections::HashSet::new();
            for (k, l) in h.iter().filter(|l| vistos.insert(l.url.clone())).take(15).enumerate() {
                let tt = if l.titulo.is_empty() { dados::dominio(&l.url) } else { l.titulo.chars().take(60).collect() };
                item(m, HIST_ITEM + k as u16, &tt.replace('&', "&&"), "");
            }
            sep(m);
            item(m, HISTORICO, &t("Show All History"), "Ctrl+Y");
            item(m, LIMPAR_HIST, &t("Clear History…"), "");
        });
        sub(bar, &t("Bookmarks"), |m| {
            item(m, VER_FAVORITOS, &t("Show Bookmarks"), "Ctrl+Shift+Alt+B");
            item(m, VER_LEITURA, &t("Show Reading List"), "");
            item(m, ADD_FAVORITO, &t("Add Bookmark…"), "Ctrl+D");
            item(m, ADD_LEITURA, &t("Add to Reading List"), "Ctrl+Shift+D");
            item(m, EDITAR_FAVORITOS, &t("Edit Bookmarks"), "Ctrl+Alt+B");
            sep(m);
            // os soltos e uma subpasta por pasta
            for (k, f) in a().favoritos.iter().enumerate().take(1000) {
                if f.pasta.is_empty() {
                    item(m, FAV_ITEM + k as u16, &f.titulo.replace('&', "&&"), "");
                }
            }
            for p in dados::pastas(&a().favoritos) {
                if let Ok(sm) = CreatePopupMenu() {
                    for (k, f) in a().favoritos.iter().enumerate().take(1000) {
                        if f.pasta == p {
                            item(sm, FAV_ITEM + k as u16, &f.titulo.replace('&', "&&"), "");
                        }
                    }
                    let w_ = wz(&p.replace('&', "&&"));
                    let _ = AppendMenuW(m, MF_POPUP, sm.0 as usize, pc(&w_));
                }
            }
        });
        if a().ajustes.menu_develop {
        sub(bar, &t("Develop"), |m| {
            item(m, INSPETOR, &t("Show Web Inspector"), "Ctrl+Alt+I");
            item(m, CODIGO, &t("Show Page Source"), "Ctrl+Alt+U");
            sep(m);
            item(m, LIMPAR_CACHE, &t("Empty Caches"), "Ctrl+Alt+E");
        });
        }
        sub(bar, &t("Window"), |m| {
            item(m, MINIMIZAR, &t("Minimize"), "Ctrl+M");
            item(m, AMPLIAR, &t("Zoom"), "");
            sep(m);
            item(m, ABA_ANT, &t("Show Previous Tab"), "Ctrl+Shift+[");
            item(m, ABA_PROX, &t("Show Next Tab"), "Ctrl+Shift+]");
            item(m, VISAO_ABAS, &t("Show Tab Overview"), "Ctrl+Shift+\\");
            item(m, MOVER_ABA, &t("Move Tab to New Window"), "");
            sep(m);
            let fix = a().abas.get(a().atual).is_some_and(|t| t.fixada);
            item(m, FIXAR_ABA, &if fix { t("Unpin Tab") } else { t("Pin Tab") }, "");
            let mudo = a().abas.get(a().atual).is_some_and(|t| t.mudo);
            item(m, MUDO_ABA, &if mudo { t("Unmute Tab") } else { t("Mute Tab") }, "");
            sep(m);
            for (k, tb) in a().abas.iter().take(70).enumerate() {
                let tt = if tb.inicio { t("Start Page") } else if tb.titulo.is_empty() { dados::dominio(&tb.url) } else { tb.titulo.chars().take(60).collect() };
                append_menu(m, MF_STRING | if k == a().atual { MF_CHECKED } else { MF_UNCHECKED }, (ABA_ITEM + k as u16) as usize, &tt.replace('&', "&&"));
            }
            // as outras janelas do Safari (cada uma é um processo) e Juntar Todas as Janelas
            let outras = outras_janelas();
            sep(m);
            append_menu(m, MF_STRING | if outras.iter().any(|x| x.2) { MF_ENABLED } else { MF_GRAYED }, JUNTAR as usize, &t("Merge All Windows"));
            for (k, (_, titulo, _)) in outras.iter().enumerate().take(20) {
                append_menu(m, MF_STRING, (JANELA_ITEM + k as u16) as usize, &titulo.chars().take(60).collect::<String>().replace('&', "&&"));
            }
        });
        sub(bar, &t("Help"), |m| {
            item(m, AJUDA, &t("Safari Help"), "");
            item(m, AJUSTES, &t("Settings…"), "Ctrl+,");
            item(m, EXTENSOES, &t("Extensions…"), "");
            item(m, PADRAO, &t("Set Safari as Default Browser"), "");
        });
        let velho = a().hmenu;
        a().hmenu = bar;
        let p = wz("MacJanelaMenu");
        let _ = SetPropW(a().hwnd, pc(&p), HANDLE(bar.0));
        if !velho.0.is_null() {
            let _ = DestroyMenu(velho);
        }
    }
}

// ------------------------------------------------------------------ eventos do motor
fn ao_evento(e: web::Ev) {
    use web::Ev;
    match e {
        Ev::Pronto => {
            medir("motor pronto (1ª aba)");
            posicionar();
        }
        Ev::Navegando(id, u) => {
            if let Some(t) = a().aba_mut(id) {
                t.carregando = true;
                if !u.is_empty() && !u.starts_with("about:") {
                    t.url = u;
                }
                t.leitor = false;
            }
            invalidar();
        }
        Ev::Fonte(id, u) => {
            if let Some(t) = a().aba_mut(id) {
                if !u.is_empty() && u != "about:blank" {
                    t.url = u;
                    t.inicio = false;
                }
            }
            invalidar();
        }
        Ev::Titulo(id, s) => {
            if let Some(t) = a().aba_mut(id) {
                t.titulo = s;
            }
            if a().aba(id).is_some_and(|t| t.id == a().cur().id) {
                let tt = a().cur().titulo.clone();
                let w_ = wz(if tt.is_empty() { "Safari" } else { &tt });
                unsafe {
                    let _ = SetWindowTextW(a().hwnd, pc(&w_));
                }
            }
            reconstruir_menu();
            invalidar();
        }
        Ev::Historico(id, b, f) => {
            if let Some(t) = a().aba_mut(id) {
                t.voltar = b;
                t.avancar = f;
            }
            invalidar();
        }
        Ev::Concluido(id, _ok) => {
            medir("página carregada");
            // teste: --testar-sugestao abre o campo, escreve "git" e clica na 1ª sugestão (timer 7)
            if tem_arg("--testar-sugestao") {
                static FEITO2: std::sync::Once = std::sync::Once::new();
                FEITO2.call_once(|| unsafe {
                    editar_endereco();
                    teste_log(&format!("campo aberto: {}", ui::campo_ativo()));
                    ui::campo_definir("git");
                    SetTimer(a().hwnd, 7, 900, None);
                });
            }
            // teste: --rolar N rola a página (para ver o efeito da borda de rolagem na foto)
            if let Some(n) = arg_valor("--rolar") {
                if let Some(wv) = a().aba(id).and_then(|t| t.wv.clone()) {
                    web::script(&wv, &format!("window.scrollTo(0,{n})"), |_| {});
                }
            }
            // teste: --testar-menu simula um clique direito na página (DevTools) para conferir o nosso menu
            if tem_arg("--testar-menu") {
                static FEITO: std::sync::Once = std::sync::Once::new();
                if let Some(wv) = a().aba(id).and_then(|t| t.wv.clone()) {
                    FEITO.call_once(|| {
                        for tipo in ["mousePressed", "mouseReleased"] {
                            web::cdp(&wv, "Input.dispatchMouseEvent", &format!(r#"{{"type":"{tipo}","x":300,"y":200,"button":"right","clickCount":1}}"#));
                        }
                    });
                }
            }
            // a janela-filha do motor só existe depois da 1ª página: recorta agora
            recortar_paginas();
            a().popup_bloqueado.clear();
            // por site: o zoom lembrado e o Leitor automático
            if let Some(t) = a().aba_mut(id) {
                let dom = dados::dominio(&t.url);
                if let Some((_, z)) = dados::zoom_sites().into_iter().find(|x| x.0 == dom) {
                    t.zoom = z;
                    if let Some(c) = &t.ctl {
                        unsafe {
                            let _ = c.SetZoomFactor(z);
                        }
                    }
                }
                if !t.leitor && !dom.is_empty() && dados::leitor_sites().contains(&dom) {
                    if let Some(wv) = t.wv.clone() {
                        t.leitor = true;
                        web::leitor(&wv, true, escuro());
                    }
                }
            }
            let privado = a().privado;
            if let Some(t) = a().aba_mut(id) {
                t.carregando = false;
                if !privado && !t.inicio {
                    dados::anotar_visita(&t.titulo, &t.url);
                    let l = dados::Link { titulo: t.titulo.clone(), url: t.url.clone(), quando: dados::agora(), ..Default::default() };
                    if let Some(v) = HIST_MENU.get().as_mut() {
                        v.retain(|x| x.url != l.url);
                        v.insert(0, l);
                        v.truncate(15);
                    }
                }
                if let Some(wv) = t.wv.clone() {
                    if app2d::modo_foto() {
                        web::capturar(id, &wv);
                    }
                }
            }
            reconstruir_menu();
            invalidar();
        }
        Ev::Icone(id, png) => {
            let dom = a().aba(id).map(|t| dados::dominio(&t.url)).unwrap_or_default();
            if !dom.is_empty() && !a().privado {
                let p = dados::pasta().join("icones");
                let _ = std::fs::create_dir_all(&p);
                let _ = std::fs::write(p.join(format!("{dom}.png")), &png);
                a().icones_dom.insert(dom, png.clone());
            }
            if let Some(t) = a().aba_mut(id) {
                t.icone = Some(png);
            }
            a().bitmaps.remove(&(id, 0));
            invalidar();
        }
        Ev::Cor(id, s) => {
            if let Some(t) = a().aba_mut(id) {
                t.cor = ui::cor_css(&s);
            }
            invalidar();
        }
        Ev::NovaJanela(u) => {
            // extensões vindas do Chrome abrem a página de boas-vindas ao instalar: lá já foram vistas
            if tick() >= a().silencio_ate {
                nova_aba(Some(&u), true);
            }
        }
        Ev::Busca(n, i) => {
            if let Some(b) = &mut a().busca {
                b.total = n;
                b.atual = i;
            }
            invalidar();
        }
        Ev::Captura(id, png) => {
            if let Some(t) = a().aba_mut(id) {
                t.miniatura = Some(png);
            }
            a().bitmaps.remove(&(id, 1));
            invalidar();
        }
        Ev::Download => {
            unsafe {
                SetTimer(a().hwnd, 2, 500, None);
            }
            invalidar();
        }
        Ev::Som(id, tocando, mudo) => {
            if let Some(t) = a().aba_mut(id) {
                t.som = tocando;
                t.mudo = mudo;
            }
            reconstruir_menu();
            invalidar();
        }
        Ev::TelaCheia(id, on) => {
            if a().aba(id).is_some_and(|t| t.id == a().cur().id) || !on {
                a().video_cheio = on;
                if on && !a().tela_cheia {
                    tela_cheia(true);
                    a().cheia_pelo_video = true;
                } else if !on && a().cheia_pelo_video {
                    a().cheia_pelo_video = false;
                    tela_cheia(false);
                }
                posicionar();
                invalidar();
            }
        }
        Ev::ExtBaixada(id, pasta, ok) => {
            if ok {
                extensoes::adicionar_pasta(&pasta);
            } else {
                a().instalando.retain(|x| *x != id);
                a().aviso_ext = t("The extension couldn't be downloaded from the Chrome Web Store.");
            }
            invalidar();
        }
        Ev::Menu(pm) => menu_da_pagina(*pm),
        Ev::Permissao(pp) => unsafe {
            // como a folha do Safari: "“site” quer usar a sua câmera"
            let nome = match pp.tipo.as_str() {
                "microphone" => t("your microphone"),
                "camera" => t("your camera"),
                "location" => t("your current location"),
                "notifications" => t("to send you notifications"),
                "clipboard" => t("your clipboard"),
                "downloads" => t("to download multiple files"),
                _ => t("a feature of your computer"),
            };
            let q = format!("“{}” {} {}", pp.dominio, t("would like to use"), nome);
            let sim = message_box(&q, "Safari", MB_YESNO | MB_ICONQUESTION) == IDYES;
            dados::guardar_permissao(&pp.dominio, &pp.tipo, sim);
            let _ = pp.args.SetState(if sim { COREWEBVIEW2_PERMISSION_STATE_ALLOW } else { COREWEBVIEW2_PERMISSION_STATE_DENY });
            let _ = pp.adiar.Complete();
        },
        Ev::ExtAtualizada(id, pasta, nova) => extensoes::trocar_versao(&id, &pasta, &nova),
        Ev::PopupBloqueado(u) => {
            a().popup_bloqueado = u;
            invalidar();
        }
        Ev::PerguntarDownload(pd) => unsafe {
            let caminho = pd.sugerido.clone();
            let nome = std::path::Path::new(&caminho).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            match pick_file(true, &[("*", "*.*")], None, Some(&nome)) {
                Some(f) => {
                    let w_ = wz(&f);
                    let _ = pd.args.SetResultFilePath(pc(&w_));
                    if let Ok(op) = pd.args.DownloadOperation() {
                        a().downloads.push(Download { op: Some(op), caminho: f, recebido: 0, total: 0, estado: 0, pausado: false });
                        SetTimer(a().hwnd, 2, 500, None);
                    }
                }
                None => {
                    let _ = pd.args.SetCancel(true);
                }
            }
            let _ = pd.adiar.Complete();
            invalidar();
        },
        Ev::Sincronizado(f, h, e) => {
            a().favoritos = dados::favoritos();
            a().historico = dados::historico();
            HIST_MENU.get().take();
            extensoes::instalar_pendentes();
            a().aviso_import = resumo_import(&chrome::Resumo { favoritos: f, historico: h, extensoes: e });
            reconstruir_menu();
            invalidar();
        }
        Ev::Pdf(caminho, ok) => {
            if !ok {
                message_box(&t("The PDF couldn't be saved."), "Safari", MB_OK | MB_ICONWARNING);
            } else {
                let _ = caminho;
            }
        }
        Ev::Fechar(id) => {
            if let Some(i) = a().abas.iter().position(|t| t.id == id) {
                fechar_aba(i);
            }
        }
    }
}

fn atualizar_downloads() {
    let mut ativo = false;
    for d in &mut a().downloads {
        let Some(op) = &d.op else { continue };
        unsafe {
            let _ = op.BytesReceived(&mut d.recebido);
            let _ = op.TotalBytesToReceive(&mut d.total);
            let mut st = COREWEBVIEW2_DOWNLOAD_STATE::default();
            let _ = op.State(&mut st);
            d.estado = if st == COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED {
                1
            } else if st == COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED {
                2
            } else {
                0
            };
        }
        if d.estado == 0 {
            ativo = true;
        }
    }
    if !ativo {
        unsafe {
            let _ = KillTimer(a().hwnd, 2);
        }
    }
    invalidar();
}

// ------------------------------------------------------------------ janela
fn criar_janela() -> Option<HWND> {
    unsafe {
        let inst: HINSTANCE = GetModuleHandleW(None).ok()?.into();
        let cls = wz("SafariJanela");
        let icone = LoadIconW(inst, comum::windows::core::PCWSTR(1 as *const u16)).unwrap_or_default();
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(proc_),
            hInstance: inst,
            lpszClassName: pc(&cls),
            hIcon: icone,
            hIconSm: icone,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        });
        let mut cur = POINT::default();
        let _ = GetCursorPos(&mut cur);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromPoint(cur, MONITOR_DEFAULTTOPRIMARY), &mut mi);
        let k = GetDpiForSystem() as f32 / 96.0;
        let wk = mi.rcWork;
        let (ww, hh) = if app2d::modo_foto() {
            (arg_valor("--largura").and_then(|v| v.parse::<f32>().ok()).unwrap_or(1108.0), arg_valor("--altura").and_then(|v| v.parse::<f32>().ok()).unwrap_or(690.0))
        } else {
            (1180.0f32.min((wk.right - wk.left) as f32 / k - 60.0), 800.0f32.min((wk.bottom - wk.top) as f32 / k - 40.0))
        };
        let (ww, hh) = ((ww * k) as i32, (hh * k) as i32);
        let titulo = wz("Safari");
        let h = CreateWindowExW(
            WS_EX_APPWINDOW,
            pc(&cls),
            pc(&titulo),
            WS_POPUP | WS_THICKFRAME | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_CLIPCHILDREN,
            wk.left + (wk.right - wk.left - ww) / 2,
            wk.top + (wk.bottom - wk.top - hh) / 2,
            ww,
            hh,
            None,
            None,
            inst,
            None,
        )
        .ok()?;
        app2d::s().wnd = h;
        let d = BOOL::from(escuro());
        let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(20), &d as *const _ as _, 4);
        let _ = DwmExtendFrameIntoClientArea(h, &MARGINS { cxLeftWidth: 0, cxRightWidth: 0, cyTopHeight: 1, cyBottomHeight: 0 });
        let canto = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, &canto as *const _ as _, 4);
        let _ = SetWindowPos(h, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
        if !app2d::modo_foto() {
            app2d::lembrar(h);
        }
        Some(h)
    }
}

unsafe fn hit_test(h: HWND, l: LPARAM) -> LRESULT {
    let p = screen_to_client(h, l);
    let mut rc = RECT::default();
    let _ = GetClientRect(h, &mut rc);
    let s_ = GetDpiForWindow(h).max(96) as f32 / 96.0;
    let b = (6.0 * s_) as i32;
    if a().tela_cheia {
        return LRESULT(HTCLIENT as isize);
    }
    if !IsZoomed(h).as_bool() {
        let e = match (p.y < b, p.y >= rc.bottom - b, p.x < b, p.x >= rc.right - b) {
            (true, _, true, _) => HTTOPLEFT,
            (true, _, _, true) => HTTOPRIGHT,
            (_, true, true, _) => HTBOTTOMLEFT,
            (_, true, _, true) => HTBOTTOMRIGHT,
            (_, _, true, _) => HTLEFT,
            (_, _, _, true) => HTRIGHT,
            (true, _, _, _) => HTTOP,
            (_, true, _, _) => HTBOTTOM,
            _ => HTCLIENT,
        };
        if e != HTCLIENT {
            return LRESULT(e as isize);
        }
    }
    let (x, y) = (p.x as f32 / s_, p.y as f32 / s_);
    let l = ui::layout();
    let controle = a().hits.iter().any(|(r, _)| in_rect(r, x, y));
    let arrasta = !controle && (y < l.barra.bottom || (l.abas.bottom > l.abas.top && in_rect(&l.abas, x, y) && !a().hits.iter().any(|(r, ac)| matches!(ac, Acao::Aba(_)) && in_rect(r, x, y))));
    LRESULT(if arrasta && x >= l.barra.left - 300.0 { HTCAPTION } else { HTCLIENT } as isize)
}

fn clique(x: f32, y: f32, direito: bool, duplo: bool) {
    let hits = a().hits.clone();
    // clicar fora do botão da extensão fecha o popup aberto (o botão abre/fecha ele mesmo)
    if !hits.iter().any(|(r, ac)| matches!(ac, Acao::Extensao(_)) && in_rect(r, x, y)) {
        extensoes::fechar_popup();
    }
    let Some((r, ac)) = hits.iter().rev().find(|(r, _)| in_rect(r, x, y)).copied() else {
        if duplo {
            comando(cmd::AMPLIAR);
        }
        return;
    };
    let h = a().hwnd;
    unsafe {
        match ac {
            Acao::Fechar => {
                let _ = PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            Acao::Minimizar => {
                let _ = ShowWindow(h, SW_MINIMIZE);
            }
            Acao::Ampliar => comando(if a().tela_cheia { cmd::TELA_CHEIA } else { cmd::AMPLIAR }),
            Acao::Lateral => comando(cmd::LATERAL),
            Acao::Grupos => ui::menu_grupos(r),
            Acao::Voltar => comando(cmd::VOLTAR),
            Acao::Avancar => comando(cmd::AVANCAR),
            Acao::Endereco => editar_endereco(),
            Acao::MenuPagina => ui::menu_pagina(r),
            Acao::Recarregar => comando(if a().cur().carregando { cmd::PARAR } else { cmd::RECARREGAR }),
            Acao::Compartilhar => ui::menu_compartilhar(),
            Acao::NovaAba => comando(cmd::NOVA_ABA),
            Acao::VisaoAbas => comando(cmd::VISAO_ABAS),
            Acao::Downloads => ui::menu_downloads(),
            Acao::Som(i) => alternar_mudo(i),
            Acao::Pasta(k) => ui::menu_pasta(k, r),
            Acao::BuscaHistorico => ui::editar_busca_historico(r),
            Acao::Grupo(k) => trocar_grupo(k),
            Acao::AbrirPopup => {
                let u = std::mem::take(&mut a().popup_bloqueado);
                if !u.is_empty() {
                    nova_aba(Some(&u), true);
                }
            }
            Acao::Fav(op, i) => ui::editar_favorito(op, i, r),
            Acao::FavGeral(op) => ui::favoritos_geral(op, r),
            Acao::PainelAjustes(k) => {
                a().painel = k;
                a().rolagem = 0.0;
                if k == 4 || k == 6 {
                    a().chrome_perfis = chrome::perfis();
                }
                if k == 5 {
                    extensoes::listar();
                }
                invalidar();
            }
            Acao::Extensao(i) => {
                let s_ = sc();
                let p = to_screen(h, (r.left * s_) as i32, (r.bottom * s_) as i32);
                let dir = to_screen(h, (r.right * s_) as i32, 0).x;
                let tem_popup = a().extensoes.get(i).is_some_and(|e| e.popup.is_some());
                if direito || !tem_popup {
                    ui::menu_extensao(i, r);
                } else {
                    extensoes::abrir_popup(i, p.x, p.y, dir);
                }
            }
            Acao::InstalarExt => {
                if let Some(id) = extensoes::id_da_loja(&a().cur().url.clone()) {
                    extensoes::instalar_da_loja(&id);
                }
            }
            Acao::Sugestao(k) => {
                teste_log(&format!("clique na sugestão {k} de {}", a().sugestoes.len()));
                if let Some(sg) = a().sugestoes.get(k).cloned() {
                    teste_log(&format!("indo para {}", sg.url));
                    a().sugestoes.clear();
                    ir_para(&sg.url);
                }
            }
            Acao::Aba(i) => {
                if direito {
                    ui::menu_aba(i);
                } else if a().vista == Vista::VisaoAbas || i != a().atual {
                    mostrar_aba(i);
                } else if a().ajustes.layout == "compacto" {
                    editar_endereco();
                }
            }
            Acao::FecharAba(i) => fechar_aba(i),
            Acao::Link(k, i) => ui::abrir_link(k, i, direito),
            Acao::Secao(s) => {
                // clicar na seção aberta recolhe (a setinha ao lado do nome)
                a().secao_aberta = !(a().secao == s && a().secao_aberta);
                a().secao = s;
                if s == Secao::Historico {
                    a().historico = dados::historico();
                }
                invalidar();
            }
            Acao::Personalizar => ui::menu_personalizar(r),
            Acao::BuscaAnterior => buscar_de_novo(true, false),
            Acao::BuscaProxima => buscar_de_novo(false, false),
            Acao::BuscaFim => comando(cmd::BUSCAR),
            Acao::BuscaCampo => ui::editar_busca(),
            Acao::Ajuste(k) => ui::mudar_ajuste(k, r),
            Acao::Perfil => ui::menu_perfis(r),
            Acao::PadraoNavegador => padrao::tornar_padrao(),
            Acao::LimparHistorico => comando(cmd::LIMPAR_HIST),
            Acao::Nada => {}
        }
    }
}

extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_NCCALCSIZE if w_.0 != 0 => {
                if IsZoomed(h).as_bool() {
                    let p = &mut *(l.0 as *mut NCCALCSIZE_PARAMS);
                    let dpi = GetDpiForWindow(h);
                    let pad = GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
                    let x = GetSystemMetricsForDpi(SM_CXFRAME, dpi) + pad;
                    let y = GetSystemMetricsForDpi(SM_CYFRAME, dpi) + pad;
                    p.rgrc[0].left += x;
                    p.rgrc[0].right -= x;
                    p.rgrc[0].top += y;
                    p.rgrc[0].bottom -= y;
                }
                return LRESULT(0);
            }
            WM_NCHITTEST => return hit_test(h, l),
            WM_NCLBUTTONDBLCLK if w_.0 == HTCAPTION as usize => {
                comando(cmd::AMPLIAR);
                return LRESULT(0);
            }
            WM_NCACTIVATE => {
                a().ativo = w_.0 != 0;
                invalidar();
                return LRESULT(1);
            }
            WM_PAINT => return wm_paint(h, ui::pintar),
            WM_ERASEBKGND => return LRESULT(1),
            WM_SIZE => {
                on_size(l);
                ui::vidro_tamanho();
                aplicar_cantos();
                posicionar();
                if let Some(ctl) = a().abas.get(a().atual).and_then(|t| t.ctl.clone()) {
                    let _ = ctl.NotifyParentWindowPositionChanged();
                }
                return LRESULT(0);
            }
            WM_MOVE => {
                for t in &a().abas {
                    if let Some(c) = &t.ctl {
                        let _ = c.NotifyParentWindowPositionChanged();
                    }
                }
            }
            WM_DPICHANGED => {
                on_dpi(w_, l);
                posicionar();
                return LRESULT(0);
            }
            WM_GETMINMAXINFO => {
                let i = &mut *(l.0 as *mut MINMAXINFO);
                let s_ = GetDpiForWindow(h).max(96) as f32 / 96.0;
                i.ptMinTrackSize.x = (560.0 * s_) as i32;
                i.ptMinTrackSize.y = (360.0 * s_) as i32;
                // janela WS_POPUP maximiza no monitor inteiro (por cima da barra de menus e do Dock): limita à área de
                // trabalho, com a borda que o WM_NCCALCSIZE tira de volta quando ampliada
                let mon = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
                let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
                if GetMonitorInfoW(mon, &mut mi).as_bool() {
                    let dpi = GetDpiForWindow(h);
                    let pad = GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
                    let fx = GetSystemMetricsForDpi(SM_CXFRAME, dpi) + pad;
                    let fy = GetSystemMetricsForDpi(SM_CYFRAME, dpi) + pad;
                    let (wk, mo) = (mi.rcWork, mi.rcMonitor);
                    i.ptMaxPosition = POINT { x: wk.left - mo.left - fx, y: wk.top - mo.top - fy };
                    i.ptMaxSize = POINT { x: wk.right - wk.left + 2 * fx, y: wk.bottom - wk.top + 2 * fy };
                    i.ptMaxTrackSize = POINT { x: i.ptMaxSize.x.max(i.ptMaxTrackSize.x), y: i.ptMaxSize.y.max(i.ptMaxTrackSize.y) };
                }
                return LRESULT(0);
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED => {
                if !app2d::modo_foto() {
                    semaforo::ler(true);
                    conferir_tema();
                }
                invalidar();
            }
            WM_ACTIVATE => {
                if a().tela_cheia {
                    // em tela cheia fica por cima da barra de menus e do Dock só enquanto está na frente
                    let _ = SetWindowPos(h, if loword(w_.0) != 0 { HWND_TOPMOST } else { HWND_NOTOPMOST }, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
                if loword(w_.0) != 0 {
                    if let Some(ctl) = a().abas.get(a().atual).and_then(|t| t.ctl.clone()) {
                        if !a().cur().inicio && a().vista == Vista::Pagina && !a().editando {
                            let _ = ctl.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
                        }
                    }
                }
            }
            WM_CTLCOLOREDIT => return ui::cor_campo(HDC(w_.0 as *mut _)),
            WM_FIELDLOST => {
                let fh = app2d::s().field.h;
                if !fh.0.is_null() && GetFocus() != fh {
                    field_close();
                }
                return LRESULT(0);
            }
            WM_COMMAND => {
                let id = loword(w_.0) as u16;
                // EN_CHANGE do campo de busca na página
                if hiword(w_.0) == 0x0300 {
                    if a().vista == Vista::Historico && (l.0 as *mut std::ffi::c_void) == app2d::s().field.h.0 {
                        let mut b = [0u16; 512];
                        let n = GetWindowTextW(app2d::s().field.h, &mut b) as usize;
                        a().filtro = String::from_utf16_lossy(&b[..n]);
                        a().rolagem = 0.0;
                        invalidar();
                        return LRESULT(0);
                    }
                    if a().busca.is_some() && (l.0 as *mut std::ffi::c_void) == app2d::s().field.h.0 {
                        let mut b = [0u16; 512];
                        let n = GetWindowTextW(app2d::s().field.h, &mut b) as usize;
                        busca_mudou(String::from_utf16_lossy(&b[..n]), false);
                    }
                    return LRESULT(0);
                }
                if l.0 == 0 {
                    comando(id);
                }
                return LRESULT(0);
            }
            WM_CMD => {
                comando(w_.0 as u16);
                return LRESULT(0);
            }
            WM_WEB => {
                let e = *Box::from_raw(l.0 as *mut web::Ev);
                ao_evento(e);
                return LRESULT(0);
            }
            WM_TIMER => {
                if w_.0 == 2 {
                    atualizar_downloads();
                }
                if w_.0 == 4 {
                    vigiar_tela_cheia();
                }
                if w_.0 == 5 && ui::tique_anim() {
                    posicionar();
                }
                if w_.0 == 6 {
                    ui::vigiar_menu();
                }
                if w_.0 == 8 {
                    let _ = KillTimer(h, 8);
                    invalidar();
                }
                if w_.0 == 9 {
                    // o cursor do campo pisca
                    invalidar();
                }
                if w_.0 == 10 {
                    // teste: --testar-temas passa por Golden Gate, Tahoe, Sequoia e volta ao Golden Gate (1 por segundo)
                    if tem_arg("--testar-temas") {
                        static PASSO: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                        let k = PASSO.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let (liquid, aqua) = match k {
                            0 => (true, true),
                            1 => (true, false),
                            2 => (false, false),
                            _ => (true, true),
                        };
                        semaforo::forcar(semaforo::Estado { liquid, aqua, ..Default::default() });
                    }
                    conferir_tema();
                }
                if w_.0 == 7 {
                    let _ = KillTimer(h, 7);
                    let c = ui::ret_campo();
                    teste_log(&format!("sugestões: {}  editando: {}  campo: {}", a().sugestoes.len(), a().editando, ui::campo_ativo()));
                    let s_ = sc();
                    let (x, y) = (((c.left + c.right) / 2.0 * s_) as isize, ((c.bottom + 51.0) * s_) as isize);
                    let _ = PostMessageW(h, WM_LBUTTONDOWN, WPARAM(1), LPARAM((y << 16) | x));
                    let _ = PostMessageW(h, WM_LBUTTONUP, WPARAM(0), LPARAM((y << 16) | x));
                }
                if w_.0 == 3 {
                    // a linha de carregamento anda enquanto a aba carrega
                    if !a().abas.iter().any(|t| t.carregando && !t.inicio) {
                        let _ = KillTimer(h, 3);
                    }
                    invalidar();
                }
                return LRESULT(0);
            }
            WM_MOUSEMOVE => {
                let s_ = sc();
                let p = (get_x_lparam(l) as f32 / s_, get_y_lparam(l) as f32 / s_);
                if a().arrastando.is_some() && w_.0 & 1 != 0 {
                    arrastar_aba_para(p.0, p.1);
                }
                if ui::campo_ativo() && w_.0 & 1 != 0 {
                    ui::arrastar_campo(p.0, false);
                }
                if p != a().mouse {
                    a().mouse = p;
                    let luzes = p.1 < 40.0 && p.0 < 90.0;
                    if luzes != a().luzes {
                        a().luzes = luzes;
                    }
                    let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                    let _ = TrackMouseEvent(&mut tme);
                    invalidar();
                }
                return LRESULT(0);
            }
            0x02A3 => {
                // WM_MOUSELEAVE
                ui::esconder_previa();
                a().mouse = (-1.0, -1.0);
                a().luzes = false;
                invalidar();
                return LRESULT(0);
            }
            WM_MOUSEWHEEL => {
                let l = ui::layout();
                let (mx, my) = a().mouse;
                if in_rect(&l.abas, mx, my) || (a().ajustes.layout == "compacto" && my < ui::BARRA) {
                    a().rolagem_abas = (a().rolagem_abas - wheel_delta(w_) / 120.0 * 60.0).max(0.0);
                    invalidar();
                    return LRESULT(0);
                }
                if a().vista != Vista::Pagina || a().cur().inicio {
                    let mx = (a().rolagem_total).max(0.0);
                    a().rolagem = (a().rolagem - wheel_delta(w_) / 120.0 * 60.0).clamp(0.0, mx);
                    invalidar();
                }
                return LRESULT(0);
            }
            WM_LBUTTONDOWN | WM_RBUTTONUP | WM_LBUTTONDBLCLK => {
                let s0 = sc();
                let (cx, cy) = (get_x_lparam(l) as f32 / s0, get_y_lparam(l) as f32 / s0);
                // clique dentro do campo aberto: só mexe no cursor
                if ui::campo_ativo() && m != WM_RBUTTONUP && ui::campo_contem(cx, cy) {
                    ui::clique_campo(cx, (w_.0 & 4) != 0, m == WM_LBUTTONDBLCLK);
                    SetCapture(h);
                    return LRESULT(0);
                }
                // o clique numa sugestão: fechar o campo apagava a lista antes de o clique ser lido
                let sugestoes = a().sugestoes.clone();
                ui::fechar_campo(0);
                if !app2d::s().field.h.0.is_null() {
                    field_close();
                }
                a().sugestoes = sugestoes;
                a().editando = false;
                let s_ = sc();
                let (x, y) = (get_x_lparam(l) as f32 / s_, get_y_lparam(l) as f32 / s_);
                clique(x, y, m == WM_RBUTTONUP, m == WM_LBUTTONDBLCLK);
                a().sugestoes.clear();
                if m == WM_LBUTTONDOWN && !a().editando {
                    if let Some((_, Acao::Aba(i))) = a().hits.clone().iter().rev().find(|(r, _)| in_rect(r, x, y)) {
                        a().arrastando = Some(*i);
                        SetCapture(h);
                    }
                }
                posicionar();
                invalidar();
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                if ui::campo_ativo() {
                    let _ = ReleaseCapture();
                    ui::arrastar_campo(get_x_lparam(l) as f32 / sc(), true);
                }
                if let Some(i) = a().arrastando.take() {
                    let _ = ReleaseCapture();
                    // soltou longe da barra (fora da janela): a aba vira uma janela nova, como no Safari
                    let mut c = POINT::default();
                    let mut wr = RECT::default();
                    let _ = GetCursorPos(&mut c);
                    let _ = GetWindowRect(h, &mut wr);
                    let longe = (60.0 * sc()) as i32;
                    let fora = c.y < wr.top - longe || c.y > wr.top + (ui::layout().abas.bottom * sc()) as i32 + longe * 2 || c.x < wr.left - longe || c.x > wr.right + longe;
                    if fora && a().abas.len() > 1 && i < a().abas.len() && !a().abas[i].inicio {
                        a().atual = i;
                        comando(cmd::MOVER_ABA);
                    }
                }
                return LRESULT(0);
            }
            WM_MBUTTONUP => {
                let s_ = sc();
                let (x, y) = (get_x_lparam(l) as f32 / s_, get_y_lparam(l) as f32 / s_);
                if let Some((_, Acao::Aba(i))) = a().hits.clone().iter().rev().find(|(r, _)| in_rect(r, x, y)) {
                    fechar_aba(*i);
                }
                return LRESULT(0);
            }
            WM_CHAR if ui::campo_ativo() => {
                ui::caracter(w_.0 as u32);
                return LRESULT(0);
            }
            WM_KILLFOCUS if ui::campo_ativo() => {
                // a página (ou outro app) pegou o foco: fecha o campo, como o Safari
                ui::fechar_campo(0);
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                if ui::campo_ativo() && ui::tecla_campo(w_.0 as u16) {
                    return LRESULT(0);
                }
                if let Some(c) = atalho(w_.0 as u16) {
                    comando(c);
                    return LRESULT(0);
                }
            }
            WM_CLOSE => {
                let _ = DestroyWindow(h);
                return LRESULT(0);
            }
            WM_QUERYENDSESSION => return LRESULT(1),
            WM_ENDSESSION if w_.0 != 0 => {
                // o Windows vai desligar: todas as janelas guardam as abas (voltam juntas)
                if !a().privado {
                    let v: Vec<String> = a().abas.iter().filter(|t| !t.fixada && !t.inicio && !t.url.is_empty()).map(|t| t.url.clone()).collect();
                    dados::salvar_sessao_janela(std::process::id(), &v);
                    guardar_grupo_atual();
                }
                return LRESULT(0);
            }
            WM_JUNTAR => {
                // só junta com o mesmo perfil (e nunca a janela privada)
                if !a().privado {
                    mandar_abas(HWND(w_.0 as *mut _));
                }
                return LRESULT(0);
            }
            WM_COPYDATA => {
                let cd = &*(l.0 as *const COPYDATASTRUCT);
                if cd.dwData == COPIA_JUNTAR && !cd.lpData.is_null() {
                    let s = String::from_utf16_lossy(std::slice::from_raw_parts(cd.lpData as *const u16, cd.cbData as usize / 2));
                    for u in s.lines().filter(|x| !x.is_empty()) {
                        nova_aba(Some(u), false);
                        a().atual = a().abas.len() - 1;
                    }
                    reconstruir_menu();
                    invalidar();
                }
                return LRESULT(1);
            }
            WM_DESTROY => {
                if !a().privado && !app2d::modo_foto() {
                    guardar_grupo_atual();
                    // a sessão: se ficaram outras janelas, esta foi fechada de propósito (não volta); se é a última,
                    // as abas dela ficam para a próxima abertura junto com as das que fecharam ao sair do Windows
                    let v: Vec<String> = a().abas.iter().filter(|t| !t.fixada && !t.inicio && !t.url.is_empty()).map(|t| t.url.clone()).collect();
                    if outras_janelas().iter().any(|x| x.2) {
                        dados::apagar_sessao_janela(std::process::id());
                    } else {
                        dados::salvar_sessao_janela(std::process::id(), &v);
                    }
                    salvar_fixadas();
                }
                for t in &a().abas {
                    if let Some(c) = &t.ctl {
                        web::fechar(c);
                    }
                }
                PostQuitMessage(0);
                return LRESULT(0);
            }
        // tema trocado nos Ajustes (comum::tema::avisar)
            _ if comum::tema::mudou(m) => return proc_(h, WM_SETTINGCHANGE, WPARAM(0), LPARAM(0)),
            _ => {}
        }
        DefWindowProcW(h, m, w_, l)
    }
}

fn main() {
    medir("início");
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|x| x == "--registrar") {
        padrao::registrar();
        return;
    }
    if app2d::modo_foto() {
        if let Some(e) = arg_valor("--estilo") {
            semaforo::forcar(semaforo::Estado { liquid: e == "tahoe" || e == "golden", aqua: e == "golden", grafite: tem_arg("--grafite"), ..Default::default() });
        }
    }
    // teste: só lê os perfis do Chrome e conta o que daria para importar (não grava nada no Safari)
    if let Some(saida) = arg_valor("--checar-chrome") {
        let mut o = String::new();
        for p in chrome::perfis() {
            o.push_str(&format!("{} | {} | favoritos={} historico={} extensoes={}\r\n", p.pasta, p.nome, chrome::favoritos(&p).len(), chrome::historico(&p, 0).len(), chrome::extensoes(&p).iter().map(|x| x.0.clone()).collect::<Vec<_>>().join(",")));
        }
        let _ = std::fs::write(saida, o);
        return;
    }
    if !app2d::init() {
        std::process::exit(1);
    }
    // a URL vinda do Windows (navegador padrão) ou da linha de comando
    let mut pula = false;
    let mut urls: Vec<String> = Vec::new();
    for x in &args {
        if pula {
            pula = false;
            continue;
        }
        if ["--foto", "--estilo", "--tema", "--vista", "--perfil", "--foto-espera", "--largura", "--altura", "--painel", "--instalar-ext", "--checar-chrome", "--importar-chrome", "--abrir-popup", "--rolar", "--mouse"].contains(&x.as_str()) {
            pula = true;
            continue;
        }
        if x.starts_with("--") {
            continue;
        }
        urls.push(x.clone());
    }
    let ajustes = dados::ajustes();
    let perfil = arg_valor("--perfil").unwrap_or_else(|| "Personal".into());
    // favoritos, histórico e o resto são de cada perfil
    dados::usar_perfil(&perfil);
    if !app2d::modo_foto() {
        dados::podar_historico(ajustes.remover_hist_dias);
    }
    *A.get() = Some(App {
        hwnd: HWND::default(),
        tema: tema_atual(),
        abas: Vec::new(),
        atual: 0,
        prox_id: 1,
        fechadas: Vec::new(),
        ajustes,
        privado: tem_arg("--privado"),
        perfil,
        secao: Secao::Abas,
        secao_aberta: true,
        vista: Vista::Pagina,
        busca: None,
        hits: Vec::new(),
        mouse: (-1.0, -1.0),
        ativo: true,
        luzes: false,
        tf: HashMap::new(),
        env: None,
        erro_motor: false,
        downloads: Vec::new(),
        favoritos: dados::favoritos(),
        leitura: dados::leitura(),
        historico: Vec::new(),
        bitmaps: HashMap::new(),
        icones_dom: HashMap::new(),
        rolagem: 0.0,
        rolagem_total: 0.0,
        filtro: String::new(),
        hmenu: HMENU::default(),
        editando: false,
        tela_cheia: false,
        barra_revelada: false,
        video_cheio: false,
        cheia_pelo_video: false,
        posicao_antes: WINDOWPLACEMENT::default(),
        sugestoes: Vec::new(),
        sug_sel: -1,
        arrastando: None,
        fechadas_titulos: Vec::new(),
        extensoes: Vec::new(),
        ext_carregadas: false,
        instalando: Vec::new(),
        aviso_ext: String::new(),
        painel: 0,
        chrome_perfis: Vec::new(),
        aviso_import: String::new(),
        silencio_ate: 0,
        popup_bloqueado: String::new(),
        grupo: String::new(),
        rolagem_abas: 0.0,
    });
    ui::fontes();
    ui::carregar_icones();
    ui::vidro_dos_menus();
    let Some(h) = criar_janela() else { std::process::exit(1) };
    a().hwnd = h;
    marcar_janela();
    aplicar_cantos();
    // as abas fixadas abrem em toda janela nova (menos na privada e nas fotos)
    if !a().privado && !app2d::modo_foto() {
        for u in dados::fixadas() {
            let i = nova_aba(Some(&u), false);
            a().abas[i].fixada = true;
            a().atual = i;
        }
    }
    let url = urls.first().cloned();
    match &url {
        Some(u) => {
            // a 1ª URL na aba ativa; as outras em abas ao lado (o Windows manda uma por vez, os testes mandam várias)
            let base = nova_aba(None, true);
            ir_para(u);
            for (k, o) in urls.iter().enumerate().skip(1) {
                a().atual = base + k - 1;
                nova_aba(Some(o), false);
            }
            a().atual = base;
        }
        None => {
            // Ajustes > Geral > "O Safari abre com": as janelas da última sessão ou uma janela nova
            // a 1ª janela pega a sessão (as outras abertas depois começam novas)
            let sessao = if a().ajustes.abrir_com == "sessao" && !a().privado && !app2d::modo_foto() && !outras_janelas().iter().any(|x| x.2) { dados::sessao() } else { Vec::new() };
            if !sessao.is_empty() {
                dados::limpar_sessao();
            }
            if sessao.is_empty() {
                nova_aba(None, true);
            } else {
                let base = a().abas.len();
                for u in &sessao {
                    nova_aba(Some(u), false);
                    a().atual = a().abas.len() - 1;
                }
                a().atual = base;
            }
        }
    }
    match arg_valor("--vista").as_deref() {
        Some("abas") => {
            // a Visão Geral com algumas abas de exemplo (as miniaturas chegam pelo motor)
            for u in ["https://www.apple.com/", "https://www.wikipedia.org/", "https://github.com/renzyxreal/WacOS"] {
                nova_aba(Some(u), false);
            }
            nova_aba(None, false);
            a().vista = Vista::VisaoAbas;
        }
        Some("ajustes") => {
            a().vista = Vista::Ajustes;
            a().painel = arg_valor("--painel").and_then(|v| v.parse().ok()).unwrap_or(0);
            a().chrome_perfis = chrome::perfis();
        }
        Some("historico") => {
            a().historico = dados::historico();
            a().vista = Vista::Historico;
        }
        Some("lateral") => {
            a().ajustes.barra_lateral = true;
            a().secao = Secao::Favoritos;
            a().secao_aberta = true;
        }
        Some("fixada") => {
            // a 1ª aba fixada e a 2ª tocando som (para conferir o desenho)
            for u in ["https://www.youtube.com/", "https://www.apple.com/"] {
                nova_aba(Some(u), false);
            }
            let n = a().abas.len();
            a().abas[n - 1].fixada = true;
            let t = a().abas.remove(n - 1);
            a().abas.insert(0, t);
            a().abas[2].som = true;
            a().atual = 1;
        }
        Some("sugestoes") => {
            a().historico = dados::historico();
            a().favoritos.push(dados::Link { titulo: "Wikipedia, the free encyclopedia".into(), url: "https://www.wikipedia.org/".into(), quando: 0, ..Default::default() });
            a().historico.push(dados::Link { titulo: "Wikimedia Commons".into(), url: "https://commons.wikimedia.org/".into(), quando: 0, ..Default::default() });
            a().historico.push(dados::Link { titulo: "WikiHow".into(), url: "https://www.wikihow.com/".into(), quando: 0, ..Default::default() });
            a().editando = true;
            let q = "wiki";
            let links = dados::sugestoes(q, &a().favoritos, &a().historico, 7);
            let mut v = Vec::new();
            for (k, l) in links.iter().enumerate() {
                if k == 0 {
                    v.push(ui::Sugestao { tipo: 0, titulo: l.titulo.clone(), url: l.url.clone() });
                    v.push(ui::Sugestao { tipo: 1, titulo: q.into(), url: dados::url_de_busca(q, &a().ajustes.motor) });
                } else {
                    v.push(ui::Sugestao { tipo: 2, titulo: l.titulo.clone(), url: l.url.clone() });
                }
            }
            a().sugestoes = v;
            a().sug_sel = 0;
            ui::campo_foto("wikipedia.org", 4);
        }
        Some("favoritos") => a().vista = Vista::Favoritos,
        Some("busca") => {
            a().busca = Some(Busca { texto: "Safari".into(), total: 3, atual: 1 });
        }
        _ => {}
    }
    // teste: importa um perfil do Chrome (a pasta dele) para o perfil desta janela
    if let Some(pc_) = arg_valor("--importar-chrome") {
        if let Some(c) = chrome::perfis().into_iter().find(|x| x.pasta == pc_) {
            let r = chrome::importar(&c, &a().perfil.clone(), true, true, true);
            a().aviso_import = resumo_import(&r);
            a().favoritos = dados::favoritos();
        }
    }
    if let Some(id) = arg_valor("--instalar-ext") {
        extensoes::instalar_da_loja(&id);
    }
    // foto: o mouse parado num ponto (para ver o realce dos botões)
    if let Some(m) = arg_valor("--mouse") {
        let v: Vec<f32> = m.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        if v.len() == 2 {
            a().mouse = (v[0], v[1]);
        }
    }
    reconstruir_menu();
    if web::tem_runtime() {
        web::iniciar();
    } else {
        a().erro_motor = true;
    }
    medir("antes de mostrar");
    app2d::show(h, SW_SHOWNORMAL);
    // o tema do WacOS (visual, cor de destaque, claro/escuro) muda com a janela aberta: confere a cada segundo
    if !app2d::modo_foto() {
        *TEMA_VISTO.get() = (a().tema, semaforo::grafite(), escuro());
        unsafe {
            SetTimer(h, 10, 1000, None);
        }
    }
    medir("janela na tela");
    posicionar();
    // perfil vinculado a um perfil do Chrome: puxa o que é novo lá (depois de a janela aparecer)
    if !a().privado && !app2d::modo_foto() && !dados::vinculo().pasta.is_empty() {
        unsafe {
            let _ = PostMessageW(h, WM_CMD, WPARAM(cmd::SINCRONIZAR as usize), LPARAM(0));
        }
    }
    if url.is_none() && !app2d::modo_foto() && a().vista == Vista::Pagina && a().cur().inicio {
        editar_endereco();
    }
    std::process::exit(run());
}
