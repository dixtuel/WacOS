//! Extensões do Chrome (Manifest V3) pelo motor do WebView2: instalar da Chrome Web Store (baixa o .crx do servidor
//! do Google e desempacota), carregar de uma pasta, importar do Chrome (chrome.rs), ligar/desligar e remover. O motor
//! não tem botões nem popup de extensão: os botões na barra e a janelinha do popup são nossos.
//! Cada extensão fica numa pasta própria em %LOCALAPPDATA%\WacOS\Safari\Extensoes\<perfil>\<id da loja>; o motor dá
//! outro id a uma extensão carregada de pasta, então dados::extensoes_pastas guarda id do motor -> pasta.

use std::path::{Path, PathBuf};

use comum::windows::core::{Interface, PWSTR};
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::app2d::*;
use comum::*;
use serde_json::Value;
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;

use crate::{a, dados};

#[derive(Clone, Debug, Default)]
pub struct Ext {
    /// id no motor
    pub id: String,
    pub nome: String,
    pub versao: String,
    pub ativa: bool,
    pub pasta: String,
    pub icone: Option<Vec<u8>>,
    pub popup: Option<String>,
    pub opcoes: Option<String>,
}

pub fn pasta_ext(perfil: &str) -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(dados::pasta);
    let p = base.join("WacOS").join("Safari").join("Extensoes").join(dados::nome_seguro(if perfil.is_empty() { "Personal" } else { perfil }));
    let _ = std::fs::create_dir_all(&p);
    p
}

fn nome_da_pasta(p: &str) -> String {
    Path::new(p).file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default()
}

/// os ids da loja (= nome da pasta) já instalados ou na fila
pub fn ids_instalados() -> Vec<String> {
    let mut v: Vec<String> = dados::extensoes_pastas().iter().map(|x| nome_da_pasta(&x.1)).collect();
    v.extend(dados::extensoes_pendentes().iter().map(|x| nome_da_pasta(x)));
    v
}

fn pwstr(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    let s = unsafe { p.to_string().unwrap_or_default() };
    unsafe { comum::windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const _)) };
    s
}

// ---------------------------------------------------------------- manifest
fn json(p: &Path) -> Option<Value> {
    let b = std::fs::read(p).ok()?;
    let b = b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&b);
    serde_json::from_slice(b).ok()
}
/// "__MSG_appName__" -> o texto do _locales no idioma do sistema (ou no padrão da extensão)
fn traduzir(pasta: &Path, m: &Value, s: &str) -> String {
    let Some(chave) = s.strip_prefix("__MSG_").and_then(|x| x.strip_suffix("__")) else { return s.to_string() };
    let loc = comum::idioma::locale().replace('-', "_");
    let curto = loc.split('_').next().unwrap_or("en").to_string();
    let padrao = m.get("default_locale").and_then(|x| x.as_str()).unwrap_or("en").to_string();
    for l in [loc, curto, padrao, "en".into()] {
        if let Some(msgs) = json(&pasta.join("_locales").join(&l).join("messages.json")) {
            if let Some(obj) = msgs.as_object() {
                if let Some((_, v)) = obj.iter().find(|(k, _)| k.eq_ignore_ascii_case(chave)) {
                    if let Some(t) = v.get("message").and_then(|x| x.as_str()) {
                        return t.to_string();
                    }
                }
            }
        }
    }
    chave.to_string()
}
fn icone_de(pasta: &Path, v: &Value) -> Option<Vec<u8>> {
    let caminho = match v {
        Value::String(s) => Some(s.clone()),
        Value::Object(o) => {
            let mut tam: Vec<(u32, String)> = o.iter().filter_map(|(k, x)| Some((k.parse().ok()?, x.as_str()?.to_string()))).collect();
            tam.sort_by_key(|x| x.0);
            tam.iter().find(|x| x.0 >= 32).or(tam.last()).map(|x| x.1.clone())
        }
        _ => None,
    }?;
    let b = std::fs::read(pasta.join(caminho.trim_start_matches('/'))).ok()?;
    // só PNG (o desenho usa o WIC; SVG de ícone de extensão é raro)
    b.starts_with(b"\x89PNG").then_some(b)
}
pub fn ler_manifest(pasta: &Path) -> Option<Ext> {
    let m = json(&pasta.join("manifest.json"))?;
    let nome = traduzir(pasta, &m, m.get("name").and_then(|x| x.as_str()).unwrap_or(""));
    let versao = m.get("version").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let acao = m.get("action").or_else(|| m.get("browser_action")).or_else(|| m.get("page_action"));
    let popup = acao.and_then(|x| x.get("default_popup")).and_then(|x| x.as_str()).filter(|x| !x.is_empty()).map(|x| x.trim_start_matches('/').to_string());
    let icone = acao.and_then(|x| x.get("default_icon")).and_then(|v| icone_de(pasta, v)).or_else(|| m.get("icons").and_then(|v| icone_de(pasta, v)));
    let opcoes = m
        .pointer("/options_ui/page")
        .or_else(|| m.get("options_page"))
        .and_then(|x| x.as_str())
        .map(|x| x.trim_start_matches('/').to_string());
    Some(Ext { nome, versao, pasta: pasta.to_string_lossy().into_owned(), icone, popup, opcoes, ..Default::default() })
}

