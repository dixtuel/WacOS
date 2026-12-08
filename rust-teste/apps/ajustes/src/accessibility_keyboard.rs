use crate::*;
use comum::windows::Win32::Globalization::{GetLocaleInfoW, LOCALE_SISO639LANGNAME};

const CLASS: PCWSTR = w!("WacOSAccessibilityKeyboard");
const WIDTH: f32 = 764.0;
const HEIGHT: f32 = 287.0;
const HEADER: f32 = 40.0;
const LAYOUT_TIMER: usize = 1;
const MODIFIERS: [VIRTUAL_KEY; 4] = [VK_LSHIFT, VK_LCONTROL, VK_LMENU, VK_LWIN];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Key {
    Scan(u16),
    Virtual(VIRTUAL_KEY, &'static str),
    Modifier(usize, &'static str),
    Caps,
}

use Key::{Caps, Modifier, Scan, Virtual};

const ROWS: &[&[(Key, f32)]] = &[
    &[
        (Virtual(VK_ESCAPE, "Esc"), 1.15),
        (Scan(0x29), 1.0),
        (Scan(0x02), 1.0),
        (Scan(0x03), 1.0),
        (Scan(0x04), 1.0),
        (Scan(0x05), 1.0),
        (Scan(0x06), 1.0),
        (Scan(0x07), 1.0),
        (Scan(0x08), 1.0),
        (Scan(0x09), 1.0),
        (Scan(0x0A), 1.0),
        (Scan(0x0B), 1.0),
        (Scan(0x0C), 1.0),
        (Scan(0x0D), 1.0),
        (Virtual(VK_BACK, "⌫"), 1.5),
    ],
    &[
        (Virtual(VK_TAB, "⇥"), 1.5),
        (Scan(0x10), 1.0),
        (Scan(0x11), 1.0),
        (Scan(0x12), 1.0),
        (Scan(0x13), 1.0),
        (Scan(0x14), 1.0),
        (Scan(0x15), 1.0),
        (Scan(0x16), 1.0),
        (Scan(0x17), 1.0),
        (Scan(0x18), 1.0),
        (Scan(0x19), 1.0),
        (Scan(0x1A), 1.0),
        (Scan(0x1B), 1.0),
        (Scan(0x2B), 1.4),
    ],
    &[
        (Caps, 1.75),
        (Scan(0x1E), 1.0),
        (Scan(0x1F), 1.0),
        (Scan(0x20), 1.0),
        (Scan(0x21), 1.0),
        (Scan(0x22), 1.0),
        (Scan(0x23), 1.0),
        (Scan(0x24), 1.0),
        (Scan(0x25), 1.0),
        (Scan(0x26), 1.0),
        (Scan(0x27), 1.0),
        (Scan(0x28), 1.0),
        (Virtual(VK_RETURN, "↵"), 1.9),
    ],
    &[
        (Modifier(0, "⇧"), 2.0),
        (Scan(0x2C), 1.0),
        (Scan(0x2D), 1.0),
        (Scan(0x2E), 1.0),
        (Scan(0x2F), 1.0),
        (Scan(0x30), 1.0),
        (Scan(0x31), 1.0),
        (Scan(0x32), 1.0),
        (Scan(0x33), 1.0),
        (Scan(0x34), 1.0),
        (Scan(0x35), 1.0),
        (Modifier(0, "⇧"), 2.0),
    ],
    &[
        (Modifier(1, "Ctrl"), 1.25),
        (Modifier(3, "Win"), 1.25),
        (Modifier(2, "Alt"), 1.25),
        (Virtual(VK_SPACE, "␣"), 5.2),
        (Virtual(VK_LEFT, "←"), 1.0),
        (Virtual(VK_DOWN, "↓"), 1.0),
        (Virtual(VK_UP, "↑"), 1.0),
        (Virtual(VK_RIGHT, "→"), 1.0),
    ],
];

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Context {
    layout: HKL,
    dark: bool,
    caps: bool,
    shift: bool,
}

impl Context {
    fn current() -> Self {
        unsafe {
            let foreground = GetForegroundWindow();
            let thread = GetWindowThreadProcessId(foreground, None);
            Self {
                layout: GetKeyboardLayout(thread),
                dark: crate::dark(),
                caps: GetKeyState(VK_CAPITAL.0 as i32) & 1 != 0,
                shift: key_down(VK_SHIFT),
            }
        }
    }

    fn language(self) -> String {
        let lcid = self.layout.0 as usize as u32 & 0xFFFF;
        let mut code = [0u16; 16];
        if unsafe { GetLocaleInfoW(lcid, LOCALE_SISO639LANGNAME, Some(&mut code)) } > 0 {
            from_w(&code).to_uppercase()
        } else {
            String::new()
        }
    }

    fn legend(self, scan: u16, shift: bool) -> String {
        let vk = unsafe { MapVirtualKeyExW(scan as u32, MAPVK_VSC_TO_VK_EX, self.layout) };
        let mut state = [0u8; 256];
        state[VK_SHIFT.0 as usize] = if shift { 0x80 } else { 0 };
        state[VK_CAPITAL.0 as usize] = u8::from(self.caps);
        let mut output = [0u16; 8];
        // Bit 2 prevents previewing a dead key from changing the target's compose state.
        let len = unsafe { ToUnicodeEx(vk, scan as u32, &state, &mut output, 4, self.layout) };
        String::from_utf16_lossy(&output[..(len.unsigned_abs() as usize).min(output.len())])
    }
}

#[derive(Default)]
struct Keyboard {
    window: HWND,
    target: Option<ID2D1HwndRenderTarget>,
    context: Context,
    modifiers: [bool; 4],
    down: Option<Key>,
    drag: Option<POINT>,
}

thread_local! {
    static KEYBOARD: std::cell::RefCell<Keyboard> = Default::default();
}

pub fn open() {
    if modo_foto() {
        return;
    }
    unsafe {
        let existing = KEYBOARD.with_borrow(|keyboard| keyboard.window);
        if !existing.0.is_null() {
            let _ = SetWindowPos(
                existing,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            return;
        }
        let instance: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        });
        let owner = window();
        let monitor = MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return;
        }
        let area = info.rcWork;
        let scale = GetDpiForWindow(owner) as f32 / 96.0;
        let (width, height) = (
            (WIDTH * scale).round() as i32,
            (HEIGHT * scale).round() as i32,
        );
        let title = wz(&tr("Teclado de acessibilidade"));
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            CLASS,
            pc(&title),
            WS_POPUP,
            area.left + (area.right - area.left - width) / 2,
            area.bottom - height - 24,
            width,
            height,
            None,
            None,
            instance,
            None,
        ) else {
            return;
        };
        KEYBOARD.with_borrow_mut(|keyboard| {
            keyboard.window = hwnd;
            keyboard.context = Context::current();
        });
        round_window(hwnd, width, height, scale);
        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        SetTimer(hwnd, LAYOUT_TIMER, 200, None);
    }
}

