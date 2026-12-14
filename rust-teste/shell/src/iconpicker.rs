//! Native Direct2D + DirectComposition macOS-style Icon Picker for WacOS.
//! Local-first & opt-in: makes zero network requests until `icones_online=1`.

#![allow(dead_code)]

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};

use comum::campo::TextField;
use comum::icones_online::{self, IconEntry, MacOSiconsPage, MacOSiconsSort};
use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTOPRIMARY, PAINTSTRUCT};
use comum::windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use comum::windows::Win32::UI::Controls::WM_MOUSELEAVE;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::Shell::ShellExecuteW;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::{anim, apps, backdrop, liquid, log, shell, ui};

const W: f32 = 660.0;
const H: f32 = 520.0;
const HEADER_H: f32 = 46.0;
const TOOLBAR_H: f32 = 46.0;
const GRID_TOP: f32 = HEADER_H + TOOLBAR_H + 8.0;
const GRID_BOTTOM: f32 = H - 36.0;
const COLS: usize = 6;
const CELL_W: f32 = 100.0;
const CELL_H: f32 = 104.0;
const GRID_PAD_X: f32 = 24.0;
const LIGHT_R: f32 = 7.0;

const WM_IP_FRAME: u32 = WM_APP + 190;
const WM_IP_CATALOG: u32 = WM_APP + 191;
const WM_IP_THUMB: u32 = WM_APP + 192;
const WM_IP_APPLIED: u32 = WM_APP + 193;
const WM_IP_MACOSICONS: u32 = WM_APP + 194;

const MAX_THUMB_CACHE: usize = 400;

#[derive(Clone, Copy, PartialEq, Eq)]
enum SourceTab {
    GitHub,
    MacOSicons,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Hit {
    None,
    Close,
    LocalBtn,
    EnableOnlineBtn,
    TabGitHub,
    TabMacOSicons,
    RefreshBtn,
    SearchBox,
    SearchClear,
    SearchGo,
    MiLoadMore,
    MiSortBtn,
    MiWebBtn,
    Tile(usize),
    LocalTile(usize),
}

struct PickerState {
    wnd: HWND,
    back: HWND,
    glass: bool,
    active: bool,
    s: ui::GpuSurface,
    open_at: f64,
    app_name: String,
    app_exe: String,
    online_enabled: bool,
    tab: SourceTab,
    search: TextField,
    search_focused: bool,
    scroll_y: f32,
    hover: Hit,
    press: Hit,
    gen: u64,
    loaded_url: String,
    catalog_loading: bool,
    catalog: Vec<IconEntry>,
    filtered: Vec<usize>,
    mi_loading: bool,
    mi_results: Vec<IconEntry>,
    mi_query: String,
    mi_page: u32,
    mi_total_pages: u32,
    mi_total_hits: u32,
    mi_has_more: bool,
    mi_sort: MacOSiconsSort,
    local_icons: Vec<(String, String)>,
    thumbs: HashMap<String, ui::Img>,
    pending_thumbs: HashSet<String>,
    applying: bool,
    status: String,
    // Hit rects in logical px
    r_close: RectF,
    r_local: RectF,
    r_enable: RectF,
    r_tab_gh: RectF,
    r_tab_mi: RectF,
    r_refresh: RectF,
    r_search: RectF,
    r_clear: RectF,
    r_go: RectF,
    r_mi_more: RectF,
    r_mi_sort: RectF,
    r_mi_web: RectF,
}

static STATE: Global<Option<PickerState>> = Global::new(None);
static CREATED: AtomicBool = AtomicBool::new(false);

fn st() -> &'static mut PickerState {
    STATE.get().get_or_insert_with(|| PickerState {
        wnd: HWND::default(),
        back: HWND::default(),
        glass: false,
        active: false,
        s: ui::GpuSurface::default(),
        open_at: 0.0,
        app_name: String::new(),
        app_exe: String::new(),
        online_enabled: false,
        tab: SourceTab::GitHub,
        search: TextField::default(),
        search_focused: false,
        scroll_y: 0.0,
        hover: Hit::None,
        press: Hit::None,
        gen: 1,
        loaded_url: String::new(),
        catalog_loading: false,
        catalog: Vec::new(),
        filtered: Vec::new(),
        mi_loading: false,
        mi_results: Vec::new(),
        mi_query: String::new(),
        mi_page: 0,
        mi_total_pages: 0,
        mi_total_hits: 0,
        mi_has_more: false,
        mi_sort: MacOSiconsSort::Relevance,
        local_icons: Vec::new(),
        thumbs: HashMap::new(),
        pending_thumbs: HashSet::new(),
        applying: false,
        status: String::new(),
        r_close: rf(16.0, 16.0, 30.0, 30.0),
        r_local: rf(0.0, 0.0, 0.0, 0.0),
        r_enable: rf(0.0, 0.0, 0.0, 0.0),
        r_tab_gh: rf(0.0, 0.0, 0.0, 0.0),
        r_tab_mi: rf(0.0, 0.0, 0.0, 0.0),
        r_refresh: rf(0.0, 0.0, 0.0, 0.0),
        r_search: rf(0.0, 0.0, 0.0, 0.0),
        r_clear: rf(0.0, 0.0, 0.0, 0.0),
        r_go: rf(0.0, 0.0, 0.0, 0.0),
        r_mi_more: rf(0.0, 0.0, 0.0, 0.0),
        r_mi_sort: rf(0.0, 0.0, 0.0, 0.0),
        r_mi_web: rf(0.0, 0.0, 0.0, 0.0),
    })
}

fn sc() -> f32 {
    ui::scale(st().wnd)
}

fn radius() -> f32 {
    if liquid::on() {
        16.0
    } else if liquid::leopard() {
        6.0
    } else {
        11.0
    }
}

fn inside(r: RectF, p: Ponto) -> bool {
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}

fn refresh_local_icons() {
    let p = st();
    p.local_icons.clear();
    let dir = apps::custom_icon_dir();
    if dir.is_empty() {
        return;
    }
    if let Ok(rd) = std::fs::read_dir(&dir) {
        let mut items: Vec<(String, String)> = Vec::new();
        for e in rd.flatten() {
            let path = e.path();
            if path.extension().and_then(|s| s.to_str()).map(|s| s.eq_ignore_ascii_case("png")).unwrap_or(false) {
                let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
                if !stem.is_empty() {
                    items.push((stem, path.to_string_lossy().into_owned()));
                }
            }
        }
        items.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
        items.truncate(48);
        p.local_icons = items;
    }
}

fn refilter() {
    let p = st();
    let q = p.search.string();
    let hits = icones_online::search(&p.catalog, &q, 360);
    let mut idxs = Vec::with_capacity(hits.len());
    let base_ptr = p.catalog.as_ptr() as usize;
    for h in hits {
        let off = (h as *const IconEntry as usize - base_ptr) / std::mem::size_of::<IconEntry>();
        idxs.push(off);
    }
    p.filtered = idxs;
    p.scroll_y = 0.0;
}

