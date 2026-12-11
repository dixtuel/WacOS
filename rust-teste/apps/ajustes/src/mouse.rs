use std::cell::Cell;
use std::ffi::c_void;
use std::mem::size_of;
use std::rc::Rc;

use comum::windows::core::{w, PCWSTR};
use comum::windows::Win32::Devices::DeviceAndDriverInstallation::*;
use comum::windows::Win32::Foundation::{HWND, POINT};
use comum::windows::Win32::System::Registry::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::{col, pc, rf, shell_open, wz, RectF};

use crate::modelo::{Page, Row};
use crate::paginas::*;
use crate::sistema as sys;

const PAGE_SCROLL: u32 = u32::MAX;
const HID_NOTE: &str = "Reconecte o mouse ou entre novamente para aplicar a direção de rolagem.";

thread_local! {
    static LAST_LINES: Cell<u32> = const { Cell::new(3) };
    static LAST_TRAILS: Cell<u32> = const { Cell::new(4) };
    static LAST_ACCELERATION: Cell<i32> = const { Cell::new(1) };
}

fn number(
    label: &str,
    range: (u32, u32),
    get: fn() -> u32,
    set: impl Fn(u32) + 'static,
    unit: &str,
) -> Row {
    let unit = unit.to_owned();
    let mut row = slider(
        label,
        range.0 as f32,
        range.1 as f32,
        move || get() as f32,
        move |v| {
            let value = v.round() as u32;
            if get() != value {
                set(value);
            }
        },
        "",
        "",
    );
    row.height = 65.0;
    row.slider_readout = Some(Rc::new(move |value| format!("{}{unit}", value.round())));
    row
}

fn get(action: SYSTEM_PARAMETERS_INFO_ACTION) -> u32 {
    sys::spi_get(action)
}

fn set(action: SYSTEM_PARAMETERS_INFO_ACTION, value: u32) {
    sys::spi_set(action, value, None);
}

fn flag(
    label: &str,
    read: SYSTEM_PARAMETERS_INFO_ACTION,
    write: SYSTEM_PARAMETERS_INFO_ACTION,
    in_pv: bool,
) -> Row {
    toggle(
        label,
        move || get(read) != 0,
        move |on| {
            if in_pv {
                sys::spi_set(write, 0, Some(on as usize as *mut c_void));
            } else {
                set(write, on as u32);
            }
        },
        "",
    )
}

fn double_click() -> Row {
    // Higher speed corresponds to a shorter interval.
    let mut row = slider(
        "Velocidade do clique duplo",
        100.0,
        800.0, // no máximo 200 ms entre os cliques, o mínimo de antes (menos que isso o clique duplo quase não sai)
        || 1000.0 - sys::double_click_ms() as f32,
        |speed| {
            let ms = 1000 - speed.round() as i32;
            if ms != sys::double_click_ms() {
                sys::set_double_click_ms(ms);
            }
        },
        "",
        "",
    );
    row.height = 65.0;
    row.slider_readout = Some(Rc::new(|speed| {
        format!("{} ms", 1000 - speed.round() as i32)
    }));
    row
}

