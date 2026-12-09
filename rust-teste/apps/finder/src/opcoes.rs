//! main.cpp (Opções de Visualização, Ctrl+J): o painel com as opções da visão atual, salvas em
//! %APPDATA%\Arquivos\opcoes.txt ("chave=valor"), e o que muda a visão (tamanho dos ícones, ordem, grupos, visão).
#![allow(dead_code)]

use comum::ctxmenu::Item;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::SetCapture;
use comum::windows::Win32::UI::Shell::FOLDERID_RoamingAppData;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::base::*;
use crate::desenho::*;
use crate::estado::*;
use crate::pasta::*;

pub const OPT_CLOSE: i32 = 1;
pub const OPT_GROUP: i32 = 2;
pub const OPT_SORT: i32 = 3;
pub const OPT_ICON_SLIDER: i32 = 4;
pub const OPT_TEXT_SIZE: i32 = 5;
pub const OPT_THUMBS: i32 = 6;
pub const OPT_LIST_SMALL: i32 = 7;
pub const OPT_LIST_LARGE: i32 = 8;
pub const OPT_COL_SIZE: i32 = 9;
pub const OPT_COL_KIND: i32 = 10;
pub const OPT_COL_DATE: i32 = 11;
pub const OPT_COL_CREATED: i32 = 12;
pub const OPT_REL_DATES: i32 = 13;
pub const OPT_COLS_ICONS: i32 = 14;
pub const OPT_COLS_PREVIEW: i32 = 15;
pub const OPT_DEFAULT_VIEW: i32 = 16;
pub const OPT_PER_FOLDER: i32 = 17;

// ---- visão lembrada por pasta (pedido no Discord, 04/12). Ajuste finder_vista_por_pasta, desligado por padrão
// (funcionalidade nova). Ligado: a visão escolhida numa pasta fica em %APPDATA%\Arquivos\vistas-pastas.txt
// ("caminho em minúsculas<TAB>número da visão") e volta ao abrir a pasta; pasta sem registro abre na visão padrão.
pub fn per_folder_on() -> bool {
    comum::ajustes::setting("finder_vista_por_pasta", "0") == "1"
}
fn set_per_folder(on: bool) {
    // o Finder grava direto no ajustes.txt (o mesmo arquivo dos Ajustes do Sistema)
    if let Some(c) = comum::ajustes::caminho_padrao() {
        let _ = comum::ajustes::atualizar(&c, |m| {
            m.insert("finder_vista_por_pasta".into(), if on { "1" } else { "0" }.into());
        });
    }
}
fn folder_views_file() -> std::path::PathBuf {
    options_file().with_file_name("vistas-pastas.txt")
}
fn folder_key(p: &str) -> String {
    p.trim_end_matches('\\').to_lowercase()
}
fn folder_view_saved(p: &str) -> Option<View> {
    let k = folder_key(p);
    app2d::read_lines(&folder_views_file()).iter().find_map(|l| {
        let (a, b) = l.rsplit_once('\t')?;
        let n = b.trim().parse::<i32>().ok()?;
        (a == k).then(|| view_from(n.clamp(0, 3)))
    })
}
fn remember_folder_view(p: &str, v: View) {
    if p.is_empty() || crate::modo_foto() {
        return;
    }
    let k = folder_key(p);
    let mut l: Vec<String> = app2d::read_lines(&folder_views_file()).into_iter().filter(|l| l.rsplit_once('\t').map(|(a, _)| a != k).unwrap_or(false)).collect();
    l.push(format!("{k}\t{}", view_num(v)));
    if l.len() > 2000 {
        l.drain(..l.len() - 2000); // as mais antigas saem
    }
    app2d::write_lines(&folder_views_file(), &l);
}
/// ao entrar numa pasta (pasta::navigate): com o ajuste ligado, usa a visão guardada dela ou a padrão
pub fn apply_folder_view() {
    if s().pick.on || !per_folder_on() || s().folder.is_empty() {
        return;
    }
    let v = folder_view_saved(&s().folder).unwrap_or(s().default_view);
    set_view_ex(v, false);
}