fn rounded(bounds: RectF, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: bounds,
        radiusX: radius,
        radiusY: radius,
    }
}

fn key_rects() -> impl Iterator<Item = (Key, RectF)> {
    const GAP: f32 = 5.0;
    const PAD: f32 = 12.0;
    const ROW: f32 = 47.0;
    ROWS.iter().enumerate().flat_map(|(index, row)| {
        let total: f32 = row.iter().map(|(_, weight)| weight).sum();
        let unit = (WIDTH - 2.0 * PAD - (row.len() - 1) as f32 * GAP) / total;
        let top = HEADER + index as f32 * ROW;
        let mut x = PAD;
        row.iter().map(move |&(key, weight)| {
            let bounds = rf(x, top, x + unit * weight, top + ROW - GAP);
            x = bounds.right + GAP;
            (key, bounds)
        })
    })
}

fn close_rect() -> RectF {
    rf(WIDTH - 35.0, 8.0, WIDTH - 10.0, 33.0)
}

unsafe fn round_window(hwnd: HWND, width: i32, height: i32, scale: f32) {
    let diameter = (27.0 * scale).round() as i32;
    let region = CreateRoundRectRgn(0, 0, width + 1, height + 1, diameter, diameter);
    if SetWindowRgn(hwnd, region, true) == 0 {
        let _ = DeleteObject(region);
    }
}

