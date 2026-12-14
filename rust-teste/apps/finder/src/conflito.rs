//! GitLab #6 (05/12/2026): colar e soltar numa pasta do Finder com nome repetido mostravam o "Substituir ou Ignorar
//! Arquivos" do Explorador. Agora, como no Finder do Mac: "Já existe um item chamado “x” neste local", com Manter Ambos
//! (o novo ganha " 2"), Parar e Substituir. A caixa é uma MessageBox com os botões renomeados (gancho CBT só nesta
//! thread), e o Shell a desenha como o alerta do Mac (alertas.rs lê os textos dos botões). Sem nome repetido, nada muda:
//! o Windows copia/move como antes.

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::Threading::GetCurrentThreadId;
use comum::windows::Win32::UI::Shell::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::acoes::{free_name, stem_of};
use crate::base::*;
use crate::pasta::{is_dir, reload};

#[derive(Clone, Copy, PartialEq)]
pub enum Escolha {
    Substituir,
    ManterAmbos,
    Parar,
}

/// os itens de `paths` que já existem em `pasta` (vindos de outra pasta)
pub fn repetidos(paths: &[String], pasta: &str) -> Vec<String> {
    paths
        .iter()
        // symlink_metadata, não exists(): um atalho ou junction quebrado em `pasta` também é nome repetido
        .filter(|p| !same_path(&parent(p), pasta) && std::fs::symlink_metadata(join(pasta, &file_name(p))).is_ok())
        .cloned()
        .collect()
}

static mut ROTULOS: [Vec<u16>; 3] = [Vec::new(), Vec::new(), Vec::new()];
static mut GANCHO: HHOOK = HHOOK(std::ptr::null_mut());

unsafe extern "system" fn cbt(code: i32, w_: WPARAM, l: LPARAM) -> LRESULT {
    if code == HCBT_ACTIVATE as i32 {
        let dlg = HWND(w_.0 as *mut _);
        // só a caixa do Finder (diálogo do Windows, nesta thread, com os três botões): antes a primeira
        // janela ativada na thread levava os rótulos e o gancho desarmava, deixando a caixa sem eles
        let mut cls = [0u16; 16];
        let e_dialogo = GetClassNameW(dlg, &mut cls) == 6 && String::from_utf16_lossy(&cls[..6]) == "#32770";
        let e_da_thread = GetWindowThreadProcessId(dlg, None) == GetCurrentThreadId();
        let tem_botoes = [IDYES.0, IDNO.0, IDCANCEL.0].iter().all(|id| GetDlgItem(dlg, *id).is_ok());
        if e_dialogo && e_da_thread && tem_botoes {
            // Sim = Substituir, Não = Manter Ambos, Cancelar = Parar
            #[allow(static_mut_refs)]
            for (id, t) in [(IDYES.0, &ROTULOS[0]), (IDNO.0, &ROTULOS[1]), (IDCANCEL.0, &ROTULOS[2])] {
                let _ = SetDlgItemTextW(dlg, id, PCWSTR(t.as_ptr()));
            }
            let _ = UnhookWindowsHookEx(GANCHO);
            GANCHO = HHOOK(std::ptr::null_mut());
        }
    }
    CallNextHookEx(None, code, w_, l)
}

