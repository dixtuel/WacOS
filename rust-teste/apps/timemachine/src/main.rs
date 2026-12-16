//! Time Machine (src\timemachine\main.cpp) sobre o Histórico de Arquivos do Windows.
#![windows_subsystem = "windows"]

use comum::app2d::{self, *};
use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Storage::FileHistory::*;
use comum::windows::Win32::Storage::FileSystem::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::WindowsProgramming::{DRIVE_FIXED, DRIVE_REMOTE, DRIVE_REMOVABLE};
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

#[derive(Clone, Copy, PartialEq)]
enum H {
    Toggle,
    Disk,
    Now,
    Restore,
    Options,
}

struct App {
    cfg: Option<IFhConfigMgr>,
    has_config: bool,
    target: String,
    target_url: String,
    until: String,
    state: String,
    msg: String,
    status: FH_BACKUP_STATUS,
    freq: u64,
    icon: Option<ID2D1Bitmap>,
    icon_tentou: bool,
    tf: Vec<IDWriteTextFormat>, // título, linha, rótulo, botão, pequeno
    hits: Vec<(H, RectF)>,
}
static A: Global<Option<App>> = Global::new(None);
fn a() -> &'static mut App {
    A.get().as_mut().unwrap()
}

fn state_text(s: u32) -> String {
    tr(match s {
        FH_STATE_OFF => "Desligado",
        FH_STATE_DISABLED_BY_GP => "Desligado pela política do sistema",
        FH_STATE_FATAL_CONFIG_ERROR => "Erro na configuração",
        FH_STATE_TARGET_ACCESS_DENIED => "Sem acesso ao disco de backup",
        FH_STATE_TARGET_FULL | FH_STATE_TARGET_FULL_RETENTION_MAX => "O disco de backup está cheio",
        FH_STATE_TARGET_LOW_SPACE => "Pouco espaço no disco de backup",
        FH_STATE_TARGET_ABSENT => "O disco de backup não está conectado",
        FH_STATE_TOO_MUCH_BEHIND => "Os backups estão atrasados",
        FH_STATE_NO_ERROR => "Tudo em dia",
        FH_STATE_RUNNING => "Fazendo backup…",
        FH_STATE_BACKUP_NOT_SUPPORTED => "Backup não suportado neste disco",
        _ => return String::new(),
    })
}

fn refresh() {
    let a = a();
    a.target.clear();
    a.target_url.clear();
    a.until.clear();
    a.state.clear();
    let Some(cfg) = &a.cfg else { return };
    unsafe {
        a.has_config = cfg.LoadConfiguration().is_ok();
        if !a.has_config {
            return;
        }
        if let Ok(s) = cfg.GetBackupStatus() {
            a.status = s;
        }
        if let Ok(t) = cfg.GetDefaultTarget() {
            if let Ok(s) = t.GetStringProperty(FH_TARGET_NAME) {
                a.target = s.to_string();
            }
            if let Ok(s) = t.GetStringProperty(FH_TARGET_URL) {
                a.target_url = s.to_string();
            }
        }
        let mut st = 0u32;
        let mut until = BSTR::new();
        if cfg.QueryProtectionStatus(&mut st, &mut until).is_ok() {
            a.state = state_text(st);
            a.until = until.to_string();
        }
        if let Ok(f) = cfg.GetLocalPolicy(FH_FREQUENCY) {
            if f != 0 {
                a.freq = f;
            }
        }
    }
}

fn reload() {
    unsafe {
        if let Ok(p) = FhServiceOpenPipe(true) {
            let _ = FhServiceReloadConfiguration(p);
            let _ = FhServiceClosePipe(p);
        }
    }
}

fn button(r: RectF, t: &str, kind: H, primary: bool, dark: bool) {
    use comum::kit::{Botao, Papel};
    let papel = if primary {
        Papel::Principal
    } else {
        Papel::Cores { fundo: if dark { rgb(72, 72, 74, 1.0) } else { rgb(229, 229, 234, 1.0) }, texto: if dark { rgb(245, 245, 247, 1.0) } else { rgb(29, 29, 31, 1.0) } }
    };
    Botao::novo(r, t, papel).raio(7.0).desenhar();
    a().hits.push((kind, r));
}

