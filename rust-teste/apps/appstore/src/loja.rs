//! O catálogo público da Microsoft Store (o mesmo serviço que o app da Store e a fonte `msstore` do winget usam):
//! storeedgefd.dsx.mp.microsoft.com/v9.0
//!   /search?query=...                         busca (cartões com ícone, capturas, nota, preço, editora)
//!   /recommendations/collections/<lista>      listas: toptrending, TopFree, TopPaid, BestRated, NewAndRising,
//!        ?mediaType=Apps|Games&category=...    com a categoria do catálogo ("Developer tools", "Photo & video"...)
//!   /products/<id>                            a página do app (descrição, todas as capturas, tamanho, idade...)
//! Tudo sem conta. As respostas ficam em cache em %LOCALAPPDATA%\WacOS\AppStore (JSON por 6 h, imagens sem prazo),
//! e o modo --foto usa só o cache quando ele existe.
//!
//! Roda nas threads de trabalho: quem pede recebe a resposta por PostMessage (WM_LOJA) na janela do app.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Imaging::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use serde_json::Value;

pub const WM_LOJA: u32 = WM_APP + 40;
const HOST: &str = "storeedgefd.dsx.mp.microsoft.com";
const AGENTE: &str = "WacOS-AppStore/1.0";

#[derive(Clone, Default, Debug)]
pub struct Produto {
    pub id: String,
    pub titulo: String,
    pub editora: String,
    pub preco_txt: String,
    pub preco: f64,
    pub nota: f32,
    pub n_notas: String,
    pub icone: String,
    pub fundo_icone: String,
    pub capturas: Vec<String>,
    pub descricao: String,
    pub categoria: String,
    pub iap: bool,
    pub jogo: bool,
    pub instalador: String,
    pub pfn: Vec<String>,
    pub tamanho: u64,
    pub atualizado: String,
    pub lancado: String,
    pub idade: String,
    pub site: String,
    pub privacidade: String,
    pub idiomas: Vec<String>,
    pub permissoes: Vec<String>,
    pub detalhado: bool,
}

pub enum Resposta {
    Lista { chave: String, itens: Vec<Produto> },
    Produto(Produto),
    Imagem { url: String, w: u32, h: u32, px: Vec<u8> },
    Falhou { chave: String },
}

static JANELA: AtomicUsize = AtomicUsize::new(0);
pub fn janela(h: HWND) {
    JANELA.store(h.0 as usize, Ordering::SeqCst);
}
pub fn enviar(r: Resposta) {
    let h = JANELA.load(Ordering::SeqCst);
    let p = Box::into_raw(Box::new(r));
    unsafe {
        if h == 0 || PostMessageW(HWND(h as *mut _), WM_LOJA, WPARAM(0), LPARAM(p as isize)).is_err() {
            drop(Box::from_raw(p));
        }
    }
}

// ---- onde: mercado e idioma
pub fn mercado() -> String {
    let mut b = [0u16; 16];
    let n = unsafe { comum::windows::Win32::Globalization::GetUserDefaultGeoName(&mut b) };
    let g = if n > 1 { String::from_utf16_lossy(&b[..n as usize - 1]) } else { String::new() };
    if g.len() == 2 && g.chars().all(|c| c.is_ascii_alphabetic()) {
        g.to_uppercase()
    } else {
        "US".into()
    }
}
pub fn idioma_loja() -> String {
    let l = comum::idioma::locale();
    if l.is_empty() {
        "en-US".into()
    } else {
        l.into()
    }
}
fn consulta() -> String {
    format!("market={}&locale={}&deviceFamily=Windows.Desktop", mercado(), idioma_loja())
}