fn double_click_test() -> Row {
    let last = Cell::new(None::<(u32, POINT)>);
    let success = Rc::new(Cell::new(false));
    let tested = success.clone();
    let target_rect = |row: RectF| {
        let cy = (row.top + row.bottom) / 2.0;
        rf(row.right - 42.0, cy - 13.0, row.right - 12.0, cy + 13.0)
    };
    let mut row = custom(44.0, move |c, rect| unsafe {
        let target = target_rect(rect);
        let passed = tested.get();
        let status = if passed {
            "Detectado!"
        } else {
            "Clique duas vezes no ícone para testar"
        };
        let label = "Teste de clique duplo";
        let right = target.left - 8.0;
        let min_left = rect.left + 20.0 + crate::text_width(label, &c.body);
        let left = (right - crate::text_width(status, &c.note_center) - 18.0)
            .max(min_left)
            .min(right);
        crate::text(
            c,
            label,
            rf(rect.left + 12.0, rect.top, left - 6.0, rect.bottom),
            &c.body,
            c.text,
        );
        let badge = rf(left, target.top + 2.0, right, target.bottom - 2.0);
        fill_rr(c, badge, 6.0, c.control);
        crate::text(
            c,
            status,
            badge,
            &c.note_center,
            if passed { c.accent } else { c.text2 },
        );
        fill_rr(c, target, 6.0, if passed { c.accent } else { c.control });
        crate::text(
            c,
            "\u{E8B7}",
            rf(target.left + 8.0, target.top, target.right, target.bottom),
            &c.glyph_small,
            if passed {
                col(1.0, 1.0, 1.0, 1.0)
            } else {
                c.text
            },
        );
    });
    row.label = "Teste de clique duplo".into();
    row.click_at = Some(Rc::new(move |p, rect| unsafe {
        let target = target_rect(rect);
        if p.x < target.left || p.x >= target.right || p.y < target.top || p.y >= target.bottom {
            return;
        }
        let mut point = POINT::default();
        if GetCursorPos(&mut point).is_err() {
            return;
        }
        let now = GetMessageTime() as u32;
        let is_double = last.get().is_some_and(|(then, first)| {
            now.wrapping_sub(then) <= sys::double_click_ms() as u32
                && first.x.abs_diff(point.x) <= (GetSystemMetrics(SM_CXDOUBLECLK) / 2) as u32
                && first.y.abs_diff(point.y) <= (GetSystemMetrics(SM_CYDOUBLECLK) / 2) as u32
        });
        success.set(is_double);
        last.set(if is_double { None } else { Some((now, point)) });
        crate::redraw();
    }));
    row
}

fn lines() -> u32 {
    get(SPI_GETWHEELSCROLLLINES)
}

fn trails() -> u32 {
    get(SPI_GETMOUSETRAILS)
}

pub fn page() -> Page {
    let current_lines = lines();
    let mut line_speed = number(
        "Linhas por rolagem",
        (1, 100),
        || match lines() {
            PAGE_SCROLL => LAST_LINES.get(),
            value => value,
        },
        |v| set(SPI_SETWHEELSCROLLLINES, v),
        "",
    );
    line_speed.enabled = current_lines != PAGE_SCROLL;
    let mk_mouse = |label: String, key: &'static str| {
        popup_v(
            &label,
            vec![
                comum::tr_pick("Desativado", "Off"),
                comum::tr_pick("Mission Control", "Mission Control"),
                comum::tr_pick("Janelas do Aplicativo", "Application Windows"),
                comum::tr_pick("Mostrar a Mesa", "Show Desktop"),
                comum::tr_pick("Launchpad", "Launchpad"),
            ],
            move || match crate::setting(key, "nada").as_str() {
                "mission" => 1,
                "janelas" => 2,
                "mesa" => 3,
                "launchpad" => 4,
                _ => 0,
            },
            move |i| crate::set_setting(key, ["nada", "mission", "janelas", "mesa", "launchpad"][i.clamp(0, 4) as usize]),
        )
    };
    Page {
        groups: vec![
            g(
                vec![
                    popup(
                        "Botão principal do mouse",
                        &[
                            "Esquerdo (clique secundário à direita)",
                            "Direito (para canhotos)",
                        ],
                        || sys::buttons_swapped() as i32,
                        |i| {
                            if sys::buttons_swapped() != (i == 1) {
                                sys::set_buttons_swapped(i == 1);
                            }
                        },
                    ),
                    number(
                        "Velocidade de rastreamento",
                        (1, 20),
                        || sys::mouse_speed() as u32,
                        |v| sys::set_mouse_speed(v as i32),
                        "",
                    ),
                    toggle(
                        "Aprimorar a precisão do ponteiro",
                        || sys::spi_get::<[i32; 3]>(SPI_GETMOUSE)[2] != 0,
                        |on| {
                            let mut values = sys::spi_get::<[i32; 3]>(SPI_GETMOUSE);
                            if on {
                                values[2] = LAST_ACCELERATION.get();
                            } else {
                                LAST_ACCELERATION.set(values[2].max(1));
                                values[2] = 0;
                            }
                            sys::spi_set(SPI_SETMOUSE, 0, Some(values.as_mut_ptr().cast()));
                        },
                        "",
                    ),
                    double_click(),
                    double_click_test(),
                ],
                "Botões e ponteiro",
                "",
            ),
            g(
                vec![
                    popup(
                        "Modo de rolagem",
                        &["Várias linhas por vez", "Uma tela por vez"],
                        move || (current_lines == PAGE_SCROLL) as i32,
                        |i| {
                            let current = lines();
                            if i == 1 && current != PAGE_SCROLL {
                                LAST_LINES.set(current);
                                set(SPI_SETWHEELSCROLLLINES, PAGE_SCROLL);
                            } else if i == 0 && current == PAGE_SCROLL {
                                set(SPI_SETWHEELSCROLLLINES, LAST_LINES.get());
                            }
                        },
                    ),
                    line_speed,
                    toggle(
                        "Rolar janelas inativas ao passar o mouse",
                        || get(SPI_GETMOUSEWHEELROUTING) == MOUSEWHEEL_ROUTING_MOUSE_POS,
                        |on| {
                            set_dword(
                                SPI_SETMOUSEWHEELROUTING,
                                if on {
                                    MOUSEWHEEL_ROUTING_MOUSE_POS
                                } else {
                                    MOUSEWHEEL_ROUTING_FOCUS
                                },
                            )
                        },
                        "",
                    ),
                    scroll_direction(),
                ],
                "Rolagem",
                HID_NOTE,
            ),
            g(
                vec![
                    mk_mouse(comum::tr_pick("Botão do meio", "Middle Click"), "mouse_botao_meio"),
                    mk_mouse(comum::tr_pick("Botão lateral 1 (Voltar)", "Mouse Button 4 (Back)"), "mouse_botao_x1"),
                    mk_mouse(comum::tr_pick("Botão lateral 2 (Avançar)", "Mouse Button 5 (Forward)"), "mouse_botao_x2"),
                    toggle(
                        &comum::tr_pick("Rolagem suave com inércia em apps Win32", "Smooth inertial wheel scroll in Win32 apps"),
                        || crate::setting("rolagem_suave_win32", "0") == "1",
                        |on| crate::set_setting("rolagem_suave_win32", if on { "1" } else { "0" }),
                        "",
                    ),
                ],
                &comum::tr_pick("Mission Control e Atalhos", "Mission Control & Shortcuts"),
                "",
            ),
            g0(vec![
                link(
                    "Avançado…",
                    || push_page("Mouse avançado", advanced),
                    0,
                    C_GRAY,
                ),
                link(
                    "Dispositivos conectados",
                    || push_page("Hardware do mouse", hardware),
                    0,
                    C_GRAY,
                ),
                uri(
                    "Mais configurações do mouse…",
                    "ms-settings:mousetouchpad",
                    0,
                    C_GRAY,
                ),
            ]),
        ],
        ..Default::default()
    }
}

