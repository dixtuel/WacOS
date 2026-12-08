//! Geral > Aplicativos: o que era Apps no Configurações do Windows. A lista dos programas instalados vem das chaves
//! Uninstall (HKLM, HKLM 32 bits e HKCU), lida numa thread; desinstalar pergunta antes ("Não" é o padrão) e roda o
//! desinstalador do próprio programa. Apps padrão, recursos opcionais e afins só o Windows muda.
#![allow(dead_code)]

use std::sync::Mutex;

use comum::windows::Win32::System::Registry::*;
use comum::*;

use crate::modelo::*;
use crate::paginas::*;
use crate::w_comum as wc;
use crate::{push, rebuild};

#[derive(Clone)]
pub struct App {
    pub nome: String,
    pub editora: String,
    pub versao: String,
    pub tamanho_kb: u64,
    pub desinstalar: String,
    pub instalado: String,
    /// app da Store: o PackageFullName (desinstala pelo Remove-AppxPackage, sem administrador)
    pub pacote: String,
}
static LISTA: Mutex<Option<Vec<App>>> = Mutex::new(None);
static LENDO: Mutex<bool> = Mutex::new(false);

fn le_raiz(root: HKEY, base: &str, r: &mut Vec<App>) {
    for k in wc::subkeys(root, base) {
        let p = format!("{base}\\{k}");
        let Some(nome) = wc::sz(root, &p, "DisplayName").filter(|s| !s.trim().is_empty()) else { continue };
        if wc::dword_or(root, &p, "SystemComponent", 0) == 1 || wc::sz(root, &p, "ParentKeyName").is_some() || wc::sz(root, &p, "ReleaseType").map(|t| t.contains("Update") || t == "Hotfix").unwrap_or(false) {
            continue;
        }
        let des = wc::sz(root, &p, "QuietUninstallString").filter(|_| false).or_else(|| wc::sz(root, &p, "UninstallString")).unwrap_or_default();
        if des.is_empty() {
            continue;
        }
        if r.iter().any(|a| a.nome == nome) {
            continue;
        }
        r.push(App {
            nome: nome.trim().to_string(),
            editora: wc::sz(root, &p, "Publisher").unwrap_or_default(),
            versao: wc::sz(root, &p, "DisplayVersion").unwrap_or_default(),
            tamanho_kb: wc::dword_or(root, &p, "EstimatedSize", 0) as u64,
            desinstalar: des,
            instalado: wc::sz(root, &p, "InstallDate").unwrap_or_default(),
            pacote: String::new(),
        });
    }
}
pub fn le_agora() -> Vec<App> {
    const U: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall";
    const U32: &str = "Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall";
    let mut r = Vec::new();
    le_raiz(HKEY_LOCAL_MACHINE, U, &mut r);
    le_raiz(HKEY_LOCAL_MACHINE, U32, &mut r);
    le_raiz(HKEY_CURRENT_USER, U, &mut r);
    for a in le_loja() {
        if !r.iter().any(|x| x.nome.eq_ignore_ascii_case(&a.nome)) {
            r.push(a);
        }
    }
    r.sort_by_key(|a| a.nome.to_lowercase());
    r
}
/// os apps da Store que dá para desinstalar: o pacote (Get-AppxPackage, sem os do sistema) com o nome do Iniciar
/// (Get-StartApps, o mesmo nome que o Windows mostra)
const LOJA: &str = r#"
$p=@{}; Get-AppxPackage -PackageTypeFilter Main | Where-Object { -not $_.NonRemovable -and $_.SignatureKind -eq 'Store' } | ForEach-Object { $p[$_.PackageFamilyName]=$_ }
$v=@{}; Get-StartApps | Where-Object { $_.AppID -like '*!*' } | ForEach-Object { $f=$_.AppID.Split('!')[0]; if($p.ContainsKey($f) -and -not $v.ContainsKey($f)){ $v[$f]=1; $x=$p[$f]; 'S'+[char]9+$_.Name+[char]9+$x.PackageFullName+[char]9+$x.Version } }
"#;
fn le_loja() -> Vec<App> {
    let out = wc::ps_saida(LOJA, 60000).unwrap_or_default();
    out.lines()
        .filter_map(|l| {
            let c: Vec<&str> = l.split('\t').collect();
            if c.len() < 4 || c[0] != "S" || c[1].trim().is_empty() {
                return None;
            }
            Some(App { nome: c[1].trim().into(), editora: "Microsoft Store".into(), versao: c[3].trim().into(), tamanho_kb: 0, desinstalar: String::new(), instalado: String::new(), pacote: c[2].trim().into() })
        })
        .collect()
}
/// a lista guardada; a primeira vez lê numa thread e refaz a página quando chega
pub fn lista() -> Option<Vec<App>> {
    if let Some(l) = LISTA.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        return Some(l.clone());
    }
    if crate::modo_foto() {
        return Some(le_agora());
    }
    let mut lendo = LENDO.lock().unwrap_or_else(|e| e.into_inner());
    if !*lendo {
        *lendo = true;
        std::thread::spawn(|| {
            let l = le_agora();
            *LISTA.lock().unwrap_or_else(|e| e.into_inner()) = Some(l);
            *LENDO.lock().unwrap_or_else(|e| e.into_inner()) = false;
            rebuild();
        });
    }
    None
}
fn esquece() {
    *LISTA.lock().unwrap_or_else(|e| e.into_inner()) = None;
}
fn tamanho(kb: u64) -> String {
    if kb == 0 {
        return String::new();
    }
    let b = kb * 1024;
    if b >= 1_000_000_000 {
        size_txt(b)
    } else if b >= 1_000_000 {
        format!("{:.0} MB", b as f64 / 1e6)
    } else {
        format!("{:.0} KB", b as f64 / 1e3)
    }
}
fn desinstala(a: &App) {
    if !wc::confirma("Desinstalar?", &format!("{}\n\n{}", a.nome, tr(if a.pacote.is_empty() { "O desinstalador do programa vai abrir. Pode ser preciso permitir como administrador." } else { "O app e os dados dele neste usuário serão apagados." }))) {
        return;
    }
    if !a.pacote.is_empty() {
        let pk = a.pacote.replace('\'', "''");
        std::thread::spawn(move || {
            wc::ps_saida(&format!("Remove-AppxPackage -Package '{pk}'"), 120000);
            esquece();
            rebuild();
        });
        return;
    }
    let cmd = a.desinstalar.clone();
    std::thread::spawn(move || {
        // "C:\x\unins000.exe" /x  ou  MsiExec.exe /X{GUID}
        let (exe, args) = if let Some(r) = cmd.strip_prefix('"') {
            match r.find('"') {
                Some(i) => (r[..i].to_string(), r[i + 1..].trim().to_string()),
                None => (r.to_string(), String::new()),
            }
        } else {
            let low = cmd.to_lowercase();
            match low.find(".exe") {
                Some(i) => (cmd[..i + 4].to_string(), cmd[i + 4..].trim().to_string()),
                None => (cmd.clone(), String::new()),
            }
        };
        shell_open(&exe, if args.is_empty() { None } else { Some(&args) });
        esquece();
        std::thread::sleep(std::time::Duration::from_secs(20));
        rebuild();
    });
}
fn detalhe(a: App) -> Page {
    let mut p = Page::default();
    let mut rows = vec![value_s("Nome", &a.nome)];
    if !a.editora.is_empty() {
        rows.push(value_s("Editora", &a.editora));
    }
    if !a.versao.is_empty() {
        rows.push(value_s("Versão", &a.versao));
    }
    if a.tamanho_kb > 0 {
        rows.push(value_s("Tamanho", &tamanho(a.tamanho_kb)));
    }
    if a.instalado.len() == 8 {
        rows.push(value_s("Instalado em", &format!("{}/{}/{}", &a.instalado[6..8], &a.instalado[4..6], &a.instalado[..4])));
    }
    for r in rows.iter_mut() {
        r.literal_value = true;
    }
    p.groups.push(g0(rows));
    let a2 = a.clone();
    p.groups.push(g0(vec![button("Desinstalar este aplicativo", "Desinstalar…", move || desinstala(&a2), "")]));
    p
}
pub fn instalados() -> Page {
    let mut p = Page::default();
    match lista() {
        None => p.groups.push(g0(vec![note("Lendo os aplicativos instalados…")])),
        Some(l) => {
            let total: u64 = l.iter().map(|a| a.tamanho_kb).sum();
            p.groups.push(g0(vec![value_s("Aplicativos instalados", &format!("{} · {}", l.len(), tamanho(total)))]));
            let mut gr = g0(vec![]);
            for a in l {
                let a2 = a.clone();
                let t = tamanho(a.tamanho_kb);
                let mut r = link_v(&a.nome, move || {
                    let a3 = a2.clone();
                    push(&a3.nome.clone(), std::rc::Rc::new(move || detalhe(a3.clone())));
                }, 0, 0, move || t.clone());
                r.detail = a.editora.clone();
                r.literal_value = true;
                gr.rows.push(r);
            }
            p.groups.push(gr);
        }
    }
    p.groups.push(g(vec![wc::so_windows("Reparar ou redefinir apps da Store", "ms-settings:appsfeatures", "E os apps do sistema, que só o Windows desinstala")], "", ""));
    p
}
/// Geral > Aplicativos
pub fn pagina() -> Page {
    let mut p = Page::default();
    p.groups.push(g0(vec![
        link_v("Aplicativos Instalados", || crate::paginas::push_page("Aplicativos Instalados", instalados), 0xE71D, C_BLUE, || lista().map(|l| l.len().to_string()).unwrap_or_default()),
        link("Itens de Início", || crate::paginas::push_page("Itens de Início", crate::paginas::inicio), 0xE8FD, C_GRAY),
    ]));
    p.groups.push(g(vec![
        wc::so_windows("Aplicativos Padrão", "ms-settings:defaultapps", "O navegador, o e-mail e o app de cada tipo de arquivo"),
        wc::so_windows("Recursos Opcionais", "ms-settings:optionalfeatures", "Recursos extras do Windows"),
        wc::so_windows("Aplicativos para Sites", "ms-settings:appsforwebsites", "Sites que abrem num app"),
        wc::so_windows("Mapas Offline", "ms-settings:maps", ""),
        wc::so_windows("Reprodução de Vídeo", "ms-settings:videoplayback", "HDR em vídeo e economia de bateria"),

    ], "Do Windows", "Só o Windows deixa mudar estes."));
    p
}
