//! Connects Google operations to Calendar. Remote events go into the display model only.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use comum::app2d::{append_menu, day_start, invalidate, message_box, modo_foto, pick_file, wnd};
use comum::windows::core::PCWSTR;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::{pc, shell_open, tr, tr_pick, wz};

use crate::google::{
    Calendar, Client, DesktopClient, Draft, Error, Event, Login, Settings, Snapshot,
};
use crate::{a, add_days, add_months, from_min, google_dialog, month_start, Cal, Ev, V_YEAR};

pub const WM_RESULT: u32 = WM_APP + 7;
const REMOTE_CALENDAR: i32 = -1_000_000;

pub fn is_remote(id: i32) -> bool {
    id <= REMOTE_CALENDAR
}

enum Change {
    SignedIn,
    Synced(Snapshot),
    Saved(Event),
    Deleted(i32),
}

struct Job {
    client: Option<Client>,
    result: Result<Change, Error>,
}

#[derive(Default)]
pub struct State {
    path: PathBuf,
    settings: Settings,
    client: Option<Client>,
    pending: Option<Receiver<Job>>,
    calendars: BTreeMap<i32, Calendar>,
    events: HashMap<i32, Event>,
    last_attempt: Option<((i64, i64), Instant)>,
    needs_login: bool,
    editing: bool,
    alert_errors: bool,
    status: String,
}

impl State {
    fn desktop(&self) -> Option<DesktopClient> {
        self.settings
            .client
            .clone()
            .or_else(DesktopClient::configured)
    }

    fn ready(&self) -> bool {
        self.client.is_some() && !self.needs_login
    }
}

pub fn init() {
    if modo_foto() {
        return;
    }
    let app = a();
    let state = &mut app.google;
    state.path = app.file.with_extension("google.bin");
    match Settings::read(&state.path) {
        Ok(settings) => state.settings = settings,
        Err(error) => state.status = error.message(),
    }
    if let Some(refresh) = state.settings.refresh_token.clone() {
        if let Some(desktop) = state.desktop() {
            state.client = Some(Client::existing(desktop, refresh));
        } else {
            state.status = Error::Client.message();
        }
    }
}

pub fn status() -> String {
    let state = &a().google;
    if state.pending.is_some() {
        if state.ready() {
            tr_pick("Sincronizando calendários…", "Syncing calendars…")
        } else {
            tr_pick(
                "Conclua o acesso no navegador",
                "Finish signing in in your browser",
            )
        }
    } else if !state.status.is_empty() {
        state.status.clone()
    } else if state.ready() {
        let name = default_calendar().map(|(_, cal)| cal.name);
        match name {
            Some(name) => format!("{} {name}", tr_pick("Novos eventos em", "New events in")),
            None => tr_pick(
                "Novos eventos no calendário local",
                "New events in local calendar",
            ),
        }
    } else {
        tr_pick("Abre no seu navegador", "Opens in your browser")
    }
}

pub fn connect_button() -> Option<String> {
    let state = &a().google;
    if state.ready() {
        return None;
    }
    Some(if state.pending.is_some() {
        tr_pick("Conectando…", "Connecting…")
    } else if state.needs_login {
        tr_pick("Reconectar Google Calendar", "Reconnect Google Calendar")
    } else {
        tr_pick("Conectar Google Calendar", "Connect Google Calendar")
    })
}

pub fn activate(screen: POINT, options: bool) {
    if options || a().google.ready() {
        menu(screen);
    } else if a().google.pending.is_none() {
        login();
    }
}

fn display_error(error: Error) {
    let _ = message_box(&error.message(), "Google Calendar", MB_OK | MB_ICONWARNING);
}

fn persist() -> bool {
    let state = &mut a().google;
    if let Err(error) = state.settings.save(&state.path) {
        state.status = error.message();
        return false;
    }
    true
}

