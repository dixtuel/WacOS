//! Histórico da área de transferência (pedido do Discord, JovanPlayzz, 04/12/2026: "Win+V mostra tudo o que eu copiei,
//! no visual do Spotlight, com imagens; não na Ilha; o Raycast faz isso"). Com `historico_copiar=1` o Shell guarda os
//! textos e as imagens copiados (até 100) e o Win+V abre um painel de vidro como o do Spotlight: busca no alto, a lista à
//! esquerda e a prévia à direita (como o Raycast). Enter cola no app que estava na frente, Ctrl+Enter só copia, Del
//! apaga. Desligado (padrão), nada é guardado e o Win+V continua sendo o do Windows.
//! Privacidade: o que os gerenciadores de senha marcam como fora do histórico (ExcludeClipboardContentFromMonitorProcessing,
//! CanIncludeInClipboardHistory=0) não entra; o índice (com os textos) fica cifrado pelo DPAPI da conta, como as cópias
//! da Ilha; desligar o ajuste apaga o histórico, como o do Windows.
#![allow(dead_code)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTOPRIMARY, PAINTSTRUCT};
use comum::windows::Win32::Security::Cryptography::*;
use comum::windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use comum::windows::Win32::System::DataExchange::*;
use comum::windows::Win32::System::Memory::*;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::{anim, apps, backdrop, liquid, log, shell, ui};

const MAX_ITENS: usize = 100;
/// texto maior que isto é cortado (um livro inteiro copiado não precisa voltar inteiro pelo histórico)
const MAX_TEXTO: usize = 200_000;
/// imagem maior que isto (bytes do DIB) fica de fora
const MAX_DIB: usize = 96 * 1024 * 1024;
const MINI: u32 = 96;

// medidas do painel, em pt (o Spotlight do Sequoia: raio 22, campo grande no alto)
const PW: f32 = 760.0;
const PH: f32 = 470.0;
const RAIO: f32 = 22.0;
const CAMPO_H: f32 = 54.0;
const RODAPE_H: f32 = 32.0;
const LISTA_W: f32 = 300.0;
const LINHA_H: f32 = 40.0;
const PAD: f32 = 8.0;

const WM_CP_ABRIR: u32 = WM_APP + 90;
const WM_CP_MUDOU: u32 = WM_APP + 91;
const T_LER: usize = 1;
const T_ESCONDER: usize = 2;
const T_FOCO: usize = 3;

#[derive(Clone)]
enum Tipo {
    Texto(String),
    Imagem { w: u32, h: u32, hash: u64 },
}
#[derive(Clone)]
struct Item {
    id: u64,
    quando: i64,
    app: String,
    tipo: Tipo,
}

/// mais novo primeiro; mexido pela interface e pela thread que grava as imagens
static ITENS: Mutex<Vec<Item>> = Mutex::new(Vec::new());
static MINIS: Mutex<Option<HashMap<u64, Arc<ui::Img>>>> = Mutex::new(None);
/// a prévia grande da imagem escolhida (lida numa thread)
static PREVIA: Mutex<Option<(u64, Arc<ui::Img>)>> = Mutex::new(None);
static LIGADO: AtomicBool = AtomicBool::new(false);
static CARREGADO: AtomicBool = AtomicBool::new(false);
static WND: AtomicIsize = AtomicIsize::new(0);
static GRAVACAO: AtomicU32 = AtomicU32::new(0);
static GRAVANDO: Mutex<()> = Mutex::new(());

struct S {
    wnd: HWND,
    back: HWND,
    glass: bool,
    s: ui::GpuSurface,
    ouvindo: bool,
    aberto: bool,
    aberto_em: f64,
    menu: bool,
    voltas: u32,
    busca: String,
    sel: usize,
    topo: usize,
    antes: HWND,
    k: f32,
    tentativas: u32,
    bmps: HashMap<u64, ID2D1Bitmap>,
    bmp_previa: Option<(u64, ID2D1Bitmap)>,
    limpar_r: RectF,
    tfs: Vec<IDWriteTextFormat>,
    limpo: bool,
}
static SS: Global<Option<S>> = Global::new(None);
fn s() -> &'static mut S {
    SS.get().get_or_insert_with(|| S {
        wnd: HWND::default(),
        back: HWND::default(),
        glass: false,
        s: ui::GpuSurface::default(),
        ouvindo: false,
        aberto: false,
        aberto_em: 0.0,
        menu: false,
        voltas: 0,
        busca: String::new(),
        sel: 0,
        topo: 0,
        antes: HWND::default(),
        k: 1.0,
        tentativas: 0,
        bmps: HashMap::new(),
        bmp_previa: None,
        limpar_r: rf(0.0, 0.0, 0.0, 0.0),
        tfs: Vec::new(),
        limpo: false,
    })
}

pub fn ligado() -> bool {
    LIGADO.load(Ordering::Relaxed)
}
/// do gancho do teclado (outra thread): só um aviso postado
pub fn pedir() {
    let h = WND.load(Ordering::Relaxed);
    if h != 0 {
        unsafe {
            let _ = PostMessageW(HWND(h as *mut _), WM_CP_ABRIR, WPARAM(0), LPARAM(0));
        }
    }
}