fn options_file() -> std::path::PathBuf {
    let dir = std::path::PathBuf::from(known_folder(&FOLDERID_RoamingAppData)).join("Arquivos");
    let _ = std::fs::create_dir_all(&dir);
    dir.join("opcoes.txt")
}
fn view_num(v: View) -> i32 {
    match v {
        View::Icons => 0,
        View::List => 1,
        View::Columns => 2,
        View::Gallery => 3,
    }
}
pub fn view_from(n: i32) -> View {
    match n {
        1 => View::List,
        2 => View::Columns,
        3 => View::Gallery,
        _ => View::Icons,
    }
}
pub fn sort_from(n: i32) -> SortCol {
    match n {
        1 => SortCol::Size,
        2 => SortCol::Kind,
        3 => SortCol::Date,
        4 => SortCol::Created,
        5 => SortCol::Letter,
        _ => SortCol::Name,
    }
}
pub fn sort_num(c: SortCol) -> i32 {
    match c {
        SortCol::Name => 0,
        SortCol::Size => 1,
        SortCol::Kind => 2,
        SortCol::Date => 3,
        SortCol::Created => 4,
        SortCol::Letter => 5,
    }
}
/// o último item do menu "Ordenar por": a letra da unidade só em "Este Computador" (PR #294)
pub fn last_sort() -> i32 {
    if s().tag_view == VIEW_COMPUTER {
        5
    } else {
        4
    }
}
/// ordem nova escolhida: crescente para nome, tipo e letra
pub fn sort_asc_padrao(c: SortCol) -> bool {
    matches!(c, SortCol::Name | SortCol::Kind | SortCol::Letter)
}
pub fn save_options() {
    // a foto (--foto) nunca grava as opções da pessoa
    if crate::modo_foto() {
        return;
    }
    let s = s();
    let b = |v: bool| v as i32;
    let mut l = vec![
        format!("visao={}", view_num(s.default_view)),
        format!("ordem={}", sort_num(s.sort_col)),
        format!("ascendente={}", b(s.sort_asc)),
        format!("grupo={}", group_to(s.group_main)),
        format!("icone={}", s.icon),
        format!("textoIcones={}", s.label_size),
        format!("textoLista={}", s.row_text_size),
        format!("previa={}", b(s.show_thumbs)),
        format!("listaGrande={}", b(s.list_large)),
        format!("colTamanho={}", b(s.col_size)),
        format!("colTipo={}", b(s.col_kind)),
        format!("colData={}", b(s.col_date)),
        format!("colCriacao={}", b(s.col_created)),
        format!("datasRelativas={}", b(s.rel_dates)),
        format!("colunasIcones={}", b(s.col_icons)),
        format!("colunasPrevia={}", b(s.col_preview)),
        format!("barraCaminho={}", b(if s.pick.on { s.path_bar_user } else { s.path_bar })),
    ];
    if s.side_width_set {
        l.push(format!("larguraLateral={}", s.lay.sidebar_w));
    }
    if col_lay::col_w() != col_lay::COL_W_PADRAO {
        l.push(format!("larguraColuna={}", col_lay::col_w()));
    }
    l.push(format!("ocultos={}", b(s.show_hidden)));
    l.push(format!("enterAbre={}", b(s.enter_abre)));
    l.push(format!("lateralNuvem={}\nlateralLocais={}\nlateralEtiquetas={}", b(s.side_cloud), b(s.side_drives), b(s.side_tags)));
    if s.group_dl >= 0 {
        l.push(format!("grupoDownloads={}", s.group_dl));
    }
    unsafe {
        let h = s.hwnd;
        if !h.0.is_null() && IsWindowVisible(h).as_bool() && !IsZoomed(h).as_bool() && !IsIconic(h).as_bool() {
            // retângulo de tela de verdade
            let mut r = RECT::default();
            let _ = GetWindowRect(h, &mut r);
            if s.pick.on {
                s.pick_win = r;
            } else {
                s.saved_win = r;
            }
        }
    }
    let r = s.pick_win;
    if r.right > r.left {
        l.push(format!("janelaEscolher={} {} {} {}", r.left, r.top, r.right, r.bottom));
    }
    if s.pick_view >= 0 {
        l.push(format!("visaoEscolher={}", s.pick_view));
    }
    let r = s.saved_win;
    if r.right > r.left {
        l.push(format!("janela={} {} {} {}", r.left, r.top, r.right, r.bottom));
    }
    app2d::write_lines(&options_file(), &l);
}
fn rect_of(v: &str) -> Option<RECT> {
    let n: Vec<i32> = v.split_whitespace().filter_map(|x| x.parse().ok()).collect();
    (n.len() == 4).then(|| RECT { left: n[0], top: n[1], right: n[2], bottom: n[3] })
}
pub fn load_options() {
    for line in app2d::read_lines(&options_file()) {
        let Some((k, val)) = line.split_once('=') else { continue };
        let v: f64 = val.trim().parse().unwrap_or(0.0);
        let s = s();
        match k {
            "janela" => {
                if let Some(r) = rect_of(val) {
                    s.saved_win = r
                }
            }
            "janelaEscolher" => {
                if let Some(r) = rect_of(val) {
                    s.pick_win = r
                }
            }
            "visaoEscolher" => s.pick_view = (v as i32).clamp(0, 3),
            "visao" => {
                s.view = view_from((v as i32).clamp(0, 3));
                s.default_view = s.view
            }
            "ordem" => s.sort_col = sort_from(v as i32),
            "ascendente" => s.sort_asc = v != 0.0,
            "grupo" => {
                s.group_by = group_from(v as i32);
                s.group_main = s.group_by
            }
            "grupoDownloads" => s.group_dl = (v as i32).clamp(0, 4),
            "icone" => s.icon = (v as f32).clamp(lay::ICON_MIN, lay::ICON_MAX),
            "textoIcones" => s.label_size = (v as f32).clamp(10.0, 16.0),
            "textoLista" => s.row_text_size = (v as f32).clamp(10.0, 16.0),
            "previa" => s.show_thumbs = v != 0.0,
            "ocultos" => s.show_hidden = v != 0.0,
            "enterAbre" => s.enter_abre = v != 0.0,
            "lateralNuvem" => s.side_cloud = v != 0.0,
            "lateralLocais" => s.side_drives = v != 0.0,
            "lateralEtiquetas" => s.side_tags = v != 0.0,
            "barraCaminho" => {
                s.path_bar = v != 0.0;
                s.lay.footer_h = s.lay.status_h + if s.path_bar || s.alt_path { lay::PATH_H } else { 0.0 }
            }
            "larguraColuna" => col_lay::set_col_w(v as f32),
            "larguraLateral" => {
                s.lay.sidebar_w = (v as f32).clamp(lay::SIDEBAR_MIN, lay::SIDEBAR_MAX);
                s.side_width_set = true
            }
            "listaGrande" => s.list_large = v != 0.0,
            "colTamanho" => s.col_size = v != 0.0,
            "colTipo" => s.col_kind = v != 0.0,
            "colData" => s.col_date = v != 0.0,
            "colCriacao" => s.col_created = v != 0.0,
            "datasRelativas" => s.rel_dates = v != 0.0,
            "colunasIcones" => s.col_icons = v != 0.0,
            "colunasPrevia" => s.col_preview = v != 0.0,
            _ => {}
        }
    }
}
pub fn sort_name(c: SortCol) -> String {
    tr(match c {
        SortCol::Name => "Nome",
        SortCol::Size => "Tamanho",
        SortCol::Kind => "Tipo",
        SortCol::Date => "Data de Modificação",
        SortCol::Created => "Data de Criação",
        SortCol::Letter => "Letra da Unidade",
    })
}
pub fn group_name(g: GroupBy) -> String {
    tr(match g {
        GroupBy::Kind => "Tipo",
        GroupBy::Date => "Data de Modificação",
        GroupBy::Size => "Tamanho",
        GroupBy::Added => "Data de Adição",
        GroupBy::None => "Nenhum",
    })
}
pub fn group_items(base: i32) -> Vec<Item> {
    let it = |t: &str, g: GroupBy| Item::new(tr(t), base + group_to(g)).checked(s().group_by == g);
    vec![it("Nenhum", GroupBy::None), Item::sep(), it("Tipo", GroupBy::Kind), it("Data de Modificação", GroupBy::Date), it("Data de Adição", GroupBy::Added), it("Tamanho", GroupBy::Size)]
}
// ---- o que muda a visão
pub fn set_icon_size(size: f32) {
    let old = thumb_bucket();
    let keep = s().focus;
    s().icon = (size.clamp(lay::ICON_MIN, lay::ICON_MAX) / 4.0).round() * 4.0;
    if thumb_bucket() != old {
        // miniaturas maiores para ícones maiores
        s().gen += 1;
        crate::thumbs::set_generation(s().gen);
        release_images();
    }
    s().scroll = s().scroll.min(max_scroll());
    s().scroll_target = s().scroll;
    if keep >= 0 {
        ensure_visible(keep);
    }
    crate::invalidate();
}
pub fn set_icon_size_from_slider(x: f32) {
    let r = slider_rect();
    let t = ((x - r.left) / (r.right - r.left)).clamp(0.0, 1.0);
    set_icon_size(lay::ICON_MIN + t * (lay::ICON_MAX - lay::ICON_MIN));
}
/// reordena depois de trocar coluna, sentido ou grupo, mantendo a seleção
pub fn resort() {
    note_group_choice();
    sort_items();
    s().rows_dirty = true;
    s().focus = -1;
    s().anchor = -1;
    if let Some(i) = s().items.iter().position(|e| e.sel) {
        s().focus = i as i32;
        s().anchor = i as i32;
    }
    s().scroll = s().scroll.min(max_scroll());
    s().scroll_target = s().scroll;
    crate::invalidate();
    save_options();
}
pub fn set_view(v: View) {
    set_view_ex(v, true);
}
/// pessoa: true = escolhida pela pessoa (vira a padrão / a da pasta); false = aplicada ao abrir uma pasta
fn set_view_ex(mut v: View, pessoa: bool) {
    if pessoa && !s().pick.on && per_folder_on() {
        remember_folder_view(&s().folder.clone(), v);
    }
    if !s().tahoe && crate::leopard_theme() {
        // Leopard: a 4ª visão é o Cover Flow (lista + capas em cima)
        let cf = v == View::Gallery;
        if cf {
            v = View::List;
        }
        if cf != s().cover_flow {
            s().cover_flow = cf;
            s().rows_dirty = true;
            crate::invalidate();
        }
    } else {
        s().cover_flow = false;
    }
    if s().view == v {
        return;
    }
    if s().rename_idx >= 0 {
        crate::vistas::end_rename(true);
    }
    s().view = v;
    if !pessoa {
        // visão da pasta: não mexe na padrão
    } else if s().pick.on {
        s().pick_view = view_num(v); // Abrir/Salvar lembra a visão dele
    } else if !per_folder_on() {
        s().default_view = v; // a próxima janela abre nesta visão
    }
    save_options();
    s().rows_dirty = true;
    s().col_trail.clear(); // as colunas começam na pasta aberta
    s().child_path.clear();
    if v == View::Gallery && s().focus < 0 && !s().items.is_empty() {
        select_only(0); // a galeria sempre mostra um item
    }
    s().scroll = s().scroll.min(max_scroll());
    s().scroll_target = s().scroll;
    if s().focus >= 0 {
        ensure_visible(s().focus);
    }
    crate::invalidate();
}
// ---- o painel
fn panel(height: f32) -> RectF {
    let (w_, _) = client_dip();
    rf(w_ - 296.0, s().lay.toolbar_h + 10.0, w_ - 16.0, s().lay.toolbar_h + 10.0 + height)
}
fn slider_track() -> RectF {
    s().opt_ctls.iter().find(|c| c.id == OPT_ICON_SLIDER).map(|c| c.r).unwrap_or(rf(0.0, 0.0, 0.0, 0.0))
}
pub unsafe fn draw_view_options(rt: &ID2D1RenderTarget, pal: &Palette, b: &ID2D1SolidColorBrush) {
    let mut rows = 4; // título, agrupar, ordenar, texto
    let per_folder = !s().pick.on;
    rows += per_folder as i32; // "Lembrar a visão de cada pasta"
    rows += match s().view {
        View::Icons => 2,
        View::List => 7,
        View::Columns => 2,
        View::Gallery => 1,
    };
    let row_h = 30.0;
    let h = 14.0 + rows as f32 * row_h + 46.0;
    let r = panel(h);
    s().opt_ctls.clear();
    for k in 1..=8 {
        let k = k as f32; // sombra
        fill_rr(rt, b, rf(r.left - k * 2.0, r.top - k + 6.0, r.right + k * 2.0, r.bottom + k * 2.5 + 6.0), 10.0 + k * 2.0, col(0.0, 0.0, 0.0, 0.03));
    }
    let dark = s().dark;
    fill_rr(rt, b, r, 10.0, if dark { col(0.17, 0.17, 0.18, 0.98) } else { col(0.97, 0.97, 0.975, 0.98) });
    stroke_rr(rt, b, r, 10.0, if dark { col(1.0, 1.0, 1.0, 0.12) } else { col(0.0, 0.0, 0.0, 0.12) }, 1.0);
    let bb = br(b);
    let (x0, x1) = (r.left + 16.0, r.right - 16.0);
    let mut y = r.top + 10.0;
    let row_f = s().f.row.clone();
    let label = |t: &str, left: f32, y: f32| {
        b.SetColor(&pal.text);
        text(rt, t, &row_f, rf(x0 + left, y, x1, y + row_h), &bb);
    };
    let mut ctls: Vec<OptCtl> = Vec::new();
    let dropdown = |id: i32, title: &str, value: &str, y: &mut f32, ctls: &mut Vec<OptCtl>| {
        label(title, 0.0, *y);
        let bx = rf(x1 - 130.0, *y + 4.0, x1, *y + row_h - 4.0);
        fill_rr(rt, b, bx, 5.0, pal.field);
        b.SetColor(&pal.text);
        text(rt, value, &row_f, rf(bx.left + 8.0, bx.top, bx.right - 20.0, bx.bottom), &bb);
        let (cx, cy) = (bx.right - 11.0, (bx.top + bx.bottom) / 2.0);
        b.SetColor(&pal.text2);
        polyline(rt, &bb, &[pt(cx - 3.0, cy - 1.5), pt(cx, cy + 1.5), pt(cx + 3.0, cy - 1.5)], 1.3, false);
        ctls.push(OptCtl { r: bx, id });
        *y += row_h;
    };
    let checkbox = |id: i32, title: &str, on: bool, indent: f32, y: &mut f32, ctls: &mut Vec<OptCtl>| {
        let bx = rf(x0 + indent, *y + 8.0, x0 + indent + 14.0, *y + 22.0);
        fill_rr(rt, b, bx, 3.5, if on { pal.accent } else { pal.field });
        if !on {
            stroke_rr(rt, b, bx, 3.5, pal.text2, 1.0);
        } else {
            b.SetColor(&col(1.0, 1.0, 1.0, 1.0));
            polyline(rt, &bb, &[pt(bx.left + 3.5, bx.top + 7.0), pt(bx.left + 6.0, bx.top + 10.0), pt(bx.left + 10.5, bx.top + 4.0)], 1.6, false);
        }
        label(title, indent + 22.0, *y);
        ctls.push(OptCtl { r: rf(x0 + indent, *y, x1, *y + row_h), id });
        *y += row_h;
    };
    let radio = |id: i32, title: &str, on: bool, left: f32, y: f32, ctls: &mut Vec<OptCtl>| {
        let (cx, cy) = (x0 + left + 7.0, y + row_h / 2.0);
        b.SetColor(&if on { pal.accent } else { pal.field });
        rt.FillEllipse(&ell(pt(cx, cy), 7.0, 7.0), b);
        if on {
            b.SetColor(&col(1.0, 1.0, 1.0, 1.0));
            rt.FillEllipse(&ell(pt(cx, cy), 2.6, 2.6), b);
        } else {
            b.SetColor(&pal.text2);
            rt.DrawEllipse(&ell(pt(cx, cy), 7.0, 7.0), b, 1.0, None);
        }
        b.SetColor(&pal.text);
        text(rt, title, &row_f, rf(cx + 12.0, y, cx + 120.0, y + row_h), &bb);
        ctls.push(OptCtl { r: rf(cx - 8.0, y, cx + 100.0, y + row_h), id });
    };
    // título + fechar
    b.SetColor(&pal.text);
    text(rt, &tr("Opções de Visualização"), &s().f.ql_title.clone(), rf(r.left, y, r.right, y + row_h), &bb);
    let close = rf(r.left + 10.0, y + 6.0, r.left + 28.0, y + 24.0);
    let (ccx, ccy) = ((close.left + close.right) / 2.0, (close.top + close.bottom) / 2.0);
    b.SetColor(&pal.text2);
    strokes(rt, &bb, &[(pt(ccx - 3.5, ccy - 3.5), pt(ccx + 3.5, ccy + 3.5)), (pt(ccx - 3.5, ccy + 3.5), pt(ccx + 3.5, ccy - 3.5))], 1.4);
    ctls.push(OptCtl { r: inflate(close, 4.0), id: OPT_CLOSE });
    y += row_h;
    let view_name = tr(match s().view {
        View::Icons => "Ícones",
        View::List => "Lista",
        View::Columns => "Colunas",
        View::Gallery => "Galeria",
    });
    b.SetColor(&pal.text2);
    text(rt, &view_name, &s().f.status.clone(), rf(r.left, y - 8.0, r.right, y + 8.0), &bb);
    y += 6.0;
    dropdown(OPT_GROUP, &tr("Agrupar por:"), &group_name(s().group_by), &mut y, &mut ctls);
    dropdown(OPT_SORT, &tr("Ordenar por:"), &sort_name(s().sort_col), &mut y, &mut ctls);
    let ts = if s().view == View::Icons { s().label_size } else { s().row_text_size };
    dropdown(OPT_TEXT_SIZE, &tr("Tamanho do texto:"), &format!("{}", ts as i32), &mut y, &mut ctls);
    match s().view {
        View::Icons => {
            label(&tr("Tamanho dos ícones:"), 0.0, y);
            let tr_ = rf(x1 - 130.0, y + row_h / 2.0 - 2.0, x1, y + row_h / 2.0 + 2.0);
            fill_rr(rt, b, tr_, 2.0, if dark { col(1.0, 1.0, 1.0, 0.18) } else { col(0.0, 0.0, 0.0, 0.14) });
            let t = (s().icon - lay::ICON_MIN) / (lay::ICON_MAX - lay::ICON_MIN);
            let kx = tr_.left + t * (tr_.right - tr_.left);
            b.SetColor(&if dark { col(0.85, 0.85, 0.86, 1.0) } else { col(1.0, 1.0, 1.0, 1.0) });
            rt.FillEllipse(&ell(pt(kx, y + row_h / 2.0), 7.0, 7.0), b);
            ctls.push(OptCtl { r: rf(tr_.left, y, tr_.right, y + row_h), id: OPT_ICON_SLIDER });
            y += row_h;
            checkbox(OPT_THUMBS, &tr("Mostrar prévia do ícone"), s().show_thumbs, 0.0, &mut y, &mut ctls);
        }
        View::List => {
            label(&tr("Ícones:"), 0.0, y);
            radio(OPT_LIST_SMALL, &tr("Pequenos"), !s().list_large, 70.0, y, &mut ctls);
            radio(OPT_LIST_LARGE, &tr("Grandes"), s().list_large, 165.0, y, &mut ctls);
            y += row_h;
            label(&tr("Mostrar colunas:"), 0.0, y);
            y += row_h;
            checkbox(OPT_COL_SIZE, &tr("Tamanho"), s().col_size, 12.0, &mut y, &mut ctls);
            checkbox(OPT_COL_KIND, &tr("Tipo"), s().col_kind, 12.0, &mut y, &mut ctls);
            checkbox(OPT_COL_DATE, &tr("Data de Modificação"), s().col_date, 12.0, &mut y, &mut ctls);
            checkbox(OPT_COL_CREATED, &tr("Data de Criação"), s().col_created, 12.0, &mut y, &mut ctls);
            checkbox(OPT_REL_DATES, &tr("Usar datas relativas"), s().rel_dates, 0.0, &mut y, &mut ctls);
        }
        View::Columns => {
            checkbox(OPT_COLS_ICONS, &tr("Mostrar ícones"), s().col_icons, 0.0, &mut y, &mut ctls);
            checkbox(OPT_COLS_PREVIEW, &tr("Mostrar coluna de prévia"), s().col_preview, 0.0, &mut y, &mut ctls);
        }
        View::Gallery => checkbox(OPT_THUMBS, &tr("Mostrar prévia do ícone"), s().show_thumbs, 0.0, &mut y, &mut ctls),
    }
    if per_folder {
        checkbox(OPT_PER_FOLDER, &tr("Lembrar a visão de cada pasta"), per_folder_on(), 0.0, &mut y, &mut ctls);
    }
    // botão "Usar como Padrão": a visão atual passa a ser a de abertura
    let cx = (r.left + r.right) / 2.0;
    let def = rf(cx - 70.0, r.bottom - 38.0, cx + 70.0, r.bottom - 12.0);
    fill_rr(rt, b, def, 6.0, pal.field);
    b.SetColor(&pal.text);
    text(rt, &tr("Usar como Padrão"), &s().f.ql_button.clone(), def, &bb);
    ctls.push(OptCtl { r: def, id: OPT_DEFAULT_VIEW });
    ctls.push(OptCtl { r, id: 0 }); // o resto do painel (consome o clique)
    s().opt_ctls = ctls;
}
pub fn options_changed() {
    s().rows_dirty = true;
    s().scroll = s().scroll.min(max_scroll());
    s().scroll_target = s().scroll;
    save_options();
    crate::invalidate();
}
pub fn opt_slider(x: f32) {
    let tr_ = slider_track();
    let t = ((x - tr_.left) / (tr_.right - tr_.left).max(1.0)).clamp(0.0, 1.0);
    set_icon_size(lay::ICON_MIN + t * (lay::ICON_MAX - lay::ICON_MIN));
    save_options();
}
/// clique com o painel aberto: true se foi no painel (consumido)
pub fn view_opts_click(p: Ponto) -> bool {
    if !s().view_opts {
        return false;
    }
    let Some(c) = s().opt_ctls.iter().find(|c| inr(&c.r, p)).copied() else { return false };
    let below = || app2d::to_screen(s().hwnd, (c.r.left * s().scale) as i32, ((c.r.bottom + 2.0) * s().scale) as i32);
    match c.id {
        OPT_CLOSE => {
            s().view_opts = false;
            crate::invalidate();
            return true;
        }
        OPT_GROUP => {
            let r = ctxmenu::show_items(s().hwnd, below(), &group_items(100));
            if r >= 100 {
                s().group_by = group_from(r - 100);
                resort();
            }
        }
        OPT_SORT => {
            let items: Vec<Item> = (0..=last_sort()).map(|c| Item::new(sort_name(sort_from(c)), 100 + c).checked(sort_num(s().sort_col) == c)).collect();
            let r = ctxmenu::show_items(s().hwnd, below(), &items);
            if r >= 100 {
                s().sort_col = sort_from(r - 100);
                s().sort_asc = sort_asc_padrao(s().sort_col);
                resort();
            }
        }
        OPT_TEXT_SIZE => {
            let cur = if s().view == View::Icons { s().label_size } else { s().row_text_size } as i32;
            let items: Vec<Item> = (10..=16).map(|v| Item::new(v.to_string(), 100 + v).checked(cur == v)).collect();
            let r = ctxmenu::show_items(s().hwnd, below(), &items);
            if r >= 100 {
                if s().view == View::Icons {
                    s().label_size = (r - 100) as f32;
                } else {
                    s().row_text_size = (r - 100) as f32;
                }
                crate::make_body_formats();
            }
        }
        OPT_ICON_SLIDER => {
            s().opt_slider_drag = true;
            unsafe {
                SetCapture(s().hwnd);
            }
            opt_slider(p.x);
            return true;
        }
        OPT_THUMBS => s().show_thumbs = !s().show_thumbs,
        OPT_LIST_SMALL => s().list_large = false,
        OPT_LIST_LARGE => s().list_large = true,
        OPT_COL_SIZE => s().col_size = !s().col_size,
        OPT_COL_KIND => s().col_kind = !s().col_kind,
        OPT_COL_DATE => s().col_date = !s().col_date,
        OPT_COL_CREATED => s().col_created = !s().col_created,
        OPT_REL_DATES => s().rel_dates = !s().rel_dates,
        OPT_COLS_ICONS => s().col_icons = !s().col_icons,
        OPT_COLS_PREVIEW => s().col_preview = !s().col_preview,
        OPT_DEFAULT_VIEW => {
            s().default_view = s().view;
            flash(&tr("Novas janelas vão abrir nesta visão"));
        }
        OPT_PER_FOLDER => {
            let on = !per_folder_on();
            set_per_folder(on);
            if on {
                // a pasta aberta já fica com a visão de agora
                remember_folder_view(&s().folder.clone(), s().view);
            }
        }
        _ => {}
    }
    options_changed();
    true
}
fn _uso(_: HWND) {}
