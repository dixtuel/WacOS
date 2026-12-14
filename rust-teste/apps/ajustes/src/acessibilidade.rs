use std::cell::Cell;
use std::ffi::c_void;
use std::mem::size_of;

use comum::windows::Win32::System::Diagnostics::ToolHelp::*;
use comum::windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use comum::windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use comum::windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, TerminateProcess,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
};
use comum::windows::Win32::UI::Accessibility::*;

use crate::*;

const ACCESS: &str = r"Software\Microsoft\Accessibility";
const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
const SCROLLBARS: &str = r"Control Panel\Accessibility";
const FILTERS: &str = r"Software\Microsoft\ColorFiltering";
const MAGNIFIER: &str = r"Software\Microsoft\ScreenMagnifier";
const AUDIO: &str = r"Software\Microsoft\Multimedia\Audio\Accessibility";
const CURSORS: &str = r"Control Panel\Cursors";
// Windows 11 cursor-size action. pvParam contains the base size in pixels.
const SET_CURSOR_SIZE: SYSTEM_PARAMETERS_INFO_ACTION = SYSTEM_PARAMETERS_INFO_ACTION(0x2029);
const UPDATE: SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS =
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(SPIF_UPDATEINIFILE.0 | SPIF_SENDCHANGE.0);

fn read(key: &str, name: &str, default: u32) -> u32 {
    sistema::reg_dword(HKEY_CURRENT_USER, key, name, default)
}

fn notify(area: &str) {
    let area = wz(area);
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(area.as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            100,
            None,
        );
    }
}

fn write(key: &str, name: &str, value: u32) -> bool {
    if modo_foto() {
        return false;
    }
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            pc(&wz(key)),
            pc(&wz(name)),
            REG_DWORD.0,
            Some((&value as *const u32).cast()),
            size_of::<u32>() as u32,
        )
        .is_ok()
    }
}

fn reg_toggle(
    label: &str,
    key: &'static str,
    name: &'static str,
    default: u32,
    inverted: bool,
    area: &'static str,
) -> Row {
    toggle(
        label,
        move || (read(key, name, default) != 0) ^ inverted,
        move |on| {
            if write(key, name, u32::from(on ^ inverted)) {
                notify(area);
            }
        },
        "",
    )
}

fn spi_get<T>(action: SYSTEM_PARAMETERS_INFO_ACTION, size: u32, state: &mut T) -> bool {
    unsafe {
        SystemParametersInfoW(
            action,
            size,
            Some((state as *mut T).cast()),
            Default::default(),
        )
        .is_ok()
    }
}

fn spi_set(action: SYSTEM_PARAMETERS_INFO_ACTION, size: u32, value: *mut c_void) -> bool {
    !modo_foto() && unsafe { SystemParametersInfoW(action, size, Some(value), UPDATE).is_ok() }
}

fn spi_bool(action: SYSTEM_PARAMETERS_INFO_ACTION, default: bool) -> bool {
    let mut value = BOOL::from(default);
    spi_get(action, 0, &mut value);
    value.as_bool()
}

// Keep the settings for the Windows shortcuts and other flags when changing the on/off bit.
macro_rules! feature_toggle {
    ($label:expr, $ty:ident, $get:expr, $set:expr, $flag:expr) => {
        feature_toggle!($label, $ty, $get, $set, $flag, "")
    };
    // com aviso: ligar pede confirmação antes (as Teclas de filtragem fazem o teclado parecer morto)
    ($label:expr, $ty:ident, $get:expr, $set:expr, $flag:expr, $warn:expr) => {{
        let size = size_of::<$ty>() as u32;
        toggle(
            $label,
            move || {
                let mut state = $ty {
                    cbSize: size,
                    ..Default::default()
                };
                spi_get($get, size, &mut state) && state.dwFlags & $flag == $flag
            },
            move |on| {
                let warn: &str = $warn;
                if on && !warn.is_empty() && !crate::storage::confirm($label, warn) {
                    rebuild();
                    return;
                }
                let mut state = $ty {
                    cbSize: size,
                    ..Default::default()
                };
                if spi_get($get, size, &mut state) {
                    state.dwFlags =
                        (state.dwFlags & !$flag) | if on { $flag } else { Default::default() };
                    spi_set($set, size, (&mut state as *mut $ty).cast());
                }
            },
            "",
        )
    }};
}

