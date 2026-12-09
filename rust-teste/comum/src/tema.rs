//! O estilo do WacOS (Ajustes > Aparência > Tema) num lugar só, para todos os apps: Sequoia, Tahoe (Liquid Glass),
//! Golden Gate e Leopard. A leitura é a do semaforo (ajustes.txt: liquid_glass, golden_gate, leopard).
//!
//! Troca ao vivo: os Ajustes chamam `avisar()` depois de gravar o tema, e todas as janelas de cima recebem a mensagem
//! registrada "WacOSTemaMudou". Os apps do app2d tratam sozinhos (app2d::run relê, troca a fonte e redesenha; o app
//! pode pedir mais com app2d::ao_trocar_tema); quem tem o próprio laço chama `mudou(m)` no wnd_proc.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tema {
    Sequoia,
    Tahoe,
    GoldenGate,
    Leopard,
}

/// o tema atual (relido do disco no máximo a cada 500 ms, ou já depois do aviso)
pub fn atual() -> Tema {
    let e = crate::semaforo::ler(false);
    if e.leopard {
        Tema::Leopard
    } else if e.aqua {
        Tema::GoldenGate
    } else if e.liquid {
        Tema::Tahoe
    } else {
        Tema::Sequoia
    }
}
/// Tahoe ou Golden Gate: os controles de vidro (Liquid Glass)
pub fn vidro() -> bool {
    matches!(atual(), Tema::Tahoe | Tema::GoldenGate)
}
pub fn sequoia() -> bool {
    atual() == Tema::Sequoia
}
pub fn golden_gate() -> bool {
    atual() == Tema::GoldenGate
}

/// a mensagem que vai para todas as janelas quando o tema muda
pub fn msg() -> u32 {
    crate::util::reg_msg("WacOSTemaMudou")
}
/// avisa todos os apps abertos que o tema mudou (os Ajustes chamam depois de gravar o ajustes.txt)
pub fn avisar() {
    crate::semaforo::ler(true);
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(windows::Win32::UI::WindowsAndMessaging::HWND_BROADCAST, msg(), windows::Win32::Foundation::WPARAM(0), windows::Win32::Foundation::LPARAM(0));
    }
}
/// no wnd_proc: true se `m` é o aviso de tema trocado (e o tema já foi relido)
pub fn mudou(m: u32) -> bool {
    if m == 0 || m != msg() {
        return false;
    }
    crate::semaforo::ler(true);
    true
}