fn paint() {
    if !begin_paint() {
        return;
    }
    let a = a();
    a.hits.clear();
    let dark = dark();
    let sz = size();
    let txt = if dark { rgb(245, 245, 247, 1.0) } else { rgb(29, 29, 31, 1.0) };
    let gray = if dark { rgb(152, 152, 157, 1.0) } else { rgb(134, 134, 139, 1.0) };
    let linha = if dark { rgb(255, 255, 255, 0.10) } else { rgb(0, 0, 0, 0.10) };
    unsafe {
        app2d::rt().Clear(Some(&if dark { rgb(36, 36, 38, 1.0) } else { rgb(242, 242, 245, 1.0) }));
        if !a.icon_tentou {
            a.icon_tentou = true;
            a.icon = load_bitmap(&install_dir().join("icones").join("sequoia").join("Time Machine.png"));
        }
        if let Some(i) = &a.icon {
            app2d::rt().DrawBitmap(i, Some(&rf(36.0, 40.0, 196.0, 200.0)), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
        }
    }
    let (x, w_) = (230.0, sz.width - 30.0);
    let tf = a.tf.clone();
    text("Time Machine", &tf[0], rf(x, 34.0, w_, 70.0), txt);
    if a.cfg.is_none() {
        text(&tr("O Histórico de Arquivos do Windows não está disponível neste computador."), &tf[1], rf(x, 80.0, w_, 110.0), gray);
        end_paint();
        return;
    }
    if !a.has_config {
        text(&tr("Os backups ainda não foram configurados."), &tf[1], rf(x, 80.0, w_, 110.0), gray);
        button(rf(x, 124.0, x + 220.0, 156.0), &tr("Escolher Disco de Backup…"), H::Disk, true, dark);
        if !a.msg.is_empty() {
            text(&a.msg, &tf[4], rf(x, 170.0, w_, 190.0), rgb(255, 69, 58, 1.0));
        }
        end_paint();
        return;
    }
    let on = a.status == FH_STATUS_ENABLED;
    let sw = rf(w_ - 50.0, 80.0, w_, 108.0);
    fill(sw, if on { rgb(48, 209, 88, 1.0) } else if dark { rgb(72, 72, 74, 1.0) } else { rgb(209, 209, 214, 1.0) }, 14.0);
    circle(pt(if on { sw.right - 14.0 } else { sw.left + 14.0 }, (sw.top + sw.bottom) / 2.0), 12.0, rgb(255, 255, 255, 1.0), true, 1.5);
    a.hits.push((H::Toggle, sw));
    text(&tr("Fazer backup automaticamente"), &tf[1], rf(x, 80.0, w_ - 60.0, 108.0), txt);
    let mut y = 126.0;
    let mut row = |label: &str, value: &str| {
        fill(rf(x, y - 6.0, w_, y - 5.0), linha, 0.0);
        text(&tr(label), &tf[2], rf(x, y, x + 170.0, y + 26.0), gray);
        text(value, &tf[1], rf(x + 180.0, y, w_, y + 26.0), txt);
        y += 40.0;
    };
    let disco = if a.target.is_empty() {
        tr("Nenhum")
    } else if a.target_url.is_empty() {
        a.target.clone()
    } else {
        format!("{}  ({})", a.target, a.target_url)
    };
    row("Disco de backup", &disco);
    row("Último backup", &if a.until.is_empty() { tr("Nenhum") } else { a.until.clone() });
    row("Estado", &a.state.clone());
    let fq = if a.freq < 3600 {
        cf!(tr("A cada %llu minutos"), a.freq / 60)
    } else if a.freq < 86400 {
        cf!(if a.freq == 3600 { tr("A cada hora") } else { tr("A cada %llu horas") }, a.freq / 3600)
    } else {
        tr("Diariamente")
    };
    row("Frequência", &fq);
    y += 10.0;
    let mut bx = x;
    button(rf(bx, y, bx + 190.0, y + 32.0), &tr("Fazer Backup Agora"), H::Now, true, dark);
    bx += 200.0;
    button(rf(bx, y, bx + 190.0, y + 32.0), &if semaforo::leopard() { tr("Entrar no Time Machine") } else { tr("Restaurar Arquivos…") }, H::Restore, false, dark);
    y += 44.0;
    bx = x;
    button(rf(bx, y, bx + 190.0, y + 32.0), &tr("Escolher Disco…"), H::Disk, false, dark);
    bx += 200.0;
    button(rf(bx, y, bx + 190.0, y + 32.0), &tr("Opções…"), H::Options, false, dark);
    if !a.msg.is_empty() {
        text(&a.msg, &tf[4], rf(x, y + 44.0, w_, y + 64.0), gray);
    }
    end_paint();
}

fn choose_disk(scr: POINT) {
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return };
        let mut roots: Vec<String> = Vec::new();
        let sys = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into()) + "\\";
        let mask = GetLogicalDrives();
        for d in 0..26 {
            if mask & (1 << d) == 0 {
                continue;
            }
            let root = format!("{}:\\", (b'A' + d as u8) as char);
            let rw = wz(&root);
            let t = GetDriveTypeW(pc(&rw));
            if t != DRIVE_REMOVABLE && t != DRIVE_FIXED && t != DRIVE_REMOTE {
                continue;
            }
            if root.eq_ignore_ascii_case(&sys) {
                continue;
            }
            let mut label = [0u16; 260];
            let _ = GetVolumeInformationW(pc(&rw), Some(&mut label), None, None, None, None);
            let (mut free, mut total) = (0u64, 0u64);
            let _ = GetDiskFreeSpaceExW(pc(&rw), Some(&mut free), Some(&mut total), None);
            let lb = from_w(&label);
            let nome = if !lb.is_empty() {
                lb
            } else if t == DRIVE_REMOVABLE {
                tr("Disco Removível")
            } else {
                tr("Disco Local")
            };
            let item = cf!("%ls  %ls  (%.0f GB %ls)", root.as_str(), nome, free as f64 / 1e9, tr("livres"));
            let iw = wz(&item);
            let _ = AppendMenuW(m, MF_STRING, roots.len() + 1, pc(&iw));
            roots.push(root);
        }
        if roots.is_empty() {
            let t = wz(&tr("Nenhum outro disco encontrado"));
            let _ = AppendMenuW(m, MF_STRING | MF_GRAYED, 0, pc(&t));
        }
        let c = TrackPopupMenu(m, TPM_RETURNCMD, scr.x, scr.y, 0, wnd(), None).0;
        let _ = DestroyMenu(m);
        if c <= 0 {
            return;
        }
        let root = roots[c as usize - 1].clone();
        let cfg = a().cfg.clone().unwrap();
        if !a().has_config {
            if cfg.CreateDefaultConfiguration(true).is_err() {
                a().msg = tr("Não foi possível criar a configuração do Histórico de Arquivos.");
                return;
            }
            a().has_config = true;
        }
        let url = BSTR::from(root.as_str());
        let vr = cfg.ValidateTarget(&url).unwrap_or(FH_INVALID_DRIVE_TYPE);
        if vr != FH_VALID_TARGET && vr != FH_CURRENT_DEFAULT {
            a().msg = if vr == FH_TARGET_PART_OF_LIBRARY { tr("Esse disco faz parte das pastas protegidas; escolha outro.") } else { tr("Esse disco não pode ser usado para backup.") };
            return;
        }
        let rw = wz(&root);
        let mut label = [0u16; 260];
        let _ = GetVolumeInformationW(pc(&rw), Some(&mut label), None, None, None, None);
        let lb = from_w(&label);
        let name = BSTR::from(if lb.is_empty() { root.as_str() } else { lb.as_str() });
        if cfg.ProvisionAndSetNewTarget(&url, &name).is_ok() {
            let ativou = cfg.SetBackupStatus(FH_STATUS_ENABLED).is_ok();
            let salvou = cfg.SaveConfiguration().is_ok();
            reload();
            refresh();
            if ativou && salvou && a().status == FH_STATUS_ENABLED && a().has_config {
                a().msg = tr("Disco escolhido. O primeiro backup começa em instantes.");
            } else {
                a().msg = tr("Não foi possível ativar ou salvar a configuração do backup.");
            }
        } else {
            a().msg = tr("Não foi possível usar esse disco.");
        }
    }
}