fn subpage(rows: Vec<Row>, fallback: &str) -> Page {
    Page {
        groups: vec![
            g0(rows),
            g0(vec![uri(
                "Mais ajustes do Windows…",
                fallback,
                0xE713,
                C_GRAY,
            )]),
        ],
        refresh_when_idle: Some(Rc::new(|| false)),
        ..Default::default()
    }
}

fn sublink(title: &'static str, f: fn() -> Page, icon: u16, color: u32) -> Row {
    link(title, move || push_page(title, f), icon, color)
}

pub fn page() -> Page {
    Page {
        groups: vec![
            g(
                vec![
                    sublink("Narrador", narrator, 0xE7F5, C_DARK),
                    sublink("Lupa", magnifier, 0xE71E, C_DARK),
                    sublink("Tela", display, 0xE7F4, C_BLUE),
                    link(
                        "Tamanho do Texto",
                        || {
                            TEXT_DRAFT.set(None);
                            push_page("Tamanho do Texto", text_size);
                        },
                        0xE8D2,
                        C_BLUE,
                    ),
                    sublink("Filtros de Cor", color_filters, 0xE790, C_ORANGE),
                ],
                "Visão",
                "",
            ),
            g(
                vec![
                    sublink("Áudio", audio, 0xE767, C_PINK),
                    sublink("Legendas", captions, 0xE7F0, C_GRAY),
                ],
                "Audição",
                "",
            ),
            g(
                vec![
                    sublink("Controle por Voz", voice, 0xE720, C_BLUE),
                    sublink("Teclado", keyboard, 0xE765, C_GRAY),
                    link(
                        "Ponteiro do Mouse",
                        || {
                            POINTER_DRAFT.set(None);
                            push_page("Ponteiro do Mouse", pointer);
                        },
                        0xE962,
                        C_GRAY,
                    ),
                ],
                "Motor",
                "",
            ),
        ],
        refresh_when_idle: Some(Rc::new(|| false)),
        ..Default::default()
    }
}

fn active_label(active: bool) -> String {
    tr(if active { "Ativado" } else { "Desativado" })
}

fn high_contrast() -> bool {
    let size = size_of::<HIGHCONTRASTW>() as u32;
    let mut state = HIGHCONTRASTW {
        cbSize: size,
        ..Default::default()
    };
    spi_get(SPI_GETHIGHCONTRAST, size, &mut state)
        && state.dwFlags & HCF_HIGHCONTRASTON == HCF_HIGHCONTRASTON
}

fn display() -> Page {
    subpage(
        vec![
            reg_toggle(
                "Efeitos de transparência",
                PERSONALIZE,
                "EnableTransparency",
                1,
                false,
                "ImmersiveColorSet",
            ),
            reg_toggle(
                "Sempre mostrar barras de rolagem",
                SCROLLBARS,
                "DynamicScrollbars",
                1,
                true,
                "Accessibility",
            ),
            link_v(
                "Alto contraste",
                || open_uri("ms-settings:easeofaccess-highcontrast"),
                0xE793,
                C_GRAY,
                || active_label(high_contrast()),
            ),
            toggle(
                "Reduzir movimento",
                // só o WacOS, como antes: a animação global do Windows (SPI_SETCLIENTAREAANIMATION) fica com o Windows
                || setting("reduzir_movimento", "0") == "1",
                |on| {
                    set_setting("reduzir_movimento", if on { "1" } else { "0" });
                    rebuild();
                },
                "Troca os movimentos e as mudanças de tamanho por cortes secos ou fades curtos.",
            ),
        ],
        "ms-settings:easeofaccess-visualeffects",
    )
}

thread_local! {
    static TEXT_DRAFT: Cell<Option<u32>> = const { Cell::new(None) };
    static POINTER_DRAFT: Cell<Option<u32>> = const { Cell::new(None) };
}

fn text_scale() -> u32 {
    TEXT_DRAFT
        .get()
        .unwrap_or_else(|| read(ACCESS, "TextScaleFactor", 100).clamp(100, 225))
}

