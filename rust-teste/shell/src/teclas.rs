//! Atalhos de teclado escolhidos pelo usuário (pedido de 02/12/2026, issue #568: "deixe o usuário colocar qual tecla
//! quiser no Launchpad, Spotlight e todos os outros recursos"). Cada ação pode ter um atalho próprio no ajustes.txt
//! (`atalho_<ação>` = "ctrl+alt+shift+win+<código da tecla>", gravado pelos Ajustes > Teclado), que vale antes dos
//! atalhos fixos; e a tecla Windows sozinha abre a ação de `tecla_win_sozinha` (padrão: Launchpad).
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::RwLock;

use crate::shell;

/// as ações, na mesma ordem dos Ajustes (o índice + 1 é o código guardado no gancho; 0 = nada)
pub const ACOES: [&str; 13] = ["launchpad", "spotlight", "mission", "siri", "ilha_ia", "central", "notificacoes", "ajustes", "finder", "mesa", "captura", "monitor", "bloquear"];

pub const CTRL: u8 = 1;
pub const ALT: u8 = 2;
pub const SHIFT: u8 = 4;
pub const WIN: u8 = 8;

#[derive(Clone, Copy)]
pub struct Atalho {
    pub mods: u8,
    pub vk: u32,
    pub acao: u8,
}

static TABELA: RwLock<Vec<Atalho>> = RwLock::new(Vec::new());
static WIN_SOZINHA: AtomicU8 = AtomicU8::new(1);

/// "ctrl+win+75" → (mods, vk)
pub fn le(s: &str) -> Option<(u8, u32)> {
    let mut mods = 0u8;
    let mut vk = 0u32;
    for p in s.split('+').map(|x| x.trim().to_ascii_lowercase()) {
        match p.as_str() {
            "ctrl" => mods |= CTRL,
            "alt" => mods |= ALT,
            "shift" => mods |= SHIFT,
            "win" => mods |= WIN,
            n => vk = n.parse().ok()?,
        }
    }
    (vk != 0).then_some((mods, vk))
}

/// relê os ajustes (na partida e quando o ajustes.txt muda)
pub fn recarregar() {
    let mut v = Vec::new();
    for (i, a) in ACOES.iter().enumerate() {
        if let Some((mods, vk)) = le(&shell::setting(&format!("atalho_{a}"), "")) {
            v.push(Atalho { mods, vk, acao: i as u8 + 1 });
        }
    }
    if let Ok(mut t) = TABELA.write() {
        *t = v;
    }
    let s = shell::setting("tecla_win_sozinha", "launchpad");
    let w = if s == "nada" { 0 } else { ACOES.iter().position(|a| *a == s).map(|i| i as u8 + 1).unwrap_or(1) };
    WIN_SOZINHA.store(w, Ordering::Relaxed);
}

/// dentro do gancho: a ação do atalho apertado (só teclas que não são modificadoras)
pub fn procura(mods: u8, vk: u32) -> Option<u8> {
    // Win+L fica reservado ao bloqueio do Windows.
    if mods == WIN && vk == 0x4C { return None; }
    let t = TABELA.try_read().ok()?;
    t.iter().find(|a| a.mods == mods && a.vk == vk).map(|a| a.acao)
}

pub fn win_sozinha() -> u8 {
    WIN_SOZINHA.load(Ordering::Relaxed)
}

pub fn tem_atalhos() -> bool {
    TABELA.try_read().map(|t| !t.is_empty()).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_custom_shortcut_with_modifiers() {
        assert_eq!(le("alt+32"), Some((ALT, 32)));
        assert_eq!(le("ctrl+shift+win+75"), Some((CTRL | SHIFT | WIN, 75)));
        assert_eq!(le(""), None);
        assert_eq!(le("alt"), None);
    }
}