// ---- cache
pub fn pasta() -> std::path::PathBuf {
    let la = std::env::var_os("LOCALAPPDATA").unwrap_or_default();
    let d = std::path::PathBuf::from(la).join("WacOS").join("AppStore");
    if !modo_foto() {
        let _ = std::fs::create_dir_all(d.join("img"));
    }
    d
}
fn hash(s: &str) -> String {
    // FNV-1a de 64 bits: nome de arquivo estável para a URL
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}
fn modo_foto() -> bool {
    comum::arg_valor("--foto").is_some()
}
/// GET no catálogo com cache de 6 h (no modo foto o cache vale sempre)
fn pegar_json(caminho: &str) -> Option<Value> {
    let arq = pasta().join(format!("{}.json", hash(caminho)));
    if let Ok(md) = std::fs::metadata(&arq) {
        let novo = md.modified().ok().and_then(|t| t.elapsed().ok()).map(|e| e.as_secs() < 6 * 3600).unwrap_or(false);
        if novo || modo_foto() {
            if let Ok(b) = std::fs::read(&arq) {
                if let Ok(v) = serde_json::from_slice::<Value>(&b) {
                    return Some(v);
                }
            }
        }
    }
    let b = comum::rede::get(HOST, caminho, AGENTE, 16 << 20).or_else(|| comum::rede::get(HOST, caminho, AGENTE, 16 << 20));
    let v = b.as_ref().and_then(|b| serde_json::from_slice::<Value>(b).ok());
    match v {
        Some(v) => {
            if v.get("Payload").is_some() && !modo_foto() {
                let _ = std::fs::write(&arq, b.unwrap());
            }
            Some(v)
        }
        // sem rede: o cache velho é melhor que nada
        None => std::fs::read(&arq).ok().and_then(|b| serde_json::from_slice(&b).ok()),
    }
}

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or("").to_string()
}
fn data_curta(iso: &str) -> String {
    // "2026-12-02T12:23:18Z" -> "02/12/2026" (ou 12/02/2026 em inglês)
    let p: Vec<&str> = iso.get(..10).unwrap_or("").split('-').collect();
    if p.len() != 3 {
        return String::new();
    }
    if comum::idioma::en() {
        format!("{}/{}/{}", p[1], p[2], p[0])
    } else {
        format!("{}/{}/{}", p[2], p[1], p[0])
    }
}

/// um cartão (busca, listas) ou a página do produto: os campos são quase os mesmos
pub fn produto_de(v: &Value) -> Option<Produto> {
    let id = s(v, "ProductId");
    if id.is_empty() {
        return None;
    }
    let mut p = Produto { id, titulo: s(v, "Title"), editora: s(v, "PublisherName"), preco_txt: s(v, "DisplayPrice"), ..Default::default() };
    p.preco = v.get("Price").and_then(Value::as_f64).unwrap_or(0.0);
    p.nota = v.get("AverageRating").and_then(Value::as_f64).unwrap_or(0.0) as f32;
    p.n_notas = match v.get("RatingsCount").or_else(|| v.get("RatingCount")) {
        Some(Value::String(t)) => t.clone(),
        Some(Value::Number(n)) => abreviar(n.as_u64().unwrap_or(0)),
        _ => String::new(),
    };
    let imagens = v.get("Images").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut melhor = 0i64;
    for im in &imagens {
        let tipo = s(im, "ImageType").to_lowercase();
        let w = im.get("Width").and_then(Value::as_i64).unwrap_or(0);
        if (tipo == "logo" || tipo == "tile" || tipo == "boxart") && (p.icone.is_empty() || (tipo == "logo" && w > melhor)) {
            if tipo == "logo" || melhor == 0 {
                melhor = w.max(1);
                p.icone = s(im, "Url");
                p.fundo_icone = s(im, "BackgroundColor");
            }
        }
        if tipo == "screenshot" {
            p.capturas.push(s(im, "Url"));
        }
    }
    if let Some(pr) = v.get("Previews").and_then(Value::as_array) {
        for im in pr {
            let u = s(im, "Url");
            if s(im, "ImageType").eq_ignore_ascii_case("screenshot") && !u.is_empty() && !p.capturas.contains(&u) {
                p.capturas.push(u);
            }
        }
    }
    p.descricao = s(v, "Description");
    if p.descricao.is_empty() {
        p.descricao = s(v, "LongDescription");
    }
    if p.descricao.is_empty() {
        p.descricao = s(v, "ShortDescription");
    }
    p.categoria = v.get("Categories").and_then(Value::as_array).and_then(|a| a.first()).and_then(Value::as_str).unwrap_or("").to_string();
    p.iap = v.get("HasIAPs").or_else(|| v.get("HasThirdPartyIAPs")).and_then(Value::as_bool).unwrap_or(false);
    let fam = s(v, "ProductFamilyName").to_lowercase();
    p.jogo = fam == "games" || s(v, "TypeTag") == "game";
    p.instalador = v.get("Installer").map(|i| s(i, "Type")).unwrap_or_default();
    p.pfn = v.get("PackageFamilyNames").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
    p.tamanho = v.get("ApproximateSizeInBytes").and_then(Value::as_u64).unwrap_or(0);
    p.atualizado = data_curta(&s(v, "LastUpdateDateUtc"));
    if p.atualizado.is_empty() {
        p.atualizado = data_curta(&s(v, "LastModifiedDate"));
    }
    p.lancado = data_curta(&s(v, "ReleaseDateUtc"));
    if p.lancado.is_empty() {
        p.lancado = data_curta(&s(v, "ReleaseDate"));
    }
    if let Some(r) = v.get("ProductRatings").and_then(Value::as_array).and_then(|a| a.first()) {
        p.idade = match r.get("RatingAge").and_then(Value::as_i64) {
            Some(a) if a > 0 => format!("{a}+"),
            Some(_) => "L".into(),
            None => s(r, "ShortName"),
        };
    }
    if p.idade.is_empty() {
        if let Some(m) = v.get("MinimumAge").and_then(Value::as_f64) {
            if m > 0.0 {
                p.idade = format!("{}+", m as i32);
            }
        }
    }
    p.site = s(v, "AppWebsiteUrl");
    p.privacidade = s(v, "PrivacyUrl");
    p.idiomas = v.get("SupportedLanguages").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
    p.permissoes = v.get("PermissionsRequired").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
    Some(p)
}
fn abreviar(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1} mi", n as f64 / 1e6).replace(".0", "")
    } else if n >= 1000 {
        format!("{}K", n / 1000)
    } else {
        n.to_string()
    }
}