fn text_size() -> Page {
    let mut page = subpage(
        vec![
            value("Tamanho do Texto", || format!("{}%", text_scale())),
            slider(
                "",
                100.0,
                225.0,
                || text_scale() as f32,
                |v| TEXT_DRAFT.set(Some(v.round() as u32)),
                "100%",
                "225%",
            ),
            button(
                "",
                "Aplicar",
                || {
                    if let Some(scale) = TEXT_DRAFT.get() {
                        if write(ACCESS, "TextScaleFactor", scale) {
                            TEXT_DRAFT.set(None);
                            notify("Accessibility");
                            notify("WindowMetrics");
                        }
                    }
                },
                "",
            ),
        ],
        "ms-settings:easeofaccess-display",
    );
    page.groups.insert(
        0,
        g(
            vec![custom(100.0, |c, r| {
                let size = 16.0 * text_scale() as f32 / 100.0;
                if let Some(format) = display_fmt(size, DWRITE_FONT_WEIGHT_NORMAL) {
                    unsafe {
                        let _ = comum::cjk::quebrar(&format, DWRITE_WORD_WRAPPING_WRAP);
                    }
                    text(
                        c,
                        "Este é um exemplo de texto.",
                        rf(r.left + 14.0, r.top, r.right - 14.0, r.bottom),
                        &format,
                        c.text,
                    );
                }
            })],
            "Prévia do texto",
            "",
        ),
    );
    page
}

fn color_filters() -> Page {
    subpage(
        vec![
            reg_toggle(
                "Filtros de Cor",
                FILTERS,
                "Active",
                0,
                false,
                "ColorFiltering",
            ),
            reg_toggle(
                "Atalho Win + Ctrl + C",
                FILTERS,
                "HotkeyEnabled",
                0,
                false,
                "ColorFiltering",
            ),
            popup(
                "Tipo de filtro",
                &[
                    "Tons de cinza",
                    "Invertido",
                    "Tons de cinza invertidos",
                    "Deuteranopia",
                    "Protanopia",
                    "Tritanopia",
                ],
                || read(FILTERS, "FilterType", 0).min(5) as i32,
                |index| {
                    if write(FILTERS, "FilterType", index as u32) {
                        notify("ColorFiltering");
                    }
                },
            ),
        ],
        "ms-settings:easeofaccess-colorfilter",
    )
}

fn system_exe(exe: &str) -> Option<String> {
    let mut dir = [0u16; 260];
    let len = unsafe { GetSystemDirectoryW(Some(&mut dir)) } as usize;
    (len > 0 && len < dir.len())
        .then(|| format!("{}\\{exe}", String::from_utf16_lossy(&dir[..len])))
}

fn launch(exe: &str, fallback: &str) {
    if modo_foto() {
        return;
    }
    if !system_exe(exe).is_some_and(|path| shell_open(&path, None)) {
        open_uri(fallback);
    }
}

fn assistive_process(exe: &str) -> Option<u32> {
    unsafe {
        let mut session = 0;
        if ProcessIdToSessionId(GetCurrentProcessId(), &mut session).is_err() {
            return None;
        }
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return None;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut next = Process32FirstW(snapshot, &mut entry);
        let mut pid = None;
        while next.is_ok() {
            let mut other_session = 0;
            if from_w(&entry.szExeFile).eq_ignore_ascii_case(exe)
                && ProcessIdToSessionId(entry.th32ProcessID, &mut other_session).is_ok()
                && other_session == session
            {
                pid = Some(entry.th32ProcessID);
                break;
            }
            next = Process32NextW(snapshot, &mut entry);
        }
        let _ = CloseHandle(snapshot);
        pid
    }
}

fn stop_with_shortcut(exe: &str, keys: &[VIRTUAL_KEY]) {
    if modo_foto() || assistive_process(exe).is_none() {
        return;
    }
    let input = |key, flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    let events: Vec<_> = keys
        .iter()
        .map(|&key| input(key, Default::default()))
        .chain(keys.iter().rev().map(|&key| input(key, KEYEVENTF_KEYUP)))
        .collect();
    unsafe {
        SendInput(&events, size_of::<INPUT>() as i32);
    }
}