// ---------------------------------------------------------------- motor
fn perfil7() -> Option<ICoreWebView2Profile7> {
    let wv = a().abas.iter().find_map(|t| t.wv.clone())?;
    unsafe { wv.cast::<ICoreWebView2_13>().ok()?.Profile().ok()?.cast::<ICoreWebView2Profile7>().ok() }
}

/// a 1ª aba ficou pronta: instala as da fila (importadas para este perfil) e lista as instaladas
pub fn carregar() {
    if a().privado || a().ext_carregadas {
        return;
    }
    a().ext_carregadas = true;
    let pend = dados::extensoes_pendentes();
    dados::salvar_extensoes_pendentes(&[]);
    verificar_atualizacoes();
    if pend.is_empty() {
        listar();
    } else {
        a().silencio_ate = crate::tick().wrapping_add(15000);
    }
    for p in pend {
        adicionar_pasta(&p);
    }
}

/// o motor instala a extensão da pasta; guarda id -> pasta e atualiza a lista
pub fn adicionar_pasta(pasta: &str) {
    let Some(p7) = perfil7() else {
        // ainda sem motor: fica na fila
        let mut v = dados::extensoes_pendentes();
        v.push(pasta.to_string());
        dados::salvar_extensoes_pendentes(&v);
        return;
    };
    let caminho = pasta.to_string();
    let w_ = wz(pasta);
    let h = ProfileAddBrowserExtensionCompletedHandler::create(Box::new(move |hr, ext| {
        match (hr.is_ok(), ext) {
            (true, Some(ext)) => {
                let mut id = PWSTR::null();
                let _ = unsafe { ext.Id(&mut id) };
                let id = pwstr(id);
                let mut v = dados::extensoes_pastas();
                v.retain(|x| x.0 != id && x.1 != caminho);
                v.push((id, caminho.clone()));
                dados::salvar_extensoes_pastas(&v);
            }
            _ => {
                let nome = ler_manifest(Path::new(&caminho)).map(|e| e.nome).unwrap_or(caminho.clone());
                a().aviso_ext = format!("{} {}", crate::texto::t("Couldn't add the extension:"), nome);
            }
        }
        a().instalando.retain(|x| *x != nome_da_pasta(&caminho));
        listar();
        Ok(())
    }));
    unsafe {
        let _ = p7.AddBrowserExtension(pc(&w_), &h);
    }
}

