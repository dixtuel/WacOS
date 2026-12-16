//! Tempo de Uso (Tela do Tempo de Tela) nos Ajustes: o resumo do uso medido pelo Shell
//! (`%APPDATA%\Shell\TempoDeTela`), com gráfico, detalhe por app, limites, exclusões e os dados.
//!
//! Os textos passados às linhas do modelo já vão traduzidos (tr) na montagem: alguns temas do
//! Ajustes desenham o rótulo do grupo e das opções sem passar pelo tr de novo.
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicI32, Ordering};

use comum::tempodetela as tt;
use comum::windows::core::Interface;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::Imaging::*;
use comum::windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
use comum::windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use comum::windows::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON};
use comum::windows::Win32::UI::WindowsAndMessaging::DestroyIcon;
use comum::*;

use crate::modelo::*;
use crate::paginas::*;
use crate::{bitmap_from_file_sync, push, rebuild, text};

/// 0 = 7 dias, 1 = 30 dias (a página é refeita a cada troca)
static PERIODO: AtomicI32 = AtomicI32::new(0);
/// dia escolhido no gráfico (-1 = o mais recente)
static DIA_SEL: AtomicI32 = AtomicI32::new(-1);
fn n_dias() -> i64 {
    match PERIODO.load(Ordering::Relaxed) {
        1 => 30,
        _ => 7,
    }
}

// ---------------------------------------------------------------------------
// ícones dos apps (os mesmos do Dock)

/// nome sem espaços/acentos/pontuação, em minúsculas, para casar o .exe com o PNG do ícone
fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect()
}

/// todos os ícones dos temas (nome normalizado -> caminho do PNG), procurando em todos os
/// lugares onde o WacOS pode estar (o exe pode rodar de target\release, da instalação, etc.)
fn icones() -> HashMap<String, String> {
    let mut bases = vec![install_dir().join("icones")];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(d) = exe.parent() {
            bases.push(d.join("icones"));
            if let Some(p) = d.parent() {
                bases.push(p.join("icones"));
            }
        }
    }
    if let Some(la) = std::env::var_os("LOCALAPPDATA") {
        let p = std::path::PathBuf::from(la).join("Programs");
        bases.push(p.join("WacOS").join("icones"));
        bases.push(p.join("WacOS-Rust").join("icones"));
    }
    let mut m = HashMap::new();
    for base in bases {
        for tema in ["sequoia", "tahoe", "goldengate", "extra", "leopard"] {
            let Ok(rd) = std::fs::read_dir(base.join(tema)) else { continue };
            for e in rd.flatten() {
                let p = e.path();
                if p.extension().and_then(|x| x.to_str()) != Some("png") {
                    continue;
                }
                let k = norm(p.file_stem().and_then(|x| x.to_str()).unwrap_or(""));
                m.entry(k).or_insert_with(|| p.to_string_lossy().into_owned());
            }
        }
    }
    m
}

/// o ícone do app (o mesmo do Dock): WacOSNotes.exe -> Notes.png, brave.exe -> Brave.png
fn icone_de(path: &str, todos: &HashMap<String, String>) -> Option<ID2D1Bitmap> {
    let exe = path.rsplit('\\').next().unwrap_or(path).to_lowercase();
    let stem = exe.strip_suffix(".exe").unwrap_or(&exe);
    let cand = norm(stem.strip_prefix("wacos").unwrap_or(stem));
    let stem = norm(stem);
    let p = todos
        .get(&cand)
        .or_else(|| todos.get(&stem))
        .or_else(|| todos.iter().find(|(k, _)| k.starts_with(&cand)).map(|(_, v)| v))?;
    bitmap_from_file_sync(p, 40)
}

/// o ícone do próprio .exe (para os apps sem PNG no pacote de temas): HICON do Windows -> bitmap do Direct2D
fn icone_exe(rt: &ID2D1RenderTarget, path: &str) -> Option<ID2D1Bitmap> {
    thread_local! {
        // os bitmaps são do alvo do Direct2D: a cache é refeita quando o alvo muda
        static ICONES: RefCell<(usize, HashMap<String, Option<ID2D1Bitmap>>)> = RefCell::new((0, HashMap::new()));
    }
    ICONES.with(|c| {
        let alvo = rt.as_raw() as usize;
        let mut c = c.borrow_mut();
        if c.0 != alvo {
            *c = (alvo, HashMap::new());
        }
        if let Some(b) = c.1.get(path) {
            return b.clone();
        }
        let b = criar_icone_exe(rt, path);
        c.1.insert(path.to_string(), b.clone());
        b
    })
}

