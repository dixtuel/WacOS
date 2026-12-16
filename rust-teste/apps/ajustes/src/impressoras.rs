//! Impressoras e Scanners. A fila é identificada pelo nome devolvido pelo spooler.
use std::cell::RefCell;
use std::process::Command;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use comum::windows::Win32::Graphics::Printing::*;
use comum::windows::Win32::Foundation::FreeLibrary;
use comum::windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};
use comum::windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::{pc, tr, wz};

use crate::modelo::{Page, Row};
use crate::paginas::*;
use crate::sistema::{self as sys, Printer};
use crate::{modo_foto, na_interface, open_uri, push, rebuild, window};

const ICON: u16 = 0xE749;
const DEFAULT: &str = "Impressora padrão";
const ADD: &str = "Adicionar Impressora, Scanner ou Fax…";
const TEST: &str = "Imprimir Página de Teste…";

type Queues = Result<(Vec<Printer>, String), ()>;

#[derive(Default)]
struct Inventory {
    queues: Option<Queues>,
    pending: bool,
    revision: u64,
}

impl Inventory {
    fn begin(&mut self) -> Option<u64> {
        if self.pending {
            return None;
        }
        self.pending = true;
        Some(self.revision)
    }

    fn invalidate(&mut self) {
        self.queues = None;
        self.pending = false;
        self.revision += 1;
    }

    fn update(&mut self, revision: u64, queues: Queues) -> bool {
        // Não restaurar dados de uma consulta iniciada antes de remover/trocar a fila.
        if revision != self.revision {
            return false;
        }
        self.pending = false;
        if self.queues.as_ref() == Some(&queues) {
            return false;
        }
        self.queues = Some(queues);
        self.revision += 1;
        true
    }
}

thread_local! {
    static INVENTORY: RefCell<Inventory> = RefCell::default();
}

fn read_queues() -> Queues {
    sys::printers().map(|list| (list, sys::default_printer())).map_err(|_| ())
}

// A lista e a impressora padrão também podem esperar pelo spooler. Compartilhar
// uma consulta entre a lista e o cartão, sem travar a interface ao ganhar foco.
fn refresh_queues() {
    // A primeira página é montada antes do CreateWindow. Sem destinatário,
    // na_interface descartaria a resposta e a consulta ficaria pendente para sempre.
    // WM_ACTIVATE e o timer voltam a chamar a página com o HWND já disponível.
    if crate::HWND_ATOM.load(Ordering::Relaxed) == 0 {
        return;
    }
    let Some(revision) = INVENTORY.with_borrow_mut(Inventory::begin) else { return };
    if std::thread::Builder::new().spawn(move || {
        let queues = read_queues();
        na_interface(Box::new(move || {
            if INVENTORY.with_borrow_mut(|s| s.update(revision, queues)) {
                let app = crate::a();
                if app.win_active && app.hist.get(app.hist_at as usize).is_some_and(|e| e.side == crate::sidebar_index_for("impressoras")) {
                    rebuild();
                }
            }
        }));
    }).is_err() {
        INVENTORY.with_borrow_mut(|s| s.update(revision, Err(())));
    }
}

fn with_queues(build: impl FnOnce(Option<Queues>) -> Page) -> Page {
    if modo_foto() {
        return build(Some(read_queues()));
    }
    if INVENTORY.with_borrow(|s| s.queues.is_none()) {
        refresh_queues();
    }
    let (queues, revision) = INVENTORY.with_borrow(|s| (s.queues.clone(), s.revision));
    let mut p = build(queues);
    let refresh_card = p.refresh_when_idle.take();
    p.refresh_when_idle = Some(Rc::new(move || {
        if !crate::a().win_active {
            return false;
        }
        if INVENTORY.with_borrow(|s| s.revision != revision) {
            return true;
        }
        refresh_queues();
        refresh_card.as_ref().is_some_and(|f| f())
    }));
    p
}