fn configure() -> Option<DesktopClient> {
    let Some(path) = pick_file(
        false,
        &[("OAuth Desktop client (*.json)", "*.json")],
        None,
        None,
    ) else {
        return None;
    };
    match DesktopClient::from_file(std::path::Path::new(&path)) {
        Ok(client) => {
            let old = a().google.settings.client.replace(client.clone());
            if persist() {
                Some(client)
            } else {
                a().google.settings.client = old;
                display_error(Error::Storage);
                None
            }
        }
        Err(error) => {
            display_error(error);
            None
        }
    }
}

fn launch(job: impl FnOnce() -> Job + Send + 'static, alert_errors: bool) {
    let (tx, rx) = mpsc::channel();
    let owner = wnd().0 as usize;
    let state = &mut a().google;
    state.pending = Some(rx);
    state.alert_errors = alert_errors;
    state.status.clear();
    std::thread::spawn(move || {
        if tx.send(job()).is_ok() {
            let _ = unsafe { PostMessageW(HWND(owner as *mut _), WM_RESULT, WPARAM(0), LPARAM(0)) };
        }
    });
    invalidate();
}

fn login() {
    let client = match a().google.desktop() {
        Some(client) => client,
        None => {
            let text = tr_pick(
                "Para entrar, este build precisa de um cliente OAuth do tipo Aplicativo para computador com a Google Calendar API ativada. Escolher o JSON desse cliente?",
                "To sign in, this build needs a Desktop app OAuth client with the Google Calendar API enabled. Choose its JSON file?",
            );
            if message_box(&text, "Google Calendar", MB_OKCANCEL | MB_ICONINFORMATION) != IDOK {
                return;
            }
            let Some(client) = configure() else { return };
            client
        }
    };
    let flow = match Login::start(client) {
        Ok(flow) => flow,
        Err(error) => {
            display_error(error);
            return;
        }
    };
    if !shell_open(&flow.url, None) {
        let _ = message_box(
            &tr_pick(
                "Não foi possível abrir o navegador padrão.",
                "Could not open the default browser.",
            ),
            "Google Calendar",
            MB_OK | MB_ICONWARNING,
        );
        return;
    }
    launch(
        move || match flow.wait() {
            Ok(client) => Job {
                client: Some(client),
                result: Ok(Change::SignedIn),
            },
            Err(error) => Job {
                client: None,
                result: Err(error),
            },
        },
        true,
    );
}

fn clear_remote() {
    let app = a();
    if app.google.events.contains_key(&app.sel_ev) {
        app.sel_ev = -1;
    }
    app.cals.retain(|c| !is_remote(c.id));
    app.ev.retain(|e| !is_remote(e.cal));
    app.google.calendars.clear();
    app.google.events.clear();
    app.google.last_attempt = None;
}

fn disconnect() {
    let old = a().google.settings.clone();
    let state = &mut a().google;
    state.settings.refresh_token = None;
    state.settings.default_calendar = None;
    state.settings.local_default = false;
    state.settings.hidden.clear();
    if !persist() {
        a().google.settings = old;
        display_error(Error::Storage);
        return;
    }
    a().google.client = None;
    a().google.needs_login = false;
    a().google.status.clear();
    clear_remote();
    invalidate();
}

fn desired_range() -> (i64, i64) {
    let anchor = month_start(a().anchor);
    if a().view == V_YEAR {
        let january = add_months(anchor, 1 - from_min(anchor).wMonth as i32);
        (january, add_months(january, 12))
    } else {
        (add_months(anchor, -1), add_months(anchor, 2))
    }
}

pub fn refresh(force: bool) {
    if modo_foto() || wnd().0.is_null() {
        return;
    }
    let range = desired_range();
    let state = &mut a().google;
    if !state.ready() || state.pending.is_some() || state.editing {
        return;
    }
    if !force
        && state
            .last_attempt
            .is_some_and(|(last, at)| last == range && at.elapsed() < Duration::from_secs(90))
    {
        return;
    }
    let mut client = state.client.clone().unwrap();
    let hidden = state.settings.hidden.clone();
    state.last_attempt = Some((range, Instant::now()));
    launch(
        move || {
            let result = client
                .snapshot(range.0, range.1, &hidden)
                .map(Change::Synced);
            Job {
                client: Some(client),
                result,
            }
        },
        force,
    );
}