pub fn listar() {
    let Some(p7) = perfil7() else { return };
    let h = ProfileGetBrowserExtensionsCompletedHandler::create(Box::new(move |hr, lista| {
        let mut v = Vec::new();
        if let (true, Some(l)) = (hr.is_ok(), lista) {
            let mapa = dados::extensoes_pastas();
            let mut n = 0u32;
            unsafe {
                let _ = l.Count(&mut n);
                for i in 0..n {
                    let Ok(e) = l.GetValueAtIndex(i) else { continue };
                    let (mut id, mut nome, mut at) = (PWSTR::null(), PWSTR::null(), BOOL(0));
                    let _ = e.Id(&mut id);
                    let _ = e.Name(&mut nome);
                    let _ = e.IsEnabled(&mut at);
                    let id = pwstr(id);
                    let nome = pwstr(nome);
                    // só as que o Safari instalou: o motor também lista as dele (PDF, área de transferência)
                    let Some(m) = mapa.iter().find(|m| m.0 == id) else { continue };
                    let mut x = ler_manifest(Path::new(&m.1)).unwrap_or_default();
                    x.id = id;
                    if x.nome.is_empty() {
                        x.nome = nome;
                    }
                    x.ativa = at.as_bool();
                    v.push(x);
                }
            }
        }
        v.sort_by_key(|e| e.nome.to_lowercase());
        a().extensoes = v;
        // teste: --abrir-popup <nome> abre o popup dessa extensão quando a lista chega
        if let Some(nome) = comum::arg_valor("--abrir-popup") {
            static FEITO: std::sync::Once = std::sync::Once::new();
            if let Some(i) = a().extensoes.iter().position(|e| e.nome.to_lowercase().contains(&nome.to_lowercase())) {
                FEITO.call_once(|| unsafe {
                    let mut r = RECT::default();
                    let _ = GetWindowRect(a().hwnd, &mut r);
                    abrir_popup(i, r.right - 300, r.top + 60, r.right - 200);
                });
            }
        }
        a().bitmaps.retain(|k, _| k.1 != 2);
        crate::invalidar();
        Ok(())
    }));
    unsafe {
        let _ = p7.GetBrowserExtensions(&h);
    }
}

fn achar(id: &str, f: impl FnOnce(ICoreWebView2BrowserExtension) + 'static) {
    let Some(p7) = perfil7() else { return };
    let id = id.to_string();
    let h = ProfileGetBrowserExtensionsCompletedHandler::create(Box::new(move |hr, lista| {
        if let (true, Some(l)) = (hr.is_ok(), lista) {
            let mut n = 0u32;
            unsafe {
                let _ = l.Count(&mut n);
                for i in 0..n {
                    let Ok(e) = l.GetValueAtIndex(i) else { continue };
                    let mut x = PWSTR::null();
                    let _ = e.Id(&mut x);
                    if pwstr(x) == id {
                        f(e);
                        break;
                    }
                }
            }
        }
        Ok(())
    }));
    unsafe {
        let _ = p7.GetBrowserExtensions(&h);
    }
}

pub fn ativar(i: usize) {
    let Some(e) = a().extensoes.get(i).cloned() else { return };
    let on = !e.ativa;
    achar(&e.id, move |x| unsafe {
        let _ = x.Enable(BOOL::from(on), &BrowserExtensionEnableCompletedHandler::create(Box::new(|_| {
            listar();
            Ok(())
        })));
    });
}

pub fn remover(i: usize) {
    let Some(e) = a().extensoes.get(i).cloned() else { return };
    let pasta = e.pasta.clone();
    let id = e.id.clone();
    achar(&e.id, move |x| unsafe {
        let _ = x.Remove(&BrowserExtensionRemoveCompletedHandler::create(Box::new(move |_| {
            let mut v = dados::extensoes_pastas();
            v.retain(|m| m.0 != id);
            dados::salvar_extensoes_pastas(&v);
            // a cópia é nossa (loja ou Chrome): apaga; uma pasta carregada de fora fica onde está
            let nossa = pasta_ext(&dados::perfil_atual());
            if !pasta.is_empty() && Path::new(&pasta).starts_with(&nossa) {
                let _ = std::fs::remove_dir_all(&pasta);
            }
            listar();
            Ok(())
        })));
    });
}