fn assistive_page(
    label: &'static str,
    exe: &'static str,
    fallback: &'static str,
    stop: impl Fn() + 'static,
) -> Page {
    let running = assistive_process(exe).is_some();
    let mut page = subpage(
        vec![
            value_s(
                "Estado",
                &tr(if running { "Em execução" } else { "Parado" }),
            ),
            if running {
                button(label, "Parar", stop, "")
            } else {
                button(label, "Iniciar", move || launch(exe, fallback), "")
            },
        ],
        fallback,
    );
    page.refresh_when_idle = Some(Rc::new(move || assistive_process(exe).is_some() != running));
    page
}

fn narrator_startup() -> bool {
    let config = sistema::reg_str(
        HKEY_CURRENT_USER,
        r"Software\Microsoft\Windows NT\CurrentVersion\Accessibility",
        "Configuration",
    );
    config
        .split(',')
        .any(|item| item.trim().eq_ignore_ascii_case("narrator"))
}

fn stop_narrator() {
    const EXE: &str = "Narrator.exe";
    if modo_foto() {
        return;
    }
    if read(
        r"Software\Microsoft\Narrator\NoRoam",
        "WinEnterLaunchEnabled",
        0,
    ) != 0
    {
        stop_with_shortcut(EXE, &[VK_LWIN, VK_CONTROL, VK_RETURN]);
        return;
    }
    // The global shortcut is optional. Only stop the system executable in this session.
    let Some(pid) = assistive_process(EXE) else {
        return;
    };
    let Some(expected_path) = system_exe(EXE) else {
        return;
    };
    unsafe {
        let Ok(process) = OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE,
            false,
            pid,
        ) else {
            open_uri("ms-settings:easeofaccess-narrator");
            return;
        };
        let mut path = [0u16; 260];
        let mut len = path.len() as u32;
        let stopped = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut len,
        )
        .is_ok()
            && expected_path.eq_ignore_ascii_case(&String::from_utf16_lossy(&path[..len as usize]))
            && TerminateProcess(process, 0).is_ok();
        let _ = CloseHandle(process);
        if !stopped {
            open_uri("ms-settings:easeofaccess-narrator");
        }
    }
}

fn narrator() -> Page {
    const URI: &str = "ms-settings:easeofaccess-narrator";
    let mut page = assistive_page("Narrador", "Narrator.exe", URI, stop_narrator);
    page.groups[0].rows.extend([
        value("Iniciar após entrar", || active_label(narrator_startup())),
        uri(
            "Inicialização do Narrador",
            "ms-settings:easeofaccess-narrator-isautostartenabled",
            0xE713,
            C_GRAY,
        ),
    ]);
    page
}

fn magnifier() -> Page {
    const URI: &str = "ms-settings:easeofaccess-magnifier";
    const STEPS: [u32; 8] = [5, 10, 25, 50, 100, 150, 200, 400];
    let mut page = assistive_page("Lupa", "Magnify.exe", URI, || {
        stop_with_shortcut("Magnify.exe", &[VK_LWIN, VK_ESCAPE])
    });
    page.groups[0].rows.extend([
        popup_v(
            "Incremento de zoom",
            STEPS.iter().map(|step| format!("{step}%")).collect(),
            || {
                let increment = read(MAGNIFIER, "ZoomIncrement", 100);
                STEPS
                    .iter()
                    .position(|&step| step == increment)
                    .map_or(-1, |i| i as i32)
            },
            |i| {
                write(MAGNIFIER, "ZoomIncrement", STEPS[i as usize]);
            },
        ),
        popup(
            "Modo de exibição",
            &["Tela cheia", "Lente", "Ancorado"],
            || read(MAGNIFIER, "MagnificationMode", 1).clamp(1, 3) as i32 - 1,
            |i| {
                write(MAGNIFIER, "MagnificationMode", i as u32 + 1);
            },
        ),
    ]);
    page
}