// ---- pedidos (fila com algumas threads de trabalho)
#[derive(Clone)]
pub enum Pedido {
    /// chave, lista (toptrending/TopFree/...), mediaType, categoria, quantos
    Lista(String, &'static str, &'static str, String, u32),
    Busca(String),
    Produto(String),
    Imagem(String, u32),
}
struct Fila {
    q: Mutex<VecDeque<Pedido>>,
    cv: Condvar,
}
static FILA: Mutex<Option<Arc<Fila>>> = Mutex::new(None);
fn fila() -> Arc<Fila> {
    let mut g = FILA.lock().unwrap();
    if let Some(f) = g.as_ref() {
        return f.clone();
    }
    let f = Arc::new(Fila { q: Mutex::new(VecDeque::new()), cv: Condvar::new() });
    for _ in 0..6 {
        let f2 = f.clone();
        std::thread::spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            loop {
                let p = {
                    let mut q = f2.q.lock().unwrap();
                    while q.is_empty() {
                        q = f2.cv.wait(q).unwrap();
                    }
                    q.pop_front().unwrap()
                };
                atender(p);
            }
        });
    }
    *g = Some(f.clone());
    f
}
/// imagens vão para o fim da fila; listas e páginas para a frente (aparecem primeiro)
pub fn pedir(p: Pedido) {
    let f = fila();
    {
        let mut q = f.q.lock().unwrap();
        match p {
            Pedido::Imagem(..) => q.push_back(p),
            _ => q.push_front(p),
        }
    }
    f.cv.notify_one();
}

fn atender(p: Pedido) {
    match p {
        Pedido::Lista(chave, lista, midia, cat, n) => {
            let mut c = format!("/v9.0/recommendations/collections/{lista}?mediaType={midia}&{}&pageSize={n}&cardsEnabled=true", consulta());
            if !cat.is_empty() {
                c.push_str(&format!("&category={}", comum::rede::url_encode(&cat)));
            }
            match pegar_json(&c) {
                Some(v) => {
                    let pl = &v["Payload"];
                    let itens: Vec<Produto> = pl.get("Cards").and_then(Value::as_array).map(|a| a.iter().filter_map(produto_de).collect()).unwrap_or_default();
                    enviar(Resposta::Lista { chave, itens });
                }
                None => enviar(Resposta::Falhou { chave }),
            }
        }
        Pedido::Busca(q) => {
            let c = format!("/v9.0/search?{}&query={}", consulta(), comum::rede::url_encode(&q));
            let chave = format!("busca:{q}");
            match pegar_json(&c) {
                Some(v) => {
                    let itens: Vec<Produto> = v["Payload"].get("SearchResults").and_then(Value::as_array).map(|a| a.iter().filter_map(produto_de).collect()).unwrap_or_default();
                    enviar(Resposta::Lista { chave, itens });
                }
                None => enviar(Resposta::Falhou { chave }),
            }
        }
        Pedido::Produto(id) => {
            let c = format!("/v9.0/products/{id}?{}", consulta());
            match pegar_json(&c).and_then(|v| produto_de(&v["Payload"])) {
                Some(mut p) => {
                    p.detalhado = true;
                    enviar(Resposta::Produto(p))
                }
                None => enviar(Resposta::Falhou { chave: format!("produto:{id}") }),
            }
        }
        Pedido::Imagem(url, lado) => {
            if let Some((w, h, px)) = imagem(&url, lado) {
                enviar(Resposta::Imagem { url: format!("{url}#{lado}"), w, h, px });
            }
        }
    }
}