// ---------------------------------------------------------------- Chrome Web Store
/// o id da extensão numa página da loja (chromewebstore.google.com/detail/<nome>/<id>)
pub fn id_da_loja(url: &str) -> Option<String> {
    let resto = url.strip_prefix("https://chromewebstore.google.com/detail/").or_else(|| url.strip_prefix("https://chrome.google.com/webstore/detail/"))?;
    let resto = resto.split(['?', '#']).next()?;
    resto.split('/').find(|s| s.len() == 32 && s.chars().all(|c| ('a'..='p').contains(&c))).map(str::to_string)
}

/// a versão do motor (a loja manda o .crx que serve para ela)
fn versao_motor() -> String {
    let mut v = PWSTR::null();
    let _ = unsafe { GetAvailableCoreWebView2BrowserVersionString(comum::windows::core::PCWSTR::null(), &mut v) };
    let s = pwstr(v);
    let s = s.split(' ').next().unwrap_or("").to_string();
    if s.is_empty() {
        "131.0.0.0".into()
    } else {
        s
    }
}

/// .crx = cabeçalho "Cr24" + zip
fn zip_do_crx(b: &[u8]) -> Option<&[u8]> {
    if !b.starts_with(b"Cr24") {
        return b.starts_with(b"PK").then_some(b);
    }
    let u = |i: usize| -> Option<usize> { Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?) as usize) };
    let ini = match u(4)? {
        3 => 12 + u(8)?,
        2 => 16 + u(8)? + u(12)?,
        _ => return None,
    };
    b.get(ini..)
}

fn desempacotar(zip: &[u8], para: &Path) -> bool {
    let _ = std::fs::remove_dir_all(para);
    let Ok(mut z) = zip::ZipArchive::new(std::io::Cursor::new(zip)) else { return false };
    if z.extract(para).is_err() {
        return false;
    }
    // "_metadata" (assinatura da loja) não pode ficar numa extensão carregada de pasta
    let _ = std::fs::remove_dir_all(para.join("_metadata"));
    para.join("manifest.json").is_file()
}

/// baixa e instala uma extensão da loja (numa thread; o fim chega como web::Ev::ExtBaixada)
pub fn instalar_da_loja(id: &str) {
    if a().privado || a().instalando.iter().any(|x| x == id) {
        return;
    }
    a().instalando.push(id.to_string());
    a().aviso_ext.clear();
    crate::invalidar();
    let id = id.to_string();
    let destino = pasta_ext(&dados::perfil_atual()).join(&id);
    let ver = versao_motor();
    std::thread::spawn(move || {
        let caminho = format!("/service/update2/crx?response=redirect&prodversion={ver}&acceptformat=crx2,crx3&x=id%3D{id}%26installsource%3Dondemand%26uc");
        let ok = comum::rede::get("clients2.google.com", &caminho, "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36", 200 * 1024 * 1024)
            .and_then(|b| zip_do_crx(&b).map(|z| desempacotar(z, &destino)))
            .unwrap_or(false);
        crate::web::postar(crate::web::Ev::ExtBaixada(id, destino.to_string_lossy().into_owned(), ok));
    });
}

/// a pasta escolhida (desenvolvedor: "Load Unpacked")
pub fn carregar_de_pasta() {
    if let Some(p) = escolher_pasta() {
        if Path::new(&p).join("manifest.json").is_file() {
            adicionar_pasta(&p);
        } else {
            message_box(&crate::texto::t("This folder doesn't have a manifest.json."), "Safari", MB_OK | MB_ICONWARNING);
        }
    }
}

pub fn escolher_pasta_pub() -> Option<String> {
    escolher_pasta()
}
fn escolher_pasta() -> Option<String> {
    use comum::windows::Win32::System::Com::*;
    use comum::windows::Win32::UI::Shell::*;
    unsafe {
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let o = d.GetOptions().ok()?;
        let _ = d.SetOptions(o | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST);
        d.Show(a().hwnd).ok()?;
        let it = d.GetResult().ok()?;
        let p = it.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        Some(pwstr(p))
    }
}