/// SPI_SETMOUSECLICKLOCKTIME e SPI_SETMOUSEWHEELROUTING levam o valor no próprio pvParam, não um ponteiro para ele
/// (com o ponteiro, o Windows gravava o endereço como tempo da trava de clique)
fn set_dword(action: SYSTEM_PARAMETERS_INFO_ACTION, value: u32) {
    sys::spi_set(action, 0, Some(value as usize as *mut _));
}

fn advanced() -> Page {
    let mut hold = number(
        "Tempo para travar o clique",
        (200, 2200),
        || get(SPI_GETMOUSECLICKLOCKTIME),
        |ms| set_dword(SPI_SETMOUSECLICKLOCKTIME, ms),
        " ms",
    );
    hold.enabled = get(SPI_GETMOUSECLICKLOCK) != 0;
    let mut trail_length = number(
        "Comprimento do rastro",
        (2, 7),
        || {
            if trails() > 1 {
                trails()
            } else {
                LAST_TRAILS.get()
            }
        },
        |v| set(SPI_SETMOUSETRAILS, v),
        "",
    );
    trail_length.enabled = trails() > 1;
    Page {
        groups: vec![
            g0(vec![
                flag(
                    "Trava de clique",
                    SPI_GETMOUSECLICKLOCK,
                    SPI_SETMOUSECLICKLOCK,
                    true,
                ),
                hold,
            ]),
            g(
                vec![
                    flag(
                        "Mover o ponteiro para o botão padrão",
                        SPI_GETSNAPTODEFBUTTON,
                        SPI_SETSNAPTODEFBUTTON,
                        false,
                    ),
                    toggle(
                        "Mostrar rastros do ponteiro",
                        || trails() > 1,
                        |on| {
                            if on {
                                set(SPI_SETMOUSETRAILS, LAST_TRAILS.get());
                            } else {
                                LAST_TRAILS.set(trails().max(2));
                                set(SPI_SETMOUSETRAILS, 0);
                            }
                        },
                        "",
                    ),
                    trail_length,
                    flag(
                        "Ocultar o ponteiro ao digitar",
                        SPI_GETMOUSEVANISH,
                        SPI_SETMOUSEVANISH,
                        true,
                    ),
                    flag(
                        "Mostrar a posição do ponteiro ao pressionar Ctrl",
                        SPI_GETMOUSESONAR,
                        SPI_SETMOUSESONAR,
                        true,
                    ),
                    flag(
                        "Ativar sombra do ponteiro",
                        SPI_GETDROPSHADOW,
                        SPI_SETDROPSHADOW,
                        true,
                    ),
                ],
                "Ponteiro",
                "",
            ),
            g(
                vec![number(
                    "Caracteres por rolagem horizontal",
                    (0, 100),
                    || get(SPI_GETWHEELSCROLLCHARS),
                    |v| set(SPI_SETWHEELSCROLLCHARS, v),
                    "",
                )],
                "Rolagem",
                "",
            ),
            g0(vec![link(
                "Abrir propriedades clássicas do mouse (main.cpl)…",
                || {
                    shell_open("control.exe", Some("main.cpl"));
                },
                0,
                C_GRAY,
            )]),
        ],
        ..Default::default()
    }
}