unsafe fn render(hwnd: HWND, keyboard: &mut Keyboard) -> Result<()> {
    if keyboard.target.is_none() {
        let dpi = GetDpiForWindow(hwnd) as f32;
        let mut rect = RECT::default();
        GetClientRect(hwnd, &mut rect)?;
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            dpiX: dpi,
            dpiY: dpi,
            ..Default::default()
        };
        let window_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd,
            pixelSize: D2D_SIZE_U {
                width: rect.right as u32,
                height: rect.bottom as u32,
            },
            ..Default::default()
        };
        keyboard.target = Some(d2d().CreateHwndRenderTarget(&props, &window_props)?);
    }
    let rt = keyboard.target.as_ref().unwrap();
    let dark = keyboard.context.dark;
    let background = if dark { 0x28282C } else { 0xE9E9ED };
    let border = if dark { 0x505054 } else { 0xCACAD0 };
    let key_fill = if dark { 0x45454A } else { 0xFCFCFD };
    let ink = if dark { 0xF5F5F7 } else { 0x202023 };
    let secondary = if dark { 0xC4C4CC } else { 0x52525B };
    let brush = rt.CreateSolidColorBrush(&gg_rgb(ink), None)?;
    let key_font = keyboard_font(16.0, true)?;
    let header_font = keyboard_font(13.0, false)?;
    let badge_font = keyboard_font(12.0, true)?;
    let draw_text = |text: &str, bounds: RectF, font: &IDWriteTextFormat, color| {
        brush.SetColor(&gg_rgb(color));
        rt.DrawText(
            &w(text),
            font,
            &bounds,
            &brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    };

    rt.BeginDraw();
    rt.Clear(Some(&gg_rgb(background)));
    brush.SetColor(&gg_rgb(border));
    rt.DrawRoundedRectangle(
        &rounded(rf(0.5, 0.5, WIDTH - 0.5, HEIGHT - 0.5), 13.0),
        &brush,
        1.0,
        None,
    );
    draw_text(
        &tr("Teclado de acessibilidade"),
        rf(15.0, 6.0, WIDTH - 96.0, HEADER - 4.0),
        &header_font,
        ink,
    );
    let badge = rf(WIDTH - 80.0, 10.0, WIDTH - 42.0, 31.0);
    brush.SetColor(&gg_rgb(if dark { 0x404047 } else { 0xDADAE1 }));
    rt.FillRoundedRectangle(&rounded(badge, 6.0), &brush);
    draw_text(&keyboard.context.language(), badge, &badge_font, secondary);
    draw_text("×", close_rect(), &key_font, secondary);

    let shift = keyboard.context.shift || keyboard.modifiers[0];
    for (key, bounds) in key_rects() {
        let (label, active) = match key {
            Scan(scan) => (keyboard.context.legend(scan, shift), false),
            Virtual(_, label) => (label.into(), false),
            Modifier(index, label) => (label.into(), keyboard.modifiers[index]),
            Caps => ("⇪".into(), keyboard.context.caps),
        };
        let pressed = keyboard.down == Some(key);
        let face = if active {
            0x005DCC
        } else if pressed {
            if dark {
                0x60606A
            } else {
                0xD5D5DC
            }
        } else {
            key_fill
        };
        let mut shadow = bounds;
        shadow.top += 1.0;
        shadow.bottom += 2.0;
        brush.SetColor(&gg_rgb(border));
        rt.FillRoundedRectangle(&rounded(shadow, 7.0), &brush);
        brush.SetColor(&gg_rgb(face));
        rt.FillRoundedRectangle(&rounded(bounds, 7.0), &brush);
        draw_text(
            &label,
            bounds,
            &key_font,
            if active { 0xFFFFFF } else { ink },
        );
    }
    rt.EndDraw(None, None)
}