// ---------------------------------------------------------------- popup da extensão
struct Popup {
    hwnd: HWND,
    ctl: Option<ICoreWebView2Controller>,
    ext: String,
}
static POPUP: Global<Option<Popup>> = Global::new(None);

pub fn fechar_popup() {
    if let Some(p) = POPUP.get().take() {
        unsafe {
            if let Some(c) = &p.ctl {
                let _ = c.Close();
            }
            let _ = DestroyWindow(p.hwnd);
        }
    }
}

/// o tamanho que o conteúdo do popup quer (como o Chrome): largura "max-content" do documento e a altura com ela
const MEDIR: &str = "(()=>{const d=document.documentElement,b=document.body;const w0=d.style.width,h0=d.style.height;d.style.width='max-content';d.style.height='max-content';const r=d.getBoundingClientRect();const w=Math.ceil(Math.max(r.width,b?b.scrollWidth:0));const h=Math.ceil(Math.max(r.height,b?b.offsetHeight:0));d.style.width=w0;d.style.height=h0;return JSON.stringify([w,h]);})()";

/// mede de novo (páginas de popup feitas em React terminam de montar depois do carregamento)
fn remedir(hw: HWND) {
    let Some(Some(c)) = POPUP.get().as_ref().filter(|p| p.hwnd == hw).map(|p| p.ctl.clone()) else { return };
    let Ok(w) = (unsafe { c.CoreWebView2() }) else { return };
    crate::web::script(&w, MEDIR, move |r| {
        let r = r.trim_matches('"').replace("\\", "");
        let n: Vec<f32> = r.trim_matches(['[', ']']).split(',').filter_map(|x| x.trim().parse().ok()).collect();
        if n.len() == 2 {
            unsafe {
                let s_ = sc();
                let (w, h) = ((n[0].clamp(25.0, 800.0) * s_) as i32, (n[1].clamp(25.0, 600.0) * s_) as i32);
                let mut wr = RECT::default();
                let _ = GetWindowRect(hw, &mut wr);
                if (wr.right - wr.left - w).abs() > 2 || (wr.bottom - wr.top - h).abs() > 2 {
                    // fica alinhado pela direita do botão
                    let _ = SetWindowPos(hw, None, wr.right - w, wr.top, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
                }
            }
        }
    });
}

/// %TEMP%\safari-popup.log: o caminho do popup de extensão (para achar onde falha)
fn log_popup(s: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(std::env::temp_dir().join("safari-popup.log")) {
        let _ = writeln!(f, "{} {s}", crate::tick());
    }
}

pub fn popup_aberto(id: &str) -> bool {
    POPUP.get().as_ref().is_some_and(|p| p.ext == id)
}

extern "system" fn popup_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_ACTIVATE if (w_.0 & 0xFFFF) == 0 => {
                // clicou fora: fecha (depois, fora do laço do evento)
                let _ = PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            WM_TIMER => {
                remedir(h);
                let n = comum::util::get_wlp(h, GWLP_USERDATA) + 1;
                let _ = SetWindowLongPtrW(h, GWLP_USERDATA, n);
                if n >= 3 {
                    let _ = KillTimer(h, 1);
                }
                return LRESULT(0);
            }
            WM_ERASEBKGND => {
                // fundo do tema enquanto a página do popup não desenha (sem isso a janela ficava transparente)
                let mut r = RECT::default();
                let _ = GetClientRect(h, &mut r);
                let c = if crate::escuro() { 0x00262626u32 } else { 0x00FFFFFFu32 };
                let br = comum::windows::Win32::Graphics::Gdi::CreateSolidBrush(COLORREF(c));
                let _ = comum::windows::Win32::Graphics::Gdi::FillRect(comum::windows::Win32::Graphics::Gdi::HDC(w_.0 as *mut _), &r, br);
                let _ = comum::windows::Win32::Graphics::Gdi::DeleteObject(br);
                return LRESULT(1);
            }
            WM_CLOSE => {
                if POPUP.get().as_ref().is_some_and(|p| p.hwnd == h) {
                    fechar_popup();
                } else {
                    let _ = DestroyWindow(h);
                }
                return LRESULT(0);
            }
            WM_SIZE => {
                if let Some(Some(c)) = POPUP.get().as_ref().filter(|p| p.hwnd == h).map(|p| p.ctl.clone()) {
                    let mut r = RECT::default();
                    let _ = GetClientRect(h, &mut r);
                    let _ = c.SetBounds(r);
                }
            }
            _ => {}
        }
        DefWindowProcW(h, m, w_, l)
    }
}

