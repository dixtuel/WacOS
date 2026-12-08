//! tempo.cpp: a "viagem no tempo" do Time Machine do Mac OS X Leopard (tema Leopard): a tela vira o espaço (galáxia com
//! estrelas piscando), a janela do Finder da pasta Documentos fica na frente e as versões antigas dela se empilham para
//! trás, sumindo no fundo; a linha do tempo fica na direita ("Hoje (Agora)" embaixo, os backups subindo), as setas andam
//! no tempo, e embaixo ficam Cancelar, a data da janela da frente e Restaurar.
//! Os backups são os do Histórico de Arquivos do Windows: a cópia de cada arquivo fica em
//! <disco>\FileHistory\<usuário>\<PC>\Data\<C>\<caminho> com a data no nome ("nome (2026_11_19 22_00_00 UTC).ext").
//! Restaurar copia a versão escolhida de volta para a pasta, sem apagar a atual (a restaurada ganha " (restaurado)").
#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::Storage::FileSystem::*;
use comum::windows::Win32::System::Com::CoTaskMemFree;
use comum::windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use comum::windows::Win32::System::Time::*;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::Shell::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::{anim, apps, log, shell, ui};

const WM_TM_FRAME: u32 = WM_APP + 142;
const ROW: f32 = 19.0;
const HEAD: f32 = 22.0 + 17.0;