fn active_entry(idx: usize) -> Option<IconEntry> {
    let p = st();
    match p.tab {
        SourceTab::GitHub => p.filtered.get(idx).and_then(|&i| p.catalog.get(i)).cloned(),
        SourceTab::MacOSicons => p.mi_results.get(idx).cloned(),
    }
}

fn active_len() -> usize {
    let p = st();
    if !p.online_enabled {
        return p.local_icons.len();
    }
    match p.tab {
        SourceTab::GitHub => p.filtered.len(),
        SourceTab::MacOSicons => p.mi_results.len(),
    }
}

fn max_scroll() -> f32 {
    let n = active_len();
    if n == 0 {
        return 0.0;
    }
    let rows = (n + COLS - 1) / COLS;
    let view_h = GRID_BOTTOM - GRID_TOP;
    let total_h = rows as f32 * CELL_H;
    (total_h - view_h).max(0.0)
}

fn spawn_catalog_load(force: bool) {
    let p = st();
    if !p.online_enabled || p.catalog_loading {
        return;
    }
    p.catalog_loading = true;
    p.status = tr_pick("Carregando catálogo do GitHub…", "Loading GitHub catalog…");
    let hwnd = p.wnd.0 as isize;
    let gen = p.gen;
    std::thread::spawn(move || {
        let res = icones_online::load_catalog(force);
        let boxed = Box::into_raw(Box::new((gen, res))) as isize;
        unsafe {
            let _ = PostMessageW(HWND(hwnd as *mut _), WM_IP_CATALOG, WPARAM(0), LPARAM(boxed));
        }
    });
}

fn mi_sort_label(sort: MacOSiconsSort) -> String {
    match sort {
        MacOSiconsSort::Relevance => tr_pick("Relevância", "Relevance"),
        MacOSiconsSort::Popular => tr_pick("Populares", "Popular"),
        MacOSiconsSort::Newest => tr_pick("Recentes", "Newest"),
    }
}

fn spawn_macosicons_search(page: u32, append: bool, force_refresh: bool) {
    let p = st();
    if !p.online_enabled || p.mi_loading {
        return;
    }
    let q = if append && !p.mi_query.trim().is_empty() {
        p.mi_query.clone()
    } else {
        p.search.string()
    };
    let q = q.trim().to_string();
    if q.is_empty() {
        p.status = tr_pick("Digite um nome de app para buscar no macOSicons.", "Type an app name to search macOSicons.");
        paint();
        return;
    }
    let page = page.max(1);
    if !append {
        p.mi_query = q.clone();
        p.mi_page = 0;
        p.mi_total_pages = 0;
        p.mi_total_hits = 0;
        p.mi_has_more = false;
    }
    p.mi_loading = true;
    p.status = if append {
        format!("{} {}…", tr_pick("Carregando página", "Loading page"), page)
    } else {
        tr_pick("Buscando no macOSicons.com…", "Searching macOSicons.com…")
    };
    let sort = p.mi_sort;
    let hwnd = p.wnd.0 as isize;
    let gen = p.gen;
    std::thread::spawn(move || {
        let res = icones_online::search_macosicons_page(&q, page, sort, force_refresh);
        let boxed = Box::into_raw(Box::new((gen, append, res))) as isize;
        unsafe {
            let _ = PostMessageW(HWND(hwnd as *mut _), WM_IP_MACOSICONS, WPARAM(0), LPARAM(boxed));
        }
    });
    paint();
}

fn ensure_visible_thumbs() {
    let p = st();
    if !p.online_enabled {
        return;
    }
    let first_row = (p.scroll_y / CELL_H).floor().max(0.0) as usize;
    let vis_rows = ((GRID_BOTTOM - GRID_TOP) / CELL_H).ceil() as usize + 2;
    let start = first_row * COLS;
    let end = (start + vis_rows * COLS + 12).min(active_len());
    let hwnd = p.wnd.0 as isize;
    let gen = p.gen;

    for idx in start..end {
        let Some(entry) = active_entry(idx) else { continue };
        let key = entry.thumb_url.clone();
        if key.is_empty() || p.thumbs.contains_key(&key) || p.pending_thumbs.contains(&key) {
            continue;
        }
        if p.pending_thumbs.len() >= 18 {
            break;
        }
        p.pending_thumbs.insert(key.clone());
        std::thread::spawn(move || {
            let mut img = icones_online::fetch_thumb(&entry).ok().and_then(|path| {
                let is_icns = path.extension().and_then(|e| e.to_str()).map(|e| e.eq_ignore_ascii_case("icns")).unwrap_or(false);
                let p = path.to_string_lossy();
                if is_icns {
                    crate::icns::load(&p, 128)
                } else {
                    ui::load_photo(&p, 128)
                }
            });
            if let Some(ref mut i) = img {
                ui::normalize_mac_icon(i);
            }
            let boxed = Box::into_raw(Box::new((gen, key, img))) as isize;
            unsafe {
                let _ = PostMessageW(HWND(hwnd as *mut _), WM_IP_THUMB, WPARAM(0), LPARAM(boxed));
            }
        });
    }
}

fn apply_online_icon(entry: IconEntry) {
    let p = st();
    if p.applying {
        return;
    }
    p.applying = true;
    p.status = tr_pick("Baixando ícone…", "Downloading icon…");
    let (name, exe) = (p.app_name.clone(), p.app_exe.clone());
    let hwnd = p.wnd.0 as isize;
    let gen = p.gen;
    std::thread::spawn(move || {
        let mut ok = false;
        let mut err = String::new();
        match icones_online::fetch_full_icon(&entry) {
            Ok(path) => {
                ok = apps::save_custom_icon(&name, &exe, &path.to_string_lossy());
                if !ok && !entry.fallback_url.is_empty() {
                    if let Ok(alt) = icones_online::fetch_url_icon(&entry.id, &entry.fallback_url) {
                        ok = apps::save_custom_icon(&name, &exe, &alt.to_string_lossy());
                    }
                }
                if !ok {
                    err = tr_pick("Não foi possível aplicar este formato de ícone.", "Could not apply this icon format.");
                }
            }
            Err(e) => err = e,
        }
        if ok {
            apps::avisar_icone_mudou();
        }
        let boxed = Box::into_raw(Box::new((gen, ok, err))) as isize;
        unsafe {
            let _ = PostMessageW(HWND(hwnd as *mut _), WM_IP_APPLIED, WPARAM(0), LPARAM(boxed));
        }
    });
    paint();
}

fn apply_local_icon_file(path: String) {
    let p = st();
    if p.applying {
        return;
    }
    p.applying = true;
    let (name, exe) = (p.app_name.clone(), p.app_exe.clone());
    let hwnd = p.wnd.0 as isize;
    let gen = p.gen;
    std::thread::spawn(move || {
        let ok = apps::save_custom_icon(&name, &exe, &path);
        if ok {
            apps::avisar_icone_mudou();
        }
        let err = if ok { String::new() } else { tr_pick("Não foi possível ler o arquivo de ícone.", "Could not read icon file.") };
        let boxed = Box::into_raw(Box::new((gen, ok, err))) as isize;
        unsafe {
            let _ = PostMessageW(HWND(hwnd as *mut _), WM_IP_APPLIED, WPARAM(0), LPARAM(boxed));
        }
    });
    paint();
}