fn default_calendar() -> Option<(i32, Calendar)> {
    let state = &a().google;
    if !state.ready() || state.settings.local_default {
        return None;
    }
    let writable = state.calendars.iter().filter(|(_, c)| c.writable);
    let found = writable
        .clone()
        .find(|(_, c)| state.settings.default_calendar.as_ref() == Some(&c.id))
        .or_else(|| writable.clone().find(|(_, c)| c.primary))
        .or_else(|| writable.clone().next());
    found.map(|(id, c)| (*id, c.clone()))
}

fn insert_event(app: &mut crate::App, event: Event, prior: Option<i32>) -> Option<i32> {
    let (&cal, _) = app
        .google
        .calendars
        .iter()
        .find(|(_, c)| c.id == event.calendar_id)?;
    let color = app.cals.iter().find(|c| c.id == cal && c.on)?.color;
    let id = prior.unwrap_or_else(|| {
        let id = app.next_id;
        app.next_id += 1;
        id
    });
    let ev = Ev {
        id,
        start: event.draft.start,
        end: event.draft.end,
        all_day: event.draft.all_day,
        title: if event.draft.title.is_empty() {
            tr_pick("Sem título", "Untitled")
        } else {
            event.draft.title.clone()
        },
        color,
        notes: event.draft.notes.clone(),
        cal,
    };
    app.ev.push(ev);
    app.google.events.insert(id, event);
    Some(id)
}

fn synced(snapshot: Snapshot) {
    let app = a();
    let last = std::mem::take(&mut app.google.calendars);
    let old_ids: HashMap<_, _> = last
        .iter()
        .map(|(id, cal)| (cal.id.as_str(), *id))
        .collect();
    let mut next_id = last.keys().next().copied().unwrap_or(REMOTE_CALENDAR + 1) - 1;
    app.cals.retain(|c| !is_remote(c.id));
    let mut calendars = snapshot.calendars;
    calendars.sort_by_key(|c| (!c.primary, c.name.to_lowercase()));
    for (i, cal) in calendars.into_iter().enumerate() {
        let id = old_ids.get(cal.id.as_str()).copied().unwrap_or_else(|| {
            let id = next_id;
            next_id -= 1;
            id
        });
        let name = format!("{} · Google", cal.name);
        let on = !app.google.settings.hidden.contains(&cal.id);
        app.cals.push(Cal {
            id,
            name,
            color: (i % 7) as i32,
            on,
        });
        app.google.calendars.insert(id, cal);
    }
    let ids: HashMap<_, _> = app
        .google
        .events
        .iter()
        .map(|(id, e)| ((e.calendar_id.clone(), e.id.clone()), *id))
        .collect();
    let mut replaced: BTreeMap<String, Vec<Event>> = BTreeMap::new();
    let mut errors = Vec::new();
    for (id, events) in snapshot.events {
        if app.google.settings.hidden.contains(&id) {
            continue;
        }
        match events {
            Ok(events) => {
                replaced.insert(id, events);
            }
            Err(error) => {
                let name = app
                    .google
                    .calendars
                    .values()
                    .find(|cal| cal.id == id)
                    .map(|cal| cal.name.as_str())
                    .unwrap_or("Google Calendar");
                errors.push(format!("{name} · {}", error.message()));
            }
        }
    }
    app.google.events.retain(|_, e| {
        app.google.calendars.values().any(|c| c.id == e.calendar_id)
            && !app.google.settings.hidden.contains(&e.calendar_id)
            && !replaced.contains_key(&e.calendar_id)
    });
    app.ev
        .retain(|e| !is_remote(e.cal) || app.google.events.contains_key(&e.id));
    for event in replaced.into_values().flatten() {
        let prior = ids
            .get(&(event.calendar_id.clone(), event.id.clone()))
            .copied();
        insert_event(app, event, prior);
    }
    if app.sel_ev >= 0 && !app.ev.iter().any(|e| e.id == app.sel_ev) {
        app.sel_ev = -1;
    }
    app.google.status = errors.join("\n\n");
}