pub fn page() -> Page {
    let mut p = with_queues(|queues| match queues {
        Some(Ok((list, default))) => printer_list(list, &default),
        Some(Err(())) => message("Não foi possível listar as impressoras."),
        None => message("Carregando…"),
    });
    p.groups.push(plain(buttons(vec![(ADD, f0(|| open_uri("ms-settings:printers")))])));
    p
}

fn message(text: &str) -> Page {
    Page { groups: vec![g0(vec![note(text)])], ..Default::default() }
}

fn printer_list(list: Vec<Printer>, default: &str) -> Page {
    let mut p = Page::default();
    if list.is_empty() {
        p.groups.push(g0(vec![note("Nenhuma impressora.")]));
        return p;
    }
    let names = list.iter().map(|q| q.name.clone()).collect();
    let index = list.iter().position(|q| q.name == default).map_or(-1, |i| i as i32);
    let mut group = g(vec![], "Impressoras", "");
    for q in &list {
        let printer = q.clone();
        let badge = if q.name == default { "Padrão" } else { "" };
        group.rows.push(link_v(&q.name, move || open(&printer), ICON, C_GRAY, move || badge.into()));
    }
    p.groups.push(g0(vec![popup_v(DEFAULT, names, move || index, move |i| {
        if let Some(q) = list.get(i as usize) {
            change(q, Change::Default);
        }
    })]));
    p.groups.push(group);
    p
}

fn open(q: &Printer) {
    let printer = q.clone();
    let status = Arc::new(Mutex::new(Status { text: "Carregando…", pending: false }));
    push(&q.name, Rc::new(move || with_queues(|queues| {
        // Uma fila removida pode continuar no histórico de navegação.
        match queues {
            Some(Ok((list, default))) if list.contains(&printer) => {
                refresh_status(&printer, &status);
                details(&printer, printer.name == default, status.clone())
            }
            None => message("Carregando…"),
            _ => message("Impressora indisponível."),
        }
    })));
}

struct Status {
    text: &'static str,
    pending: bool,
}

fn status_text(flags: u32) -> &'static str {
    match flags {
        0 => "Pronta",
        s if s & PRINTER_STATUS_PENDING_DELETION != 0 => "Removendo…",
        s if s & (PRINTER_STATUS_OFFLINE | PRINTER_STATUS_SERVER_OFFLINE) != 0 => "Offline",
        s if s & PRINTER_STATUS_PAPER_JAM != 0 => "Papel atolado",
        s if s & PRINTER_STATUS_PAPER_OUT != 0 => "Sem papel",
        s if s & (PRINTER_STATUS_NOT_AVAILABLE | PRINTER_STATUS_SERVER_UNKNOWN) != 0 => "Indisponível",
        s if s & (PRINTER_STATUS_ERROR | PRINTER_STATUS_USER_INTERVENTION | PRINTER_STATUS_NO_TONER | PRINTER_STATUS_DOOR_OPEN) != 0 => "Erro",
        s if s & PRINTER_STATUS_PAUSED != 0 => "Pausado",
        s if s & PRINTER_STATUS_PRINTING != 0 => "Imprimindo",
        s if s & PRINTER_STATUS_TONER_LOW != 0 => "Pouco toner",
        s if s & (PRINTER_STATUS_BUSY | PRINTER_STATUS_PROCESSING | PRINTER_STATUS_INITIALIZING | PRINTER_STATUS_WARMING_UP) != 0 => "Ocupada",
        _ => "Indisponível",
    }
}

