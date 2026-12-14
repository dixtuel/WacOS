//! Modal editor for Google events. Times use the Windows time zone.

use chrono::{DateTime, Days, Local, NaiveDate, NaiveDateTime, TimeZone, Utc};
use comum::app2d::{message_box, wnd};
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::UI::Controls::{
    CheckDlgButton, IsDlgButtonChecked, BST_CHECKED, BST_UNCHECKED, EM_SETLIMITTEXT,
};
use comum::windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::{from_w, pc, tr_pick, wz};

use crate::google::{Draft, Error};

const TITLE: i32 = 101;
const ALL_DAY: i32 = 102;
const START: i32 = 103;
const END: i32 = 104;
const NOTES: i32 = 105;
const FORMAT: i32 = 106;
const CALENDAR: i32 = 107;
const DATETIME: &str = "%Y-%m-%d %H:%M";
const DATE: &str = "%Y-%m-%d";

struct Editor<'a> {
    calendar: &'a str,
    initial: Draft,
    result: Option<Draft>,
}

fn date_text(minutes: i64, all_day: bool, end: bool) -> String {
    let Some(time) = DateTime::<Utc>::from_timestamp(minutes.saturating_mul(60), 0) else {
        return String::new();
    };
    let local = time.with_timezone(&Local);
    if all_day {
        let date = local.date_naive();
        let last = if end {
            date.pred_opt().unwrap_or(date)
        } else {
            date
        };
        last.format(DATE).to_string()
    } else {
        local.format(DATETIME).to_string()
    }
}

fn read_date(value: &str, all_day: bool, end: bool, prior: i64) -> Option<i64> {
    let value = value.trim();
    if value == date_text(prior, all_day, end) {
        return Some(prior);
    }
    let local = if all_day {
        let date = NaiveDate::parse_from_str(value, DATE).ok()?;
        (if end {
            date.checked_add_days(Days::new(1))?
        } else {
            date
        })
        .and_hms_opt(0, 0, 0)?
    } else {
        NaiveDateTime::parse_from_str(value, DATETIME).ok()?
    };
    let time = Local.from_local_datetime(&local);
    let time = if all_day {
        time.earliest()?
    } else {
        time.single()?
    };
    Some(time.timestamp().div_euclid(60))
}

// Store the DLGTEMPLATE in WORDs and pack it into a Vec<u32> for Win32 alignment.
struct Template(Vec<u16>);
impl Template {
    fn word(&mut self, value: u16) {
        self.0.push(value);
    }
    fn dword(&mut self, value: u32) {
        self.0.extend([value as u16, (value >> 16) as u16]);
    }
    fn string(&mut self, value: &str) {
        self.0.extend(wz(value));
    }

    fn control(&mut self, class: u16, id: i32, extra: u32, rect: [u16; 4], label: &str) {
        if self.0.len() % 2 != 0 {
            self.word(0);
        }
        self.dword(WS_CHILD.0 | WS_VISIBLE.0 | extra);
        self.dword(0);
        self.0.extend(rect);
        self.word(id as u16);
        self.0.extend([0xffff, class]);
        self.string(label);
        self.word(0);
    }