pub fn received() {
    let outcome = match a().google.pending.as_ref().map(Receiver::try_recv) {
        Some(Ok(outcome)) => outcome,
        Some(Err(TryRecvError::Disconnected)) => Job {
            client: None,
            result: Err(Error::Network),
        },
        _ => return,
    };
    a().google.pending = None;
    let alert = a().google.alert_errors;
    let mut store = false;
    if let Some(client) = outcome.client {
        if a().google.settings.refresh_token.as_deref() != Some(client.refresh_token()) {
            a().google.settings.refresh_token = Some(client.refresh_token().into());
            store = true;
        }
        a().google.client = Some(client);
    }
    match outcome.result {
        Ok(Change::SignedIn) => {
            clear_remote();
            a().google.needs_login = false;
            a().google.settings.hidden.clear();
            a().google.settings.default_calendar = None;
            a().google.settings.local_default = false;
            store = true;
        }
        Ok(Change::Synced(snapshot)) => synced(snapshot),
        Ok(Change::Saved(event)) => {
            let day = day_start(event.draft.start);
            let app = a();
            let prior = app.google.events.iter().find_map(|(&id, old)| {
                (old.calendar_id == event.calendar_id && old.id == event.id).then_some(id)
            });
            if let Some(id) = prior {
                app.ev.retain(|e| e.id != id);
                app.google.events.remove(&id);
            }
            if let Some(id) = insert_event(app, event, prior) {
                a().sel_ev = id;
                a().sel_day = day;
                a().anchor = day;
            }
            a().google.last_attempt = None;
        }
        Ok(Change::Deleted(id)) => {
            a().google.events.remove(&id);
            a().ev.retain(|e| e.id != id);
            if a().sel_ev == id {
                a().sel_ev = -1;
            }
            a().google.last_attempt = None;
        }
        Err(error) => {
            if matches!(error, Error::SignIn | Error::Client) && a().google.client.is_some() {
                a().google.needs_login = true;
            }
            if matches!(error, Error::Conflict | Error::Missing) {
                a().google.last_attempt = None;
            }
            a().google.status = error.message();
            if alert {
                display_error(error);
            }
        }
    }
    if store && !persist() {
        display_error(Error::Storage);
    }
    invalidate();
}

pub fn toggle(id: i32) {
    let Some(cal) = a().google.calendars.get(&id).cloned() else {
        return;
    };
    let old = a().google.settings.hidden.clone();
    let hidden = &mut a().google.settings.hidden;
    let hidden_now = if hidden.remove(&cal.id) {
        false
    } else {
        hidden.insert(cal.id.clone());
        true
    };
    if persist() {
        if let Some(c) = crate::find_cal(id) {
            c.on = !hidden_now;
        }
        if hidden_now {
            let app = a();
            app.ev.retain(|e| e.cal != id);
            app.google.events.retain(|_, e| e.calendar_id != cal.id);
        }
        a().google.last_attempt = None;
    } else {
        a().google.settings.hidden = old;
        display_error(Error::Storage);
    }
    invalidate();
}