#[derive(Clone)]
struct Item {
    name: String,
    src: String,
    dir: bool,
    mtime: u64,
}
/// t = 0: agora
struct Snap {
    t: u64,
    items: Vec<Item>,
}
#[derive(Default)]
struct S {
    wnd: HWND,
    s: ui::GpuSurface,
    open: bool,
    closing: bool,
    at: f64,
    last_tick: f64,
    w: f32,
    h: f32,
    /// anda até `sel` (índice em `snaps`: 0 = agora, 1 = o backup mais novo...)
    pos: f32,
    sel: usize,
    row: Option<usize>,
    hover_tick: Option<usize>,
    snaps: Vec<Snap>,
    folder: String,
    root: String,
    msg: String,
    fonts: Vec<IDWriteTextFormat>,
    foto: bool,
}
static SS: Global<Option<S>> = Global::new(None);
fn s() -> &'static mut S {
    SS.get().get_or_insert_with(S::default)
}
fn sc() -> f32 {
    if s().foto {
        ui::foto_scale()
    } else {
        ui::scale(s().wnd)
    }
}
fn ft_of(f: &FILETIME) -> u64 {
    ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64
}
/// "nome (2026_11_19 22_00_00 UTC).ext" -> nome.ext e a hora (UTC, FILETIME)
fn parse_version(fn_: &str) -> Option<(String, u64)> {
    let p = fn_.rfind(" UTC)")?;
    let b = fn_.as_bytes();
    if p < 21 || b[p - 20] != b'(' || b[p - 21] != b' ' {
        return None;
    }
    let d = &fn_[p - 19..p]; // 2026_11_19 22_00_00
    let nums: Vec<u16> = d.split(|c| c == '_' || c == ' ').filter_map(|x| x.parse().ok()).collect();
    if nums.len() != 6 {
        return None;
    }
    let st = SYSTEMTIME { wYear: nums[0], wMonth: nums[1], wDay: nums[2], wHour: nums[3], wMinute: nums[4], wSecond: nums[5], ..Default::default() };
    let mut ft = FILETIME::default();
    unsafe { SystemTimeToFileTime(&st, &mut ft).ok()? };
    Some((format!("{}{}", &fn_[..p - 21], &fn_[p + 5..]), ft_of(&ft)))
}
fn env(n: &str) -> String {
    std::env::var(n).unwrap_or_default()
}
fn is_dir(p: &str) -> bool {
    std::fs::metadata(p).map(|m| m.is_dir()).unwrap_or(false)
}
fn find_root() -> String {
    let (user, pc) = (env("USERNAME"), env("COMPUTERNAME"));
    let mut bases = Vec::new();
    // o disco escolhido no Histórico de Arquivos (Config1.xml guarda o caminho do destino)
    let la = env("LOCALAPPDATA");
    for cfg in ["Config1.xml", "Config2.xml"] {
        let Ok(bytes) = std::fs::read(format!("{la}\\Microsoft\\Windows\\FileHistory\\Configuration\\{cfg}")) else { continue };
        let ws = if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
            String::from_utf16_lossy(&bytes[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())
        } else {
            String::from_utf8_lossy(&bytes).into_owned()
        };
        if let Some(a) = ws.find("<TargetUrl>") {
            let a = a + "<TargetUrl>".len();
            if let Some(b) = ws[a..].find('<') {
                bases.push(ws[a..a + b].to_string());
            }
        }
    }
    let drives = unsafe { GetLogicalDrives() };
    for d in 0..26u32 {
        if drives & (1 << d) != 0 {
            let r = format!("{}:\\", (b'A' + d as u8) as char);
            let ty = unsafe { GetDriveTypeW(pc_(&r)) };
            if (2..=4).contains(&ty) {
                // DRIVE_REMOVABLE, DRIVE_FIXED, DRIVE_REMOTE
                bases.push(r);
            }
        }
    }
    for mut b in bases {
        if !b.ends_with('\\') {
            b.push('\\');
        }
        let p = format!("{b}FileHistory\\{user}\\{pc}\\Data");
        if is_dir(&p) {
            return p;
        }
    }
    String::new()
}
fn pc_(s: &str) -> PCWSTR {
    // a String temporária precisa viver: guarda num buffer estático por thread
    thread_local!(static B: std::cell::RefCell<Vec<u16>> = const { std::cell::RefCell::new(Vec::new()) });
    B.with(|b| {
        *b.borrow_mut() = wz(s);
        PCWSTR(b.borrow().as_ptr())
    })
}
fn list_dir(dir: &str) -> Vec<(String, u32, u64)> {
    let mut r = Vec::new();
    unsafe {
        let mut fd = WIN32_FIND_DATAW::default();
        let Ok(h) = FindFirstFileW(pc_(&format!("{dir}\\*")), &mut fd) else { return r };
        loop {
            let name = from_w(&fd.cFileName);
            if !name.starts_with('.') {
                r.push((name, fd.dwFileAttributes, ft_of(&fd.ftLastWriteTime)));
            }
            if FindNextFileW(h, &mut fd).is_err() {
                break;
            }
        }
        let _ = FindClose(h);
    }
    r
}
fn load() {
    let st = s();
    st.snaps.clear();
    st.msg.clear();
    unsafe {
        if let Ok(p) = SHGetKnownFolderPath(&FOLDERID_Documents, KF_FLAG_DEFAULT, None) {
            st.folder = from_w(p.as_wide());
            CoTaskMemFree(Some(p.0 as *const _));
        }
    }
    // agora: a pasta como está
    let mut now = Snap { t: 0, items: Vec::new() };
    for (name, attr, mt) in list_dir(&st.folder) {
        if attr & (FILE_ATTRIBUTE_HIDDEN.0 | FILE_ATTRIBUTE_SYSTEM.0) != 0 {
            continue;
        }
        now.items.push(Item { src: format!("{}\\{name}", st.folder), name, dir: attr & FILE_ATTRIBUTE_DIRECTORY.0 != 0, mtime: mt });
    }
    st.snaps.push(now);
    // os backups
    let root = find_root();
    st.root.clear();
    if !root.is_empty() && st.folder.len() > 2 && st.folder.as_bytes()[1] == b':' {
        st.root = format!("{root}\\{}{}", &st.folder[..1], &st.folder[2..]);
    }
    let mut files: BTreeMap<String, Vec<(u64, String)>> = BTreeMap::new(); // nome -> versões
    let mut times = BTreeSet::new();
    let mut dirs = Vec::new();
    if !st.root.is_empty() {
        for (name, attr, _) in list_dir(&st.root) {
            if attr & FILE_ATTRIBUTE_DIRECTORY.0 != 0 {
                dirs.push(name);
                continue;
            }
            let Some((orig, t)) = parse_version(&name) else { continue };
            let t = t - t % 600_000_000; // junta as versões do mesmo backup (mesmo minuto)
            files.entry(orig).or_default().push((t, format!("{}\\{name}", st.root)));
            times.insert(t);
        }
    }
    for &t in times.iter().rev() {
        // do mais novo para o mais antigo
        let mut sn = Snap { t, items: dirs.iter().map(|d| Item { name: d.clone(), src: String::new(), dir: true, mtime: 0 }).collect() };
        for (name, vs) in &files {
            if let Some(best) = vs.iter().filter(|v| v.0 <= t).max_by_key(|v| v.0) {
                sn.items.push(Item { name: name.clone(), src: best.1.clone(), dir: false, mtime: best.0 });
            }
        }
        st.snaps.push(sn);
    }
    for sn in st.snaps.iter_mut() {
        sn.items.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    }
    if st.root.is_empty() {
        st.msg = tr("Nenhum backup encontrado. Escolha o disco de backup no app Time Machine.");
    } else if st.snaps.len() == 1 {
        st.msg = tr("Ainda não há backups desta pasta.");
    }
}
fn date_text(t: u64, full: bool) -> String {
    if t == 0 {
        return tr("Hoje (Agora)");
    }
    let ft = FILETIME { dwLowDateTime: t as u32, dwHighDateTime: (t >> 32) as u32 };
    let mut lt = FILETIME::default();
    let mut st = SYSTEMTIME::default();
    unsafe {
        let _ = FileTimeToLocalFileTime(&ft, &mut lt);
        let _ = FileTimeToSystemTime(&lt, &mut st);
    }
    if full {
        format!("{}, {:02}:{:02}", comum::idioma::date(&st, comum::idioma::D_LONG), st.wHour, st.wMinute) // "20 de novembro de 2026, 14:30"
    } else if comum::idioma::decimal_comma() {
        format!("{:02}/{:02} {:02}:{:02}", st.wDay, st.wMonth, st.wHour, st.wMinute)
    } else {
        format!("{:02}/{:02} {:02}:{:02}", st.wMonth, st.wDay, st.wHour, st.wMinute) // en, ja, zh, ko: mês antes do dia
    }
}
fn font(size: f32, bold: bool, al: DWRITE_TEXT_ALIGNMENT) -> IDWriteTextFormat {
    let f = ui::format_face("Lucida Sans Unicode", size, if bold { DWRITE_FONT_WEIGHT_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL });
    unsafe {
        let _ = comum::cjk::alinhar(&f, al);
        let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        let _ = comum::cjk::quebrar(&f, DWRITE_WORD_WRAPPING_NO_WRAP);
        let _ = f.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 }, None);
    }
    f
}
/// 0 título, 1 linha, 2 cabeçalho, 3 vazia, 4 linha do tempo, 5 data, 6 botão, 7 aviso
fn fonts() -> &'static [IDWriteTextFormat] {
    let st = s();
    if st.fonts.is_empty() {
        let (c, l, t) = (DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING);
        st.fonts = vec![font(13.0, false, c), font(12.0, false, l), font(11.0, false, l), font(13.0, false, c), font(11.0, true, t), font(16.0, true, c), font(13.0, false, c), font(13.0, false, c)];
    }
    &st.fonts
}
fn front_rect() -> RectF {
    let st = s();
    let (w_, h) = ((900.0f32).min(st.w * 0.56), st.h * 0.52);
    rf(st.w / 2.0 - w_ / 2.0, st.h * 0.84 - 60.0 - h, st.w / 2.0 + w_ / 2.0, st.h * 0.84 - 60.0)
}
fn vp() -> Ponto {
    pt(s().w / 2.0, s().h * 0.10)
}
fn timeline_rect() -> RectF {
    let st = s();
    rf(st.w - 84.0, st.h * 0.08, st.w - 20.0, st.h * 0.84 - 60.0)
}
/// 0 = agora (embaixo), os backups subindo
fn tick_pt(i: usize) -> Ponto {
    let t = timeline_rect();
    let n = s().snaps.len();
    let step = if n > 1 { 28.0f32.min((t.bottom - t.top - 20.0) / (n - 1) as f32) } else { 0.0 };
    pt((t.left + t.right) / 2.0, t.bottom - 10.0 - i as f32 * step)
}
fn arrow_rect(up: bool) -> RectF {
    let f = front_rect();
    let x = f.right + 30.0;
    if up {
        rf(x, f.bottom - 120.0, x + 56.0, f.bottom - 70.0)
    } else {
        rf(x, f.bottom - 62.0, x + 56.0, f.bottom - 12.0)
    }
}
fn btn_rect(k: usize) -> RectF {
    let (cx, y) = (s().w / 2.0, s().h - 44.0);
    if k == 0 {
        rf(cx - 280.0, y, cx - 180.0, y + 26.0)
    } else {
        rf(cx + 180.0, y, cx + 280.0, y + 26.0)
    }
}
unsafe fn grad(dc: &ID2D1DeviceContext, r: RectF, rad: f32, stops: &[(f32, Cor)]) {
    if let Some(lb) = linear(&dc.cast().unwrap(), stops, pt(0.0, r.top), pt(0.0, r.bottom)) {
        dc.FillRoundedRectangle(&rr(r, rad, rad), &lb);
    }
}
unsafe fn nebula(dc: &ID2D1DeviceContext, c: Ponto, rx: f32, ry: f32, cl: Cor) {
    if let Some(rb) = radial(&dc.cast().unwrap(), &[(0.0, cl), (1.0, Cor { a: 0.0, ..cl })], c, pt(0.0, 0.0), rx, ry) {
        dc.FillEllipse(&ell(c, rx, ry), &rb);
    }
}
unsafe fn txt(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, t: &str, f: &IDWriteTextFormat, r: RectF) {
    dc.DrawText(&w(t), f, &r, br, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
}
unsafe fn draw_window(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, sn: &Snap, r: RectF, front: bool) {
    let st = s();
    let f = fonts();
    br.SetColor(&col(0.0, 0.0, 0.0, 0.45));
    dc.FillRoundedRectangle(&rr(rf(r.left - 2.0, r.top + 2.0, r.right + 2.0, r.bottom + 8.0), 7.0, 7.0), br);
    br.SetColor(&col(1.0, 1.0, 1.0, 1.0));
    dc.FillRoundedRectangle(&rr(r, 5.0, 5.0), br);
    let fr = front_rect();
    let (ww, hh) = (fr.right - fr.left, fr.bottom - fr.top);
    let k = (r.right - r.left) / ww; // escala desta janela
    let mut old = mat::ident();
    dc.GetTransform(&mut old);
    dc.SetTransform(&mat::mul(&mat::mul(&mat::scale(k, k, 0.0, 0.0), &mat::trans(r.left, r.top)), &old));
    dc.PushAxisAlignedClip(&rf(0.0, 0.0, ww, hh), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    comum::leopard::metal(&dc.cast().unwrap(), rf(0.0, 0.0, ww, 22.0), front, false, true, 5.0);
    for i in 0..3 {
        // os três botões (cinza nas de trás)
        let c = pt(14.5 + i as f32 * 21.0, 11.0);
        br.SetColor(&if !front {
            col(0.75, 0.75, 0.76, 1.0)
        } else {
            [col(0.93, 0.33, 0.31, 1.0), col(0.97, 0.74, 0.25, 1.0), col(0.40, 0.76, 0.26, 1.0)][i]
        });
        dc.FillEllipse(&ell(c, 6.0, 6.0), br);
        br.SetColor(&col(0.0, 0.0, 0.0, 0.35));
        dc.DrawEllipse(&ell(c, 6.0, 6.0), br, 0.8, None);
    }
    let title = st.folder.rsplit('\\').next().unwrap_or("");
    br.SetColor(&col(0.0, 0.0, 0.0, 0.85));
    txt(dc, br, title, &f[0], rf(80.0, 0.0, ww - 80.0, 22.0));
    // cabeçalho da lista e as linhas (listras azul-claras do 10.5)
    grad(dc, rf(0.0, 22.0, ww, HEAD), 0.0, &[(0.0, col(1.0, 1.0, 1.0, 1.0)), (1.0, col(0.90, 0.90, 0.90, 1.0))]);
    br.SetColor(&col(0.62, 0.62, 0.62, 1.0));
    dc.DrawLine(pt(0.0, HEAD - 0.5), pt(ww, HEAD - 0.5), br, 1.0, None);
    br.SetColor(&col(0.0, 0.0, 0.0, 0.85));
    txt(dc, br, &tr("Nome"), &f[2], rf(30.0, 22.0, ww * 0.6, HEAD));
    txt(dc, br, &tr("Data de Modificação"), &f[2], rf(ww * 0.62, 22.0, ww - 10.0, HEAD));
    let rows = ((hh - HEAD) / ROW) as usize + 1;
    for i in 0..rows {
        let y = HEAD + i as f32 * ROW;
        let sel = front && st.row == Some(i) && i < sn.items.len();
        if sel {
            br.SetColor(&col(56.0 / 255.0, 117.0 / 255.0, 215.0 / 255.0, 1.0));
            dc.FillRectangle(&rf(0.0, y, ww, y + ROW), br);
        } else if i % 2 == 1 {
            br.SetColor(&col(237.0 / 255.0, 243.0 / 255.0, 254.0 / 255.0, 1.0));
            dc.FillRectangle(&rf(0.0, y, ww, y + ROW), br);
        }
        let Some(it) = sn.items.get(i) else { continue };
        // a pastinha azul ou a folha do documento, desenhadas (simples)
        if it.dir {
            br.SetColor(&col(0.45, 0.65, 0.90, 1.0));
            dc.FillRoundedRectangle(&rr(rf(10.0, y + 5.0, 24.0, y + 15.0), 1.5, 1.5), br);
            dc.FillRectangle(&rf(10.0, y + 3.5, 16.0, y + 6.0), br);
        } else {
            br.SetColor(&col(0.97, 0.97, 0.97, 1.0));
            dc.FillRectangle(&rf(12.0, y + 3.0, 22.0, y + 16.0), br);
            br.SetColor(&col(0.55, 0.55, 0.55, 1.0));
            dc.DrawRectangle(&rf(12.5, y + 3.5, 21.5, y + 15.5), br, 1.0, None);
        }
        br.SetColor(&if sel { col(1.0, 1.0, 1.0, 1.0) } else { col(0.0, 0.0, 0.0, 0.9) });
        txt(dc, br, &it.name, &f[1], rf(30.0, y, ww * 0.6, y + ROW));
        let d = if it.dir { "--".to_string() } else { date_text(it.mtime.max(1), true) };
        txt(dc, br, &d, &f[1], rf(ww * 0.62, y, ww - 10.0, y + ROW));
    }
    if sn.items.is_empty() && front {
        br.SetColor(&col(0.0, 0.0, 0.0, 0.5));
        txt(dc, br, &tr("Pasta vazia"), &f[3], rf(0.0, hh / 2.0 - 10.0, ww, hh / 2.0 + 10.0));
    }
    dc.PopAxisAlignedClip();
    dc.SetTransform(&old);
    br.SetColor(&col(0.0, 0.0, 0.0, 0.5));
    dc.DrawRoundedRectangle(&rr(rf(r.left + 0.5, r.top + 0.5, r.right - 0.5, r.bottom - 0.5), 5.0, 5.0), br, 1.0, None);
}
fn layer(dc: &ID2D1DeviceContext, op: f32) {
    let lp = D2D1_LAYER_PARAMETERS1 { contentBounds: rf(-1e7, -1e7, 1e7, 1e7), geometricMask: std::mem::ManuallyDrop::new(None), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, maskTransform: mat::ident(), opacity: op, opacityBrush: std::mem::ManuallyDrop::new(None), layerOptions: D2D1_LAYER_OPTIONS1_NONE };
    unsafe { dc.PushLayer(&lp, None) };
}
unsafe fn paint_on(dc: &ID2D1DeviceContext) {
    let st = s();
    let f = fonts();
    let Ok(br) = dc.CreateSolidColorBrush(&col(0.0, 0.0, 0.0, 1.0), None) else { return };
    let now = anim::now();
    let mut k = if st.foto { 1.0 } else { anim::ease(((now - st.at) / 450.0).clamp(0.0, 1.0) as f32) };
    if st.closing {
        k = 1.0 - k;
    }
    let (gw, gh) = (st.w, st.h);
    layer(dc, k);
    // o espaço: azul-escuro quase preto, nebulosas e as estrelas piscando devagar
    grad(dc, rf(0.0, 0.0, gw, gh), 0.0, &[(0.0, col(0.01, 0.02, 0.06, 1.0)), (1.0, col(0.04, 0.03, 0.10, 1.0))]);
    nebula(dc, pt(gw * 0.30, gh * 0.30), gw * 0.42, gh * 0.38, col(0.42, 0.22, 0.58, 0.40));
    nebula(dc, pt(gw * 0.72, gh * 0.22), gw * 0.36, gh * 0.30, col(0.18, 0.32, 0.70, 0.35));
    nebula(dc, pt(gw * 0.52, gh * 0.12), gw * 0.20, gh * 0.14, col(0.85, 0.80, 0.95, 0.30)); // o brilho no ponto de fuga
    let mut seed: u32 = 12345;
    let mut rnd = || {
        seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
        (seed >> 8) as f32 / 16777216.0
    };
    for _ in 0..520 {
        let (x, y, sz, ph) = (rnd() * gw, rnd() * gh, 0.5 + rnd() * 1.4, rnd() * 6.28);
        let a = 0.35 + 0.65 * (0.5 + 0.5 * ((now / 900.0) as f32 + ph).sin());
        br.SetColor(&col(0.9, 0.92, 1.0, a * (0.4 + 0.6 * rnd())));
        dc.FillEllipse(&ell(pt(x, y), sz, sz), &br);
    }
    // a pilha de janelas: a escolhida na frente, as mais antigas para trás, rumo ao ponto de fuga
    let (f0, v) = (front_rect(), vp());
    let c0 = pt((f0.left + f0.right) / 2.0, (f0.top + f0.bottom) / 2.0);
    let first = st.pos.floor().max(0.0) as usize;
    let last = (st.snaps.len() - 1).min(first + 9);
    for i in (first..=last).rev() {
        let d = i as f32 - st.pos;
        if d < -0.95 {
            continue;
        }
        let mut sz = 0.84f32.powf(d) * (0.85 + 0.15 * k);
        let mut c = pt(v.x + (c0.x - v.x) * 0.80f32.powf(d), v.y + (c0.y - v.y) * 0.80f32.powf(d));
        if d < 0.0 {
            // saindo para a frente (indo para o futuro)
            sz = 1.0 + (-d) * 0.6;
            c.y = c0.y + (-d) * gh * 0.5;
        }
        let (ww, hh) = ((f0.right - f0.left) * sz, (f0.bottom - f0.top) * sz);
        let a = if d < 0.0 { 1.0 + d } else { (1.0 - d * 0.10).clamp(0.0, 1.0) };
        layer(dc, a);
        draw_window(dc, &br, &st.snaps[i], rf(c.x - ww / 2.0, c.y - hh / 2.0, c.x + ww / 2.0, c.y + hh / 2.0), d.abs() < 0.5);
        dc.PopLayer();
    }
    // a linha do tempo na direita
    for i in 0..st.snaps.len() {
        let p = tick_pt(i);
        let (on, hv) = (i == st.sel, st.hover_tick == Some(i));
        br.SetColor(&col(1.0, 1.0, 1.0, if on { 1.0 } else if hv { 0.85 } else { 0.45 }));
        let hw = if on { 22.0 } else if hv { 18.0 } else { 12.0 };
        dc.FillRectangle(&rf(p.x - hw / 2.0, p.y - 1.5, p.x + hw / 2.0, p.y + 1.5), &br);
        if on || hv || i == 0 {
            br.SetColor(&col(1.0, 1.0, 1.0, if on { 1.0 } else { 0.8 }));
            txt(dc, &br, &date_text(st.snaps[i].t, false), &f[4], rf(p.x - 200.0, p.y - 9.0, p.x - 16.0, p.y + 9.0));
        }
    }
    // as setas (para trás = mais antigo; para a frente = mais novo)
    for up in [true, false] {
        let r = arrow_rect(up);
        let en = if up { st.sel + 1 < st.snaps.len() } else { st.sel > 0 };
        let a = if en { 0.95 } else { 0.4 };
        grad(dc, r, 8.0, &[(0.0, col(0.55, 0.55, 0.58, a)), (1.0, col(0.20, 0.20, 0.22, a))]);
        br.SetColor(&col(1.0, 1.0, 1.0, if en { 0.95 } else { 0.35 }));
        let (cx, cy) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
        let s_ = if up { 1.0 } else { -1.0 };
        dc.DrawLine(pt(cx - 12.0, cy + 6.0 * s_), pt(cx, cy - 6.0 * s_), &br, 4.0, None);
        dc.DrawLine(pt(cx, cy - 6.0 * s_), pt(cx + 12.0, cy + 6.0 * s_), &br, 4.0, None);
    }
    // a barra de baixo: Cancelar, a data da janela da frente e Restaurar
    grad(dc, rf(0.0, gh - 60.0, gw, gh), 0.0, &[(0.0, col(0.15, 0.15, 0.17, 0.85)), (1.0, col(0.05, 0.05, 0.06, 0.95))]);
    br.SetColor(&col(1.0, 1.0, 1.0, 0.18));
    dc.DrawLine(pt(0.0, gh - 59.5), pt(gw, gh - 59.5), &br, 1.0, None);
    let dt = st.snaps.get(st.sel).map(|x| date_text(x.t, true)).unwrap_or_default();
    br.SetColor(&col(1.0, 1.0, 1.0, 0.95));
    txt(dc, &br, &dt, &f[5], rf(gw / 2.0 - 170.0, gh - 47.0, gw / 2.0 + 170.0, gh - 17.0));
    let can_restore = can_restore();
    for b in 0..2 {
        let r = btn_rect(b);
        let en = b == 0 || can_restore;
        let a = if en { 1.0 } else { 0.5 };
        let rad = (r.bottom - r.top) / 2.0;
        grad(dc, r, rad, &[(0.0, col(1.0, 1.0, 1.0, a)), (0.5, col(0.93, 0.93, 0.93, a)), (0.5, col(0.85, 0.85, 0.85, a)), (1.0, col(0.97, 0.97, 0.97, a))]);
        br.SetColor(&col(0.0, 0.0, 0.0, 0.5));
        dc.DrawRoundedRectangle(&rr(r, rad, rad), &br, 1.0, None);
        br.SetColor(&col(0.0, 0.0, 0.0, if en { 0.9 } else { 0.4 }));
        txt(dc, &br, &tr(if b == 0 { "Cancelar" } else { "Restaurar" }), &f[6], r);
    }
    if !st.msg.is_empty() {
        br.SetColor(&col(1.0, 1.0, 1.0, 0.85));
        txt(dc, &br, &st.msg, &f[7], rf(0.0, f0.top - 40.0, gw, f0.top - 14.0));
    }
    dc.PopLayer();
}
fn can_restore() -> bool {
    let st = s();
    st.sel > 0 && st.row.and_then(|r| st.snaps[st.sel].items.get(r)).is_some_and(|i| !i.dir)
}
fn paint() {
    let st = s();
    if !st.open {
        return;
    }
    let k = sc();
    let Some(dc) = ui::gpu_begin(&mut st.s, (st.w * k).round() as i32, (st.h * k).round() as i32, k) else { return };
    unsafe { paint_on(&dc) };
    ui::gpu_end(&mut st.s);
}
fn hide_now() {
    let st = s();
    ui::frame_clock(st.wnd, WM_TM_FRAME, false);
    unsafe {
        let _ = ShowWindow(st.wnd, SW_HIDE);
    }
    st.open = false;
    st.closing = false;
    st.snaps.clear();
}
fn close() {
    let st = s();
    if !st.open || st.closing {
        return;
    }
    st.closing = true;
    st.at = anim::now();
}
fn go(to: i64) {
    let st = s();
    let to = to.clamp(0, st.snaps.len() as i64 - 1) as usize;
    if to != st.sel {
        st.sel = to;
        st.row = None;
    }
}
fn restore() {
    let st = s();
    if !can_restore() {
        return;
    }
    let it = st.snaps[st.sel].items[st.row.unwrap()].clone();
    if it.src.is_empty() {
        return;
    }
    let mut dst = format!("{}\\{}", st.folder, it.name);
    if std::path::Path::new(&dst).exists() {
        // mantém as duas: a restaurada ganha " (restaurado)"
        let (base, ext) = match it.name.rfind('.') {
            Some(d) => (&it.name[..d], &it.name[d..]),
            None => (it.name.as_str(), ""),
        };
        let rest = tr("restaurado");
        dst = format!("{}\\{base} ({rest}){ext}", st.folder);
        let mut n = 2;
        while std::path::Path::new(&dst).exists() && n < 100 {
            dst = format!("{}\\{base} ({rest} {n}){ext}", st.folder);
            n += 1;
        }
    }
    let ok = unsafe { CopyFileW(pc(&wz(&it.src)), pc(&wz(&dst)), true).is_ok() };
    log!("time machine: restaurar {} -> {dst}: {}", it.src, if ok { "ok" } else { "falhou" });
    close();
}
fn tick_at(x: f32, y: f32) -> Option<usize> {
    (0..s().snaps.len()).rev().find(|&i| {
        let t = tick_pt(i);
        (x - t.x).abs() < 30.0 && (y - t.y).abs() < 8.0
    })
}
unsafe extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    let st = s();
    let k = sc();
    let (x, y) = (get_x_lparam(l) as f32 / k, get_y_lparam(l) as f32 / k);
    match m {
        WM_TM_FRAME => {
            ui::frame_ack(h, WM_TM_FRAME);
            if st.open {
                let now = anim::now();
                let dt = (now - st.last_tick).min(100.0);
                st.last_tick = now;
                let diff = st.sel as f32 - st.pos;
                st.pos += diff * (1.0 - (-(dt as f32) / 110.0).exp());
                if (st.sel as f32 - st.pos).abs() < 0.002 {
                    st.pos = st.sel as f32;
                }
                paint();
                if st.closing && now - st.at > 470.0 {
                    hide_now();
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            if in_rect(&btn_rect(0), x, y) {
                close();
            } else if in_rect(&btn_rect(1), x, y) {
                restore();
            } else if in_rect(&arrow_rect(true), x, y) {
                go(st.sel as i64 + 1);
            } else if in_rect(&arrow_rect(false), x, y) {
                go(st.sel as i64 - 1);
            } else if let Some(i) = tick_at(x, y) {
                go(i as i64);
            } else {
                let f = front_rect();
                if in_rect(&f, x, y) && y > f.top + HEAD {
                    let r = ((y - f.top - HEAD) / ROW) as usize;
                    st.row = if r < st.snaps[st.sel].items.len() { Some(r) } else { None };
                }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            st.hover_tick = tick_at(x, y);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let d = ((w_.0 >> 16) as u16 as i16) as i64;
            go(st.sel as i64 + if d > 0 { 1 } else { -1 });
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = VIRTUAL_KEY(w_.0 as u16);
            if vk == VK_ESCAPE {
                close();
            } else if vk == VK_UP {
                go(st.sel as i64 + 1);
            } else if vk == VK_DOWN {
                go(st.sel as i64 - 1);
            } else if vk == VK_RETURN {
                restore();
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            close();
            LRESULT(0)
        }
        _ => DefWindowProcW(h, m, w_, l),
    }
}
pub fn create(hi: HINSTANCE) -> bool {
    let st = s();
    unsafe {
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hi, lpszClassName: w!("ShellTimeMachine"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() });
        st.wnd = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP, w!("ShellTimeMachine"), w!("Time Machine"), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
    }
    if st.wnd.0.is_null() {
        return false;
    }
    apps::ours().push(st.wnd);
    st.s.hwnd = st.wnd;
    true
}
pub fn is_open() -> bool {
    s().open && !s().closing
}
pub fn enter() {
    let st = s();
    if st.wnd.0.is_null() && !create(shell::inst()) {
        return;
    }
    if st.open {
        if !st.closing {
            close();
        }
        return;
    }
    load();
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let _ = GetMonitorInfoW(MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY), &mut mi);
    }
    let r = mi.rcMonitor;
    unsafe {
        let _ = SetWindowPos(st.wnd, HWND_TOPMOST, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOACTIVATE);
    }
    let k = sc();
    st.w = (r.right - r.left) as f32 / k;
    st.h = (r.bottom - r.top) as f32 / k;
    st.open = true;
    st.closing = false;
    st.sel = 0;
    st.pos = 0.0;
    st.row = None;
    st.hover_tick = None;
    st.at = anim::now();
    st.last_tick = st.at;
    paint();
    unsafe {
        let _ = ShowWindow(st.wnd, SW_SHOW);
        let fg = GetForegroundWindow();
        let ft = if fg.0.is_null() { 0 } else { GetWindowThreadProcessId(fg, None) };
        let me = GetCurrentThreadId();
        let att = ft != 0 && ft != me && AttachThreadInput(me, ft, true).as_bool();
        let _ = SetForegroundWindow(st.wnd);
        let _ = SetFocus(st.wnd);
        if att {
            let _ = AttachThreadInput(me, ft, false);
        }
    }
    ui::frame_clock(st.wnd, WM_TM_FRAME, true);
    log!("time machine: {} versões de {} (backup: {})", st.snaps.len(), st.folder, if st.root.is_empty() { "nenhum" } else { &st.root });
}
/// modo foto: a viagem no tempo aberta (lê a pasta Documentos e os backups; nada muda)
pub fn foto(tela_w: f32, tela_h: f32) {
    let st = s();
    st.foto = true;
    load();
    st.w = tela_w;
    st.h = tela_h;
    st.open = true;
    st.s.foto_pos = (0.0, 0.0);
    paint();
}