// OpenPrinter e GetPrinter podem esperar pela rede. No máximo uma consulta por cartão.
fn refresh_status(printer: &Printer, state: &Arc<Mutex<Status>>) {
    {
        let mut s = state.lock().unwrap();
        if s.pending || modo_foto() {
            return;
        }
        s.pending = true;
    }
    let q = printer.clone();
    let result = state.clone();
    if std::thread::Builder::new().spawn(move || {
        let text = q.status().map(status_text).unwrap_or("Indisponível");
        let mut s = result.lock().unwrap();
        s.pending = false;
        if s.text != text {
            s.text = text;
            drop(s);
            na_interface(Box::new(move || {
                if crate::a().win_active && crate::a().page.title == q.name {
                    crate::redraw();
                }
            }));
        }
    }).is_err() {
        *state.lock().unwrap() = Status { text: "Indisponível", pending: false };
    }
}

fn details(q: &Printer, default: bool, status: Arc<Mutex<Status>>) -> Page {
    let mut p = Page::default();
    let current = q.clone();
    let state = status.clone();
    p.refresh_when_idle = Some(Rc::new(move || {
        refresh_status(&current, &state);
        false
    }));
    let kind = if default { DEFAULT } else if q.connection { "Impressora de rede" } else { "Impressora local" };
    p.groups.push(plain(hero(ICON, C_GRAY, &q.name, kind)));
    p.groups.push(g0(vec![
        value("Estado", move || status.lock().unwrap().text.into()),
        driver_row(q, Driver::Queue, "Fila de Impressão", 0xE8FD),
        driver_row(q, Driver::Preferences, "Preferências de Impressão", 0xE713),
        driver_row(q, Driver::Properties, "Propriedades da Impressora", 0xE946),
    ]));
    let mut actions = vec![driver_row(q, Driver::Test, TEST, ICON)];
    if !default {
        let target = q.clone();
        actions.push(button(DEFAULT, "Definir como Padrão", move || change(&target, Change::Default), ""));
    }
    let target = q.clone();
    actions.push(button("Remover Impressora", "Remover…", move || change(&target, Change::Remove), ""));
    p.groups.push(g0(actions));
    p
}

#[derive(Clone, Copy, PartialEq)]
enum Driver {
    Queue,
    Preferences,
    Properties,
    Test,
}

// O printui.exe exige elevação. Usar a entrada de alta resolução da mesma biblioteca
// pelo rundll32, com a entrada clássica nas versões antigas do Windows.
fn print_ui_entry() -> &'static str {
    static ENTRY: std::sync::OnceLock<&str> = std::sync::OnceLock::new();
    ENTRY.get_or_init(|| unsafe {
        use comum::windows::core::{s, w};
        if let Ok(module) = LoadLibraryExW(w!("printui.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) {
            let supported = GetProcAddress(module, s!("PrintUIEntryDPIAwareW")).is_some();
            let _ = FreeLibrary(module);
            if supported {
                return "printui.dll,PrintUIEntryDPIAware";
            }
        }
        "printui.dll,PrintUIEntry"
    })
}

impl Driver {
    fn command(self, name: &str) -> Option<Command> {
        // PrintUI aceita /n seguido do nome exato. Não passar por cmd.exe.
        if name.is_empty() || name.contains(['"', '\0', '\r', '\n']) {
            return None;
        }
        let mut dir = [0u16; 512];
        let len = unsafe { GetSystemDirectoryW(Some(&mut dir)) } as usize;
        if len == 0 || len >= dir.len() {
            return None;
        }
        let system = std::path::PathBuf::from(String::from_utf16_lossy(&dir[..len]));
        let option = match self {
            Self::Queue => "/o",
            Self::Preferences => "/e",
            Self::Properties => "/p",
            Self::Test => "/k",
        };
        let mut cmd = Command::new(system.join("rundll32.exe"));
        cmd.current_dir(system).args([print_ui_entry(), option, "/n", name]);
        Some(cmd)
    }
}