pub fn menu(screen: POINT) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let enabled = |yes| {
            if yes {
                MF_STRING
            } else {
                MF_STRING | MF_GRAYED
            }
        };
        let ready = a().google.ready();
        let idle = a().google.pending.is_none();
        let label = if a().google.needs_login {
            tr_pick("Entrar novamente", "Sign in again")
        } else {
            tr_pick("Entrar com Google…", "Sign in with Google…")
        };
        append_menu(menu, enabled(idle && !ready), 1, &label);
        if a().google.client.is_none() {
            append_menu(
                menu,
                enabled(idle),
                2,
                &tr_pick("Configurar cliente OAuth…", "Configure OAuth client…"),
            );
        } else {
            append_menu(
                menu,
                enabled(idle && ready),
                3,
                &tr_pick("Sincronizar agora", "Sync now"),
            );
            append_menu(
                menu,
                enabled(idle),
                4,
                &tr_pick("Desconectar neste dispositivo", "Disconnect this device"),
            );
        }
        if !a().google.status.is_empty() {
            append_menu(
                menu,
                MF_STRING,
                6,
                &tr_pick("Detalhes da sincronização…", "Sync details…"),
            );
        }
        let choices: Vec<_> = a()
            .google
            .calendars
            .values()
            .filter(|cal| cal.writable)
            .cloned()
            .collect();
        if ready && !choices.is_empty() {
            if let Ok(sub) = CreatePopupMenu() {
                let default = default_calendar().map(|(_, c)| c.id);
                let check = |on| if on { MF_CHECKED } else { MF_UNCHECKED };
                append_menu(
                    sub,
                    MF_STRING | check(default.is_none()),
                    5,
                    &tr_pick("Calendário local", "Local calendar"),
                );
                for (i, cal) in choices.iter().enumerate() {
                    append_menu(
                        sub,
                        MF_STRING | check(default.as_ref() == Some(&cal.id)),
                        10 + i,
                        &cal.name.replace('&', "&&"),
                    );
                }
                let _ = AppendMenuW(
                    menu,
                    MF_POPUP,
                    sub.0 as usize,
                    pc(&wz(&tr_pick(
                        "Calendário para novos eventos",
                        "Calendar for new events",
                    ))),
                );
            }
        }
        let selected = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            screen.x,
            screen.y,
            0,
            wnd(),
            None,
        )
        .0;
        let _ = DestroyMenu(menu);
        if a().google.pending.is_some() {
            return;
        }
        match selected {
            1 => login(),
            2 => {
                configure();
                invalidate();
            }
            3 => refresh(true),
            4 => disconnect(),
            5 => change_default(None),
            6 => {
                let status = a().google.status.clone();
                let _ = message_box(&status, "Google Calendar", MB_OK | MB_ICONINFORMATION);
            }
            x if x >= 10 => {
                if let Some(c) = choices.get((x - 10) as usize) {
                    change_default(Some(c.id.clone()));
                }
            }
            _ => {}
        }
    }
}

fn change_default(calendar: Option<String>) {
    let old = a().google.settings.clone();
    let state = &mut a().google;
    state.settings.local_default = calendar.is_none();
    if let Some(id) = calendar.as_ref() {
        state.settings.hidden.remove(id);
    }
    state.settings.default_calendar = calendar;
    if persist() {
        a().google.last_attempt = None;
    } else {
        a().google.settings = old;
        display_error(Error::Storage);
    }
    invalidate();
}

fn can_write() -> bool {
    if !a().google.ready() {
        display_error(Error::SignIn);
        return false;
    }
    if a().google.pending.is_some() {
        let _ = message_box(
            &tr_pick(
                "Aguarde a sincronização e tente novamente.",
                "Wait for the sync to finish and try again.",
            ),
            "Google Calendar",
            MB_OK | MB_ICONINFORMATION,
        );
        return false;
    }
    true
}

fn editor(calendar: &Calendar, draft: Draft, creating: bool) -> Option<Draft> {
    a().google.editing = true;
    let result = google_dialog::edit(&calendar.name, draft, creating);
    a().google.editing = false;
    result
}

pub fn create(day: i64, at: i64, all_day: bool) -> bool {
    if a().google.settings.local_default || a().google.client.is_none() {
        return false;
    }
    if a().google.needs_login {
        display_error(Error::SignIn);
        return true;
    }
    let Some((id, cal)) = default_calendar() else {
        if a().google.settings.default_calendar.is_some() || a().google.pending.is_some() {
            let _ = message_box(&tr_pick("O calendário do Google ainda não está disponível. Sincronize ou escolha outro calendário.", "The Google calendar is not available yet. Sync or choose another calendar."), "Google Calendar", MB_OK | MB_ICONINFORMATION);
            return true;
        }
        return false;
    };
    if !can_write() {
        return true;
    }
    let base = Draft {
        start: if all_day { day } else { at },
        end: if all_day { add_days(day, 1) } else { at + 60 },
        all_day,
        ..Default::default()
    };
    let Some(draft) = editor(&cal, base, true) else {
        return true;
    };
    if a().google.settings.hidden.contains(&cal.id) {
        toggle(id);
    }
    if !can_write() {
        return true;
    }
    let mut client = a().google.client.clone().unwrap();
    launch(
        move || {
            let result = client.create(&cal, &draft).map(Change::Saved);
            Job {
                client: Some(client),
                result,
            }
        },
        true,
    );
    true
}