fn criar_icone_exe(rt: &ID2D1RenderTarget, path: &str) -> Option<ID2D1Bitmap> {
    unsafe {
        let p = wz(path);
        let mut fi = SHFILEINFOW::default();
        if SHGetFileInfoW(pc(&p), FILE_FLAGS_AND_ATTRIBUTES(0), Some(&mut fi), std::mem::size_of::<SHFILEINFOW>() as u32, SHGFI_ICON | SHGFI_LARGEICON) == 0 || fi.hIcon.0.is_null() {
            return None;
        }
        let r = (|| {
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
            let wb = wic.CreateBitmapFromHICON(fi.hIcon).ok()?;
            let cv = wic.CreateFormatConverter().ok()?;
            cv.Initialize(&wb, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
            rt.CreateBitmapFromWicBitmap(&cv, None).ok()
        })();
        let _ = DestroyIcon(fi.hIcon);
        r
    }
}

// ---------------------------------------------------------------------------
// dados

struct Resumo {
    dias: Vec<(u64, u32, u32, u64, u64)>, // (dia da semana, dia, mês, segundos ativos, segundos inativos)
    por_dia: Vec<HashMap<String, u64>>,
    total: u64,
}

fn resumo(n: i64) -> Resumo {
    let agora = app2d::now_min();
    let mut r = Resumo { dias: Vec::new(), por_dia: Vec::new(), total: 0 };
    for i in (0..n).rev() {
        let st = app2d::local_days(agora, -i);
        let m = tt::ler_dia(&tt::dia(&st));
        let oci = *m.get(tt::OCIOSO).unwrap_or(&0);
        let ativo: u64 = m.iter().filter(|(k, _)| k.as_str() != tt::OCIOSO).map(|(_, v)| *v).sum();
        r.dias.push((st.wDayOfWeek as u64, st.wDay as u32, st.wMonth as u32, ativo, oci));
        r.por_dia.push(m);
        r.total += ativo;
    }
    r
}

/// "JJ/MM" de um dia do período (para o detalhe)
fn data_curta(i: i64) -> String {
    let st = app2d::local_days(app2d::now_min(), -i);
    format!("{:02}/{:02}", st.wDay, st.wMonth)
}

// ---------------------------------------------------------------------------
// desenho

fn seletor() -> Row {
    let r = custom(36.0, |c, rr| unsafe {
        let opts = [tr("7 dias"), tr("30 dias")];
        let sel = PERIODO.load(Ordering::Relaxed) as usize;
        let w_ = (rr.right - rr.left) / 2.0;
        for (i, o) in opts.iter().enumerate() {
            let b = rf(rr.left + w_ * i as f32 + 3.0, rr.top + 3.0, rr.left + w_ * (i + 1) as f32 - 3.0, rr.bottom - 3.0);
            fill_rr(c, b, 7.0, if i == sel { c.control } else { c.group });
            text(c, o, rf(b.left, b.top, b.right, b.bottom), &c.center, if i == sel { c.text } else { c.text2 });
        }
    });
    on_click_at(r, |p, rr| {
        let w_ = (rr.right - rr.left) / 2.0;
        let i = ((p.x - rr.left) / w_).floor().clamp(0.0, 1.0) as i32;
        if i != PERIODO.load(Ordering::Relaxed) {
            PERIODO.store(i, Ordering::Relaxed);
            DIA_SEL.store(-1, Ordering::Relaxed);
            rebuild();
        }
    })
}

fn grafico(dias: Vec<(u64, u32, u32, u64, u64)>, n: i64, sel: usize) -> Row {
    custom(150.0, move |c, rr| unsafe {
        let max = dias.iter().map(|d| d.3 + d.4).max().unwrap_or(0).max(1800);
        let base = rr.bottom - 24.0;
        let topo = rr.top + 16.0;
        let slot = (rr.right - rr.left) / n as f32;
        for (i, (wd, dia, mes, ativo, oci)) in dias.iter().enumerate() {
            let bw = if n == 1 { 48.0 } else { (slot - 8.0).max(2.0) };
            let bx = rr.left + slot * i as f32 + (slot - bw) / 2.0;
            let h = ((*ativo + *oci) as f32 / max as f32) * (base - topo);
            let ha = if *ativo + *oci > 0 { (h * *ativo as f32 / (*ativo + *oci) as f32).max(1.0) } else { 0.0 };
            let cor = if i == sel { c.accent } else { col(c.accent.r, c.accent.g, c.accent.b, 0.3) };
            fill_rr(c, rf(bx, base - 2.0, bx + bw, base), 2.0, c.line);
            if *ativo > 0 {
                fill_rr(c, rf(bx, base - ha, bx + bw, base), 3.0, cor);
            }
            if *oci > 0 {
                fill_rr(c, rf(bx, base - h, bx + bw, base - ha), 3.0, c.text3);
            }
            if n <= 7 {
                text(c, &tt::dur(*ativo), rf(bx - 10.0, base - h - 15.0, bx + bw + 10.0, base - h - 1.0), &c.note_center, c.text2);
                text(c, &app2d::weekday_short(*wd as i32), rf(bx - 10.0, base + 3.0, bx + bw, base + 18.0), &c.note_center, if i == sel { c.text } else { c.text2 });
            } else if i % 5 == 0 || i as i64 == n - 1 {
                text(c, &format!("{dia:02}/{mes:02}"), rf(bx - 14.0, base + 3.0, bx + bw + 14.0, base + 18.0), &c.note_center, if i == sel { c.text } else { c.text2 });
            }
        }
    })
}

fn linha_app(path: String, seg: u64, maxapp: u64, todos: Rc<HashMap<String, String>>) -> Row {
    let nome = tt::nome_app(&path);
    let titulo = nome.clone();
    let (p_ic, t_ic) = (path.clone(), todos.clone());
    let r = custom(30.0, move |c, rr| unsafe {
        // o ícone só pode ser criado quando o alvo do Ajustes já existe (durante o desenho)
        if let Some(i) = icone_de(&p_ic, &t_ic).or_else(|| icone_exe(&c.rt, &p_ic)) {
            c.rt.DrawBitmap(&i, Some(&rf(rr.left + 8.0, rr.top + 5.0, rr.left + 28.0, rr.top + 25.0)), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
        } else {
            // sem PNG no pacote: um quadradinho com a inicial (sempre aparece alguma coisa)
            fill_rr(c, rf(rr.left + 8.0, rr.top + 5.0, rr.left + 28.0, rr.top + 25.0), 5.0, c.accent);
            let ini: String = nome.chars().next().map(|x| x.to_uppercase().to_string()).unwrap_or_default();
            text(c, &ini, rf(rr.left + 8.0, rr.top + 5.0, rr.left + 28.0, rr.top + 25.0), &c.center, col(1.0, 1.0, 1.0, 1.0));
        }
        text(c, &nome, rf(rr.left + 34.0, rr.top, rr.left + 34.0 + (rr.right - rr.left) * 0.35, rr.bottom), &c.body, c.text);
        // largura adaptada à janela: nome, barra e duração nunca se sobrepõem
        let w_ = rr.right - rr.left;
        let nome_w = (w_ * 0.35).clamp(80.0, 210.0);
        let dur_w = 74.0;
        let bx = rr.left + 34.0 + nome_w + 8.0;
        let bw = (rr.right - 28.0 - dur_w - 8.0 - bx).max(10.0);
        fill_rr(c, rf(bx, rr.top + 11.0, bx + bw, rr.top + 19.0), 4.0, c.control);
        fill_rr(c, rf(bx, rr.top + 11.0, bx + bw * (seg as f32 / maxapp as f32), rr.top + 19.0), 4.0, c.accent);
        text(c, &tt::dur(seg), rf(rr.right - 28.0 - dur_w, rr.top, rr.right - 28.0, rr.bottom), &c.note, c.text2);
        // a seta: a linha abre a página do app (excluir, detalhe por dia)
        text(c, &g1(0xE76C), rf(rr.right - 26.0, rr.top, rr.right - 6.0, rr.bottom), &c.glyph_small, c.text3);
    });
    let p2 = path.clone();
    let b: Builder = Rc::new(move || pagina_app(p2.clone(), titulo.clone(), todos.clone()));
    on_click_at(r, move |_, _| push(&tt::nome_app(&path), b.clone()))
}

fn linha_ocioso(seg: u64) -> Row {
    custom(30.0, move |c, rr| {
        text(c, &tr("Inatividade"), rf(rr.left + 34.0, rr.top, rr.left + 214.0, rr.bottom), &c.body, c.text2);
        text(c, &tt::dur(seg), rf(rr.right - 100.0, rr.top, rr.right - 10.0, rr.bottom), &c.note, c.text2);
    })
}

fn pagina_app(exe: String, nome: String, todos: Rc<HashMap<String, String>>) -> Page {
    let mut p = Page::default();
    let agora = app2d::now_min();
    let mut dias: Vec<(u32, u32, u64)> = Vec::new(); // (dia, mês, segundos)
    let mut total = 0u64;
    for i in (0..30).rev() {
        let st = app2d::local_days(agora, -i);
        let m = tt::ler_dia(&tt::dia(&st));
        let seg = *m.get(&exe).unwrap_or(&0);
        total += seg;
        dias.push((st.wDay as u32, st.wMonth as u32, seg));
    }
    let desc = format!("{} · {}", tr("30 dias"), tt::dur(total));
    let (e_h, t_h, n_h, d_h) = (exe.clone(), todos.clone(), nome.clone(), desc.clone());
    p.groups.push(plain(custom(112.0, move |c, rr| unsafe {
        let cx = (rr.left + rr.right) / 2.0;
        if let Some(i) = icone_de(&e_h, &t_h).or_else(|| icone_exe(&c.rt, &e_h)) {
            let _ = c.rt.DrawBitmap(&i, Some(&rf(cx - 24.0, rr.top + 14.0, cx + 24.0, rr.top + 62.0)), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
        }
        text(c, &n_h, rf(rr.left + 10.0, rr.top + 66.0, rr.right - 10.0, rr.top + 86.0), &c.center, c.text);
        text(c, &d_h, rf(rr.left + 40.0, rr.top + 87.0, rr.right - 40.0, rr.bottom), &c.note_center, c.text2);
    })));
    let e1 = exe.clone();
    let e2 = exe.clone();
    p.groups.push(plain(toggle(&tr("Não seguir %1").replace("%1", &nome), move || tt::excluido(&e1), move |v| tt::set_excluido(&e2, v), &tr("Deixa de ser medido"))));
    // o limite só desta app
    let lim = tt::limite_app(&exe);
    let idx = LIMITES.iter().position(|x| *x == lim).unwrap_or(0) as i32;
    let e3 = exe.clone();
    p.groups.push(g(vec![popup_v(&tr("Limite diário"), limite_opcoes(), move || idx, move |i| tt::set_limite_app(&e3, LIMITES[i as usize]))], &tr("Limites"), ""));

    let dias2 = dias.clone();
    p.groups.push(g(
        vec![custom(150.0, move |c, rr| unsafe {
            let max = dias2.iter().map(|d| d.2).max().unwrap_or(0).max(1800);
            let base = rr.bottom - 24.0;
            let topo = rr.top + 16.0;
            let slot = (rr.right - rr.left) / 30.0;
            for (i, (dia, mes, seg)) in dias2.iter().enumerate() {
                let bw = (slot - 2.0).max(2.0);
                let bx = rr.left + slot * i as f32 + (slot - bw) / 2.0;
                let h = ((*seg as f32 / max as f32) * (base - topo)).max(if *seg > 0 { 2.0 } else { 0.0 });
                fill_rr(c, rf(bx, base - 2.0, bx + bw, base), 1.0, c.line);
                if *seg > 0 {
                    fill_rr(c, rf(bx, base - h, bx + bw, base), 1.5, c.accent);
                }
                if i % 5 == 0 || i == 29 {
                    text(c, &format!("{dia:02}/{mes:02}"), rf(bx - 14.0, base + 3.0, bx + bw + 14.0, base + 18.0), &c.note_center, c.text2);
                }
            }
        })],
        &tr("Últimos 30 dias"),
        "",
    ));

    let mut linhas = Vec::new();
    let maxdia = dias.iter().map(|x| x.2).max().unwrap_or(1).max(1);
    for i in 0..30 {
        let seg = dias[(29 - i) as usize].2;
        if seg == 0 {
            continue;
        }
        let d = data_curta(i as i64);
        linhas.push(custom(28.0, move |c, rr| unsafe {
            text(c, &d, rf(rr.left + 10.0, rr.top, rr.left + 120.0, rr.bottom), &c.body, c.text);
            text(c, &tt::dur(seg), rf(rr.left + 130.0, rr.top, rr.left + 260.0, rr.bottom), &c.body, c.text2);
            let bw = (rr.right - rr.left - 300.0).max(40.0);
            fill_rr(c, rf(rr.left + 280.0, rr.top + 10.0, rr.left + 280.0 + bw, rr.top + 18.0), 4.0, c.control);
            fill_rr(c, rf(rr.left + 280.0, rr.top + 10.0, rr.left + 280.0 + bw * (seg as f32 / maxdia as f32), rr.top + 18.0), 4.0, c.accent);
        }));
    }
    if linhas.is_empty() {
        linhas.push(note(&tr("Nenhum uso registrado deste app.")));
    }
    p.groups.push(g0(linhas));
    p
}

fn limite_opcoes() -> Vec<String> {
    vec![tr("Desativado"), "30 min".into(), tr("1 hora"), tr("2 horas"), tr("4 horas"), tr("6 horas"), tr("8 horas")]
}

// ---------------------------------------------------------------------------
// limites

const LIMITES: [u64; 7] = [0, 30, 60, 120, 240, 360, 480];

fn horas() -> Vec<String> {
    let mut v = vec![tr("Desativado")];
    for h in 0..24 {
        v.push(format!("{h:02}:00"));
    }
    v
}

fn idx_hora(s: &str) -> i32 {
    tt::hora_min(s).map(|m| (m / 60) as i32 + 1).unwrap_or(0)
}

fn set_hora(i: i32, inicio: bool) {
    let (mut ini, mut fim) = tt::descanso_txt();
    let v = if i <= 0 { String::new() } else { format!("{:02}:00", i - 1) };
    if inicio {
        ini = v;
        if !ini.is_empty() && fim.is_empty() {
            fim = "07:00".into();
        }
    } else {
        fim = v;
        if !fim.is_empty() && ini.is_empty() {
            ini = "22:00".into();
        }
    }
    tt::set_descanso(&ini, &fim);
}

// ---------------------------------------------------------------------------
// página

pub fn pagina() -> Page {
    let mut p = Page::default();
    let ativo = tt::ativo();
    p.groups.push(plain(toggle(&tr("Tempo de Tela"), tt::ativo, tt::set_ativo, &tr("Mede o uso dos apps em segundo plano"))));

    if !ativo {
        p.groups.push(plain(note(&tr("O Tempo de Tela está desativado."))));
    } else {
        let n = n_dias();
        let r = resumo(n);
        let sel = {
            let s = DIA_SEL.load(Ordering::Relaxed);
            if s < 0 || s >= n as i32 { (n - 1) as usize } else { s as usize }
        };
        let total_dia = r.dias[sel].3;
        let ocioso_dia = r.dias[sel].4;
        let mut apps_dia: Vec<(String, u64)> = r.por_dia[sel].iter().filter(|(k, _)| k.as_str() != tt::OCIOSO).map(|(k, v)| (k.clone(), *v)).collect();
        apps_dia.sort_by(|a, b| b.1.cmp(&a.1));
        let dias_com_dados = r.dias.iter().filter(|d| d.3 + d.4 > 0).count() as u64;
        let media = if dias_com_dados > 0 { r.total / dias_com_dados } else { 0 };
        let desc = format!("{:02}/{:02} · {}{}", r.dias[sel].1, r.dias[sel].2, tt::dur(total_dia), if n > 1 { format!("  ·  {} {}", tr("Média"), tt::dur(media)) } else { String::new() });
        p.groups.push(plain(hero(0xE916, C_INDIGO, &tr("Tempo de Uso"), &desc)));
        p.groups.push(plain(seletor()));
        p.groups.push(g(vec![on_click_at(grafico(r.dias.clone(), n, sel), move |p, rr| {
            let nn = n_dias() as f32;
            let i = ((p.x - rr.left) / ((rr.right - rr.left) / nn)).floor().clamp(0.0, nn - 1.0) as i32;
            DIA_SEL.store(i, Ordering::Relaxed);
            rebuild();
        })], &tr("Últimos dias"), ""));

        let todos = Rc::new(icones());
        let maxapp = apps_dia.first().map(|x| x.1).unwrap_or(1).max(60);
        let mut linhas = Vec::new();
        for (path, seg) in apps_dia.iter().take(8) {
            linhas.push(linha_app(path.clone(), *seg, maxapp, todos.clone()));
        }
        if ocioso_dia > 0 {
            linhas.push(linha_ocioso(ocioso_dia));
        }
        if linhas.is_empty() {
            linhas.push(note(&tr("Nenhum app medido ainda. O Shell mede o uso em segundo plano enquanto o Tempo de Tela está ligado.")));
        }
        p.groups.push(g(linhas, &tr("Apps mais usados"), ""));

        // dados
        p.groups.push(g(
            vec![
                button(&tr("Exportar dados"), &tr("Exportar…"), || {
                    if let Some(f) = app2d::pick_file(true, &[("Texto", "*.txt")], Some("txt"), Some("tempo-de-tela.txt")) {
                        let _ = tt::exportar(std::path::Path::new(&f));
                    }
                }, &tr("Um .txt com o uso de cada dia")),
                button(&tr("Apagar histórico"), &tr("Apagar…"), || {
                    tt::apagar_historico();
                    rebuild();
                }, &tr("Remove todos os dias medidos")),
            ],
            &tr("Dados"),
            "",
        ));

        // a página se refaz sozinha quando o Shell grava algo novo
        let sig = assinatura();
        p.refresh_when_idle = Some(Rc::new(move || assinatura() != sig));
    }

    // limites
    let lim = tt::limite_min();
    let idx = LIMITES.iter().position(|x| *x == lim).unwrap_or(0) as i32;
    let opts = horas();
    let (o1, o2) = (opts.clone(), opts.clone());
    p.groups.push(g(
        vec![
            popup_v(&tr("Limite diário"), limite_opcoes(), move || idx, |i| tt::set_limite_min(LIMITES[i as usize])),
            popup_v(&tr("Lembrete de pausa"), vec![tr("Desativado"), tr("1 hora"), tr("2 horas")], move || match tt::pausa_min() { 60 => 1, 120 => 2, _ => 0 }, |i| tt::set_pausa_min([0, 60, 120][i as usize])),
            popup_v(&tr("Tempo de Descanso: início"), o1, move || idx_hora(&tt::descanso_txt().0), |i| set_hora(i, true)),
            popup_v(&tr("Tempo de Descanso: fim"), o2, move || idx_hora(&tt::descanso_txt().1), |i| set_hora(i, false)),
        ],
        &tr("Limites"),
        "",
    ));

    // os links da Microsoft
    p.groups.push(g0(vec![
        uri(&tr("Família e Limites"), "ms-settings:family-group", 0xE716, C_INDIGO),
        uri(&tr("Histórico de Atividades"), "ms-settings:privacy-activityhistory", 0xE81C, C_GRAY),
    ]));
    p
}

/// tamanho + data dos arquivos: a página se refaz sozinha quando o Shell grava algo novo
fn assinatura() -> u128 {
    let mut s = 0u128;
    if let Ok(rd) = std::fs::read_dir(tt::dir()) {
        for e in rd.flatten() {
            if let Ok(m) = e.metadata() {
                let t = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
                s = s.wrapping_add(m.len() as u128 * 31 + t as u128);
            }
        }
    }
    s
}