fn audio() -> Page {
    let size = size_of::<SOUNDSENTRYW>() as u32;
    subpage(
        vec![
            reg_toggle(
                "Áudio mono",
                AUDIO,
                "MonoMixState",
                0,
                false,
                "Accessibility",
            ),
            popup(
                "Piscar a tela com notificações sonoras",
                &[
                    "Nunca",
                    "Barra de título ativa",
                    "Janela ativa",
                    "Tela inteira",
                ],
                move || {
                    let mut state = SOUNDSENTRYW {
                        cbSize: size,
                        ..Default::default()
                    };
                    if spi_get(SPI_GETSOUNDSENTRY, size, &mut state)
                        && state.dwFlags & SSF_SOUNDSENTRYON == SSF_SOUNDSENTRYON
                    {
                        return state.iWindowsEffect.0.min(3) as i32;
                    }
                    0
                },
                move |i| {
                    let mut state = SOUNDSENTRYW {
                        cbSize: size,
                        ..Default::default()
                    };
                    if spi_get(SPI_GETSOUNDSENTRY, size, &mut state) {
                        state.dwFlags = (state.dwFlags & !SSF_SOUNDSENTRYON)
                            | if i == 0 {
                                Default::default()
                            } else {
                                SSF_SOUNDSENTRYON
                            };
                        state.iWindowsEffect = SOUNDSENTRY_WINDOWS_EFFECT(i as u32);
                        spi_set(
                            SPI_SETSOUNDSENTRY,
                            size,
                            (&mut state as *mut SOUNDSENTRYW).cast(),
                        );
                    }
                },
            ),
        ],
        "ms-settings:easeofaccess-audio",
    )
}

fn captions() -> Page {
    const URI: &str = "ms-settings:easeofaccess-closedcaptioning";
    subpage(
        vec![
            button(
                "Legendas ao vivo",
                "Iniciar",
                || launch("LiveCaptions.exe", URI),
                "",
            ),
            uri("Estilo das legendas", URI, 0xE713, C_GRAY),
        ],
        URI,
    )
}

fn keyboard() -> Page {
    const URI: &str = "ms-settings:easeofaccess-keyboard";
    subpage(
        vec![
            feature_toggle!(
                "Teclas de aderência",
                STICKYKEYS,
                SPI_GETSTICKYKEYS,
                SPI_SETSTICKYKEYS,
                SKF_STICKYKEYSON
            ),
            feature_toggle!(
                "Teclas de filtragem",
                FILTERKEYS,
                SPI_GETFILTERKEYS,
                SPI_SETFILTERKEYS,
                FKF_FILTERKEYSON,
                "Com as Teclas de filtragem, o Windows ignora toques rápidos ou repetidos: o teclado pode parecer parado até você segurar cada tecla. Para desligar, volte aqui com o mouse. Ligar agora?"
            ),
            feature_toggle!(
                "Teclas de alternância",
                TOGGLEKEYS,
                SPI_GETTOGGLEKEYS,
                SPI_SETTOGGLEKEYS,
                TKF_TOGGLEKEYSON
            ),
            toggle(
                "Sublinhar teclas de acesso",
                || spi_bool(SPI_GETKEYBOARDCUES, false),
                |on| {
                    spi_set(SPI_SETKEYBOARDCUES, 0, usize::from(on) as *mut c_void);
                },
                "",
            ),
            button(
                "Teclado de acessibilidade",
                "Abrir",
                crate::accessibility_keyboard::open,
                "",
            ),
            button(
                "Teclado de toque do Windows",
                "Abrir",
                || {
                    comum::touch_keyboard::toggle();
                },
                "",
            ),
            link(
                "Abrir teclado virtual clássico do Windows…",
                || launch("osk.exe", URI),
                0xE765,
                C_GRAY,
            ),
        ],
        URI,
    )
}

fn rgb_to_colorref(rgb: u32) -> COLORREF {
    let r = (rgb >> 16) & 0xFF;
    let g = (rgb >> 8) & 0xFF;
    let b = rgb & 0xFF;
    COLORREF(r | (g << 8) | (b << 16))
}

fn colorref_to_rgb(cr: COLORREF) -> u32 {
    let r = cr.0 & 0xFF;
    let g = (cr.0 >> 8) & 0xFF;
    let b = (cr.0 >> 16) & 0xFF;
    (r << 16) | (g << 8) | b
}