fn draw_pill(
    dc: &ID2D1DeviceContext,
    br: &ID2D1SolidColorBrush,
    r: RectF,
    label: &str,
    accent: bool,
    hovered: bool,
    pressed: bool,
    dark: bool,
) {
    let bg = if accent {
        if pressed {
            crate::ui::destaque_ou(col(0.0, 0.42, 0.88, 1.0))
        } else if hovered {
            crate::ui::destaque_ou(col(0.08, 0.52, 0.98, 1.0))
        } else {
            crate::ui::destaque_ou(col(0.04, 0.48, 0.96, 0.95))
        }
    } else if dark {
        col(1.0, 1.0, 1.0, if pressed { 0.28 } else if hovered { 0.20 } else { 0.13 })
    } else {
        col(0.0, 0.0, 0.0, if pressed { 0.16 } else if hovered { 0.10 } else { 0.06 })
    };
    unsafe {
        br.SetColor(&bg);
        let rad = (r.bottom - r.top) / 2.0;
        dc.FillRoundedRectangle(&comum::rr(r, rad, rad), br);
        let tc = if accent || dark {
            col(1.0, 1.0, 1.0, 0.95)
        } else {
            col(0.0, 0.0, 0.0, 0.86)
        };
        br.SetColor(&tc);
        let tf = ui::format(12.0, DWRITE_FONT_WEIGHT_MEDIUM, false, DWRITE_TEXT_ALIGNMENT_CENTER);
        let rt: ID2D1RenderTarget = dc.cast().unwrap();
        ui::text(&rt, label, &tf, r, &br.cast().unwrap());
    }
}