pub fn edit_event(id: i32) -> bool {
    let Some(event) = a().google.events.get(&id).cloned() else {
        return false;
    };
    if !event.editable {
        display_error(Error::Denied);
        return true;
    }
    if !can_write() {
        return true;
    }
    let Some(calendar) = a()
        .google
        .calendars
        .values()
        .find(|c| c.id == event.calendar_id)
        .cloned()
    else {
        return true;
    };
    let Some(draft) = editor(&calendar, event.draft.clone(), false) else {
        return true;
    };
    if draft == event.draft {
        return true;
    }
    if event.recurring || event.guests {
        let text = match (event.recurring, event.guests) {
            (true, true) => tr_pick(
                "Alterar apenas esta ocorrência e avisar os convidados?",
                "Update only this occurrence and notify its guests?",
            ),
            (true, false) => tr_pick(
                "Alterar apenas esta ocorrência?",
                "Update only this occurrence?",
            ),
            _ => tr_pick(
                "Salvar no Google Calendar e avisar os convidados?",
                "Save to Google Calendar and notify the guests?",
            ),
        };
        a().google.editing = true;
        let confirmed =
            message_box(&text, "Google Calendar", MB_OKCANCEL | MB_ICONINFORMATION) == IDOK;
        a().google.editing = false;
        if !confirmed {
            return true;
        }
    }
    let mut client = a().google.client.clone().unwrap();
    launch(
        move || {
            let result = client.edit(&calendar, &event, &draft).map(Change::Saved);
            Job {
                client: Some(client),
                result,
            }
        },
        true,
    );
    true
}

pub fn delete_event(id: i32) -> bool {
    let Some(event) = a().google.events.get(&id).cloned() else {
        return false;
    };
    if !event.editable {
        display_error(Error::Denied);
        return true;
    }
    if !can_write() {
        return true;
    }
    let prompt = match (event.recurring, event.guests) {
        (true, true) => tr_pick(
            "Apagar só esta ocorrência do Google Calendar e avisar os convidados?",
            "Delete only this occurrence from Google Calendar and notify guests?",
        ),
        (true, false) => tr_pick(
            "Apagar só esta ocorrência do Google Calendar?",
            "Delete only this occurrence from Google Calendar?",
        ),
        (false, true) => tr_pick(
            "Apagar o evento do Google Calendar e avisar os convidados?",
            "Delete the event from Google Calendar and notify guests?",
        ),
        (false, false) => tr_pick(
            "Apagar o evento do Google Calendar?",
            "Delete the event from Google Calendar?",
        ),
    };
    a().google.editing = true;
    let confirmed = message_box(
        &format!("{prompt}\n\n{}", event.draft.title),
        "Google Calendar",
        MB_OKCANCEL | MB_ICONWARNING | MB_DEFBUTTON2,
    ) == IDOK;
    a().google.editing = false;
    if !confirmed {
        return true;
    }
    let mut client = a().google.client.clone().unwrap();
    launch(
        move || {
            let result = client.delete(&event).map(|()| Change::Deleted(id));
            Job {
                client: Some(client),
                result,
            }
        },
        true,
    );
    true
}

pub fn event_menu(id: i32, screen: POINT) -> bool {
    let Some(event) = a().google.events.get(&id) else {
        return false;
    };
    let editable = event.editable;
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return true;
        };
        let enabled = if editable {
            MF_STRING
        } else {
            MF_STRING | MF_GRAYED
        };
        append_menu(menu, enabled, 1, &tr_pick("Editar evento…", "Edit event…"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        append_menu(menu, enabled, 2, &tr("Apagar"));
        let picked = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            screen.x,
            screen.y,
            0,
            wnd(),
            None,
        )
        .0;
        let _ = DestroyMenu(menu);
        match picked {
            1 => {
                edit_event(id);
            }
            2 => {
                delete_event(id);
            }
            _ => {}
        }
    }
    true
}