unsafe fn keyboard_font(size: f32, centered: bool) -> Result<IDWriteTextFormat> {
    let font = dw().CreateTextFormat(
        w!("Segoe UI"),
        None,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        DWRITE_FONT_STYLE_NORMAL,
        DWRITE_FONT_STRETCH_NORMAL,
        size,
        w!(""),
    )?;
    font.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
    if centered {
        comum::cjk::alinhar(&font, DWRITE_TEXT_ALIGNMENT_CENTER)?;
    }
    Ok(font)
}

fn key_down(key: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(key.0 as i32) < 0 }
}

fn virtual_input(key: VIRTUAL_KEY) -> KEYBDINPUT {
    let extended = matches!(key, VK_LWIN | VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN);
    KEYBDINPUT {
        wVk: key,
        dwFlags: if extended {
            KEYEVENTF_EXTENDEDKEY
        } else {
            Default::default()
        },
        ..Default::default()
    }
}

fn input(mut key: KEYBDINPUT, up: bool) -> INPUT {
    if up {
        key.dwFlags |= KEYEVENTF_KEYUP;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: key },
    }
}

fn inject(key: Key, modifiers: [bool; 4]) -> bool {
    let foreground = unsafe { GetForegroundWindow() };
    if foreground.0.is_null() {
        return false;
    }
    let primary = match key {
        Scan(scan) => KEYBDINPUT {
            wScan: scan,
            dwFlags: KEYEVENTF_SCANCODE,
            ..Default::default()
        },
        Virtual(vk, _) => virtual_input(vk),
        Caps => virtual_input(VK_CAPITAL),
        Modifier(..) => return false,
    };
    let mut keys: Vec<_> = MODIFIERS
        .iter()
        .zip(modifiers)
        .filter_map(|(&vk, selected)| {
            let physical = match vk {
                VK_LSHIFT => VK_SHIFT,
                VK_LCONTROL => VK_CONTROL,
                VK_LMENU => VK_MENU,
                _ => vk,
            };
            (selected && !key_down(physical)).then(|| virtual_input(vk))
        })
        .collect();
    keys.push(primary);
    let events: Vec<_> = keys
        .iter()
        .map(|&key| input(key, false))
        .chain(keys.iter().rev().map(|&key| input(key, true)))
        .collect();
    let size = size_of::<INPUT>() as i32;
    let sent = unsafe { SendInput(&events, size) } as usize;
    if sent == events.len() {
        return true;
    }
    // Release every synthetic key whose down event arrived but whose up did not.
    let held = sent
        .min(keys.len())
        .saturating_sub(sent.saturating_sub(keys.len()));
    if held > 0 {
        let releases: Vec<_> = keys[..held]
            .iter()
            .rev()
            .map(|&key| input(key, true))
            .collect();
        unsafe { SendInput(&releases, size) };
    }
    false
}

fn press(key: Key) {
    let modifiers = KEYBOARD.with_borrow_mut(|keyboard| {
        if let Modifier(index, _) = key {
            keyboard.modifiers[index] = !keyboard.modifiers[index];
        }
        keyboard.modifiers
    });
    if key == Caps {
        if inject(key, [false; 4]) {
            KEYBOARD.with_borrow_mut(|keyboard| keyboard.context.caps = !keyboard.context.caps);
        }
    } else if !matches!(key, Modifier(..)) && inject(key, modifiers) {
        KEYBOARD.with_borrow_mut(|keyboard| keyboard.modifiers = [false; 4]);
    }
}