fn options(scr: POINT) {
    unsafe {
        let a = a();
        let cfg = a.cfg.clone().unwrap();
        let (Ok(m), Ok(fq), Ok(keep)) = (CreatePopupMenu(), CreatePopupMenu(), CreatePopupMenu()) else { return };
        let fv: [u64; 9] = [600, 900, 1200, 1800, 3600, 3 * 3600, 6 * 3600, 12 * 3600, 86400];
        let fnm = ["10 minutos", "15 minutos", "20 minutos", "30 minutos", "1 hora", "3 horas", "6 horas", "12 horas", "Diariamente"];
        for i in 0..9 {
            let t = wz(&tr(fnm[i]));
            let _ = AppendMenuW(fq, MF_STRING | if a.freq == fv[i] { MF_CHECKED } else { MF_UNCHECKED }, 10 + i, pc(&t));
        }
        let ret = cfg.GetLocalPolicy(FH_RETENTION_TYPE).unwrap_or(0);
        let age = cfg.GetLocalPolicy(FH_RETENTION_AGE).unwrap_or(0);
        let unl = FH_RETENTION_UNLIMITED.0 as u64;
        let ab = FH_RETENTION_AGE_BASED.0 as u64;
        let add = |menu: HMENU, on: bool, id: usize, t: &str| {
            let t = wz(&tr(t));
            let _ = AppendMenuW(menu, MF_STRING | if on { MF_CHECKED } else { MF_UNCHECKED }, id, pc(&t));
        };
        add(keep, ret == unl, 30, "Para sempre");
        add(keep, ret == ab && age == 30, 31, "1 mês");
        add(keep, ret == ab && age == 365, 32, "1 ano");
        add(keep, ret == ab && age == 730, 33, "2 anos");
        let t1 = wz(&tr("Fazer backup"));
        let t2 = wz(&tr("Manter os backups"));
        let _ = AppendMenuW(m, MF_POPUP, fq.0 as usize, pc(&t1));
        let _ = AppendMenuW(m, MF_POPUP, keep.0 as usize, pc(&t2));
        let c = TrackPopupMenu(m, TPM_RETURNCMD, scr.x, scr.y, 0, wnd(), None).0;
        let _ = DestroyMenu(m);
        if (10..19).contains(&c) {
            let _ = cfg.SetLocalPolicy(FH_FREQUENCY, fv[c as usize - 10]);
        } else if c == 30 {
            let _ = cfg.SetLocalPolicy(FH_RETENTION_TYPE, unl);
        } else if (31..=33).contains(&c) {
            let _ = cfg.SetLocalPolicy(FH_RETENTION_TYPE, ab);
            let _ = cfg.SetLocalPolicy(FH_RETENTION_AGE, if c == 31 { 30 } else if c == 32 { 365 } else { 730 });
        }
        if c != 0 {
            let _ = cfg.SaveConfiguration();
            reload();
            refresh();
        }
    }
}

extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_PAINT => return wm_paint(h, paint),
            WM_ERASEBKGND => return LRESULT(1),
            WM_SIZE => {
                on_size(l);
                return LRESULT(0);
            }
            WM_DPICHANGED => {
                on_dpi(w_, l);
                return LRESULT(0);
            }
            WM_SETTINGCHANGE => {
                invalidate();
                return LRESULT(0);
            }
            WM_TIMER => {
                refresh();
                invalidate();
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => {
                let s_ = sc();
                let (x, y) = (get_x_lparam(l) as f32 / s_, get_y_lparam(l) as f32 / s_);
                let hits = a().hits.clone();
                for (kind, r) in hits {
                    if !in_rect(&r, x, y) {
                        continue;
                    }
                    let mut scr = POINT { x: (r.left * s_).round() as i32, y: (r.bottom * s_).round() as i32 };
                    let _ = comum::windows::Win32::Graphics::Gdi::ClientToScreen(h, &mut scr);
                    a().msg.clear();
                    let cfg = a().cfg.clone();
                    match kind {
                        H::Toggle => {
                            if let Some(cfg) = cfg {
                                let _ = cfg.SetBackupStatus(if a().status == FH_STATUS_ENABLED { FH_STATUS_DISABLED } else { FH_STATUS_ENABLED });
                                let _ = cfg.SaveConfiguration();
                                reload();
                                refresh();
                            }
                        }
                        H::Disk => choose_disk(scr),
                        H::Now => {
                            a().msg = match FhServiceOpenPipe(true) {
                                Ok(p) => {
                                    let r = FhServiceStartBackup(p, false);
                                    let _ = FhServiceClosePipe(p);
                                    if r.is_ok() { tr("Backup iniciado.") } else { tr("Não foi possível iniciar o backup (o disco está conectado?).") }
                                }
                                Err(_) => tr("O serviço do Histórico de Arquivos não respondeu."),
                            };
                            SetTimer(h, 1, 3000, None);
                        }
                        H::Restore => {
                            let sh = if semaforo::leopard() { find_window("ShellMensagens") } else { None };
                            if let Some(sh) = sh {
                                let mut pid = 0u32;
                                GetWindowThreadProcessId(sh, Some(&mut pid));
                                let _ = AllowSetForegroundWindow(pid);
                                let _ = PostMessageW(sh, reg_msg("ShellAbrirPainel"), WPARAM(18), LPARAM(0));
                            } else {
                                shell_open("FileHistory.exe", None);
                            }
                        }
                        H::Options => options(scr),
                    }
                    invalidate();
                    return LRESULT(0);
                }
                return LRESULT(0);
            }
            WM_KEYDOWN => {
                if GetKeyState(VK_CONTROL.0 as i32) < 0 && w_.0 == 'W' as usize {
                    let _ = DestroyWindow(h);
                }
                return LRESULT(0);
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                return LRESULT(0);
            }
            _ => {}
        }
        DefWindowProcW(h, m, w_, l)
    }
}

fn main() {
    if !app2d::init() {
        std::process::exit(1);
    }
    let cfg: Option<IFhConfigMgr> = unsafe { CoCreateInstance(&FhConfigMgr, None, CLSCTX_INPROC_SERVER).ok() };
    *A.get() = Some(App {
        cfg,
        has_config: false,
        target: String::new(),
        target_url: String::new(),
        until: String::new(),
        state: String::new(),
        msg: String::new(),
        status: FH_STATUS_DISABLED,
        freq: 3600,
        icon: None,
        icon_tentou: false,
        tf: Vec::new(),
        hits: Vec::new(),
    });
    refresh();
    let disp = if has_font("SF Pro Display") { "SF Pro Display".to_string() } else { family() };
    a().tf = vec![
        fmt_full(26.0, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, false, Some(&disp)),
        fmt(14.0),
        fmt(13.0),
        fmt_wa(13.0, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_CENTER),
        fmt(12.0),
    ];
    let Some(h) = create_main("TimeMachineJanela", "Time Machine", proc_, 780, 470) else { std::process::exit(1) };
    unsafe {
        SetTimer(h, 1, 10000, None);
    }
    show(h, SW_SHOWNORMAL);
    std::process::exit(run());
}