/// abre o popup da extensão `i` embaixo do botão (x, y em pixels de tela, canto de baixo do botão)
pub fn abrir_popup(i: usize, x: i32, y: i32, direita: i32) {
    let Some(e) = a().extensoes.get(i).cloned() else { return };
    let ja = popup_aberto(&e.id);
    fechar_popup();
    if ja {
        return;
    }
    let Some(pag) = e.popup.clone() else { return };
    let Some(env) = a().env.clone() else { return };
    unsafe {
        let inst: HINSTANCE = GetModuleHandleW(None).map(|m| m.into()).unwrap_or_default();
        let cls = wz("SafariExtPopup");
        static REG: std::sync::Once = std::sync::Once::new();
        REG.call_once(|| {
            RegisterClassExW(&WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(popup_proc),
                hInstance: inst,
                lpszClassName: pc(&cls),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                ..Default::default()
            });
        });
        let s_ = sc();
        let (w, h) = ((360.0 * s_) as i32, (420.0 * s_) as i32);
        let px = (direita - w).max(x - w / 2);
        let Ok(hw) = CreateWindowExW(WS_EX_TOOLWINDOW, pc(&cls), pc(&wz(&e.nome)), WS_POPUP | WS_CLIPCHILDREN, px, y + (4.0 * s_) as i32, w, h, a().hwnd, None, inst, None) else { return };
        let canto = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(hw, DWMWA_WINDOW_CORNER_PREFERENCE, &canto as *const _ as _, 4);
        let d = BOOL::from(crate::escuro());
        let _ = DwmSetWindowAttribute(hw, DWMWINDOWATTRIBUTE(20), &d as *const _ as _, 4);
        *POPUP.get() = Some(Popup { hwnd: hw, ctl: None, ext: e.id.clone() });
        let url = format!("chrome-extension://{}/{}", e.id, pag);
        log_popup(&format!("abrindo {url}"));
        let hc = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |hr, ctl| {
            log_popup(&format!("controlador: {:?}", hr));
            let Some(ctl) = ctl.filter(|_| hr.is_ok()) else {
                fechar_popup();
                return Ok(());
            };
            if !POPUP.get().as_ref().is_some_and(|p| p.hwnd == hw) {
                let _ = ctl.Close();
                return Ok(());
            }
            let mut r = RECT::default();
            let _ = GetClientRect(hw, &mut r);
            let _ = ctl.SetBounds(r);
            if let Some(p) = POPUP.get().as_mut() {
                p.ctl = Some(ctl.clone());
            }
            if let Ok(wv) = ctl.CoreWebView2() {
                let mut tk = comum::windows::Win32::System::WinRT::EventRegistrationToken::default();
                let _ = wv.add_WindowCloseRequested(
                    &WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
                        let _ = PostMessageW(hw, WM_CLOSE, WPARAM(0), LPARAM(0));
                        Ok(())
                    })),
                    &mut tk,
                );
                let _ = wv.add_NavigationCompleted(
                    &NavigationCompletedEventHandler::create(Box::new(move |w, args| {
                        let mut ok = BOOL(0);
                        if let Some(a_) = &args {
                            let _ = a_.IsSuccess(&mut ok);
                        }
                        log_popup(&format!("navegou: ok={}", ok.as_bool()));
                        // o popup diz o tamanho dele: a janela segue (como no Chrome, até 800 × 600)
                        if let Some(w) = w {
                            crate::web::script(&w, MEDIR, move |r| {
                                log_popup(&format!("tamanho: {r}"));
                                let r = r.trim_matches('"').replace("\\", "");
                                let n: Vec<f32> = r.trim_matches(['[', ']']).split(',').filter_map(|x| x.trim().parse().ok()).collect();
                                if n.len() == 2 {
                                    let s_ = sc();
                                    let (w, h) = ((n[0].clamp(25.0, 800.0) * s_) as i32, (n[1].clamp(25.0, 600.0) * s_) as i32);
                                    let mut wr = RECT::default();
                                    let _ = GetWindowRect(hw, &mut wr);
                                    let _ = SetWindowPos(hw, None, wr.right - w, wr.top, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
                                }
                                let _ = ShowWindow(hw, SW_SHOW);
                                let _ = SetForegroundWindow(hw);
                                if let Some(Some(c)) = POPUP.get().as_ref().map(|p| p.ctl.clone()) {
                                    // o motor não desenha numa janela que estava escondida até ser avisado
                                    let mut r = RECT::default();
                                    let _ = GetClientRect(hw, &mut r);
                                    let _ = c.SetBounds(r);
                                    let _ = c.SetIsVisible(true);
                                    let _ = c.NotifyParentWindowPositionChanged();
                                    let _ = c.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
                                }
                                SetTimer(hw, 1, 300, None);
                            });
                        }
                        Ok(())
                    })),
                    &mut tk,
                );
                let u = wz(&url);
                let _ = wv.Navigate(pc(&u));
            }
            Ok(())
        }));
        if let Ok(env10) = env.cast::<ICoreWebView2Environment10>() {
            if let Ok(o) = env10.CreateCoreWebView2ControllerOptions() {
                let perfil = wz(&a().perfil_motor());
                let _ = o.SetProfileName(pc(&perfil));
                let _ = env10.CreateCoreWebView2ControllerWithOptions(hw, &o, &hc);
                return;
            }
        }
        let _ = env.CreateCoreWebView2Controller(hw, &hc);
    }
}