fn hit_key(point: Ponto) -> Option<Key> {
    key_rects().find_map(|(key, bounds)| inr(&bounds, point).then_some(key))
}

unsafe fn mouse_point(hwnd: HWND, l: LPARAM) -> Ponto {
    let scale = GetDpiForWindow(hwnd) as f32 / 96.0;
    pt(
        (l.0 as i16) as f32 / scale,
        ((l.0 >> 16) as i16) as f32 / scale,
    )
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wparam: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_POINTERACTIVATE => return LRESULT(PA_NOACTIVATE as isize),
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            BeginPaint(hwnd, &mut paint);
            KEYBOARD.with_borrow_mut(|keyboard| {
                if render(hwnd, keyboard).is_err() {
                    keyboard.target = None;
                }
            });
            let _ = EndPaint(hwnd, &paint);
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            let point = mouse_point(hwnd, l);
            if inr(&close_rect(), point) {
                let _ = DestroyWindow(hwnd);
                return LRESULT(0);
            }
            let key = hit_key(point);
            if point.y < HEADER {
                let mut cursor = POINT::default();
                let mut bounds = RECT::default();
                if GetCursorPos(&mut cursor).is_ok() && GetWindowRect(hwnd, &mut bounds).is_ok() {
                    KEYBOARD.with_borrow_mut(|keyboard| {
                        keyboard.drag = Some(POINT {
                            x: cursor.x - bounds.left,
                            y: cursor.y - bounds.top,
                        })
                    });
                }
            }
            KEYBOARD.with_borrow_mut(|keyboard| keyboard.down = key);
            SetCapture(hwnd);
            let _ = InvalidateRect(hwnd, None, false);
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            if let Some(offset) = KEYBOARD.with_borrow(|keyboard| keyboard.drag) {
                let mut cursor = POINT::default();
                if GetCursorPos(&mut cursor).is_ok() {
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        cursor.x - offset.x,
                        cursor.y - offset.y,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
        }
        WM_LBUTTONUP => {
            let down = KEYBOARD.with_borrow_mut(|keyboard| {
                keyboard.drag = None;
                keyboard.down.take()
            });
            let _ = ReleaseCapture();
            if let Some(key) = down.filter(|&key| hit_key(mouse_point(hwnd, l)) == Some(key)) {
                press(key);
            }
            let _ = InvalidateRect(hwnd, None, false);
            return LRESULT(0);
        }
        WM_CANCELMODE | WM_CAPTURECHANGED => {
            KEYBOARD.with_borrow_mut(|keyboard| {
                keyboard.drag = None;
                keyboard.down = None;
            });
            let _ = InvalidateRect(hwnd, None, false);
        }
        WM_TIMER if wparam.0 == LAYOUT_TIMER => {
            let next = Context::current();
            let changed = KEYBOARD.with_borrow_mut(|keyboard| {
                if keyboard.context == next {
                    return false;
                }
                keyboard.context = next;
                true
            });
            if changed {
                let _ = InvalidateRect(hwnd, None, false);
            }
            return LRESULT(0);
        }
        WM_DPICHANGED => {
            let suggested = &*(l.0 as *const RECT);
            let scale = (wparam.0 as u16) as f32 / 96.0;
            let (width, height) = (
                (WIDTH * scale).round() as i32,
                (HEIGHT * scale).round() as i32,
            );
            KEYBOARD.with_borrow_mut(|keyboard| keyboard.target = None);
            let _ = SetWindowPos(
                hwnd,
                None,
                suggested.left,
                suggested.top,
                width,
                height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            round_window(hwnd, width, height, scale);
            let _ = InvalidateRect(hwnd, None, false);
            return LRESULT(0);
        }
        WM_DESTROY => {
            let _ = KillTimer(hwnd, LAYOUT_TIMER);
            KEYBOARD.with_borrow_mut(|keyboard| *keyboard = Keyboard::default());
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wparam, l)
}