unsafe fn paint_on(dc: &ID2D1DeviceContext) {
    let p = st();
    let rt: ID2D1RenderTarget = dc.cast().unwrap();
    let dark = ui::dark();
    let rad = radius();
    let Ok(br) = dc.CreateSolidColorBrush(&col(0.0, 0.0, 0.0, 1.0), None) else { return };

    // Base surface tint (Liquid Glass uses translucent tint over backdrop; fallback uses frosted solid)
    if liquid::leopard() {
        br.SetColor(&col(0.91, 0.91, 0.91, 1.0));
        dc.FillRoundedRectangle(&comum::rr(rf(0.0, 0.0, W, H), rad, rad), &br);
        leopard::metal(&rt, rf(0.0, 0.0, W, 28.0), p.active, false, true, rad);
    } else {
        let base = if p.glass {
            if dark { col(0.11, 0.11, 0.13, 0.42) } else { col(0.97, 0.97, 0.98, 0.42) }
        } else if dark {
            col(0.13, 0.13, 0.15, 0.96)
        } else {
            col(0.95, 0.95, 0.97, 0.96)
        };
        br.SetColor(&base);
        dc.FillRoundedRectangle(&comum::rr(rf(0.0, 0.0, W, H), rad, rad), &br);
    }

    // Outer hairline border
    br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.16) } else { col(0.0, 0.0, 0.0, 0.14) });
    dc.DrawRoundedRectangle(&comum::rr(rf(0.5, 0.5, W - 0.5, H - 0.5), rad - 0.5, rad - 0.5), &br, 1.0, None);

    // Close traffic light
    let cc = pt(23.0, 23.0);
    p.r_close = rf(cc.x - LIGHT_R - 3.0, cc.y - LIGHT_R - 3.0, cc.x + LIGHT_R + 3.0, cc.y + LIGHT_R + 3.0);
    br.SetColor(&if p.active { semaforo::close() } else { col(0.55, 0.55, 0.57, 0.8) });
    dc.FillEllipse(&ell(cc, LIGHT_R, LIGHT_R), &br);
    if p.hover == Hit::Close {
        br.SetColor(&col(0.35, 0.0, 0.0, 0.85));
        dc.DrawLine(pt(cc.x - 2.6, cc.y - 2.6), pt(cc.x + 2.6, cc.y + 2.6), &br, 1.2, None);
        dc.DrawLine(pt(cc.x - 2.6, cc.y + 2.6), pt(cc.x + 2.6, cc.y - 2.6), &br, 1.2, None);
    }

    let ink1 = if dark { col(1.0, 1.0, 1.0, 0.94) } else { col(0.0, 0.0, 0.0, 0.88) };
    let ink2 = if dark { col(1.0, 1.0, 1.0, 0.58) } else { col(0.0, 0.0, 0.0, 0.55) };

    // Title
    let title = format!("{} — {}", tr("Alterar Ícone…").trim_end_matches('…'), p.app_name);
    let tf_title = ui::format(14.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, false, DWRITE_TEXT_ALIGNMENT_LEADING);
    br.SetColor(&ink1);
    ui::text(&rt, &title, &tf_title, rf(44.0, 8.0, W - 150.0, HEADER_H), &br.cast().unwrap());

    // Local File... button in top-right (always instant)
    let local_lbl = tr_pick("Arquivo Local…", "Local File…");
    let lw = (ui::text_width(&ui::fmt(12.0, DWRITE_FONT_WEIGHT_MEDIUM), &local_lbl) + 26.0).max(106.0);
    p.r_local = rf(W - 18.0 - lw, 10.0, W - 18.0, 36.0);
    draw_pill(&dc, &br, p.r_local, &local_lbl, false, p.hover == Hit::LocalBtn, p.press == Hit::LocalBtn, dark);

    // Header divider
    br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.10) } else { col(0.0, 0.0, 0.0, 0.08) });
    dc.DrawLine(pt(16.0, HEADER_H), pt(W - 16.0, HEADER_H), &br, 1.0, None);

    if !p.online_enabled {
        // Local-first offline view + opt-in card
        p.r_tab_gh = rf(0.0, 0.0, 0.0, 0.0);
        p.r_tab_mi = rf(0.0, 0.0, 0.0, 0.0);
        p.r_refresh = rf(0.0, 0.0, 0.0, 0.0);
        p.r_search = rf(0.0, 0.0, 0.0, 0.0);
        p.r_clear = rf(0.0, 0.0, 0.0, 0.0);
        p.r_go = rf(0.0, 0.0, 0.0, 0.0);

        // Opt-in card
        let card = rf(20.0, HEADER_H + 12.0, W - 20.0, HEADER_H + 92.0);
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.08) } else { col(0.0, 0.0, 0.0, 0.05) });
        dc.FillRoundedRectangle(&comum::rr(card, 12.0, 12.0), &br);
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.12) } else { col(0.0, 0.0, 0.0, 0.08) });
        dc.DrawRoundedRectangle(&comum::rr(card, 12.0, 12.0), &br, 1.0, None);

        br.SetColor(&ink1);
        let tf_h = ui::format(13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, false, DWRITE_TEXT_ALIGNMENT_LEADING);
        ui::text(
            &rt,
            &tr_pick("Catálogo online do GitHub (opcional)", "Online GitHub Icon Catalog (Optional)"),
            &tf_h,
            rf(card.left + 16.0, card.top + 12.0, card.right - 220.0, card.top + 34.0),
            &br.cast().unwrap(),
        );
        br.SetColor(&ink2);
        let tf_sub = ui::format(11.5, DWRITE_FONT_WEIGHT_NORMAL, false, DWRITE_TEXT_ALIGNMENT_LEADING);
        let _ = tf_sub.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
        ui::text(
            &rt,
            &tr_pick(
                "Busca ícones open-source do macOS sob demanda sem baixar todo o repositório.",
                "Search open-source macOS icons on demand without downloading the full repo.",
            ),
            &tf_sub,
            rf(card.left + 16.0, card.top + 36.0, card.right - 220.0, card.bottom - 10.0),
            &br.cast().unwrap(),
        );

        let en_lbl = tr_pick("Ativar Catálogo Online", "Enable Online Catalog");
        let ew = (ui::text_width(&ui::fmt(12.0, DWRITE_FONT_WEIGHT_MEDIUM), &en_lbl) + 28.0).max(168.0);
        p.r_enable = rf(card.right - 16.0 - ew, card.top + 25.0, card.right - 16.0, card.top + 55.0);
        draw_pill(&dc, &br, p.r_enable, &en_lbl, true, p.hover == Hit::EnableOnlineBtn, p.press == Hit::EnableOnlineBtn, dark);

        // Local saved icons header
        br.SetColor(&ink2);
        let tf_sec = ui::format(12.0, DWRITE_FONT_WEIGHT_MEDIUM, false, DWRITE_TEXT_ALIGNMENT_LEADING);
        let sec_y = card.bottom + 14.0;
        let sec_txt = if p.local_icons.is_empty() {
            tr_pick("Nenhum ícone salvo localmente ainda. Clique em Arquivo Local… para escolher .icns, .png ou .ico.", "No saved local icons yet. Click Local File… to pick .icns, .png, or .ico.")
        } else {
            tr_pick("Ícones locais salvos (%APPDATA%\\Shell\\icones-dock):", "Saved local icons (%APPDATA%\\Shell\\icones-dock):")
        };
        ui::text(&rt, &sec_txt, &tf_sec, rf(24.0, sec_y, W - 24.0, sec_y + 22.0), &br.cast().unwrap());

        // Local icon grid
        let local_top = sec_y + 28.0;
        let clip_r = rf(16.0, local_top, W - 16.0, GRID_BOTTOM);
        dc.PushAxisAlignedClip(&clip_r, D2D1_ANTIALIAS_MODE_ALIASED);
        for (i, (label, path)) in p.local_icons.iter().enumerate() {
            let row = i / COLS;
            let col_i = i % COLS;
            let x = GRID_PAD_X + col_i as f32 * CELL_W;
            let y = local_top + row as f32 * CELL_H - p.scroll_y;
            if y + CELL_H < local_top || y > GRID_BOTTOM {
                continue;
            }
            let cell = rf(x + 4.0, y + 4.0, x + CELL_W - 4.0, y + CELL_H - 4.0);
            if p.hover == Hit::LocalTile(i) {
                br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.12) } else { col(0.0, 0.0, 0.0, 0.07) });
                dc.FillRoundedRectangle(&comum::rr(cell, 10.0, 10.0), &br);
            }
            if let Some(img) = p.thumbs.get(path) {
                if let Some(bmp) = ui::bitmap(&rt, img.w, img.h, &img.px) {
                    let ix = x + (CELL_W - 56.0) / 2.0;
                    let iy = y + 10.0;
                    rt.DrawBitmap(&bmp, Some(&rf(ix, iy, ix + 56.0, iy + 56.0)), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
                }
            }
            br.SetColor(&ink1);
            let tf_lbl = ui::format(11.0, DWRITE_FONT_WEIGHT_NORMAL, false, DWRITE_TEXT_ALIGNMENT_CENTER);
            ui::text(&rt, label, &tf_lbl, rf(x + 6.0, y + 72.0, x + CELL_W - 6.0, y + 96.0), &br.cast().unwrap());
        }
        dc.PopAxisAlignedClip();
    } else {
        p.r_enable = rf(0.0, 0.0, 0.0, 0.0);

        // Toolbar: Search bar + Tabs + Refresh
        let has_mi = icones_online::has_macosicons_key();
        let mut right_x = W - 18.0;

        // Refresh button
        p.r_refresh = rf(right_x - 30.0, HEADER_H + 10.0, right_x, HEADER_H + 38.0);
        draw_pill(&dc, &br, p.r_refresh, "↻", false, p.hover == Hit::RefreshBtn, p.press == Hit::RefreshBtn, dark);
        right_x = p.r_refresh.left - 8.0;

        if has_mi {
            let mi_w = 104.0;
            p.r_tab_mi = rf(right_x - mi_w, HEADER_H + 10.0, right_x, HEADER_H + 38.0);
            draw_pill(&dc, &br, p.r_tab_mi, "macOSicons", p.tab == SourceTab::MacOSicons, p.hover == Hit::TabMacOSicons, p.press == Hit::TabMacOSicons, dark);
            right_x = p.r_tab_mi.left - 6.0;
        } else {
            p.r_tab_mi = rf(0.0, 0.0, 0.0, 0.0);
        }

        let gh_w = 72.0;
        p.r_tab_gh = rf(right_x - gh_w, HEADER_H + 10.0, right_x, HEADER_H + 38.0);
        draw_pill(&dc, &br, p.r_tab_gh, "GitHub", p.tab == SourceTab::GitHub, p.hover == Hit::TabGitHub, p.press == Hit::TabGitHub, dark);
        right_x = p.r_tab_gh.left - 8.0;

        if p.tab == SourceTab::MacOSicons {
            let go_lbl = tr_pick("Buscar", "Search");
            let gw = 66.0;
            p.r_go = rf(right_x - gw, HEADER_H + 10.0, right_x, HEADER_H + 38.0);
            draw_pill(&dc, &br, p.r_go, &go_lbl, true, p.hover == Hit::SearchGo, p.press == Hit::SearchGo, dark);
            right_x = p.r_go.left - 8.0;
        } else {
            p.r_go = rf(0.0, 0.0, 0.0, 0.0);
        }

        p.r_search = rf(18.0, HEADER_H + 10.0, right_x, HEADER_H + 38.0);
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.10) } else { col(1.0, 1.0, 1.0, 0.72) });
        dc.FillRoundedRectangle(&comum::rr(p.r_search, 8.0, 8.0), &br);
        br.SetColor(&if p.search_focused {
            col(0.08, 0.52, 0.98, 0.9)
        } else if dark {
            col(1.0, 1.0, 1.0, 0.18)
        } else {
            col(0.0, 0.0, 0.0, 0.15)
        });
        dc.DrawRoundedRectangle(&comum::rr(p.r_search, 8.0, 8.0), &br, if p.search_focused { 1.5 } else { 1.0 }, None);

        let tf_search = ui::fmt(13.0, DWRITE_FONT_WEIGHT_NORMAL);
        if p.search.is_empty() {
            br.SetColor(&ink2);
            ui::text(
                &rt,
                &tr_pick("Buscar ícone (ex.: Discord, Chrome, VS Code)…", "Search icons (e.g. Discord, Chrome, VS Code)…"),
                &tf_search,
                rf(p.r_search.left + 10.0, p.r_search.top, p.r_search.right - 28.0, p.r_search.bottom),
                &br.cast().unwrap(),
            );
            p.r_clear = rf(0.0, 0.0, 0.0, 0.0);
        } else {
            let Ok(sel_b) = dc.CreateSolidColorBrush(&col(0.08, 0.48, 0.96, 0.35), None) else { return };
            let Ok(car_b) = dc.CreateSolidColorBrush(&ink1, None) else { return };
            br.SetColor(&ink1);
            p.search.draw(
                &rt,
                ui::dw(),
                &tf_search,
                rf(p.r_search.left + 8.0, p.r_search.top + 3.0, p.r_search.right - 26.0, p.r_search.bottom - 3.0),
                &br.clone().cast().unwrap(),
                &sel_b.cast().unwrap(),
                &car_b.cast().unwrap(),
                p.search_focused && p.active,
                false,
            );
            p.r_clear = rf(p.r_search.right - 24.0, p.r_search.top + 3.0, p.r_search.right - 4.0, p.r_search.bottom - 3.0);
            br.SetColor(&ink2);
            let tf_x = ui::format(12.0, DWRITE_FONT_WEIGHT_BOLD, false, DWRITE_TEXT_ALIGNMENT_CENTER);
            ui::text(&rt, "×", &tf_x, p.r_clear, &br.cast().unwrap());
        }

        // Scrollable icon grid
        let clip_r = rf(12.0, GRID_TOP, W - 12.0, GRID_BOTTOM);
        dc.PushAxisAlignedClip(&clip_r, D2D1_ANTIALIAS_MODE_ALIASED);
        let n = active_len();
        if n == 0 {
            br.SetColor(&ink2);
            let msg = if p.catalog_loading || p.mi_loading {
                tr_pick("Carregando ícones…", "Loading icons…")
            } else if p.tab == SourceTab::MacOSicons {
                tr_pick("Pressione Enter ou Buscar para pesquisar no macOSicons.com.", "Press Enter or Search to query macOSicons.com.")
            } else {
                tr_pick("Nenhum ícone encontrado para essa busca.", "No icons match your search.")
            };
            let tf_empty = ui::format(13.0, DWRITE_FONT_WEIGHT_NORMAL, false, DWRITE_TEXT_ALIGNMENT_CENTER);
            ui::text(&rt, &msg, &tf_empty, rf(30.0, GRID_TOP + 60.0, W - 30.0, GRID_TOP + 120.0), &br.cast().unwrap());
        } else {
            let ph_bg = if dark { col(1.0, 1.0, 1.0, 0.08) } else { col(0.0, 0.0, 0.0, 0.06) };
            let tf_lbl = ui::format(11.0, DWRITE_FONT_WEIGHT_NORMAL, false, DWRITE_TEXT_ALIGNMENT_CENTER);
            let tf_src = ui::format(9.5, DWRITE_FONT_WEIGHT_NORMAL, false, DWRITE_TEXT_ALIGNMENT_CENTER);
            if let Ok(dots) = ui::dw().CreateEllipsisTrimmingSign(&tf_lbl) {
                let tr_ = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
                let _ = tf_lbl.SetTrimming(&tr_, &dots);
            }

            for idx in 0..n {
                let row = idx / COLS;
                let col_i = idx % COLS;
                let x = GRID_PAD_X + col_i as f32 * CELL_W;
                let y = GRID_TOP + row as f32 * CELL_H - p.scroll_y;
                if y + CELL_H < GRID_TOP || y > GRID_BOTTOM {
                    continue;
                }
                let Some(entry) = active_entry(idx) else { continue };
                let cell = rf(x + 4.0, y + 4.0, x + CELL_W - 4.0, y + CELL_H - 4.0);
                let is_hov = p.hover == Hit::Tile(idx);
                let is_prs = p.press == Hit::Tile(idx);
                if is_hov || is_prs {
                    br.SetColor(&if dark {
                        col(1.0, 1.0, 1.0, if is_prs { 0.22 } else { 0.13 })
                    } else {
                        col(0.0, 0.0, 0.0, if is_prs { 0.14 } else { 0.07 })
                    });
                    dc.FillRoundedRectangle(&comum::rr(cell, 10.0, 10.0), &br);
                }
                let ix = x + (CELL_W - 54.0) / 2.0;
                let iy = y + 8.0;
                if let Some(img) = p.thumbs.get(&entry.thumb_url) {
                    if let Some(bmp) = ui::bitmap(&rt, img.w, img.h, &img.px) {
                    rt.DrawBitmap(&bmp, Some(&rf(ix, iy, ix + 54.0, iy + 54.0)), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
                    }
                } else {
                    br.SetColor(&ph_bg);
                    dc.FillRoundedRectangle(&comum::rr(rf(ix, iy, ix + 54.0, iy + 54.0), 12.0, 12.0), &br);
                }
                br.SetColor(&ink1);
                ui::text(&rt, &entry.name, &tf_lbl, rf(x + 6.0, y + 66.0, x + CELL_W - 6.0, y + 83.0), &br.cast().unwrap());
                br.SetColor(&ink2);
                ui::text(&rt, &entry.source, &tf_src, rf(x + 6.0, y + 83.0, x + CELL_W - 6.0, y + 97.0), &br.cast().unwrap());
            }
        }
        dc.PopAxisAlignedClip();
    }

    // Status bar + macOSicons pagination/sort/web controls
    let mut status_right = W - 18.0;
    if p.online_enabled && p.tab == SourceTab::MacOSicons {
        let bar_top = H - 30.0;
        let bar_bot = H - 6.0;
        let tf_btn = ui::fmt(11.5, DWRITE_FONT_WEIGHT_MEDIUM);

        let web_lbl = "Web ↗";
        let ww = (ui::text_width(&tf_btn, web_lbl) + 18.0).max(58.0);
        p.r_mi_web = rf(status_right - ww, bar_top, status_right, bar_bot);
        draw_pill(&dc, &br, p.r_mi_web, web_lbl, false, p.hover == Hit::MiWebBtn, p.press == Hit::MiWebBtn, dark);
        status_right = p.r_mi_web.left - 6.0;

        let sort_lbl = mi_sort_label(p.mi_sort);
        let sw = (ui::text_width(&tf_btn, &sort_lbl) + 20.0).max(74.0);
        p.r_mi_sort = rf(status_right - sw, bar_top, status_right, bar_bot);
        draw_pill(&dc, &br, p.r_mi_sort, &sort_lbl, false, p.hover == Hit::MiSortBtn, p.press == Hit::MiSortBtn, dark);
        status_right = p.r_mi_sort.left - 6.0;

        if p.mi_has_more && !p.mi_loading {
            let more_lbl = tr_pick("Carregar mais", "Load More");
            let mw = (ui::text_width(&tf_btn, &more_lbl) + 20.0).max(86.0);
            p.r_mi_more = rf(status_right - mw, bar_top, status_right, bar_bot);
            draw_pill(&dc, &br, p.r_mi_more, &more_lbl, true, p.hover == Hit::MiLoadMore, p.press == Hit::MiLoadMore, dark);
            status_right = p.r_mi_more.left - 8.0;
        } else {
            p.r_mi_more = rf(0.0, 0.0, 0.0, 0.0);
        }
    } else {
        p.r_mi_more = rf(0.0, 0.0, 0.0, 0.0);
        p.r_mi_sort = rf(0.0, 0.0, 0.0, 0.0);
        p.r_mi_web = rf(0.0, 0.0, 0.0, 0.0);
    }

    br.SetColor(&ink2);
    let tf_st = ui::format(11.0, DWRITE_FONT_WEIGHT_NORMAL, false, DWRITE_TEXT_ALIGNMENT_LEADING);
    if let Ok(dots) = ui::dw().CreateEllipsisTrimmingSign(&tf_st) {
        let tr_ = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
        let _ = tf_st.SetTrimming(&tr_, &dots);
    }
    ui::text(&rt, &p.status, &tf_st, rf(18.0, H - 30.0, status_right, H - 6.0), &br.cast().unwrap());
}

