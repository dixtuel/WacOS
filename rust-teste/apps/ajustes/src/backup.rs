//! A portable, versioned subset of ajustes.txt. No paths, startup flags or credentials.
use std::collections::BTreeMap;
use std::io::{self, Read};
use std::path::Path;
use comum::{ajustes, app2d, tr};
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use crate::paginas::{button, g};

type Values = BTreeMap<String, String>;
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Backup {
    wacos_desktop: u8,
    preferences: Values,
}

fn valid(key: &str, v: &str) -> Option<bool> {
    let range = |lo: f32, hi: f32| v.parse::<f32>().is_ok_and(|n| (lo..=hi).contains(&n));
    Some(match key {
        "tamanho" => range(16., 128.),
        "ampliacao_tamanho" => range(16., 256.),
        "dock_espaco" => range(0., 32.),
        "dock_margem" => range(0., 40.),
        "dock_folga" => range(0., 24.),
        "dock_raio" | "dock_opacidade" => range(0., 100.),
        "dock_posicao" => matches!(v, "baixo" | "esquerda" | "direita"),
        "dock_cor" => matches!(v, "auto" | "clara" | "escura" | "destaque"),
        "dock_indicador" => matches!(v, "ponto" | "traco"),
        "dock_indicador_tamanho" => matches!(v, "normal" | "grande"),
        "dock_previa_tamanho" => matches!(v, "p" | "m" | "g"),
        "dock_previa_atraso" => matches!(v, "80" | "250" | "600"),
        "minimizar_efeito" => matches!(v, "genio" | "escala"),
        "ocultar" => matches!(v, "0" | "1" | "inteligente" | "desligado"),
        "clique_mostra_mesa" => matches!(v, "0" | "1" | "palco"),
        "ampliacao" | "dock_barra_oculto" | "dock_downloads" | "dock_mostrar_mesa"
        | "mesa_icones" | "barra_ocultar" | "barra_embaixo" | "barra_ocultar_maximizada"
        | "barra_todos_monitores" | "relogio_segundos" | "barra_privacidade" => matches!(v, "0" | "1"),
        _ => return None,
    })
}

fn snapshot(m: &Values) -> io::Result<Vec<u8>> {
    let preferences = m.iter().filter(|(k, v)| valid(k, v) == Some(true))
        .map(|(k, v)| (k.clone(), v.clone())).collect();
    Ok(serde_json::to_vec_pretty(&Backup { wacos_desktop: 1, preferences })?)
}
fn parse(bytes: &[u8]) -> io::Result<Values> {
    let b: Backup = serde_json::from_slice(bytes)?;
    if b.wacos_desktop != 1 || !b.preferences.iter().all(|(k, v)| valid(k, v) == Some(true)) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(b.preferences)
}
fn replace(m: &mut Values, preferences: Values) {
    m.retain(|k, _| valid(k, "").is_none());
    m.extend(preferences);
}

#[derive(Clone, Copy, PartialEq)]
enum Action { Export, Import, Reset, Undo }

fn run(action: Action) -> io::Result<()> {
    if crate::modo_foto() {
        return Ok(());
    }
    crate::flush_slide();
    let path = Path::new(crate::SETTINGS_PATH.get().as_str()).to_owned();
    let undo = path.with_file_name("wacos-desktop-previous.json");
    let export = action == Action::Export;
    let source = match action {
        Action::Reset => None,
        Action::Undo => Some(undo.clone()),
        _ => {
            let Some(file) = app2d::pick_file(export, &[("WacOS", "*.json")], Some("json"), export.then_some("WacOS-desktop.json")) else { return Ok(()) };
            let file = Path::new(&file);
            if !file.extension().is_some_and(|s| s.eq_ignore_ascii_case("json")) {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            if export {
                ajustes::gravar_texto_atomico(file, &snapshot(&ajustes::ler(&path)?)?)?;
                app2d::message_box(&tr("Backup salvo."), "WacOS", MB_OK);
                return Ok(());
            }
            Some(file.to_owned())
        }
    };
    let preferences = if let Some(file) = source {
        let mut buf = Vec::new();
        std::fs::File::open(file)?.take(65537).read_to_end(&mut buf)?;
        if buf.len() > 65536 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        parse(&buf)?
    } else {
        Values::new()
    };
    let question = match action {
        Action::Reset => "Restaurar as preferências padrão da mesa?",
        Action::Undo => "Reverter última alteração",
        _ => "Substituir as preferências da mesa pelo backup selecionado?",
    };
    if app2d::message_box(&tr(question), "WacOS", MB_OKCANCEL | MB_ICONQUESTION | MB_DEFBUTTON2) != IDOK {
        return Ok(());
    }
    ajustes::com_trava(|| -> io::Result<()> {
        let mut current = ajustes::ler(&path)?;
        let before = snapshot(&current)?;
        replace(&mut current, preferences);
        ajustes::gravar_texto_atomico_sem_trava(&undo, &before)?;
        ajustes::gravar_texto_atomico_sem_trava(&path, ajustes::serializar(&current).as_bytes())
    })??;
    crate::load_settings();
    if let Some(h) = crate::paginas2::shell_msg_window() {
        use comum::windows::Win32::Foundation::{LPARAM, WPARAM};
        unsafe { let _ = PostMessageW(h, comum::reg_msg("ShellAjustesMudaram"), WPARAM(0), LPARAM(0)); }
    }
    crate::rebuild();
    Ok(())
}

pub fn group() -> crate::modelo::Group {
    let mut rows = Vec::new();
    for (label, action) in [
        ("Exportar…", Action::Export),
        ("Importar…", Action::Import),
        ("Restaurar padrões…", Action::Reset),
        ("Reverter última alteração", Action::Undo),
    ] {
        rows.push(button("Preferências da mesa", label, move || {
            if run(action).is_err() {
                app2d::message_box(&tr("Não foi possível ler ou gravar o backup. Confira o arquivo e as permissões."), "WacOS", MB_OK | MB_ICONERROR);
            }
        }, ""));
    }
    g(rows, "Preferências da mesa", "Inclui a aparência e o comportamento do Dock, da mesa e da barra de menus. Não inclui contas, senhas, arquivos ou atalhos.")
}

#[test]
fn desktop_backup_roundtrip_reset_and_rejection() {
    let mut m = Values::from([("tamanho".into(), "48".into()), ("token".into(), "secret".into())]);
    let saved = snapshot(&m).unwrap();
    assert!(!String::from_utf8_lossy(&saved).contains("secret"));
    replace(&mut m, Values::new());
    assert_eq!(m.len(), 1);
    replace(&mut m, parse(&saved).unwrap());
    assert_eq!(m["tamanho"], "48");
    assert_eq!(m["token"], "secret");
    for (k, v) in [("tamanho", "129"), ("tamanho", "NaN"), ("mesa_icones", "1\\nstartup=1"), ("token", "0")] {
        let bad = Backup { wacos_desktop: 1, preferences: Values::from([(k.into(), v.into())]) };
        assert!(parse(&serde_json::to_vec(&bad).unwrap()).is_err());
    }
    assert!(parse(br#"{"wacos_desktop":2,"preferences":{}}"#).is_err());
}