struct Devices(HDEVINFO);

impl Drop for Devices {
    fn drop(&mut self) {
        unsafe {
            let _ = SetupDiDestroyDeviceInfoList(self.0);
        }
    }
}

impl Devices {
    fn present() -> Option<Self> {
        unsafe {
            SetupDiGetClassDevsW(
                Some(&GUID_DEVCLASS_MOUSE),
                PCWSTR::null(),
                HWND::default(),
                DIGCF_PRESENT,
            )
            .ok()
            .map(Self)
        }
    }

    fn entries(&self) -> impl Iterator<Item = SP_DEVINFO_DATA> + '_ {
        (0..).map_while(|i| {
            let mut data = SP_DEVINFO_DATA {
                cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
                ..Default::default()
            };
            unsafe {
                SetupDiEnumDeviceInfo(self.0, i, &mut data)
                    .ok()
                    .map(|()| data)
            }
        })
    }

    fn property(
        &self,
        device: &SP_DEVINFO_DATA,
        property: SETUP_DI_REGISTRY_PROPERTY,
    ) -> Option<String> {
        let mut size = 0;
        unsafe {
            let _ = SetupDiGetDeviceRegistryPropertyW(
                self.0,
                device,
                property,
                None,
                None,
                Some(&mut size),
            );
            if size < 2 {
                return None;
            }
            let mut bytes = vec![0; size as usize];
            SetupDiGetDeviceRegistryPropertyW(
                self.0,
                device,
                property,
                None,
                Some(&mut bytes),
                None,
            )
            .ok()?;
            let wide: Vec<_> = bytes
                .chunks_exact(2)
                .map(|p| u16::from_le_bytes([p[0], p[1]]))
                .take_while(|c| *c != 0)
                .collect();
            (!wide.is_empty()).then(|| String::from_utf16_lossy(&wide))
        }
    }

    fn hid_mice(&self) -> impl Iterator<Item = SP_DEVINFO_DATA> + '_ {
        self.entries().filter(|device| {
            let mut id = [0; 256];
            (unsafe { SetupDiGetDeviceInstanceIdW(self.0, device, Some(&mut id), None).is_ok() })
                && id.starts_with(&[b'H' as u16, b'I' as u16, b'D' as u16, b'\\' as u16])
        })
    }

    fn parameters(&self, device: &SP_DEVINFO_DATA, access: REG_SAM_FLAGS) -> Option<HKEY> {
        unsafe {
            SetupDiOpenDevRegKey(self.0, device, DICS_FLAG_GLOBAL.0, 0, DIREG_DEV, access.0).ok()
        }
    }

    fn natural(&self, device: &SP_DEVINFO_DATA) -> Option<bool> {
        let key = self.parameters(device, KEY_QUERY_VALUE)?;
        let mut value = 0u32;
        let mut size = size_of::<u32>() as u32;
        unsafe {
            let result = RegGetValueW(
                key,
                PCWSTR::null(),
                w!("FlipFlopWheel"),
                RRF_RT_REG_DWORD,
                None,
                Some((&mut value as *mut u32).cast()),
                Some(&mut size),
            );
            let _ = RegCloseKey(key);
            match result {
                comum::windows::Win32::Foundation::ERROR_SUCCESS => Some(value != 0),
                comum::windows::Win32::Foundation::ERROR_FILE_NOT_FOUND => Some(false),
                _ => None,
            }
        }
    }

    fn set_natural(&self, device: &SP_DEVINFO_DATA, natural: bool) -> bool {
        if self.natural(device) == Some(natural) {
            return true;
        }
        let Some(key) = self.parameters(device, KEY_SET_VALUE) else {
            return false;
        };
        unsafe {
            let result = RegSetValueExW(
                key,
                w!("FlipFlopWheel"),
                0,
                REG_DWORD,
                Some(&(natural as u32).to_le_bytes()),
            );
            let _ = RegCloseKey(key);
            result.is_ok()
        }
    }
}