fn paint() {
    let p = st();
    if p.wnd.0.is_null() || !unsafe { IsWindowVisible(p.wnd).as_bool() } {
        return;
    }
    let k = sc();
    let (wpx, hpx) = ((W * k).round() as i32, (H * k).round() as i32);
    let Some(dc) = ui::gpu_begin(&mut p.s, wpx, hpx, k) else { return };
    unsafe { paint_on(&dc) };
    ui::gpu_end(&mut p.s);

    let dark = ui::dark();
    if p.glass {
        let tint = if liquid::leopard() {
            col(0.91, 0.91, 0.91, 1.0)
        } else if dark {
            col(0.12, 0.12, 0.14, 0.72)
        } else {
            col(0.94, 0.94, 0.96, 0.56)
        };
        backdrop::set_pieces(
            p.back,
            wpx as f32,
            hpx as f32,
            &[backdrop::Piece { r: rf(0.0, 0.0, wpx as f32, hpx as f32), radius: radius() * k, ..Default::default() }],
            tint,
            if liquid::leopard() { 0.0 } else { 30.0 },
        );
    }
    let mo = anim::panel_in(anim::now() - p.open_at);
    ui::gpu_motion(&p.s, mo.scale, wpx as f32 / 2.0, hpx as f32 / 2.0, mo.fade);
    if p.glass {
        backdrop::fade(p.back, mo.fade, mo.scale, wpx as f32 / 2.0, hpx as f32 / 2.0);
    }
}

