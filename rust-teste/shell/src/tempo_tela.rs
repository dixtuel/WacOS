//! Tempo de Tela (Screen Time): mede o app da frente a cada 5 s e grava o uso por dia e por hora
//! em %APPDATA%\Shell\TempoDeTela (formato em comum::tempodetela). A página dos Ajustes só lê.
//!
//! Fica no Shell porque ele já roda a sessão inteira: não precisa de um app separado nem de um
//! agente escondido. Desligado em Ajustes > Tempo de Uso (tempo_de_tela=0), não conta nada;
//! apps excluídos e a inatividade (sessão bloqueada ou parada) também ficam de fora do uso dos apps.
//! Também avisa quando um limite (geral, por app ou Tempo de Descanso) é atingido e os lembretes de pausa.

use std::time::Duration;

use comum::tempodetela as tt;
use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::System::SystemInformation::GetTickCount;
use comum::windows::Win32::System::Threading::*;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::{app2d, tr};

const PASSO_SEG: u64 = 5;
/// parado há tanto tempo (ou sessão bloqueada): conta como inatividade, não como uso do app
const OCIOSO_MS: u32 = 5 * 60 * 1000;

/// dicas de pausa (as mesmas do Mac "de verdade": olho 20-20-20, levantar, água, alongar)
const DICAS: [&str; 5] = [
    "20-20-20: olhe para algo a 6 metros por 20 segundos",
    "Levante e ande 5 minutos",
    "Beba um pouco de água",
    "Alongue o pescoço e os ombros devagar",
    "Pisque devagar e olhe para longe antes de voltar à tela",
];

fn caminho_do_processo(pid: u32) -> String {
    let mut out = String::new();
    unsafe {
        if let Ok(hp) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            let mut buf = [0u16; 520];
            let mut n = buf.len() as u32;
            if QueryFullProcessImageNameW(hp, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n).is_ok() {
                out = String::from_utf16_lossy(&buf[..n as usize]);
            }
            let _ = CloseHandle(hp);
        }
    }
    out
}

/// true: registrou o passo (a hora vem do relógio local)
fn amostrar(acc: &mut tt::Uso) -> bool {
    let hora = app2d::local_now().wHour as u8;
    unsafe {
        let mut lii = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
        let mut inativo = GetLastInputInfo(&mut lii).as_bool() && GetTickCount().wrapping_sub(lii.dwTime) > OCIOSO_MS;
        let fg = GetForegroundWindow();
        if !fg.0.is_null() {
            let mut pid = 0u32;
            GetWindowThreadProcessId(fg, Some(&mut pid));
            let exe = if pid != 0 { caminho_do_processo(pid) } else { String::new() };
            let nome = exe.rsplit('\\').next().unwrap_or(&exe).to_lowercase();
            if nome == "logonui.exe" || nome == "lockapp.exe" {
                inativo = true; // tela de bloqueio
            } else if !inativo && !exe.is_empty() && nome != "wacoshell.exe" && !tt::excluido(&nome) {
                *acc.entry((hora, exe)).or_default() += PASSO_SEG;
                return true;
            }
        }
        if inativo {
            *acc.entry((hora, tt::OCIOSO.to_string())).or_default() += PASSO_SEG;
        }
        !inativo
    }
}

/// um aviso por dia quando o limite diário, o de uma app ou o Tempo de Descanso são atingidos
fn verificar_limites(acc: &tt::Uso) {
    if tt::aviso_dia() == tt::hoje() {
        return;
    }
    let agora = app2d::local_now();
    let min = agora.wHour as u32 * 60 + agora.wMinute as u32;
    let mut motivo = None;
    if let Some((i, f)) = tt::descanso() {
        if tt::dentro_descanso(min, i, f) {
            motivo = Some(tr("Tempo de Descanso"));
        }
    }
    let apps = tt::por_app(acc);
    if motivo.is_none() {
        let lim = tt::limite_min();
        let total: u64 = apps.iter().filter(|(k, _)| k.as_str() != tt::OCIOSO).map(|(_, v)| *v).sum();
        if lim > 0 && total >= lim * 60 {
            motivo = Some(tr("Limite de Tempo"));
        }
    }
    if motivo.is_none() {
        for (k, v) in &apps {
            let lim = tt::limite_app(k);
            if lim > 0 && *v >= lim * 60 {
                motivo = Some(format!("{}: {}", tr("Limite de Tempo"), tt::nome_app(k)));
                break;
            }
        }
    }
    if let Some(m) = motivo {
        tt::marcar_aviso();
        crate::atualizacao::avisar(&m, &tr("Você atingiu o tempo definido em Ajustes > Tempo de Uso."));
    }
}

/// lembrete de pausa a cada X minutos de uso (o índice da dica roda a cada aviso)
fn verificar_pausa(desde: &mut u64, ativo: bool) {
    let pausa = tt::pausa_min();
    if pausa == 0 || !ativo {
        return;
    }
    *desde += PASSO_SEG;
    if *desde >= pausa * 60 {
        *desde = 0;
        let idx: usize = tt::setting_num("tempo_dica", 0) as usize % DICAS.len();
        tt::set_num("tempo_dica", ((idx + 1) % DICAS.len()) as u64);
        crate::atualizacao::avisar(&tr("Pausa"), &tr(DICAS[idx]));
    }
}

/// uma thread só, sem janela: dorme 5 s, mede, e grava o dia a cada 30 s (e ao virar o dia)
pub fn iniciar() {
    std::thread::spawn(|| {
        let mut dia = tt::hoje();
        let mut acc = tt::ler_uso(&dia);
        let mut tique = 0u32;
        let mut desde_pausa = 0u64;
        loop {
            std::thread::sleep(Duration::from_secs(PASSO_SEG));
            if !tt::ativo() {
                continue; // desligado nos Ajustes
            }
            let d = tt::hoje();
            if d != dia {
                tt::gravar_uso(&dia, &acc);
                dia = d;
                acc = tt::ler_uso(&dia);
            }
            let ativo = amostrar(&mut acc);
            verificar_limites(&acc);
            verificar_pausa(&mut desde_pausa, ativo);
            tique += 1;
            if tique % 6 == 0 {
                tt::gravar_uso(&dia, &acc);
            }
        }
    });
}