/// abre a página de opções da extensão numa aba
pub fn abrir_opcoes(i: usize) {
    if let Some(e) = a().extensoes.get(i) {
        if let Some(o) = &e.opcoes {
            let u = format!("chrome-extension://{}/{}", e.id, o);
            crate::nova_aba(Some(&u), true);
        }
    }
}

/// instala as da fila agora (a sincronização com o Chrome pôs extensões novas com a janela aberta)
pub fn instalar_pendentes() {
    if !a().ext_carregadas {
        return;
    }
    let pend = dados::extensoes_pendentes();
    dados::salvar_extensoes_pendentes(&[]);
    if !pend.is_empty() {
        a().silencio_ate = crate::tick().wrapping_add(15000);
    }
    for p in pend {
        adicionar_pasta(&p);
    }
}

// ---------------------------------------------------------------- atualização e permissões
/// o que a extensão pode fazer (do manifest): permissões e sites
pub fn permissoes(pasta: &str) -> Vec<String> {
    let Some(m) = json(&Path::new(pasta).join("manifest.json")) else { return Vec::new() };
    let mut v: Vec<String> = Vec::new();
    for k in ["permissions", "optional_permissions", "host_permissions"] {
        if let Some(a) = m.get(k).and_then(|x| x.as_array()) {
            for p in a.iter().filter_map(|x| x.as_str()) {
                if !v.iter().any(|y| y == p) {
                    v.push(p.to_string());
                }
            }
        }
    }
    if let Some(cs) = m.get("content_scripts").and_then(|x| x.as_array()) {
        for c in cs {
            for p in c.get("matches").and_then(|x| x.as_array()).into_iter().flatten().filter_map(|x| x.as_str()) {
                if !v.iter().any(|y| y == p) {
                    v.push(p.to_string());
                }
            }
        }
    }
    v
}