fn close() {
    let p = st();
    p.gen = p.gen.wrapping_add(1);
    p.applying = false;
    unsafe {
        let _ = ShowWindow(p.wnd, SW_HIDE);
        let _ = ShowWindow(p.back, SW_HIDE);
    }
    p.hover = Hit::None;
    p.press = Hit::None;
}

fn hit_test(pt_: Ponto) -> Hit {
    let p = st();
    if inside(p.r_close, pt_) {
        return Hit::Close;
    }
    if inside(p.r_local, pt_) {
        return Hit::LocalBtn;
    }
    if !p.online_enabled {
        if inside(p.r_enable, pt_) {
            return Hit::EnableOnlineBtn;
        }
        let local_top = HEADER_H + 12.0 + 80.0 + 14.0 + 28.0;
        if pt_.y >= local_top && pt_.y < GRID_BOTTOM {
            for i in 0..p.local_icons.len() {
                let row = i / COLS;
                let col_i = i % COLS;
                let x = GRID_PAD_X + col_i as f32 * CELL_W;
                let y = local_top + row as f32 * CELL_H - p.scroll_y;
                if inside(rf(x + 4.0, y + 4.0, x + CELL_W - 4.0, y + CELL_H - 4.0), pt_) {
                    return Hit::LocalTile(i);
                }
            }
        }
        return Hit::None;
    }
    if inside(p.r_refresh, pt_) {
        return Hit::RefreshBtn;
    }
    if inside(p.r_tab_mi, pt_) {
        return Hit::TabMacOSicons;
    }
    if inside(p.r_tab_gh, pt_) {
        return Hit::TabGitHub;
    }
    if inside(p.r_go, pt_) {
        return Hit::SearchGo;
    }
    if inside(p.r_clear, pt_) {
        return Hit::SearchClear;
    }
    if inside(p.r_search, pt_) {
        return Hit::SearchBox;
    }
    if inside(p.r_mi_more, pt_) {
        return Hit::MiLoadMore;
    }
    if inside(p.r_mi_sort, pt_) {
        return Hit::MiSortBtn;
    }
    if inside(p.r_mi_web, pt_) {
        return Hit::MiWebBtn;
    }
    if pt_.y >= GRID_TOP && pt_.y < GRID_BOTTOM {
        let n = active_len();
        for i in 0..n {
            let row = i / COLS;
            let col_i = i % COLS;
            let x = GRID_PAD_X + col_i as f32 * CELL_W;
            let y = GRID_TOP + row as f32 * CELL_H - p.scroll_y;
            if inside(rf(x + 4.0, y + 4.0, x + CELL_W - 4.0, y + CELL_H - 4.0), pt_) {
                return Hit::Tile(i);
            }
        }
    }
    Hit::None
}