/// baixa (ou lê do cache) e decodifica para BGRA pré-multiplicado, com o lado maior em `lado` px
fn imagem(url: &str, lado: u32) -> Option<(u32, u32, Vec<u8>)> {
    let arq = pasta().join("img").join(format!("{}-{lado}", hash(url)));
    // "file:<caminho>": o ícone de um programa instalado (as atualizações do winget que não são da Store)
    if let Some(f) = url.strip_prefix("file:") {
        // uma imagem (a foto da conta): o próprio arquivo, não o ícone dele
        let x = f.rsplit('.').next().unwrap_or("").to_lowercase();
        if matches!(x.as_str(), "jpg" | "jpeg" | "png" | "bmp" | "gif" | "webp") {
            return std::fs::read(f).ok().and_then(|b| unsafe { decodificar(&b, lado) });
        }
        use comum::windows::Win32::UI::Shell::{SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY};
        return comum::shell_thumbnail(f, lado as i32, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK);
    }
    let bytes = match std::fs::read(&arq) {
        Ok(b) if !b.is_empty() => b,
        _ => {
            let r = url.strip_prefix("https://")?;
            let (host, path) = r.split_once('/')?;
            let sep = if path.contains('?') { '&' } else { '?' };
            // os servidores de imagens da Store redimensionam (w/h) antes de mandar; o do Xbox (images-eds) recusa
            // "mode" e "q" (400) e quer o formato
            let path = if host.contains("xboxlive") {
                format!("/{path}{sep}w={lado}&h={lado}&format=png")
            } else {
                format!("/{path}{sep}w={lado}&h={lado}&mode=scale&q=90")
            };
            let b = comum::rede::get(host, &path, AGENTE, 12 << 20)?;
            if b.len() < 64 {
                return None;
            }
            if !modo_foto() {
                let _ = std::fs::write(&arq, &b); // a foto não grava nada além do PNG
            }
            b
        }
    };
    unsafe { decodificar(&bytes, lado) }
}
unsafe fn decodificar(b: &[u8], lado: u32) -> Option<(u32, u32, Vec<u8>)> {
    let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
    let st = wic.CreateStream().ok()?;
    st.InitializeFromMemory(b).ok()?;
    let dec = wic.CreateDecoderFromStream(&st, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?;
    let fr = dec.GetFrame(0).ok()?;
    let (mut w, mut h) = (0u32, 0u32);
    fr.GetSize(&mut w, &mut h).ok()?;
    if w == 0 || h == 0 {
        return None;
    }
    let k = (lado as f32 / w.max(h) as f32).min(1.0);
    let (nw, nh) = (((w as f32 * k).round() as u32).max(1), ((h as f32 * k).round() as u32).max(1));
    let src: IWICBitmapSource = if k < 1.0 {
        let sc = wic.CreateBitmapScaler().ok()?;
        sc.Initialize(&fr, nw, nh, WICBitmapInterpolationModeHighQualityCubic).ok()?;
        sc.cast().ok()?
    } else {
        fr.cast().ok()?
    };
    let cv = wic.CreateFormatConverter().ok()?;
    cv.Initialize(&src, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
    let mut px = vec![0u8; (nw * nh * 4) as usize];
    cv.CopyPixels(std::ptr::null(), nw * 4, &mut px).ok()?;
    Some((nw, nh, px))
}

/// as categorias do catálogo (o nome que a Store usa no filtro, o nome na tela, o símbolo do Segoe Fluent Icons)
pub const CATEGORIAS: [(&str, &str, &str); 20] = [
    ("Productivity", "Produtividade", "\u{E8A5}"),
    ("Business", "Negócios", "\u{E821}"),
    ("Developer tools", "Ferramentas de desenvolvedor", "\u{E943}"),
    ("Utilities & tools", "Utilitários", "\u{E90F}"),
    ("Multimedia design", "Design gráfico", "\u{E790}"),
    ("Photo & video", "Foto e vídeo", "\u{E722}"),
    ("Music", "Música", "\u{E8D6}"),
    ("Entertainment", "Entretenimento", "\u{E7F4}"),
    ("Social", "Redes sociais", "\u{E716}"),
    ("Education", "Educação", "\u{E7BE}"),
    ("Books & reference", "Livros e referência", "\u{E82D}"),
    ("Health & fitness", "Saúde e fitness", "\u{E95E}"),
    ("Lifestyle", "Estilo de vida", "\u{E80F}"),
    ("News & weather", "Notícias e clima", "\u{E909}"),
    ("Navigation & maps", "Navegação", "\u{E707}"),
    ("Personal finance", "Finanças", "\u{E8C7}"),
    ("Personalization", "Personalização", "\u{E771}"),
    ("Security", "Segurança", "\u{E72E}"),
    ("Travel", "Viagem", "\u{E709}"),
    ("Sports", "Esportes", "\u{E805}"),
];
