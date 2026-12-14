//! "Desligar o Windows" (Alt+F4 na área de trabalho, "What do you want the computer to do?") no alerta do Mac:
//! "Tem certeza de que deseja desligar o computador agora?" com a contagem de 60 s do Mac (sem resposta, desliga) e
//! Desligar, Reiniciar e Cancelar, o mesmo do menu da
//! Apple. `desligar_mac=1` liga; desligado por padrão; fica de fora no Leopard.
//! A janela do Windows é reconhecida pelos ids (não pelo título) e recebe Cancelar; quem desliga é o Shell, como no
//! menu da Apple (menubar::shutdown). Quem vê a janela aparecer é o gancho da Executar (executar.rs), o mesmo evento.
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::System::Shutdown::{EWX_POWEROFF, EWX_REBOOT};
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::{alertas, liquid, log, menubar, shell};

/// ids de "Shut Down Windows" (shell32): o combo da ação, a pergunta, o rastreador de desligamento escondido
const ID_ACAO: i32 = 2001;
const ID_PERGUNTA: i32 = 2028;
const ID_RASTREADOR: i32 = 2010;

pub fn ligado() -> bool {
    shell::setting("desligar_mac", "0") == "1" && !liquid::leopard()
}
fn tem(h: HWND, id: i32, classe: &str) -> bool {
    unsafe { GetDlgItem(h, id).map(|c| !c.0.is_null() && shell::class_name(c).eq_ignore_ascii_case(classe)).unwrap_or(false) }
}
/// é a "Desligar o Windows"? (sem depender do idioma)
pub fn e_desligar(h: HWND) -> bool {
    shell::class_name(h) == "#32770" && tem(h, ID_ACAO, "ComboBox") && tem(h, ID_PERGUNTA, "Static") && tem(h, ID_RASTREADOR, "Button") && tem(h, IDOK.0, "Button") && tem(h, IDCANCEL.0, "Button")
}
pub fn take(dlg: HWND) {
    if !ligado() || !e_desligar(dlg) {
        return;
    }
    // sai da tela já (o alerta leva um quadro para aparecer); volta se não houver como perguntar
    let mut wr = RECT::default();
    unsafe {
        let _ = GetWindowRect(dlg, &mut wr);
        let _ = SetWindowPos(dlg, None, -32000, -32000, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
    }
    if !pergunta() {
        unsafe {
            let _ = SetWindowPos(dlg, HWND_TOP, wr.left, wr.top, 0, 0, SWP_NOSIZE | SWP_ASYNCWINDOWPOS);
        }
        return; // outro alerta na tela: fica a do Windows
    }
    unsafe {
        let _ = PostMessageW(dlg, WM_COMMAND, WPARAM(IDCANCEL.0 as usize), LPARAM(0));
    }
    log!("desligar: Desligar do Windows no alerta do Mac");
}
/// Alt+F4 na mesa do Shell (mesa.rs): a mesa não fecha (fechar a janela apagava todos os ícones da área de trabalho).
/// O alerta do Mac abre direto, já no 1º toque e sem a "Desligar o Windows" piscar antes
pub fn alt_f4_na_mesa() {
    // o usuário pediu (13/12): na mesa o Alt+F4 abre sempre o alerta do Mac, mesmo com o desligar_mac desligado
    if pergunta() {
        log!("desligar: Alt+F4 na mesa, alerta do Mac");
    }
}
/// o alerta do Mac (Desligar, Cancelar, Reiniciar, com a contagem de 60 s); false se outro alerta já está na tela
fn pergunta() -> bool {
    let ok = alertas::escolher(
        &tr("Tem certeza de que deseja desligar o computador agora?"),
        &tr("Se você não fizer nada, o computador será desligado automaticamente em {n} segundos.").replace("{n}", "60"),
        &tr("Desligar"),
        &tr("Cancelar"),
        &tr("Reiniciar"),
        Box::new(|r| match r {
            1 => menubar::shutdown(EWX_POWEROFF),
            2 => menubar::shutdown(EWX_REBOOT),
            _ => {}
        }),
        menubar::icone_pc(),
    );
    if ok {
        // como o Desligar do Mac: sem resposta, desliga sozinho em 60 s
        alertas::contagem(60, &tr("Se você não fizer nada, o computador será desligado automaticamente em {n} segundos."));
    }
    ok
}