fn on_click(what: Hit, pos: Ponto, shift: bool) {
    let p = st();
    match what {
        Hit::Close => close(),
        Hit::LocalBtn => {
            let (name, exe) = (p.app_name.clone(), p.app_exe.clone());
            close();
            std::thread::spawn(move || apps::pick_local_icon(name, exe));
        }
        Hit::EnableOnlineBtn => {
            shell::set_setting(icones_online::KEY_ONLINE, "1");
            p.online_enabled = true;
            p.search_focused = true;
            spawn_catalog_load(false);
            paint();
        }
        Hit::TabGitHub => {
            p.tab = SourceTab::GitHub;
            p.scroll_y = 0.0;
            ensure_visible_thumbs();
            paint();
        }
        Hit::TabMacOSicons => {
            p.tab = SourceTab::MacOSicons;
            p.scroll_y = 0.0;
            if p.mi_results.is_empty() {
                spawn_macosicons_search(1, false, false);
            } else {
                ensure_visible_thumbs();
                paint();
            }
        }
        Hit::RefreshBtn => {
            if p.tab == SourceTab::GitHub {
                spawn_catalog_load(true);
            } else {
                spawn_macosicons_search(1, false, true);
            }
            paint();
        }
        Hit::SearchBox => {
            p.search_focused = true;
            let tf = ui::fmt(13.0, DWRITE_FONT_WEIGHT_NORMAL);
            p.search.click(ui::dw(), &tf, pos, shift);
            paint();
        }
        Hit::SearchClear => {
            p.search_focused = true;
            p.search.set_text("", false);
            if p.tab == SourceTab::GitHub {
                refilter();
                ensure_visible_thumbs();
            }
            paint();
        }
        Hit::SearchGo => spawn_macosicons_search(1, false, false),
        Hit::MiLoadMore => {
            if p.mi_has_more && !p.mi_loading {
                spawn_macosicons_search(p.mi_page.saturating_add(1).max(1), true, false);
            }
        }
        Hit::MiSortBtn => {
            p.mi_sort = p.mi_sort.next();
            if !p.search.string().trim().is_empty() || !p.mi_query.is_empty() {
                spawn_macosicons_search(1, false, false);
            } else {
                paint();
            }
        }
        Hit::MiWebBtn => {
            let q = p.search.string();
            let q = if q.trim().is_empty() { p.mi_query.as_str() } else { q.as_str() };
            let url = icones_online::macosicons_web_url(q);
            if url.starts_with("https://macosicons.com/") {
                unsafe {
                    ShellExecuteW(None, w!("open"), &HSTRING::from(url.as_str()), None, None, SW_SHOWNORMAL);
                }
            }
        }
        Hit::Tile(idx) => {
            if let Some(entry) = active_entry(idx) {
                apply_online_icon(entry);
            }
        }
        Hit::LocalTile(idx) => {
            if let Some((_, path)) = p.local_icons.get(idx).cloned() {
                apply_local_icon_file(path);
            }
        }
        Hit::None => {}
    }
}