    fn build(title: &str) -> Vec<u32> {
        let mut t = Self(Vec::new());
        t.dword(
            WS_POPUP.0
                | WS_CAPTION.0
                | WS_SYSMENU.0
                | DS_MODALFRAME as u32
                | DS_SETFONT as u32
                | DS_CENTER as u32,
        );
        t.dword(0);
        t.0.extend([13, 0, 0, 289, 192, 0, 0]);
        t.string(title);
        t.word(9);
        t.string("Segoe UI");
        let static_style = 0x0000_0080; // SS_NOPREFIX preserves ampersands in calendar names.
        let edit = WS_TABSTOP.0 | WS_BORDER.0 | ES_AUTOHSCROLL as u32;
        t.control(0x82, CALENDAR, static_style, [10, 10, 268, 12], "");
        t.control(
            0x82,
            -1,
            static_style,
            [10, 27, 65, 12],
            &tr_pick("Título", "Title"),
        );
        t.control(0x81, TITLE, edit, [79, 25, 200, 15], "");
        t.control(
            0x80,
            ALL_DAY,
            WS_TABSTOP.0 | BS_AUTOCHECKBOX as u32,
            [79, 44, 200, 12],
            &tr_pick("Dia inteiro", "All day"),
        );
        t.control(
            0x82,
            -1,
            static_style,
            [10, 63, 65, 12],
            &tr_pick("Início", "Start"),
        );
        t.control(0x81, START, edit, [79, 61, 200, 15], "");
        t.control(
            0x82,
            -1,
            static_style,
            [10, 83, 65, 12],
            &tr_pick("Fim", "End"),
        );
        t.control(0x81, END, edit, [79, 81, 200, 15], "");
        t.control(0x82, FORMAT, static_style, [79, 99, 200, 11], "");
        t.control(
            0x82,
            -1,
            static_style,
            [10, 116, 65, 12],
            &tr_pick("Notas", "Notes"),
        );
        t.control(
            0x81,
            NOTES,
            WS_TABSTOP.0
                | WS_BORDER.0
                | WS_VSCROLL.0
                | (ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32,
            [79, 114, 200, 43],
            "",
        );
        t.control(
            0x80,
            IDOK.0,
            WS_TABSTOP.0 | BS_DEFPUSHBUTTON as u32,
            [160, 165, 56, 17],
            &tr_pick("Salvar", "Save"),
        );
        t.control(
            0x80,
            IDCANCEL.0,
            WS_TABSTOP.0,
            [223, 165, 56, 17],
            &tr_pick("Cancelar", "Cancel"),
        );
        if t.0.len() % 2 != 0 {
            t.word(0);
        }
        t.0.chunks_exact(2)
            .map(|p| u32::from(p[0]) | u32::from(p[1]) << 16)
            .collect()
    }
}

unsafe fn set(h: HWND, id: i32, value: &str) {
    let _ = SetDlgItemTextW(h, id, pc(&wz(value)));
}

unsafe fn get(h: HWND, id: i32, limit: usize) -> String {
    let mut text = vec![0; limit + 1];
    let n = GetDlgItemTextW(h, id, &mut text) as usize;
    from_w(&text[..n])
}

unsafe fn hint(h: HWND, all_day: bool) {
    set(
        h,
        FORMAT,
        &if all_day {
            tr_pick(
                "AAAA-MM-DD • fim inclusivo",
                "YYYY-MM-DD • inclusive end date",
            )
        } else {
            tr_pick(
                "AAAA-MM-DD HH:MM • hora local",
                "YYYY-MM-DD HH:MM • local time",
            )
        },
    );
}

unsafe extern "system" fn proc(h: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> isize {
    if message == WM_INITDIALOG {
        SetWindowLongPtrW(h, GWLP_USERDATA, lp.0);
        let editor = &*(lp.0 as *const Editor<'_>);
        set(
            h,
            CALENDAR,
            &format!("Google Calendar · {}", editor.calendar),
        );
        set(h, TITLE, &editor.initial.title);
        set(
            h,
            NOTES,
            &editor
                .initial
                .notes
                .replace("\r\n", "\n")
                .replace('\n', "\r\n"),
        );
        set(
            h,
            START,
            &date_text(editor.initial.start, editor.initial.all_day, false),
        );
        set(
            h,
            END,
            &date_text(editor.initial.end, editor.initial.all_day, true),
        );
        for (id, limit) in [(TITLE, 1024), (NOTES, 16_384), (START, 24), (END, 24)] {
            let _ = SendDlgItemMessageW(h, id, EM_SETLIMITTEXT, WPARAM(limit), LPARAM(0));
        }
        let _ = CheckDlgButton(
            h,
            ALL_DAY,
            if editor.initial.all_day {
                BST_CHECKED
            } else {
                BST_UNCHECKED
            },
        );
        hint(h, editor.initial.all_day);
        return 1;
    }
    if message != WM_COMMAND {
        return 0;
    }
    let pointer = GetWindowLongPtrW(h, GWLP_USERDATA) as *mut Editor<'_>;
    let Some(editor) = pointer.as_mut() else {
        return 0;
    };
    let all_day = IsDlgButtonChecked(h, ALL_DAY) == BST_CHECKED.0;
    match (wp.0 & 0xffff) as i32 {
        ALL_DAY => {
            for (id, clock) in [(START, "09:00"), (END, "10:00")] {
                let value = get(h, id, 24);
                if all_day {
                    if let Some((date, _)) = value.split_once(' ') {
                        set(h, id, date);
                    }
                } else if NaiveDate::parse_from_str(&value, DATE).is_ok() {
                    set(h, id, &format!("{value} {clock}"));
                }
            }
            hint(h, all_day);
            1
        }
        id if id == IDOK.0 => {
            let title = get(h, TITLE, 1024).trim().to_owned();
            if title.is_empty() {
                let message = tr_pick("Informe o título do evento.", "Enter an event title.");
                let _ = MessageBoxW(
                    h,
                    pc(&wz(&message)),
                    pc(&wz("Google Calendar")),
                    MB_OK | MB_ICONWARNING,
                );
                if let Ok(field) = GetDlgItem(h, TITLE) {
                    let _ = SetFocus(field);
                }
                return 1;
            }
            let start = read_date(&get(h, START, 24), all_day, false, editor.initial.start);
            let end = read_date(&get(h, END, 24), all_day, true, editor.initial.end);
            if let (Some(start), Some(end)) = (start, end) {
                if start < end {
                    editor.result = Some(Draft {
                        title,
                        start,
                        end,
                        all_day,
                        notes: get(h, NOTES, 16_384).replace("\r\n", "\n"),
                    });
                    let _ = EndDialog(h, 1);
                    return 1;
                }
            }
            let _ = MessageBoxW(
                h,
                pc(&wz(&Error::Dates.message())),
                pc(&wz("Google Calendar")),
                MB_OK | MB_ICONWARNING,
            );
            1
        }
        id if id == IDCANCEL.0 => {
            let _ = EndDialog(h, 0);
            1
        }
        _ => 0,
    }
}

pub fn edit(calendar: &str, initial: Draft, creating: bool) -> Option<Draft> {
    let title = if creating {
        tr_pick("Novo evento do Google", "New Google event")
    } else {
        tr_pick("Editar evento do Google", "Edit Google event")
    };
    let template = Template::build(&title);
    let mut editor = Editor {
        calendar,
        initial,
        result: None,
    };
    let result = unsafe {
        DialogBoxIndirectParamW(
            None,
            template.as_ptr().cast(),
            wnd(),
            Some(proc),
            LPARAM((&mut editor as *mut Editor<'_>) as isize),
        )
    };
    if result == -1 {
        let _ = message_box(
            &tr_pick(
                "Não foi possível abrir o editor de eventos.",
                "Could not open the event editor.",
            ),
            "Google Calendar",
            MB_OK | MB_ICONWARNING,
        );
    }
    editor.result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_day_dates_use_the_last_visible_day_in_the_editor() {
        let end = read_date("2026-03-09", true, true, 0).unwrap();
        assert_eq!(date_text(end, true, true), "2026-03-09");
        assert_eq!(date_text(end, true, false), "2026-03-10");
    }

    #[test]
    fn native_editor_loads_controls_and_saves_an_event() {
        unsafe extern "system" fn submit(h: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> isize {
            let result = proc(h, message, wp, lp);
            if message == WM_INITDIALOG {
                set(h, TITLE, "New title");
                set(h, NOTES, "New notes");
                proc(h, WM_COMMAND, WPARAM(IDOK.0 as usize), LPARAM(0));
            }
            result
        }

        let mut editor = Editor {
            calendar: "Test calendar",
            initial: Draft {
                title: "Old title".into(),
                start: read_date("2026-12-10", true, false, 0).unwrap(),
                end: read_date("2026-12-12", true, true, 0).unwrap(),
                all_day: true,
                ..Default::default()
            },
            result: None,
        };
        let template = Template::build("Calendar editor");
        let result = unsafe {
            DialogBoxIndirectParamW(
                None,
                template.as_ptr().cast(),
                HWND::default(),
                Some(submit),
                LPARAM((&mut editor as *mut Editor<'_>) as isize),
            )
        };
        assert_eq!(result, 1);
        let edited = editor.result.unwrap();
        assert_eq!(edited.title, "New title");
        assert_eq!(edited.notes, "New notes");
        assert_eq!(edited.start, editor.initial.start);
        assert_eq!(edited.end, editor.initial.end);
        assert!(edited.all_day);
    }
}
