//! A versão em Rust é uma instalação à parte, ao lado da do C++ (pedido do usuário, 27/11/2026): pasta, tarefa de
//! login, registro em Aplicativos instalados, atalhos e "Abrir com" próprios, e nunca se atualiza pelo GitHub (as
//! releases de lá são o build do C++ e trocariam esta instalação por ele). Os dados (%APPDATA%\Shell) são os mesmos,
//! para trocar de uma para a outra sem perder os ajustes. Só uma das duas pode ser o shell ativo por vez.

//!
//! Edição única (01/12/2026: o usuário decidiu publicar só a versão em Rust e parar de manter as duas): compilado com
//! a variável WACOS_EDICAO_UNICA (build-rust.ps1 -Unica), o Rust assume a identidade da instalação normal: a pasta
//! Programs\WacOS, a tarefa "WacOS", "WacOS" em Aplicativos instalados, os ProgIDs Sequoia* e a atualização pelo
//! GitHub. Assim o atualizador de quem tem o C++ troca os programas pelos do Rust no mesmo lugar, sem reinstalar.

/// compilado como a edição única (no lugar do C++)
pub const UNICA: bool = option_env!("WACOS_EDICAO_UNICA").is_some();

/// %LOCALAPPDATA%\Programs\<PASTA>
pub const PASTA: &str = if UNICA { "WacOS" } else { "WacOS-Rust" };
/// nome em Aplicativos instalados, no atalho do Menu Iniciar e na pasta dos apps
pub const NOME: &str = if UNICA { "WacOS" } else { "WacOS (Rust)" };
/// tarefa agendada do login (a do C++ é "WacOS")
pub const TAREFA: &str = if UNICA { "WacOS" } else { "WacOS-Rust" };
/// tarefa das barras de título sem o Shell (a do C++ é "WacOS Title Bars")
pub const TAREFA_BARRAS: &str = if UNICA { "WacOS Title Bars" } else { "WacOS-Rust Title Bars" };
/// HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\<CHAVE>
pub const CHAVE_DESINSTALAR: &str = if UNICA { "WacOS" } else { "WacOS-Rust" };
/// prefixo dos ProgIDs e das Capabilities de Música e QuickTime (os do C++ são SequoiaMusic/SequoiaQuickTime)
pub const PROGID: &str = if UNICA { "Sequoia" } else { "WacOSRust" };
/// ProgIDs, chaves das Capabilities e nomes em Aplicativos padrão de Música e QuickTime (os mesmos do C++ na única)
pub const PROG_MUSICA: &str = if UNICA { "SequoiaMusic.Audio" } else { "WacOSRust.Music.Audio" };
pub const PROG_QUICKTIME: &str = if UNICA { "SequoiaQuickTime.Video" } else { "WacOSRust.QuickTime.Video" };
pub const CHAVE_SOFTWARE: &str = if UNICA { "Software\\SequoiaShell" } else { "Software\\WacOS-Rust" };
pub const CAP_MUSICA: &str = if UNICA { "Software\\SequoiaShell\\Musica\\Capabilities" } else { "Software\\WacOS-Rust\\Musica\\Capabilities" };
pub const CAP_QUICKTIME: &str = if UNICA { "Software\\SequoiaShell\\QuickTime\\Capabilities" } else { "Software\\WacOS-Rust\\QuickTime\\Capabilities" };
pub const REG_MUSICA: &str = if UNICA { "WacOS Music" } else { "WacOS (Rust) Music" };
pub const REG_QUICKTIME: &str = if UNICA { "WacOS QuickTime Player" } else { "WacOS (Rust) QuickTime Player" };
/// Pré-Visualização como visualizador de imagens (issue #442)
pub const PROG_PREVIEW: &str = if UNICA { "SequoiaPreview.Image" } else { "WacOSRust.Preview.Image" };
pub const CAP_PREVIEW: &str = if UNICA { "Software\\SequoiaShell\\Preview\\Capabilities" } else { "Software\\WacOS-Rust\\Preview\\Capabilities" };
pub const REG_PREVIEW: &str = if UNICA { "WacOS Preview" } else { "WacOS (Rust) Preview" };
/// TextEdit para texto simples e RTF (Ajustes > Geral > Apps Padrão), como no Mac
pub const PROG_TEXTEDIT: &str = if UNICA { "SequoiaTextEdit.Document" } else { "WacOSRust.TextEdit.Document" };
pub const CAP_TEXTEDIT: &str = if UNICA { "Software\\SequoiaShell\\TextEdit\\Capabilities" } else { "Software\\WacOS-Rust\\TextEdit\\Capabilities" };
pub const REG_TEXTEDIT: &str = if UNICA { "WacOS TextEdit" } else { "WacOS (Rust) TextEdit" };
/// procurar e instalar versões novas pelo GitHub (no beta as releases são do C++: nunca; na única, sim)
pub const ATUALIZA_PELO_GITHUB: bool = UNICA;

/// pasta da instalação desta edição
pub fn pasta_instalacao() -> String {
    format!("{}\\Programs\\{PASTA}", std::env::var("LOCALAPPDATA").unwrap_or_default())
}
/// o processo `exe` (caminho completo) é desta instalação? (o instalador só fecha os seus, nunca os do C++)
pub fn desta_instalacao(caminho: &str) -> bool {
    let base = pasta_instalacao().to_lowercase();
    let c = caminho.to_lowercase();
    c.starts_with(&format!("{base}\\")) || !c.contains("\\programs\\wacos\\")
}