unsafe extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    let p = st();
    match m {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(h, &mut ps);
            let _ = EndPaint(h, &ps);
            paint();
            LRESULT(0)
        }
        WM_IP_FRAME => {
            ui::frame_ack(h, WM_IP_FRAME);
            paint();
            if anim::panel_in(anim::now() - p.open_at).done {
                ui::frame_clock(h, WM_IP_FRAME, false);
            }
            LRESULT(0)
        }
        WM_IP_CATALOG => {
            let boxed = Box::from_raw(l.0 as *mut (u64, std::result::Result<icones_online::Catalog, String>));
            let (gen, res) = *boxed;
            if gen == p.gen {
                p.catalog_loading = false;
                match res {
                    Ok(cat) => {
                        p.status = format!("{} {} ({})", cat.icons.len(), tr_pick("ícones prontos", "icons ready"), cat.base_url);
                        p.catalog = cat.icons;
                        refilter();
                        ensure_visible_thumbs();
                    }
                    Err(e) => {
                        p.status = format!("{} {e}", tr_pick("Erro ao carregar catálogo:", "Catalog load error:"));
                        log!("iconpicker: erro catálogo: {e}");
                    }
                }
                paint();
            }
            LRESULT(0)
        }
        WM_IP_MACOSICONS => {
            let boxed = Box::from_raw(l.0 as *mut (u64, bool, std::result::Result<MacOSiconsPage, String>));
            let (gen, append, res) = *boxed;
            if gen == p.gen {
                p.mi_loading = false;
                match res {
                    Ok(pg) => {
                        let page_has_more = if append {
                            let existing: HashSet<String> = p.mi_results.iter().map(|e| e.id.clone()).collect();
                            let mut added = 0usize;
                            for hit in &pg.hits {
                                if !existing.contains(&hit.id) {
                                    p.mi_results.push(hit.clone());
                                    added += 1;
                                }
                            }
                            added > 0 && pg.has_more(p.mi_results.len())
                        } else {
                            p.mi_results = pg.hits.clone();
                            p.scroll_y = 0.0;
                            pg.has_more(p.mi_results.len())
                        };
                        p.mi_page = pg.page;
                        p.mi_total_pages = pg.total_pages;
                        p.mi_total_hits = pg.total_hits;
                        p.mi_has_more = page_has_more;

                        let cache_note = if pg.from_cache { " · cache" } else { "" };
                        p.status = if pg.total_hits > 0 && pg.total_pages > 0 {
                            format!(
                                "macOSicons: {}/{} (p. {}/{}{})",
                                p.mi_results.len(),
                                pg.total_hits,
                                pg.page,
                                pg.total_pages,
                                cache_note
                            )
                        } else if pg.total_hits > 0 {
                            format!("macOSicons: {}/{}{}", p.mi_results.len(), pg.total_hits, cache_note)
                        } else {
                            format!(
                                "macOSicons: {} {} (p. {}{})",
                                p.mi_results.len(),
                                tr_pick("resultados", "results"),
                                pg.page,
                                cache_note
                            )
                        };
                        ensure_visible_thumbs();
                    }
                    Err(e) => {
                        p.status = format!("macOSicons: {e}");
                    }
                }
                paint();
            }
            LRESULT(0)
        }
        WM_IP_THUMB => {
            let boxed = Box::from_raw(l.0 as *mut (u64, String, Option<ui::Img>));
            let (gen, key, img) = *boxed;
            p.pending_thumbs.remove(&key);
            if gen == p.gen {
                if let Some(im) = img {
                    if p.thumbs.len() >= MAX_THUMB_CACHE {
                        if let Some(k_old) = p.thumbs.keys().next().cloned() {
                            p.thumbs.remove(&k_old);
                        }
                    }
                    p.thumbs.insert(key, im);
                    paint();
                }
            }
            LRESULT(0)
        }
        WM_IP_APPLIED => {
            let boxed = Box::from_raw(l.0 as *mut (u64, bool, String));
            let (gen, ok, err) = *boxed;
            if gen == p.gen {
                p.applying = false;
                if ok {
                    close();
                } else {
                    p.status = err;
                    paint();
                }
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            p.active = w_.0 & 0xFFFF != WA_INACTIVE as usize;
            paint();
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = w_.0 as u16;
            if vk == VK_ESCAPE.0 || (vk == 'W' as u16 && GetKeyState(VK_CONTROL.0 as i32) < 0) {
                close();
                return LRESULT(0);
            }
            if p.online_enabled && p.search_focused {
                if vk == VK_RETURN.0 && p.tab == SourceTab::MacOSicons {
                    spawn_macosicons_search(1, false, false);
                    return LRESULT(0);
                }
                let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
                let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
                if p.search.on_key(vk, shift, ctrl) {
                    if p.tab == SourceTab::GitHub {
                        refilter();
                        ensure_visible_thumbs();
                    }
                    paint();
                    return LRESULT(0);
                }
            }
            LRESULT(0)
        }
        WM_CHAR => {
            if p.online_enabled && p.search_focused {
                let c = w_.0 as u16;
                if c >= 32 && c != 127 && GetKeyState(VK_CONTROL.0 as i32) >= 0 {
                    p.search.on_char(c);
                    if p.tab == SourceTab::GitHub {
                        refilter();
                        ensure_visible_thumbs();
                    }
                    paint();
                }
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = (w_.0 >> 16) as i16 as f32;
            p.scroll_y = (p.scroll_y - delta * 0.45).clamp(0.0, max_scroll());
            ensure_visible_thumbs();
            paint();
            LRESULT(0)
        }
        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP => {
            let k = sc();
            let pos = pt(get_x_lparam(l) as f32 / k, get_y_lparam(l) as f32 / k);
            let ht = hit_test(pos);
            if m == WM_LBUTTONDOWN {
                if ht == Hit::None && pos.y < HEADER_H {
                    let _ = ReleaseCapture();
                    SendMessageW(h, WM_NCLBUTTONDOWN, WPARAM(HTCAPTION as usize), LPARAM(0));
                    return LRESULT(0);
                }
                p.search_focused = ht == Hit::SearchBox;
                p.press = ht;
                SetCapture(h);
            } else if m == WM_LBUTTONUP {
                let was = p.press;
                p.press = Hit::None;
                let _ = ReleaseCapture();
                if was != Hit::None && was == ht {
                    let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
                    on_click(ht, pos, shift);
                    if ht == Hit::Close || ht == Hit::LocalBtn {
                        return LRESULT(0);
                    }
                }
            } else {
                let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut t);
            }
            if ht != p.hover || m != WM_MOUSEMOVE {
                p.hover = ht;
                paint();
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if p.hover != Hit::None && p.press == Hit::None {
                p.hover = Hit::None;
                paint();
            }
            LRESULT(0)
        }
        WM_MOVE => {
            if IsWindowVisible(p.back).as_bool() {
                let mut r = RECT::default();
                let _ = GetWindowRect(h, &mut r);
                let _ = SetWindowPos(p.back, None, r.left, r.top, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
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

unsafe extern "system" fn back_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    DefWindowProcW(h, m, w_, l)
}

pub fn create(hi: HINSTANCE) -> bool {
    let p = st();
    unsafe {
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(back_proc), hInstance: hi, lpszClassName: w!("ShellIconPickerFundo"), ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hi, lpszClassName: w!("ShellIconPicker"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() });
        p.back = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP, w!("ShellIconPickerFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        if p.back.0.is_null() {
            return false;
        }
        p.glass = backdrop::attach(p.back);
        let corner: u32 = if p.glass { 1 } else { 2 };
        if !p.glass {
            let _ = DestroyWindow(p.back);
            p.back = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("ShellIconPickerFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
            ui::acrylic(p.back, if ui::dark() { 0xE020_1E1E } else { 0xE0F6_F6F6 });
        }
        let _ = DwmSetWindowAttribute(p.back, DWMWINDOWATTRIBUTE(33), &corner as *const _ as *const _, 4);
        let none: u32 = 0xFFFF_FFFE;
        let _ = DwmSetWindowAttribute(p.back, DWMWINDOWATTRIBUTE(34), &none as *const _ as *const _, 4);
        p.wnd = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP, w!("ShellIconPicker"), w!("Alterar Ícone"), WS_POPUP, 0, 0, 10, 10, p.back, None, hi, None).unwrap_or_default();
        if p.wnd.0.is_null() {
            return false;
        }
    }
    apps::ours().push(p.wnd);
    apps::ours().push(p.back);
    p.s.hwnd = p.wnd;
    CREATED.store(true, Ordering::Relaxed);
    true
}

pub fn show(name: &str, exe: &str) -> bool {
    if !CREATED.load(Ordering::Relaxed) {
        return false;
    }
    let p = st();
    p.gen = p.gen.wrapping_add(1);
    p.app_name = name.to_string();
    p.app_exe = exe.to_string();
    shell::espera_ajustes();
    p.online_enabled = icones_online::enabled();
    let cur_url = icones_online::catalog_url();
    if p.loaded_url != cur_url {
        p.catalog.clear();
        p.filtered.clear();
        p.loaded_url = cur_url;
    }
    p.tab = SourceTab::GitHub;
    p.search.set_text(name, true);
    p.search_focused = p.online_enabled;
    p.scroll_y = 0.0;
    p.hover = Hit::None;
    p.press = Hit::None;
    p.applying = false;
    p.catalog_loading = false;
    p.mi_loading = false;
    p.mi_results.clear();
    p.mi_query.clear();
    p.mi_page = 0;
    p.mi_total_pages = 0;
    p.mi_total_hits = 0;
    p.mi_has_more = false;
    p.pending_thumbs.clear();

    refresh_local_icons();
    for (_, path) in p.local_icons.iter().take(24).cloned() {
        if !p.thumbs.contains_key(&path) {
            if let Some(im) = ui::load_photo(&path, 128) {
                p.thumbs.insert(path, im);
            }
        }
    }

    if p.online_enabled {
        if p.catalog.is_empty() {
            spawn_catalog_load(false);
        } else {
            p.status = format!("{} {}", p.catalog.len(), tr_pick("ícones no catálogo", "icons in catalog"));
            refilter();
            ensure_visible_thumbs();
        }
    } else {
        p.status = tr_pick("Modo local ativo (catálogo online desligado por padrão).", "Local mode active (online catalog off by default).");
    }

    unsafe {
        if !IsWindowVisible(p.wnd).as_bool() {
            let k = sc();
            let (wpx, hpx) = ((W * k).round() as i32, (H * k).round() as i32);
            let mut c = POINT::default();
            let _ = GetCursorPos(&mut c);
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(MonitorFromPoint(c, MONITOR_DEFAULTTOPRIMARY), &mut mi);
            let (x, y) = ((mi.rcWork.left + mi.rcWork.right - wpx) / 2, mi.rcWork.top + (mi.rcWork.bottom - mi.rcWork.top - hpx) / 5);
            let _ = SetWindowPos(p.back, HWND_TOP, x, y, wpx, hpx, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            let _ = SetWindowPos(p.wnd, HWND_TOP, x, y, wpx, hpx, SWP_NOACTIVATE);
            p.open_at = anim::now();
            let _ = ShowWindow(p.wnd, SW_SHOW);
            paint();
            ui::frame_clock(p.wnd, WM_IP_FRAME, true);
        }
        let fg = GetForegroundWindow();
        let ft = if fg.0.is_null() { 0 } else { GetWindowThreadProcessId(fg, None) };
        let me = GetCurrentThreadId();
        let att = ft != 0 && ft != me && AttachThreadInput(me, ft, true).as_bool();
        let _ = SetWindowPos(p.back, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        let _ = SetForegroundWindow(p.wnd);
        let _ = SetFocus(p.wnd);
        if att {
            let _ = AttachThreadInput(me, ft, false);
        }
    }
    p.active = true;
    paint();
    true
}