// ---------------------------------------------------------------------------
// arquivos: %APPDATA%\Shell\copiados\ (indice.bin cifrado + <id>.png)
fn pasta() -> std::path::PathBuf {
    let d = data_path("copiados");
    let _ = std::fs::create_dir_all(&d);
    d
}
fn png_de(id: u64) -> String {
    pasta().join(format!("{id}.png")).to_string_lossy().to_string()
}
fn agora() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}
fn novo_id() -> u64 {
    static ULT: Mutex<u64> = Mutex::new(0);
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_micros() as u64).unwrap_or(1);
    let mut u = ULT.lock().unwrap();
    *u = (*u + 1).max(t);
    *u
}
fn com_na_thread() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}
/// os campos vão separados por U+001F e os itens por U+001E (tirados do texto na hora de guardar)
fn serializa(v: &[Item]) -> String {
    let mut o = String::new();
    for it in v {
        let corpo = match &it.tipo {
            Tipo::Texto(t) => format!("T\u{1F}{t}"),
            Tipo::Imagem { w, h, hash } => format!("I\u{1F}{w}\u{1F}{h}\u{1F}{hash}"),
        };
        o += &format!("{}\u{1F}{}\u{1F}{}\u{1F}{}\u{1E}", it.id, it.quando, it.app, corpo);
    }
    o
}
fn le_indice(t: &str) -> Vec<Item> {
    let mut v = Vec::new();
    for reg in t.split('\u{1E}').filter(|r| !r.is_empty()) {
        let c: Vec<&str> = reg.split('\u{1F}').collect();
        if c.len() < 5 {
            continue;
        }
        let (Ok(id), Ok(quando)) = (c[0].parse::<u64>(), c[1].parse::<i64>()) else { continue };
        let tipo = match c[3] {
            "T" => Tipo::Texto(c[4..].join("")),
            "I" if c.len() >= 7 => Tipo::Imagem { w: c[4].parse().unwrap_or(0), h: c[5].parse().unwrap_or(0), hash: c[6].parse().unwrap_or(0) },
            _ => continue,
        };
        v.push(Item { id, quando, app: c[2].to_string(), tipo });
    }
    v.truncate(MAX_ITENS);
    v
}
// escrita volátil: o compilador não pode descartar a limpeza antes de liberar o buffer
unsafe fn limpar_temporario(p: *mut u8, n: usize) {
    for i in 0..n {
        std::ptr::write_volatile(p.add(i), 0);
    }
}
/// grava numa thread; várias mudanças seguidas viram uma gravação só (a mais nova)
fn salva() {
    if shell::foto() {
        return;
    }
    let mut texto = serializa(&ITENS.lock().unwrap());
    let minha = GRAVACAO.fetch_add(1, Ordering::Relaxed) + 1;
    std::thread::spawn(move || unsafe {
        let _g = GRAVANDO.lock().unwrap();
        if minha != GRAVACAO.load(Ordering::Relaxed) {
            limpar_temporario(texto.as_mut_ptr(), texto.len());
            return;
        }
        let path = pasta().join("indice.bin");
        if texto.is_empty() {
            let _ = std::fs::remove_file(&path);
            return;
        }
        let mut all: Vec<u16> = texto.encode_utf16().collect();
        limpar_temporario(texto.as_mut_ptr(), texto.len());
        let inb = CRYPT_INTEGER_BLOB { cbData: (all.len() * 2) as u32, pbData: all.as_mut_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB::default();
        let protegeu = CryptProtectData(&inb, w!("WacOS"), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out).is_ok();
        limpar_temporario(inb.pbData, inb.cbData as usize);
        if !protegeu {
            return;
        }
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        limpar_temporario(out.pbData, out.cbData as usize);
        let _ = LocalFree(HLOCAL(out.pbData as *mut _));
        let tmp = path.with_extension("tmp");
        if std::fs::write(&tmp, &bytes).is_ok() && std::fs::rename(&tmp, &path).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    });
}
/// lê o índice e as miniaturas (numa thread, na 1ª vez que o ajuste liga)
fn carrega() {
    if CARREGADO.swap(true, Ordering::Relaxed) {
        return;
    }
    std::thread::spawn(|| unsafe {
        com_na_thread();
        let Ok(mut buf) = std::fs::read(pasta().join("indice.bin")) else { return };
        if buf.is_empty() || buf.len() > 64 * 1024 * 1024 {
            return;
        }
        let inb = CRYPT_INTEGER_BLOB { cbData: buf.len() as u32, pbData: buf.as_mut_ptr() };
        let mut out = CRYPT_INTEGER_BLOB::default();
        if CryptUnprotectData(&inb, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out).is_err() {
            log!("copiados: o índice não abriu (DPAPI)");
            return;
        }
        let w_ = std::slice::from_raw_parts(out.pbData as *const u16, out.cbData as usize / 2);
        let mut t = String::from_utf16_lossy(w_);
        limpar_temporario(out.pbData, out.cbData as usize);
        let _ = LocalFree(HLOCAL(out.pbData as *mut _));
        let lidos = le_indice(&t);
        limpar_temporario(t.as_mut_ptr(), t.len());
        let imgs: Vec<u64> = lidos.iter().filter(|i| matches!(i.tipo, Tipo::Imagem { .. })).map(|i| i.id).collect();
        {
            // o que já foi copiado desde que ligou fica na frente
            let mut v = ITENS.lock().unwrap();
            let novos: Vec<Item> = v.drain(..).collect();
            *v = novos;
            for it in lidos {
                if !v.iter().any(|x| x.id == it.id) {
                    v.push(it);
                }
            }
            v.truncate(MAX_ITENS);
        }
        for id in imgs {
            if let Some(mut img) = ui::load_png(&png_de(id)) {
                ui::downscale(&mut img, MINI);
                MINIS.lock().unwrap().get_or_insert_with(HashMap::new).insert(id, Arc::new(img));
            }
        }
        log!("copiados: {} itens no histórico", ITENS.lock().unwrap().len());
        avisa();
    });
}
fn avisa() {
    let h = WND.load(Ordering::Relaxed);
    if h != 0 {
        unsafe {
            let _ = PostMessageW(HWND(h as *mut _), WM_CP_MUDOU, WPARAM(0), LPARAM(0));
        }
    }
}
fn apaga_png(it: &Item) {
    if matches!(it.tipo, Tipo::Imagem { .. }) {
        let _ = std::fs::remove_file(png_de(it.id));
        if let Some(m) = MINIS.lock().unwrap().as_mut() {
            m.remove(&it.id);
        }
    }
}
/// põe na frente (sem repetir) e corta o excesso
fn insere(it: Item) {
    let fora = {
        let mut v = ITENS.lock().unwrap();
        v.insert(0, it);
        if v.len() > MAX_ITENS {
            v.split_off(MAX_ITENS)
        } else {
            Vec::new()
        }
    };
    for f in &fora {
        apaga_png(f);
    }
    salva();
}
fn sobe(id: u64) {
    let mut v = ITENS.lock().unwrap();
    if let Some(i) = v.iter().position(|x| x.id == id) {
        let it = v.remove(i);
        v.insert(0, it);
    }
    drop(v);
    salva();
}
fn apaga(id: u64) {
    let it = {
        let mut v = ITENS.lock().unwrap();
        v.iter().position(|x| x.id == id).map(|i| v.remove(i))
    };
    if let Some(it) = it {
        apaga_png(&it);
    }
    salva();
}
fn limpa_tudo() {
    ITENS.lock().unwrap().clear();
    if let Some(m) = MINIS.lock().unwrap().as_mut() {
        m.clear();
    }
    *PREVIA.lock().unwrap() = None;
    let _ = std::fs::remove_dir_all(pasta());
    salva();
    log!("copiados: histórico apagado");
}

// ---------------------------------------------------------------------------
// leitura da área de transferência
fn hash(px: &[u8]) -> u64 {
    // FNV-1a: só para não guardar a mesma imagem duas vezes
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in px.iter().step_by(7) {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    h ^ px.len() as u64
}
/// CF_DIB → BGRA pré-multiplicado de cima para baixo (32 e 24 bits; o resto fica de fora)
fn dib_bgra(b: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let u32_ = |o: usize| u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
    if b.len() < 40 {
        return None;
    }
    let hs = u32_(0) as usize;
    let w = u32_(4) as i32;
    let h = u32_(8) as i32;
    let bpp = u16::from_le_bytes([b[14], b[15]]) as i32;
    let comp = u32_(16);
    if w <= 0 || h == 0 || w > 16384 || h.abs() > 16384 || !(bpp == 32 || bpp == 24) || !(comp == 0 || comp == 3) {
        return None;
    }
    let mut off = hs.max(40);
    if comp == 3 && hs == 40 {
        off += 12; // as três máscaras depois do cabeçalho simples
    }
    let (wu, hu) = (w as usize, h.unsigned_abs() as usize);
    let stride = ((wu * bpp as usize + 31) / 32) * 4;
    if off + stride * hu > b.len() {
        return None;
    }
    let mut px = vec![0u8; wu * hu * 4];
    let mut alfa_zero = true;
    for y in 0..hu {
        let sy = if h > 0 { hu - 1 - y } else { y };
        let src = &b[off + sy * stride..];
        for x in 0..wu {
            let d = (y * wu + x) * 4;
            if bpp == 32 {
                px[d..d + 4].copy_from_slice(&src[x * 4..x * 4 + 4]);
                if px[d + 3] != 0 {
                    alfa_zero = false;
                }
            } else {
                px[d..d + 3].copy_from_slice(&src[x * 3..x * 3 + 3]);
                px[d + 3] = 255;
            }
        }
    }
    if bpp == 32 {
        // quase todo app põe alfa 0 no CF_DIB de 32 bits: aí a imagem é opaca
        for p in px.chunks_exact_mut(4) {
            if alfa_zero {
                p[3] = 255;
            } else if p[3] < 255 {
                let a = p[3] as u32;
                for c in 0..3 {
                    p[c] = (p[c] as u32 * a / 255) as u8;
                }
            }
        }
    }
    Some((w as u32, hu as u32, px))
}
fn app_da_frente() -> String {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
        let exe = apps::exe_of_pid(pid);
        let n = exe.rsplit(['\\', '/']).next().unwrap_or("").to_string();
        n.strip_suffix(".exe").or_else(|| n.strip_suffix(".EXE")).unwrap_or(&n).to_string()
    }
}
fn le_area() {
    let st = s();
    if !ligado() {
        return;
    }
    unsafe {
        // o que nós mesmos pusemos (colar do histórico) já está na lista
        if GetClipboardOwner().ok() == Some(st.wnd) {
            return;
        }
        let exclui = RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing"));
        let historico = RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory"));
        let ignora = RegisterClipboardFormatW(w!("Clipboard Viewer Ignore"));
        if IsClipboardFormatAvailable(exclui).is_ok() || IsClipboardFormatAvailable(ignora).is_ok() {
            return;
        }
        let tem_texto = IsClipboardFormatAvailable(13).is_ok();
        let tem_img = IsClipboardFormatAvailable(8).is_ok();
        if !tem_texto && !tem_img {
            return;
        }
        // quem copiou ainda segura a área: tenta de novo por timer (até ~2 s), como as cópias da Ilha
        if OpenClipboard(st.wnd).is_err() {
            st.tentativas += 1;
            if st.tentativas <= 20 {
                SetTimer(st.wnd, T_LER, 100, None);
            }
            return;
        }
        st.tentativas = 0;
        let _ = KillTimer(st.wnd, T_LER);
        let mut pular = false;
        if let Ok(hh) = GetClipboardData(historico) {
            let v = GlobalLock(HGLOBAL(hh.0)) as *const u32;
            if !v.is_null() {
                pular = *v == 0;
                let _ = GlobalUnlock(HGLOBAL(hh.0));
            }
        }
        let mut texto = String::new();
        let mut dib: Vec<u8> = Vec::new();
        if !pular && tem_texto {
            if let Ok(h) = GetClipboardData(13) {
                let p = GlobalLock(HGLOBAL(h.0)) as *const u16;
                if !p.is_null() {
                    let max = (GlobalSize(HGLOBAL(h.0)) / 2).min(MAX_TEXTO);
                    let mut n = 0;
                    while n < max && *p.add(n) != 0 {
                        n += 1;
                    }
                    texto = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
                    let _ = GlobalUnlock(HGLOBAL(h.0));
                }
            }
        } else if !pular && tem_img {
            if let Ok(h) = GetClipboardData(8) {
                let n = GlobalSize(HGLOBAL(h.0));
                let p = GlobalLock(HGLOBAL(h.0)) as *const u8;
                if !p.is_null() {
                    if n <= MAX_DIB {
                        dib = std::slice::from_raw_parts(p, n).to_vec();
                    }
                    let _ = GlobalUnlock(HGLOBAL(h.0));
                }
            }
        }
        let _ = CloseClipboard();
        if pular {
            return;
        }
        let app = app_da_frente();
        let texto = texto.replace(['\u{1E}', '\u{1F}'], " ");
        if !texto.trim().is_empty() {
            let repetido = ITENS.lock().unwrap().iter().find(|x| matches!(&x.tipo, Tipo::Texto(t) if *t == texto)).map(|x| x.id);
            match repetido {
                Some(id) => sobe(id),
                None => insere(Item { id: novo_id(), quando: agora(), app, tipo: Tipo::Texto(texto) }),
            }
            avisa();
            return;
        }
        if !dib.is_empty() {
            // converter e gravar o PNG pesa (uma captura 4K): numa thread
            std::thread::spawn(move || {
                com_na_thread();
                let Some((w_, h_, px)) = dib_bgra(&dib) else { return };
                let hs = hash(&px);
                let repetido = ITENS.lock().unwrap().iter().find(|x| matches!(x.tipo, Tipo::Imagem { hash, .. } if hash == hs)).map(|x| x.id);
                if let Some(id) = repetido {
                    sobe(id);
                    avisa();
                    return;
                }
                let id = novo_id();
                if !apps::save_png(&png_de(id), w_, h_, &px) {
                    log!("copiados: não deu para gravar a imagem {w_}x{h_}");
                    return;
                }
                let mut mini = ui::Img { w: w_, h: h_, px };
                ui::downscale(&mut mini, MINI);
                MINIS.lock().unwrap().get_or_insert_with(HashMap::new).insert(id, Arc::new(mini));
                insere(Item { id, quando: agora(), app, tipo: Tipo::Imagem { w: w_, h: h_, hash: hs } });
                avisa();
            });
        }
    }
}

// ---------------------------------------------------------------------------
// devolver à área de transferência e colar
unsafe fn global_com(bytes: &[u8]) -> Option<HGLOBAL> {
    let g = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1)).ok()?;
    let p = GlobalLock(g) as *mut u8;
    if p.is_null() {
        let _ = GlobalFree(g);
        return None;
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
    let _ = GlobalUnlock(g);
    Some(g)
}
/// PBGRA de cima para baixo → CF_DIB de 32 bits (de baixo para cima, sem alfa pré-multiplicado)
fn dib_de(w_: u32, h_: u32, px: &[u8]) -> Vec<u8> {
    let mut b = Vec::with_capacity(40 + px.len());
    let le32 = |b: &mut Vec<u8>, v: u32| b.extend_from_slice(&v.to_le_bytes());
    le32(&mut b, 40);
    le32(&mut b, w_);
    le32(&mut b, h_); // positivo: de baixo para cima, o que todo app entende
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&32u16.to_le_bytes());
    le32(&mut b, 0);
    le32(&mut b, (w_ * h_ * 4) as u32);
    le32(&mut b, 2835);
    le32(&mut b, 2835);
    le32(&mut b, 0);
    le32(&mut b, 0);
    for y in (0..h_ as usize).rev() {
        let linha = &px[y * w_ as usize * 4..(y + 1) * w_ as usize * 4];
        for p in linha.chunks_exact(4) {
            let a = p[3] as u32;
            if a > 0 && a < 255 {
                b.extend_from_slice(&[(p[0] as u32 * 255 / a).min(255) as u8, (p[1] as u32 * 255 / a).min(255) as u8, (p[2] as u32 * 255 / a).min(255) as u8, p[3]]);
            } else {
                b.extend_from_slice(p);
            }
        }
    }
    b
}
fn poe_na_area(it: &Item) -> bool {
    let st = s();
    unsafe {
        let mut ok = false;
        for _ in 0..8 {
            if OpenClipboard(st.wnd).is_ok() {
                ok = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        if !ok {
            return false;
        }
        let _ = EmptyClipboard();
        let mut certo = false;
        match &it.tipo {
            Tipo::Texto(t) => {
                let w_: Vec<u16> = t.encode_utf16().chain(std::iter::once(0)).collect();
                let bytes = std::slice::from_raw_parts(w_.as_ptr() as *const u8, w_.len() * 2);
                if let Some(g) = global_com(bytes) {
                    certo = SetClipboardData(13, HANDLE(g.0)).is_ok();
                    if !certo {
                        let _ = GlobalFree(g);
                    }
                }
            }
            Tipo::Imagem { .. } => {
                let arq = png_de(it.id);
                if let Some(img) = ui::load_png(&arq) {
                    if let Some(g) = global_com(&dib_de(img.w, img.h, &img.px)) {
                        certo = SetClipboardData(8, HANDLE(g.0)).is_ok();
                        if !certo {
                            let _ = GlobalFree(g);
                        }
                    }
                }
                // o PNG junto: Office, navegadores e o Discord preferem (mantém a transparência)
                if let Ok(bytes) = std::fs::read(&arq) {
                    if let Some(g) = global_com(&bytes) {
                        if SetClipboardData(RegisterClipboardFormatW(w!("PNG")), HANDLE(g.0)).is_err() {
                            let _ = GlobalFree(g);
                        }
                    }
                }
            }
        }
        let _ = CloseClipboard();
        certo
    }
}
/// Ctrl+V no app que estava na frente. As teclas vão marcadas como nossas (o gancho do Shell não as troca)
fn manda_colar(alvo: HWND) {
    let alvo = alvo.0 as isize;
    std::thread::spawn(move || unsafe {
        let alvo = HWND(alvo as *mut _);
        // espera soltar Win/Alt/Ctrl/Shift (Win+V segurado viraria outro atalho)
        for _ in 0..40 {
            let preso = [VK_LWIN, VK_RWIN, VK_MENU, VK_CONTROL, VK_SHIFT].iter().any(|v| GetAsyncKeyState(v.0 as i32) < 0);
            if !preso {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
        let fg = GetForegroundWindow();
        if fg != alvo && GetAncestor(fg, GA_ROOTOWNER) != GetAncestor(alvo, GA_ROOTOWNER) {
            log!("copiados: o app da frente mudou; ficou só copiado");
            return;
        }
        let tecla = |vk: VIRTUAL_KEY, up: bool| {
            let mut i = INPUT { r#type: INPUT_KEYBOARD, ..Default::default() };
            i.Anonymous.ki = KEYBDINPUT { wVk: vk, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, dwExtraInfo: shell::KEY_MARK, ..Default::default() };
            i
        };
        let e = [tecla(VK_CONTROL, false), tecla(VK_V, false), tecla(VK_V, true), tecla(VK_CONTROL, true)];
        SendInput(&e, std::mem::size_of::<INPUT>() as i32);
    });
}

// ---------------------------------------------------------------------------
// o painel
fn filtrados() -> Vec<Item> {
    let q = s().busca.trim().to_lowercase();
    let v = ITENS.lock().unwrap();
    if q.is_empty() {
        return v.clone();
    }
    let img = tr("Imagem").to_lowercase();
    v.iter()
        .filter(|it| {
            it.app.to_lowercase().contains(&q)
                || match &it.tipo {
                    Tipo::Texto(t) => t.to_lowercase().contains(&q),
                    Tipo::Imagem { .. } => img.contains(&q),
                }
        })
        .cloned()
        .collect()
}
fn visiveis() -> usize {
    (((PH - CAMPO_H - RODAPE_H - 12.0) / LINHA_H).floor() as usize).max(1)
}
fn mostra_sel(n: usize) {
    let st = s();
    if n == 0 {
        st.sel = 0;
        st.topo = 0;
        return;
    }
    st.sel = st.sel.min(n - 1);
    let vis = visiveis();
    if st.sel < st.topo {
        st.topo = st.sel;
    } else if st.sel >= st.topo + vis {
        st.topo = st.sel + 1 - vis;
    }
    st.topo = st.topo.min(n.saturating_sub(vis));
}
fn formatos() {
    let st = s();
    if !st.tfs.is_empty() {
        return;
    }
    let t = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
    let campo = ui::fmt(21.0, DWRITE_FONT_WEIGHT_NORMAL);
    let linha = ui::fmt(13.5, DWRITE_FONT_WEIGHT_NORMAL);
    let previa = ui::fmt(13.0, DWRITE_FONT_WEIGHT_NORMAL);
    let meta = ui::fmt(11.5, DWRITE_FONT_WEIGHT_NORMAL);
    let meta_d = ui::format(11.5, DWRITE_FONT_WEIGHT_NORMAL, false, DWRITE_TEXT_ALIGNMENT_TRAILING);
    let vazio = ui::format(15.0, DWRITE_FONT_WEIGHT_MEDIUM, false, DWRITE_TEXT_ALIGNMENT_CENTER);
    unsafe {
        let _ = linha.SetTrimming(&t, None);
        let _ = meta.SetTrimming(&t, None);
        let _ = campo.SetTrimming(&t, None);
        let _ = previa.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
        let _ = comum::cjk::quebrar(&previa, DWRITE_WORD_WRAPPING_WRAP);
    }
    st.tfs = vec![campo, linha, previa, meta, meta_d, vazio];
}
#[derive(Clone, Copy)]
struct Pal {
    tinta: Cor,
    texto: Cor,
    texto2: Cor,
    linha: Cor,
    sel: Cor,
}
/// as cores do Spotlight (spotlight.rs, colors/tahoe_tint): o painel parece parte dele
fn cores() -> Pal {
    if liquid::golden() {
        return Pal { tinta: col(0.09, 0.07, 0.06, 0.62), texto: col(1.0, 1.0, 1.0, 0.95), texto2: col(1.0, 1.0, 1.0, 0.55), linha: col(1.0, 1.0, 1.0, 0.10), sel: crate::ui::destaque_ou(col(0.04, 0.45, 0.96, 1.0)) };
    }
    let dark = ui::dark();
    let tinta = if liquid::on() {
        if dark {
            col(0.148, 0.148, 0.155, 0.81)
        } else {
            col(0.986, 0.986, 0.99, 0.74)
        }
    } else if dark {
        col(0.12, 0.12, 0.13, 0.62)
    } else {
        col(0.97, 0.97, 0.98, 0.62)
    };
    if dark {
        Pal { tinta, texto: col(1.0, 1.0, 1.0, 0.92), texto2: col(1.0, 1.0, 1.0, 0.50), linha: col(1.0, 1.0, 1.0, 0.10), sel: crate::ui::destaque_ou(col(0.04, 0.40, 0.86, 1.0)) }
    } else {
        Pal { tinta, texto: col(0.0, 0.0, 0.0, 0.86), texto2: col(0.0, 0.0, 0.0, 0.48), linha: col(0.0, 0.0, 0.0, 0.10), sel: crate::ui::destaque_ou(col(0.04, 0.45, 0.93, 1.0)) }
    }
}
fn escuro() -> bool {
    liquid::golden() || ui::dark()
}
fn quando_txt(t: i64) -> String {
    let d = (agora() - t).max(0);
    if d < 60 {
        tr("agora")
    } else if d < 3600 {
        comum::cf!(tr("há %d min"), (d / 60) as i32)
    } else if d < 86400 {
        comum::cf!(tr("há %d h"), (d / 3600) as i32)
    } else {
        comum::cf!(tr("há %d dias"), (d / 86400) as i32)
    }
}
fn primeira_linha(t: &str) -> String {
    let l: String = t.split(['\r', '\n']).map(str::trim).find(|l| !l.is_empty()).unwrap_or("").chars().take(300).collect();
    l.replace('\t', " ")
}
fn eh_link(t: &str) -> bool {
    let t = t.trim();
    !t.contains(char::is_whitespace) && (t.starts_with("http://") || t.starts_with("https://") || t.starts_with("www."))
}
unsafe fn txt(rt: &ID2D1RenderTarget, t: &str, tf: &IDWriteTextFormat, r: RectF, br: &ID2D1SolidColorBrush, c: Cor) {
    if t.is_empty() {
        return;
    }
    br.SetColor(&c);
    rt.DrawText(&w(t), tf, &r, br, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
}
unsafe fn simb(rt: &ID2D1RenderTarget, nome: &str, r: RectF, br: &ID2D1SolidColorBrush, c: Cor) {
    br.SetColor(&c);
    if let Ok(b) = br.cast::<ID2D1Brush>() {
        simbolo::draw(rt, nome, r, &b);
    }
}
/// a imagem inteira dentro de r, centrada e sem distorcer
unsafe fn desenha_img(rt: &ID2D1RenderTarget, b: &ID2D1Bitmap, r: RectF) {
    let sz = b.GetSize();
    if sz.width <= 0.0 || sz.height <= 0.0 {
        return;
    }
    let (rw, rh) = (r.right - r.left, r.bottom - r.top);
    let k = (rw / sz.width).min(rh / sz.height).min(1.0_f32.max(rw.min(rh) / sz.width.max(sz.height)));
    let (dw_, dh) = (sz.width * k, sz.height * k);
    let x = r.left + (rw - dw_) / 2.0;
    let y = r.top + (rh - dh) / 2.0;
    rt.DrawBitmap(b, Some(&rf(x, y, x + dw_, y + dh)), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
}
fn bmp_mini(rt: &ID2D1RenderTarget, id: u64) -> Option<ID2D1Bitmap> {
    let st = s();
    if let Some(b) = st.bmps.get(&id) {
        return Some(b.clone());
    }
    let img = MINIS.lock().unwrap().as_ref().and_then(|m| m.get(&id).cloned())?;
    let b = ui::bitmap(rt, img.w, img.h, &img.px)?;
    st.bmps.insert(id, b.clone());
    Some(b)
}
/// a prévia grande: lida numa thread; enquanto isso, a miniatura
fn bmp_previa(rt: &ID2D1RenderTarget, id: u64) -> Option<ID2D1Bitmap> {
    let st = s();
    if let Some((i, b)) = &st.bmp_previa {
        if *i == id {
            return Some(b.clone());
        }
    }
    let pronta = PREVIA.lock().unwrap().as_ref().filter(|(i, _)| *i == id).map(|(_, img)| img.clone());
    if let Some(img) = pronta {
        if let Some(b) = ui::bitmap(rt, img.w, img.h, &img.px) {
            st.bmp_previa = Some((id, b.clone()));
            return Some(b);
        }
    }
    static PEDIDA: Mutex<u64> = Mutex::new(0);
    let mut p = PEDIDA.lock().unwrap();
    if *p != id {
        *p = id;
        std::thread::spawn(move || {
            com_na_thread();
            if let Some(img) = ui::load_photo(&png_de(id), 1400) {
                *PREVIA.lock().unwrap() = Some((id, Arc::new(img)));
                avisa();
            }
        });
    }
    bmp_mini(rt, id)
}
fn pinta() {
    let st = s();
    if !st.aberto && st.limpo {
        return;
    }
    formatos();
    let k = st.k;
    let (wpx, hpx) = ((PW * k).round() as i32, (PH * k).round() as i32);
    let mut dc = if st.glass { backdrop::content_begin(st.back, wpx, hpx, k) } else { None };
    let no_vidro = dc.is_some();
    if no_vidro && !st.limpo {
        // a janela de cima fica vazia (só para o mouse e o teclado): a cadeia de troca dela começa limpa
        if ui::gpu_begin(&mut st.s, wpx, hpx, k).is_some() {
            ui::gpu_end(&mut st.s);
        }
    }
    st.limpo = true;
    if dc.is_none() {
        dc = ui::gpu_begin(&mut st.s, wpx, hpx, k);
    }
    let Some(dc) = dc else { return };
    let p = cores();
    unsafe {
        let rt: ID2D1RenderTarget = dc.cast().unwrap();
        desenha(&rt, &p);
    }
    if no_vidro {
        backdrop::content_end(st.back);
        backdrop::set(st.back, PW * k, PH * k, RAIO * k, p.tinta);
    } else {
        ui::gpu_end(&mut st.s);
    }
}
unsafe fn desenha(rt: &ID2D1RenderTarget, p: &Pal) {
    let st = s();
    let Ok(br) = rt.CreateSolidColorBrush(&p.texto, None) else { return };
    let dark = escuro();
    let tf = st.tfs.clone();
    // contorno: o aro do Liquid Glass no Tahoe, a linha fina no Sequoia
    if liquid::on() {
        liquid::rim0(rt, rf(0.0, 0.0, PW, PH), RAIO, dark);
    } else {
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.14) } else { col(0.0, 0.0, 0.0, 0.10) });
        rt.DrawRoundedRectangle(&rr(rf(0.5, 0.5, PW - 0.5, PH - 0.5), RAIO - 0.5, RAIO - 0.5), &br, 1.0, None);
    }
    // campo de busca
    simb(rt, "magnifyingglass", rf(20.0, CAMPO_H / 2.0 - 11.0, 42.0, CAMPO_H / 2.0 + 11.0), &br, p.texto2);
    let campo = rf(54.0, 0.0, PW - 20.0, CAMPO_H);
    if st.busca.is_empty() {
        txt(rt, &tr("Buscar no histórico"), &tf[0], campo, &br, p.texto2);
        br.SetColor(&p.sel);
        rt.FillRectangle(&rf(campo.left, CAMPO_H / 2.0 - 12.0, campo.left + 2.0, CAMPO_H / 2.0 + 12.0), &br);
    } else {
        txt(rt, &st.busca, &tf[0], campo, &br, p.texto);
        let x = (campo.left + ui::text_width(&tf[0], &st.busca) + 1.0).min(campo.right);
        br.SetColor(&p.sel);
        rt.FillRectangle(&rf(x, CAMPO_H / 2.0 - 12.0, x + 2.0, CAMPO_H / 2.0 + 12.0), &br);
    }
    br.SetColor(&p.linha);
    rt.FillRectangle(&rf(0.0, CAMPO_H, PW, CAMPO_H + 1.0), &br);
    rt.FillRectangle(&rf(0.0, PH - RODAPE_H, PW, PH - RODAPE_H + 1.0), &br);
    let lista = filtrados();
    mostra_sel(lista.len());
    if lista.is_empty() {
        let c = rf(0.0, CAMPO_H, PW, PH - RODAPE_H);
        let cy = (c.top + c.bottom) / 2.0;
        simb(rt, "list.bullet.rectangle", rf(PW / 2.0 - 22.0, cy - 50.0, PW / 2.0 + 22.0, cy - 10.0), &br, p.texto2);
        let msg = if ITENS.lock().unwrap().is_empty() { tr("Nada copiado ainda") } else { tr("Nenhum resultado") };
        txt(rt, &msg, &tf[5], rf(0.0, cy, PW, cy + 26.0), &br, p.texto2);
    } else {
        br.SetColor(&p.linha);
        rt.FillRectangle(&rf(LISTA_W, CAMPO_H + 1.0, LISTA_W + 1.0, PH - RODAPE_H), &br);
        // a lista
        let mut y = CAMPO_H + 6.0;
        for (i, it) in lista.iter().enumerate().skip(st.topo).take(visiveis()) {
            let r = rf(PAD, y, LISTA_W - PAD, y + LINHA_H);
            let escolhido = i == st.sel;
            if escolhido {
                br.SetColor(&p.sel);
                rt.FillRoundedRectangle(&rr(r, 8.0, 8.0), &br);
            }
            let cor = if escolhido { col(1.0, 1.0, 1.0, 1.0) } else { p.texto };
            let cor2 = if escolhido { col(1.0, 1.0, 1.0, 0.75) } else { p.texto2 };
            let ic = rf(r.left + 10.0, r.top + 7.0, r.left + 36.0, r.bottom - 7.0);
            match &it.tipo {
                Tipo::Texto(t) => {
                    simb(rt, if eh_link(t) { "link" } else { "textformat" }, inflate(ic, -4.0), &br, cor2);
                    txt(rt, &primeira_linha(t), &tf[1], rf(ic.right + 10.0, r.top, r.right - 8.0, r.bottom), &br, cor);
                }
                Tipo::Imagem { w: iw, h: ih, .. } => {
                    match bmp_mini(rt, it.id) {
                        Some(b) => desenha_img(rt, &b, ic),
                        None => simb(rt, "photo.fill", inflate(ic, -4.0), &br, cor2),
                    }
                    txt(rt, &format!("{} ({iw}\u{00D7}{ih})", tr("Imagem")), &tf[1], rf(ic.right + 10.0, r.top, r.right - 8.0, r.bottom), &br, cor);
                }
            }
            y += LINHA_H;
        }
        // a prévia e os dados do item escolhido
        if let Some(it) = lista.get(st.sel) {
            let area = rf(LISTA_W + 18.0, CAMPO_H + 14.0, PW - 18.0, PH - RODAPE_H - 52.0);
            let info: String;
            match &it.tipo {
                Tipo::Texto(t) => {
                    let curto: String = t.chars().take(4000).collect();
                    txt(rt, &curto, &tf[2], area, &br, p.texto);
                    info = comum::cf!(tr("%d caracteres"), t.chars().count() as i32);
                }
                Tipo::Imagem { w: iw, h: ih, .. } => {
                    if let Some(b) = bmp_previa(rt, it.id) {
                        desenha_img(rt, &b, area);
                    }
                    info = format!("{iw} \u{00D7} {ih}");
                }
            }
            br.SetColor(&p.linha);
            rt.FillRectangle(&rf(LISTA_W + 18.0, PH - RODAPE_H - 44.0, PW - 18.0, PH - RODAPE_H - 43.0), &br);
            let tipo = if matches!(it.tipo, Tipo::Texto(_)) { tr("Texto") } else { tr("Imagem") };
            let l1 = rf(LISTA_W + 18.0, PH - RODAPE_H - 42.0, PW - 18.0, PH - RODAPE_H - 22.0);
            let l2 = rf(LISTA_W + 18.0, PH - RODAPE_H - 22.0, PW - 18.0, PH - RODAPE_H - 4.0);
            txt(rt, &tipo, &tf[3], l1, &br, p.texto2);
            txt(rt, &info, &tf[4], l1, &br, p.texto);
            txt(rt, &it.app, &tf[3], l2, &br, p.texto2);
            txt(rt, &quando_txt(it.quando), &tf[4], l2, &br, p.texto);
        }
    }
    // rodapé: limpar à esquerda, as teclas à direita
    let rod = rf(18.0, PH - RODAPE_H, PW - 18.0, PH);
    let limpar = tr("Limpar Histórico");
    let lw = ui::text_width(&tf[3], &limpar);
    st.limpar_r = rf(rod.left - 4.0, rod.top + 4.0, rod.left + lw + 4.0, rod.bottom - 4.0);
    if !ITENS.lock().unwrap().is_empty() {
        txt(rt, &limpar, &tf[3], rod, &br, p.texto2);
    }
    let dicas = format!("{} \u{21B5}    {} Ctrl+\u{21B5}    {} Del", tr("Colar"), tr("Copiar"), tr("Apagar"));
    txt(rt, &dicas, &tf[4], rod, &br, p.texto2);
}

fn posiciona() {
    let st = s();
    unsafe {
        let mut c = POINT::default();
        let _ = GetCursorPos(&mut c);
        let hm = MonitorFromPoint(c, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(hm, &mut mi);
        st.k = ui::scale_mon(hm);
        let (wpx, hpx) = ((PW * st.k).round() as i32, (PH * st.k).round() as i32);
        let m = mi.rcMonitor;
        let wk = mi.rcWork;
        // na altura do Spotlight (22 % da tela; Tahoe 30 %), sem passar da área livre
        let x = m.left + (m.right - m.left - wpx) / 2;
        let mut y = m.top + ((m.bottom - m.top) as f32 * if liquid::on() { 0.24 } else { 0.18 }) as i32;
        let folga = (12.0 * st.k).round() as i32;
        if y + hpx > wk.bottom - folga {
            y = (wk.top + folga).max(wk.bottom - folga - hpx);
        }
        let _ = SetWindowPos(st.wnd, HWND_TOPMOST, x, y, wpx, hpx, SWP_NOACTIVATE);
        let _ = SetWindowPos(st.back, st.wnd, x, y, wpx, hpx, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
}
fn pega_foco(w_: HWND) {
    unsafe {
        let fg = GetForegroundWindow();
        let fg_t = if fg.0.is_null() { 0 } else { GetWindowThreadProcessId(fg, None) };
        use comum::windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
        let eu = GetCurrentThreadId();
        let junto = fg_t != 0 && fg_t != eu && AttachThreadInput(eu, fg_t, true).as_bool();
        let _ = SetForegroundWindow(w_);
        let _ = BringWindowToTop(w_);
        let _ = SetFocus(w_);
        if junto {
            let _ = AttachThreadInput(eu, fg_t, false);
        }
    }
}
fn abre() {
    let st = s();
    if st.aberto {
        fecha(true);
        return;
    }
    if !ligado() || st.wnd.0.is_null() {
        return;
    }
    unsafe {
        let fg = GetForegroundWindow();
        st.antes = if apps::ours().contains(&fg) { HWND::default() } else { fg };
        let _ = KillTimer(st.wnd, T_ESCONDER);
    }
    st.busca.clear();
    st.sel = 0;
    st.topo = 0;
    st.bmps.clear();
    st.bmp_previa = None;
    st.aberto = true;
    st.voltas = 0;
    st.aberto_em = anim::now();
    posiciona();
    pinta();
    unsafe {
        let _ = ShowWindow(st.wnd, SW_SHOW);
    }
    // entra como o Spotlight: de 96 % a 100 % com fade, pelo compositor
    let k = st.k;
    let (cx, cy) = (PW * k / 2.0, CAMPO_H * k / 2.0);
    let n = 12;
    let curva: Vec<f32> = (0..=n).map(|i| 1.0 - (1.0 - i as f32 / n as f32).powi(3)).collect();
    let escala: Vec<f32> = curva.iter().map(|t| 0.96 + 0.04 * t).collect();
    let opac: Vec<f32> = curva.iter().map(|t| (t * 1.6).min(1.0)).collect();
    if anim::REDUCE_MOTION.load(Ordering::Relaxed) {
        if st.glass {
            backdrop::fade(st.back, 1.0, 1.0, cx, cy);
        } else {
            ui::gpu_motion(&st.s, 1.0, cx, cy, 1.0);
        }
    } else if st.glass {
        backdrop::fade_anim(st.back, cx, cy, &escala, &opac, 16.0);
    } else {
        ui::gpu_motion_anim(&st.s, cx, cy, &escala, &opac, 16.0);
    }
    pega_foco(st.wnd);
    log!("copiados: aberto ({} itens)", ITENS.lock().unwrap().len());
}
fn fecha(volta_foco: bool) {
    let st = s();
    if !st.aberto {
        return;
    }
    st.aberto = false;
    st.menu = false;
    unsafe {
        if st.glass {
            backdrop::fade_out_anim(st.back, 120);
        } else {
            let k = st.k;
            ui::gpu_motion_anim(&st.s, PW * k / 2.0, CAMPO_H * k / 2.0, &[1.0, 0.98], &[1.0, 0.0], 120.0);
        }
        SetTimer(st.wnd, T_ESCONDER, 130, None);
        if volta_foco && !st.antes.0.is_null() && IsWindow(st.antes).as_bool() {
            let _ = SetForegroundWindow(st.antes);
        }
    }
    st.bmps.clear();
    st.bmp_previa = None;
}
fn usa(i: usize, colar: bool) {
    let lista = filtrados();
    let Some(it) = lista.get(i).cloned() else { return };
    if !poe_na_area(&it) {
        log!("copiados: a área de transferência não abriu");
        return;
    }
    sobe(it.id);
    let antes = s().antes;
    fecha(true);
    if colar && !antes.0.is_null() {
        manda_colar(antes);
    }
}
fn menu_item(x: i32, y: i32, i: Option<usize>) {
    let st = s();
    let mut itens = Vec::new();
    if i.is_some() {
        itens.push(ctxmenu::Item::new(tr("Colar"), 1).shortcut("Enter"));
        itens.push(ctxmenu::Item::new(tr("Copiar"), 2).shortcut("Ctrl+Enter"));
        itens.push(ctxmenu::Item::sep());
        itens.push(ctxmenu::Item::new(tr("Apagar"), 3).shortcut("Del"));
        itens.push(ctxmenu::Item::sep());
    }
    itens.push(ctxmenu::Item::new(tr("Limpar Histórico"), 4));
    st.menu = true;
    let id = ctxmenu::show_items(st.wnd, POINT { x, y }, &itens);
    st.menu = false;
    if !st.aberto {
        return;
    }
    match (id, i) {
        (1, Some(i)) => usa(i, true),
        (2, Some(i)) => usa(i, false),
        (3, Some(i)) => {
            if let Some(it) = filtrados().get(i) {
                apaga(it.id);
            }
            pinta();
        }
        (4, _) => {
            limpa_tudo();
            pinta();
        }
        _ => pega_foco(st.wnd),
    }
}
fn linha_em(x: f32, y: f32) -> Option<usize> {
    let st = s();
    if !(PAD..LISTA_W - PAD).contains(&x) || y < CAMPO_H + 6.0 || y >= PH - RODAPE_H {
        return None;
    }
    let i = st.topo + ((y - CAMPO_H - 6.0) / LINHA_H).floor() as usize;
    (i < filtrados().len() && i < st.topo + visiveis()).then_some(i)
}

unsafe extern "system" fn proc_(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let st = s();
    let ponto = |lp: LPARAM| -> (f32, f32) {
        let x = (lp.0 & 0xFFFF) as i16 as f32;
        let y = ((lp.0 >> 16) & 0xFFFF) as i16 as f32;
        (x / st.k, y / st.k)
    };
    match m {
        WM_CP_ABRIR => {
            abre();
            return LRESULT(0);
        }
        WM_CP_MUDOU => {
            if st.aberto {
                pinta();
            }
            return LRESULT(0);
        }
        WM_CLIPBOARDUPDATE => {
            st.tentativas = 0;
            le_area();
            return LRESULT(0);
        }
        WM_TIMER => {
            match wp.0 {
                T_LER => {
                    let _ = KillTimer(h, T_LER);
                    le_area();
                }
                T_ESCONDER => {
                    let _ = KillTimer(h, T_ESCONDER);
                    if !st.aberto {
                        let _ = ShowWindow(st.wnd, SW_HIDE);
                        let _ = ShowWindow(st.back, SW_HIDE);
                    }
                }
                T_FOCO => {
                    let _ = KillTimer(h, T_FOCO);
                    if st.aberto {
                        pega_foco(h);
                    }
                }
                _ => {}
            }
            return LRESULT(0);
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(h, &mut ps);
            let _ = EndPaint(h, &ps);
            return LRESULT(0);
        }
        WM_MOUSEACTIVATE => return LRESULT(MA_ACTIVATE as isize),
        WM_SETCURSOR => {
            let _ = SetCursor(LoadCursorW(None, IDC_ARROW).unwrap_or_default());
            return LRESULT(1);
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            if !st.aberto {
                return LRESULT(0);
            }
            let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
            let n = filtrados().len();
            let vk = VIRTUAL_KEY(wp.0 as u16);
            match vk {
                VK_ESCAPE => {
                    if st.busca.is_empty() {
                        fecha(true);
                    } else {
                        st.busca.clear();
                        st.sel = 0;
                        st.topo = 0;
                        pinta();
                    }
                }
                VK_UP => {
                    st.sel = st.sel.saturating_sub(1);
                    pinta();
                }
                VK_DOWN => {
                    if n > 0 {
                        st.sel = (st.sel + 1).min(n - 1);
                    }
                    pinta();
                }
                VK_PRIOR => {
                    st.sel = st.sel.saturating_sub(visiveis());
                    pinta();
                }
                VK_NEXT => {
                    if n > 0 {
                        st.sel = (st.sel + visiveis()).min(n - 1);
                    }
                    pinta();
                }
                VK_HOME if ctrl => {
                    st.sel = 0;
                    pinta();
                }
                VK_END if ctrl => {
                    st.sel = n.saturating_sub(1);
                    pinta();
                }
                VK_RETURN => usa(st.sel, !ctrl),
                VK_DELETE => {
                    if let Some(it) = filtrados().get(st.sel) {
                        apaga(it.id);
                    }
                    pinta();
                }
                VK_BACK => {
                    if ctrl {
                        st.busca.clear();
                    } else {
                        st.busca.pop();
                    }
                    st.sel = 0;
                    st.topo = 0;
                    pinta();
                }
                _ => {}
            }
            return LRESULT(0);
        }
        WM_CHAR => {
            if !st.aberto {
                return LRESULT(0);
            }
            let c = wp.0 as u32;
            let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0 && GetKeyState(VK_MENU.0 as i32) >= 0;
            if c >= 0x20 && c != 0x7F && !ctrl {
                if let Some(ch) = char::from_u32(c) {
                    if st.busca.chars().count() < 200 {
                        st.busca.push(ch);
                        st.sel = 0;
                        st.topo = 0;
                        pinta();
                    }
                }
            }
            return LRESULT(0);
        }
        WM_MOUSEWHEEL => {
            let d = ((wp.0 >> 16) & 0xFFFF) as i16 as i32;
            let n = filtrados().len();
            let vis = visiveis();
            if d < 0 {
                st.topo = (st.topo + 3).min(n.saturating_sub(vis));
            } else {
                st.topo = st.topo.saturating_sub(3);
            }
            // a seleção acompanha a rolagem (fica dentro do que se vê)
            st.sel = st.sel.clamp(st.topo, (st.topo + vis).min(n).saturating_sub(1).max(st.topo));
            pinta();
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            let (x, y) = ponto(lp);
            if in_rect(&st.limpar_r, x, y) && !ITENS.lock().unwrap().is_empty() {
                let mut c = POINT::default();
                let _ = GetCursorPos(&mut c);
                menu_item(c.x, c.y, None);
                return LRESULT(0);
            }
            if let Some(i) = linha_em(x, y) {
                st.sel = i;
                pinta();
            }
            return LRESULT(0);
        }
        WM_LBUTTONDBLCLK => {
            let (x, y) = ponto(lp);
            if let Some(i) = linha_em(x, y) {
                usa(i, true);
            }
            return LRESULT(0);
        }
        WM_RBUTTONUP => {
            let (x, y) = ponto(lp);
            let i = linha_em(x, y);
            if let Some(i) = i {
                st.sel = i;
                pinta();
            }
            let mut c = POINT::default();
            let _ = GetCursorPos(&mut c);
            menu_item(c.x, c.y, i);
            return LRESULT(0);
        }
        WM_ACTIVATE => {
            if (wp.0 & 0xFFFF) as u32 == WA_INACTIVE && st.aberto && !st.menu {
                let clicou = GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0 || GetAsyncKeyState(VK_RBUTTON.0 as i32) < 0;
                // logo depois de abrir, sem clique: o Windows tirou o foco por conta própria (o Win ainda descendo); pega de volta
                if !clicou && anim::now() - st.aberto_em < 1200.0 && st.voltas < 3 {
                    st.voltas += 1;
                    SetTimer(h, T_FOCO, 1, None);
                    return LRESULT(0);
                }
                fecha(false);
            }
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(h, m, wp, lp)
}
unsafe extern "system" fn fundo_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if m == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    DefWindowProcW(h, m, wp, lp)
}

/// cria as janelas (escondidas) e liga o que o ajuste pedir
pub fn create(hi: HINSTANCE) {
    let st = s();
    unsafe {
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hi, lpszClassName: w!("ShellCopiados"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), style: CS_DBLCLKS, ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(fundo_proc), hInstance: hi, lpszClassName: w!("ShellCopiadosFundo"), ..Default::default() });
        st.wnd = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP, w!("ShellCopiados"), w!("Clipboard"), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        st.back = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP, w!("ShellCopiadosFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        if st.wnd.0.is_null() || st.back.0.is_null() {
            log!("copiados: as janelas não foram criadas");
            return;
        }
        WND.store(st.wnd.0 as isize, Ordering::Relaxed);
        // o mesmo vidro do Spotlight; sem ele, o acrílico do Windows (como o Spotlight faz)
        st.glass = backdrop::attach(st.back);
        let nenhuma = 0xFFFF_FFFEu32;
        if !st.glass {
            let _ = DestroyWindow(st.back);
            st.back = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("ShellCopiadosFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
            let canto = 2u32;
            let _ = DwmSetWindowAttribute(st.back, DWMWINDOWATTRIBUTE(33), &canto as *const _ as *const std::ffi::c_void, 4);
            ui::acrylic(st.back, if ui::dark() { 0x4020_1E1E } else { 0x40F6_F6F6 });
        } else {
            let canto = 1u32;
            let _ = DwmSetWindowAttribute(st.back, DWMWINDOWATTRIBUTE(33), &canto as *const _ as *const std::ffi::c_void, 4);
        }
        let _ = DwmSetWindowAttribute(st.back, DWMWINDOWATTRIBUTE(34), &nenhuma as *const _ as *const std::ffi::c_void, 4);
    }
    apps::ours().push(st.wnd);
    apps::ours().push(st.back);
    st.s.hwnd = st.wnd;
    sync();
}
/// relê o ajuste (na partida e quando o ajustes.txt muda)
pub fn sync() {
    let st = s();
    if st.wnd.0.is_null() {
        return;
    }
    let on = shell::setting("historico_copiar", "0") == "1" && !shell::foto();
    LIGADO.store(on, Ordering::Relaxed);
    unsafe {
        if on && !st.ouvindo {
            st.ouvindo = AddClipboardFormatListener(st.wnd).is_ok();
            carrega();
            log!("copiados: ligado (Win+V abre o histórico)");
        } else if !on && st.ouvindo {
            let _ = RemoveClipboardFormatListener(st.wnd);
            st.ouvindo = false;
            fecha(false);
            // como o histórico do Windows: desligar apaga o que foi guardado
            limpa_tudo();
            CARREGADO.store(false, Ordering::Relaxed);
            log!("copiados: desligado; histórico apagado");
        }
    }
}