pub fn pergunta(dono: HWND, rep: &[String], mover: bool) -> Escolha {
    let nome = rep.first().map(|p| file_name(p)).unwrap_or_default();
    let texto = match (rep.len() > 1, mover) {
        (false, false) => tr_pick("Já existe um item chamado “{}” neste local. Deseja substituí-lo pelo que está copiando?", "An item named “{}” already exists in this location. Do you want to replace it with the one you’re copying?").replace("{}", &nome),
        (false, true) => tr_pick("Já existe um item chamado “{}” neste local. Deseja substituí-lo pelo que está movendo?", "An item named “{}” already exists in this location. Do you want to replace it with the one you’re moving?").replace("{}", &nome),
        (true, false) => tr_pick("Já existem {} itens com o mesmo nome neste local. Deseja substituí-los pelos que está copiando?", "{} items with the same names already exist in this location. Do you want to replace them with the ones you’re copying?").replace("{}", &rep.len().to_string()),
        (true, true) => tr_pick("Já existem {} itens com o mesmo nome neste local. Deseja substituí-los pelos que está movendo?", "{} items with the same names already exist in this location. Do you want to replace them with the ones you’re moving?").replace("{}", &rep.len().to_string()),
    };
    unsafe {
        ROTULOS = [wz(&tr_pick("Substituir", "Replace")), wz(&tr_pick("Manter Ambos", "Keep Both")), wz(&tr_pick("Parar", "Stop"))];
        GANCHO = SetWindowsHookExW(WH_CBT, Some(cbt), None, GetCurrentThreadId()).unwrap_or_default();
        let t = wz(&texto);
        let c = wz("Finder");
        let r = MessageBoxW(dono, PCWSTR(t.as_ptr()), PCWSTR(c.as_ptr()), MB_YESNOCANCEL | MB_ICONWARNING | MB_DEFBUTTON2);
        if !GANCHO.0.is_null() {
            let _ = UnhookWindowsHookEx(GANCHO);
            GANCHO = HHOOK(std::ptr::null_mut());
        }
        match r {
            IDYES => Escolha::Substituir,
            IDNO => Escolha::ManterAmbos,
            _ => Escolha::Parar,
        }
    }
}

/// resposta do alerta de programa/instalador
#[derive(Clone, Copy, PartialEq)]
pub enum Exec {
    Abrir,
    Admin,
    Cancelar,
}

/// programa ou instalador: Abrir / Abrir como Administrador / Cancelar, no alerta do Mac
pub fn pergunta_executavel(dono: HWND, nome: &str) -> Exec {
    let texto = tr_pick("“{}” é um programa ou instalador e pode fazer alterações neste computador. Deseja abri-lo?", "“{}” is a program or installer and can make changes to this computer. Do you want to open it?").replace("{}", nome);
    unsafe {
        ROTULOS = [wz(&tr_pick("Abrir", "Open")), wz(&tr_pick("Abrir como Administrador", "Open as Administrator")), wz(&tr_pick("Cancelar", "Cancel"))];
        GANCHO = SetWindowsHookExW(WH_CBT, Some(cbt), None, GetCurrentThreadId()).unwrap_or_default();
        let t = wz(&texto);
        let c = wz("Finder");
        let r = MessageBoxW(dono, PCWSTR(t.as_ptr()), PCWSTR(c.as_ptr()), MB_YESNOCANCEL | MB_ICONWARNING);
        if !GANCHO.0.is_null() {
            let _ = UnhookWindowsHookEx(GANCHO);
            GANCHO = HHOOK(std::ptr::null_mut());
        }
        match r {
            IDYES => Exec::Abrir,
            IDNO => Exec::Admin,
            _ => Exec::Cancelar,
        }
    }
}

/// copia ou move `paths` para `pasta` com a escolha feita (o Windows mostra o progresso, sem perguntar de novo)
pub fn executa(dono: HWND, paths: &[String], pasta: &str, mover: bool, e: Escolha) {
    if e == Escolha::Parar {
        return;
    }
    unsafe {
        let Ok(op) = CoCreateInstance::<_, IFileOperation>(&FileOperation, None, CLSCTX_ALL) else { return };
        let _ = op.SetOwnerWindow(dono);
        let mut flags = FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR;
        if e == Escolha::Substituir {
            flags |= FOF_NOCONFIRMATION;
        }
        let _ = op.SetOperationFlags(flags);
        let pw = wz(pasta);
        let Ok(dir) = SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(pw.as_ptr()), None) else { return };
        for p in paths {
            let w = wz(p);
            let Ok(it) = SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(w.as_ptr()), None) else { continue };
            let nome = file_name(p);
            // Manter Ambos: o que chega ganha " 2" (" 3"...), como no Mac
            let novo = if e == Escolha::ManterAmbos && std::fs::symlink_metadata(join(pasta, &nome)).is_ok() {
                let (mut st, mut ex) = stem_of(&nome);
                if is_dir(p) {
                    st += &ex;
                    ex.clear();
                }
                Some(wz(&free_name(pasta, &st, &ex)))
            } else {
                None
            };
            let n = novo.as_ref().map(|v| PCWSTR(v.as_ptr())).unwrap_or(PCWSTR::null());
            let _ = if mover { op.MoveItem(&it, &dir, n, None) } else { op.CopyItem(&it, &dir, n, None) };
        }
        let _ = op.PerformOperations();
    }
    reload();
}