fn pick_color(initial_rgb: u32) -> Option<u32> {
    use comum::windows::Win32::UI::Controls::Dialogs::{
        ChooseColorW, CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW,
    };
    use std::cell::RefCell;

    thread_local! {
        static CUSTOM_COLORS: RefCell<[COLORREF; 16]> = RefCell::new([
            0xFFFFFF, 0x000000, 0xFF3B30, 0xFF9500,
            0xFFCC00, 0x34C759, 0x00C7BE, 0x30B0C7,
            0x007AFF, 0x5856D6, 0xAF52DE, 0xFF2D55,
            0xA2845E, 0x8E8E93, 0xAEAEB2, 0xD1D1D6,
        ].map(rgb_to_colorref));
    }

    CUSTOM_COLORS.with(|palette| {
        let mut cust = palette.borrow_mut();
        let mut cc = CHOOSECOLORW {
            lStructSize: size_of::<CHOOSECOLORW>() as u32,
            hwndOwner: crate::window(),
            rgbResult: rgb_to_colorref(initial_rgb),
            lpCustColors: cust.as_mut_ptr(),
            Flags: CC_FULLOPEN | CC_RGBINIT,
            ..Default::default()
        };
        if unsafe { ChooseColorW(&mut cc).as_bool() } {
            Some(colorref_to_rgb(cc.rgbResult))
        } else {
            None
        }
    })
}

fn current_pointer_colors() -> (u32, u32) {
    if crate::setting(comum::cursor::KEY_CUSTOM, "0") != "1" {
        return (comum::cursor::DEFAULT_FILL, comum::cursor::DEFAULT_OUTLINE);
    }
    let fill = comum::cursor::parse_hex_rgb(&crate::setting(comum::cursor::KEY_FILL, "#000000"))
        .unwrap_or(comum::cursor::DEFAULT_FILL);
    let outline = comum::cursor::parse_hex_rgb(&crate::setting(comum::cursor::KEY_OUTLINE, "#FFFFFF"))
        .unwrap_or(comum::cursor::DEFAULT_OUTLINE);
    (fill, outline)
}

fn apply_pointer_colors(fill: u32, outline: u32) {
    crate::set_setting(comum::cursor::KEY_FILL, &comum::cursor::format_hex_rgb(fill));
    crate::set_setting(comum::cursor::KEY_OUTLINE, &comum::cursor::format_hex_rgb(outline));
    crate::set_setting(comum::cursor::KEY_CUSTOM, "1");
    if !modo_foto() {
        let _ = comum::cursor::apply_colors(fill, outline);
    }
    rebuild();
}

fn reset_pointer_colors() {
    crate::set_setting(comum::cursor::KEY_FILL, "#000000");
    crate::set_setting(comum::cursor::KEY_OUTLINE, "#FFFFFF");
    crate::set_setting(comum::cursor::KEY_CUSTOM, "0");
    if !modo_foto() {
        let _ = comum::cursor::restore_original();
    }
    rebuild();
}

fn pointer_preview_row() -> Row {
    custom(52.0, |c, rr| unsafe {
        text(
            c,
            "Pré-visualização do ponteiro",
            rf(rr.left + 12.0, rr.top, rr.right - 80.0, rr.bottom),
            &c.body,
            c.text,
        );
        let box_r = rf(rr.right - 64.0, rr.top + 8.0, rr.right - 12.0, rr.bottom - 8.0);
        fill_rr(
            c,
            box_r,
            7.0,
            col(0.5, 0.5, 0.5, if c.dark { 0.20 } else { 0.12 }),
        );
        stroke_rr(c, box_r, 7.0, c.line, 1.0);

        let (fill, outline) = current_pointer_colors();
        let ox = box_r.left + 19.0;
        let oy = box_r.top + 6.5;
        let pts = [
            pt(ox + 0.0, oy + 0.0),
            pt(ox + 0.0, oy + 19.0),
            pt(ox + 4.4, oy + 14.8),
            pt(ox + 7.6, oy + 21.8),
            pt(ox + 10.4, oy + 20.5),
            pt(ox + 7.2, oy + 13.6),
            pt(ox + 13.4, oy + 13.6),
        ];
        if let Ok(pg) = app2d::d2d().CreatePathGeometry() {
            if let Ok(sk) = pg.Open() {
                sk.BeginFigure(pts[0], D2D1_FIGURE_BEGIN_FILLED);
                for &p in &pts[1..] {
                    sk.AddLine(p);
                }
                sk.EndFigure(D2D1_FIGURE_END_CLOSED);
                let _ = sk.Close();
                c.br.SetColor(&gg_rgb(fill));
                c.rt.FillGeometry(&pg, &c.br, None);
                c.br.SetColor(&gg_rgb(outline));
                c.rt.DrawGeometry(&pg, &c.br, 1.8, None);
            }
        }
    })
}