fn driver_row(q: &Printer, action: Driver, label: &'static str, icon: u16) -> Row {
    let name = q.name.clone();
    link(label, move || {
        if modo_foto() || (action == Driver::Test && !confirm(&name, "Imprimir uma página de teste nesta impressora?")) {
            return;
        }
        let queue = name.clone();
        if std::thread::Builder::new().spawn(move || {
            if action.command(&queue).and_then(|mut cmd| cmd.spawn().ok()).is_none() {
                na_interface(Box::new(move || error(&queue, "Não foi possível iniciar a ação da impressora.")));
            }
        }).is_err() {
            error(&name, "Não foi possível iniciar a ação da impressora.");
        }
    }, icon, C_GRAY)
}

fn confirm(name: &str, question: &str) -> bool {
    let prompt = wz(&format!("{}\n\n{}", tr(question), name));
    unsafe { MessageBoxW(window(), pc(&prompt), pc(&wz(&tr("Impressoras"))), MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) == IDYES }
}

fn error(name: &str, message: &str) {
    unsafe {
        let _ = MessageBoxW(window(), pc(&wz(&format!("{}\n\n{}", tr(message), name))), pc(&wz(&tr("Impressoras"))), MB_OK | MB_ICONERROR);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Change {
    Default,
    Remove,
}

static CHANGING: AtomicBool = AtomicBool::new(false);

fn change(printer: &Printer, action: Change) {
    if modo_foto() || CHANGING.load(Ordering::Relaxed) {
        return;
    }
    if action == Change::Remove && !confirm(&printer.name, "Remover esta impressora deste computador?") {
        return;
    }
    if CHANGING.swap(true, Ordering::Relaxed) {
        return;
    }
    let q = printer.clone();
    if std::thread::Builder::new().spawn(move || {
        let ok = sys::printers().is_ok_and(|list| list.contains(&q)) && match action {
            Change::Default => q.set_default().is_ok(),
            Change::Remove => q.remove().is_ok(),
        };
        CHANGING.store(false, Ordering::Relaxed);
        na_interface(Box::new(move || {
            if !ok {
                error(&q.name, match action {
                    Change::Default => "Não foi possível definir a impressora padrão.",
                    Change::Remove => "Não foi possível remover a impressora.",
                });
            } else {
                INVENTORY.with_borrow_mut(Inventory::invalidate);
                refresh_queues();
                if action == Change::Remove && crate::a().page.title == q.name {
                    crate::go_back();
                }
            }
            rebuild();
        }));
    }).is_err() {
        CHANGING.store(false, Ordering::Relaxed);
        error(&printer.name, "Não foi possível iniciar a ação da impressora.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modelo::Kind;

    fn example(name: &str) -> Printer {
        Printer { name: name.into(), connection: name.starts_with(r"\\") }
    }

    #[test]
    fn building_the_start_page_before_the_window_does_not_leave_a_pending_request() {
        assert_eq!(crate::HWND_ATOM.load(Ordering::Relaxed), 0);
        let p = page();
        assert!(p.refresh_when_idle.is_some());
        INVENTORY.with_borrow(|s| assert!(!s.pending && s.queues.is_none()));
    }

    #[test]
    fn inventory_only_refreshes_the_page_when_visible_data_changes() {
        let mut state = Inventory::default();
        let printers = vec![example("PDF"), example("Local")];
        assert!(state.update(state.revision, Ok((printers.clone(), "PDF".into()))));
        let revision = state.begin().unwrap();
        assert!(state.begin().is_none());
        assert!(!state.update(revision, Ok((printers.clone(), "PDF".into()))));
        assert!(!state.pending);
        assert_eq!(state.revision, 1);
        assert!(state.update(state.revision, Ok((printers, "Local".into()))));
        assert!(state.update(state.revision, Ok((vec![example("Local")], "Local".into()))));
        assert!(state.update(state.revision, Err(())));
        assert!(!state.update(state.revision, Err(())));
        assert!(state.update(state.revision, Ok((vec![], String::new()))));
    }

    #[test]
    fn late_reply_after_removal_does_not_restore_the_old_queue() {
        let mut state = Inventory::default();
        let old = state.begin().unwrap();
        state.invalidate();
        let current = state.begin().unwrap();
        assert!(!state.update(old, Ok((vec![example("PDF")], "PDF".into()))));
        assert!(state.pending && state.queues.is_none());
        assert!(state.update(current, Ok((vec![], String::new()))));
    }

    #[test]
    fn every_printer_opens_its_own_page_and_the_default_stays_selected() {
        let names = ["Local", r"\\server\Печать на складе"];
        let page = printer_list(names.iter().map(|n| example(n)).collect(), names[1]);
        let popup = &page.groups[0].rows[0];
        assert_eq!(popup.get_idx.as_ref().unwrap()(), 1);
        assert_eq!(popup.options, names);
        let rows = &page.groups[1].rows;
        assert_eq!(rows.len(), 2);
        for (i, row) in rows.iter().enumerate() {
            assert!(row.kind == Kind::Link && row.click.is_some());
            assert_eq!(row.label, names[i]);
            assert_eq!(row.value.as_ref().unwrap()(), if i == 1 { "Padrão" } else { "" });
        }
        let empty = printer_list(Vec::new(), "");
        assert_eq!(empty.groups[0].rows[0].label, "Nenhuma impressora.");
    }

    #[test]
    fn card_has_live_status_and_actions_and_skips_redundant_default_action() {
        let state = Arc::new(Mutex::new(Status { text: "Carregando…", pending: true }));
        for default in [true, false] {
            let page = details(&example("PDF"), default, state.clone());
            let status = page.groups[1].rows[0].value.as_ref().unwrap();
            state.lock().unwrap().text = "Imprimindo";
            assert_eq!(status(), "Imprimindo");
            let actions: Vec<_> = page.groups.iter().flat_map(|g| &g.rows).filter(|r| r.click.is_some()).collect();
            assert_eq!(actions.len(), if default { 5 } else { 6 });
            assert_eq!(actions.iter().any(|r| r.label == DEFAULT), !default);
            assert!(actions.iter().any(|r| r.label == TEST));
            assert!(actions.iter().any(|r| r.label == "Remover Impressora"));
        }
    }

    #[test]
    fn status_prioritizes_faults_over_activity() {
        assert_eq!(status_text(0), "Pronta");
        assert_eq!(status_text(PRINTER_STATUS_OFFLINE | PRINTER_STATUS_PRINTING), "Offline");
        assert_eq!(status_text(PRINTER_STATUS_PAPER_JAM | PRINTER_STATUS_ERROR), "Papel atolado");
        assert_eq!(status_text(PRINTER_STATUS_PAUSED | PRINTER_STATUS_BUSY), "Pausado");
        assert_eq!(status_text(PRINTER_STATUS_PRINTING), "Imprimindo");
    }

    #[test]
    fn driver_arguments_target_one_queue_without_executing_any_command() {
        for name in ["Microsoft Print to PDF", r"\\printserver\Склад & Офис (2)", "Lab, Desk 1"] {
            for (driver, option) in [(Driver::Queue, "/o"), (Driver::Preferences, "/e"), (Driver::Properties, "/p"), (Driver::Test, "/k")] {
                let cmd = driver.command(name).unwrap();
                let program = std::path::Path::new(cmd.get_program());
                assert!(program.is_absolute() && program.ends_with("rundll32.exe"));
                assert_eq!(cmd.get_args().collect::<Vec<_>>(), [print_ui_entry(), option, "/n", name]);
            }
        }
        for invalid in ["", "pdf\" /k", "desk\0name", "office\r\n"] {
            assert!(Driver::Queue.command(invalid).is_none());
        }
    }

    #[test]
    #[ignore = "reads the Microsoft Print to PDF queue on Windows"]
    fn reads_virtual_printer_status_without_submitting_a_job() {
        let list = sys::printers().unwrap();
        let pdf = list.iter().find(|q| q.name == "Microsoft Print to PDF").unwrap();
        assert!(pdf.status().is_ok());
    }
}