fn scroll_direction() -> Row {
    let mut standard = false;
    let mut natural = false;
    if let Some(devices) = Devices::present() {
        for device in devices.hid_mice() {
            match devices.natural(&device) {
                Some(false) => standard = true,
                Some(true) => natural = true,
                None => {}
            }
        }
    }
    let (index, options): (i32, &[_]) = match (standard, natural) {
        (true, false) => (0, &["Rolagem padrão", "Rolagem natural"]),
        (false, true) => (1, &["Rolagem padrão", "Rolagem natural"]),
        (true, true) => (
            2,
            &["Rolagem padrão", "Rolagem natural", "!Direções diferentes"],
        ),
        (false, false) => (0, &["Indisponível"]),
    };
    let mut row = popup(
        "Direção da rolagem",
        options,
        move || index,
        |i| {
            let failed = Devices::present().is_none_or(|devices| {
                let mut failed = false;
                for device in devices.hid_mice() {
                    failed |= !devices.set_natural(&device, i == 1);
                }
                failed
            });
            if failed {
                let body = wz(&comum::idioma::tr("Não foi possível alterar a direção em todos os mouses HID. Verifique as permissões de administrador."));
                let title = wz(&comum::idioma::tr("Direção da rolagem"));
                unsafe {
                    MessageBoxW(
                        crate::window(),
                        pc(&body),
                        pc(&title),
                        MB_OK | MB_ICONWARNING,
                    );
                }
            }
        },
    );
    row.enabled = standard || natural;
    row
}

fn hardware() -> Page {
    let mut groups = Vec::new();
    if let Some(devices) = Devices::present() {
        for device in devices.entries() {
            let name = devices
                .property(&device, SPDRP_FRIENDLYNAME)
                .or_else(|| devices.property(&device, SPDRP_DEVICEDESC))
                .unwrap_or_else(|| comum::idioma::tr("Mouse sem nome"));
            let manufacturer = devices
                .property(&device, SPDRP_MFG)
                .unwrap_or_else(|| comum::idioma::tr("Desconhecido"));
            let mut flags = CM_DEVNODE_STATUS_FLAGS(0);
            let mut problem = CM_PROB(0);
            let result =
                unsafe { CM_Get_DevNode_Status(&mut flags, &mut problem, device.DevInst, 0) };
            let status = if result != CR_SUCCESS {
                "Desconhecido"
            } else if flags.0 & DN_HAS_PROBLEM.0 != 0 {
                "Problema no dispositivo"
            } else if flags.0 & DN_STARTED.0 != 0 {
                "Em funcionamento"
            } else {
                "Inativo"
            };
            // Device-provided text is a value so the page renderer never localizes it.
            groups.push(g0(vec![
                Row {
                    literal_value: true,
                    ..value_s("Nome do dispositivo", &name)
                },
                Row {
                    literal_value: true,
                    ..value_s("Fabricante", &manufacturer)
                },
                value_s("Status do dispositivo", &comum::idioma::tr(status)),
            ]));
        }
        if groups.is_empty() {
            groups.push(g0(vec![value_s("Nenhum mouse conectado.", "")]));
        }
    } else {
        groups.push(g0(vec![value_s("Não foi possível listar os mouses.", "")]));
    }
    Page {
        groups,
        ..Default::default()
    }
}