fn versao_maior(a: &str, b: &str) -> bool {
    let n = |s: &str| s.split('.').map(|x| x.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    n(a) > n(b)
}

/// uma vez por dia: pergunta à loja se há versão nova das extensões que vieram dela (ou do Chrome) e troca
pub fn verificar_atualizacoes() {
    if a().privado || dados::agora() - dados::ext_verificado() < 86400 {
        return;
    }
    dados::marcar_ext_verificado();
    let lista: Vec<(String, String, String)> = dados::extensoes_pastas()
        .into_iter()
        .filter_map(|(id_motor, pasta)| {
            let loja = nome_da_pasta(&pasta);
            let ok = loja.len() == 32 && loja.chars().all(|c| ('a'..='p').contains(&c));
            let ver = ler_manifest(Path::new(&pasta))?.versao;
            ok.then_some((id_motor, pasta, ver))
        })
        .collect();
    if lista.is_empty() {
        return;
    }
    let motor = versao_motor();
    std::thread::spawn(move || {
        for (id_motor, pasta, ver) in lista {
            let loja = nome_da_pasta(&pasta);
            let q = format!("/service/update2/crx?response=updatecheck&prodversion={motor}&acceptformat=crx3&x=id%3D{loja}%26v%3D{ver}%26uc");
            let Some(r) = comum::rede::get("clients2.google.com", &q, "Mozilla/5.0", 256 * 1024) else { continue };
            let r = String::from_utf8_lossy(&r).into_owned();
            if !r.contains("status=\"ok\"") {
                continue;
            }
            let attr = |nome: &str| r.split(&format!("{nome}=\"")).nth(1).and_then(|x| x.split('"').next()).map(|x| x.replace("&amp;", "&"));
            let (Some(nova), Some(url)) = (attr("version"), attr("codebase")) else { continue };
            if !versao_maior(&nova, &ver) {
                continue;
            }
            let Some(resto) = url.strip_prefix("https://") else { continue };
            let (host, caminho) = resto.split_once('/').map(|(h, p)| (h.to_string(), format!("/{p}"))).unwrap_or_default();
            let destino = Path::new(&pasta).with_extension("novo");
            let ok = comum::rede::get(&host, &caminho, "Mozilla/5.0", 200 * 1024 * 1024).and_then(|b| zip_do_crx(&b).map(|z| desempacotar(z, &destino))).unwrap_or(false);
            if ok {
                crate::web::postar(crate::web::Ev::ExtAtualizada(id_motor, pasta, destino.to_string_lossy().into_owned()));
            }
        }
    });
}

/// a versão nova chegou: tira a velha do motor, troca a pasta e instala de novo
pub fn trocar_versao(id_motor: &str, pasta: &str, nova: &str) {
    let (pasta, nova) = (pasta.to_string(), nova.to_string());
    achar(id_motor, move |x| unsafe {
        let _ = x.Remove(&BrowserExtensionRemoveCompletedHandler::create(Box::new(move |_| {
            let _ = std::fs::remove_dir_all(&pasta);
            if std::fs::rename(&nova, &pasta).is_ok() {
                adicionar_pasta(&pasta);
            }
            Ok(())
        })));
    });
}

/// o ícone é escuro (some no tema escuro): ganha um fundo claro
pub fn icone_escuro(png: &[u8]) -> bool {
    static CACHE: Global<Option<std::collections::HashMap<usize, bool>>> = Global::new(None);
    let chave = png.len() ^ png.iter().take(64).fold(0usize, |h, b| h.wrapping_mul(31).wrapping_add(*b as usize));
    let c = CACHE.get().get_or_insert_with(std::collections::HashMap::new);
    if let Some(v) = c.get(&chave) {
        return *v;
    }
    let r = crate::ui::png_bgra(png, 16)
        .map(|px| {
            let (mut soma, mut n) = (0f32, 0f32);
            for p in px.chunks(4) {
                let al = p[3] as f32 / 255.0;
                if al > 0.5 {
                    soma += (0.0722 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.2126 * p[2] as f32) / al / 255.0;
                    n += 1.0;
                }
            }
            n > 0.0 && soma / n < 0.28
        })
        .unwrap_or(false);
    c.insert(chave, r);
    r
}