fn pointer_color_row(label: &'static str, is_outline: bool) -> Row {
    let row = custom(38.0, move |c, rr| unsafe {
        text(
            c,
            label,
            rf(rr.left + 12.0, rr.top, rr.right - 72.0, rr.bottom),
            &c.body,
            c.text,
        );
        let cy = (rr.top + rr.bottom) / 2.0;
        let well = rf(rr.right - 56.0, cy - 11.0, rr.right - 12.0, cy + 11.0);
        let (fill, outline) = current_pointer_colors();
        let rgb = if is_outline { outline } else { fill };
        fill_rr(c, well, 5.5, gg_rgb(rgb));
        stroke_rr(
            c,
            well,
            5.5,
            if c.dark {
                col(1.0, 1.0, 1.0, 0.28)
            } else {
                col(0.0, 0.0, 0.0, 0.22)
            },
            1.0,
        );
    });
    on_click_at(row, move |_p, _rr| {
        let (fill, outline) = current_pointer_colors();
        let cur = if is_outline { outline } else { fill };
        if let Some(chosen) = pick_color(cur) {
            if is_outline {
                apply_pointer_colors(fill, chosen);
            } else {
                apply_pointer_colors(chosen, outline);
            }
        }
    })
}

fn pointer_size() -> u32 {
    POINTER_DRAFT.get().unwrap_or_else(|| {
        let pixels = read(CURSORS, "CursorBaseSize", 32).clamp(32, 256);
        let legacy = 1 + (pixels - 32 + 8) / 16;
        read(ACCESS, "CursorSize", legacy).clamp(1, 15)
    })
}

fn pointer() -> Page {
    const URI: &str = "ms-settings:easeofaccess-mousepointer";
    subpage(
        vec![
            slider(
                "Tamanho do ponteiro",
                1.0,
                15.0,
                || pointer_size() as f32,
                |v| POINTER_DRAFT.set(Some(v.round() as u32)),
                "1",
                "15",
            ),
            button(
                "",
                "Aplicar",
                || {
                    if let Some(size) = POINTER_DRAFT.get() {
                        let base_size = 32 + (size - 1) * 16;
                        if write(ACCESS, "CursorSize", size)
                            && write(CURSORS, "CursorBaseSize", base_size)
                            && spi_set(SET_CURSOR_SIZE, 0, base_size as usize as *mut c_void)
                        {
                            POINTER_DRAFT.set(None);
                        }
                    }
                },
                "",
            ),
            // o "Sacudir o ponteiro do mouse para localizá-lo" do Mac (shell/src/ponteiro.rs, sacudir_ponteiro)
            toggle(
                "Sacudir o ponteiro do mouse para localizá-lo",
                || crate::setting("sacudir_ponteiro", "1") == "1",
                |on| crate::set_setting("sacudir_ponteiro", if on { "1" } else { "0" }),
                "",
            ),
            pointer_preview_row(),
            pointer_color_row("Cor do contorno do ponteiro", true),
            pointer_color_row("Cor de preenchimento do ponteiro", false),
            button(
                "Redefinir cores do ponteiro",
                "Redefinir cores",
                reset_pointer_colors,
                "",
            ),
            feature_toggle!(
                "Teclas do mouse",
                MOUSEKEYS,
                SPI_GETMOUSEKEYS,
                SPI_SETMOUSEKEYS,
                MKF_MOUSEKEYSON
            ),
        ],
        URI,
    )
}

fn voice() -> Page {
    const URI: &str = "ms-settings:easeofaccess-speechrecognition";
    subpage(
        vec![
            button(
                "Acesso por voz",
                "Iniciar",
                || launch("voiceaccess.exe", URI),
                "",
            ),
            uri("Ajustes de fala", URI, 0xE720, C_GRAY),
        ],
        URI,
    )
}
