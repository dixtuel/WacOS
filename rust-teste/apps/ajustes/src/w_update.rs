//! Geral > Windows Update: o estado, as atualizações pendentes e o histórico vêm do COM do Windows Update
//! (Microsoft.Update.Session, o mesmo do WUApi) num PowerShell escondido, numa thread; procurar não pede
//! administrador. Pausar grava as datas de pausa do Configurações (HKLM, pede administrador e confirmação);
//! instalar fica com o Windows (ms-settings:windowsupdate-action).
#![allow(dead_code)]

use std::sync::Mutex;

use comum::windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
use comum::*;

use crate::modelo::*;
use crate::paginas::*;
use crate::rebuild;
use crate::w_comum as wc;

#[derive(Clone, Default)]
struct Estado {
    ultima_busca: String,
    ultima_instalacao: String,
    reiniciar: bool,
    historico: Vec<(String, i32, String)>,
    /// None: ainda não procurou nesta sessão
    pendentes: Option<Vec<String>>,
    lendo: bool,
    procurando: bool,
}
static E: Mutex<Option<Estado>> = Mutex::new(None);
fn est() -> Estado {
    E.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default()
}
fn muda(f: impl FnOnce(&mut Estado)) {
    let mut g = E.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(Estado::default));
}

const LER: &str = r#"
$s=New-Object -ComObject Microsoft.Update.Session; $q=$s.CreateUpdateSearcher()
$a=New-Object -ComObject Microsoft.Update.AutoUpdate
try { 'L'+[char]9+$a.Results.LastSearchSuccessDate.ToLocalTime().ToString('yyyy-MM-dd HH:mm') } catch {}
try { 'I'+[char]9+$a.Results.LastInstallationSuccessDate.ToLocalTime().ToString('yyyy-MM-dd HH:mm') } catch {}
try { 'R'+[char]9+(New-Object -ComObject Microsoft.Update.SystemInfo).RebootRequired } catch {}
$n=$q.GetTotalHistoryCount(); if($n -gt 0){ $q.QueryHistory(0,[Math]::Min(80,$n)) | Where-Object { $_.Title -and $_.Title -notmatch '^[0-9A-Z]{12}-' } | ForEach-Object { 'H'+[char]9+$_.Date.ToLocalTime().ToString('yyyy-MM-dd')+[char]9+$_.ResultCode+[char]9+$_.Title } }
"#;
const PROCURAR: &str = r#"
$s=New-Object -ComObject Microsoft.Update.Session; $q=$s.CreateUpdateSearcher()
$r=$q.Search("IsInstalled=0 and IsHidden=0 and Type='Software'"); 'OK'
foreach($u in $r.Updates){ 'P'+[char]9+$u.Title }
"#;

fn le() {
    muda(|e| e.lendo = true);
    std::thread::spawn(le_agora);
}
/// os apps da Store também entram no histórico do Windows Update: ficam de fora (o título começa pelo id do pacote)
fn le_agora() {
    {
        let out = wc::ps_saida(LER, 60000).unwrap_or_default();
        let mut n = Estado::default();
        for l in out.lines() {
            let c: Vec<&str> = l.split('\t').collect();
            match c.first().copied() {
                Some("L") if c.len() > 1 => n.ultima_busca = c[1].to_string(),
                Some("I") if c.len() > 1 => n.ultima_instalacao = c[1].to_string(),
                Some("R") if c.len() > 1 => n.reiniciar = c[1].trim().eq_ignore_ascii_case("true"),
                Some("H") if c.len() > 3 && n.historico.len() < 30 && !n.historico.iter().any(|h| h.2 == c[3]) => n.historico.push((c[1].to_string(), c[2].trim().parse().unwrap_or(0), c[3].to_string())),
                _ => {}
            }
        }
        muda(|e| {
            e.ultima_busca = n.ultima_busca;
            e.ultima_instalacao = n.ultima_instalacao;
            e.reiniciar = n.reiniciar;
            e.historico = n.historico;
        });
        rebuild();
    }
}
fn procura() {
    if est().procurando || crate::modo_foto() {
        return;
    }
    muda(|e| e.procurando = true);
    rebuild();
    std::thread::spawn(|| {
        let out = wc::ps_saida(PROCURAR, 300_000).unwrap_or_default();
        let ok = out.lines().any(|l| l.trim() == "OK");
        let lista: Vec<String> = out.lines().filter_map(|l| l.strip_prefix("P\t").map(|s| s.to_string())).collect();
        muda(|e| {
            e.procurando = false;
            e.pendentes = if ok { Some(lista) } else { e.pendentes.clone() };
        });
        le();
    });
}

// ---- pausa
const UX: &str = "SOFTWARE\\Microsoft\\WindowsUpdate\\UX\\Settings";
fn pausado_ate() -> Option<String> {
    let v = wc::sz(HKEY_LOCAL_MACHINE, UX, "PauseUpdatesExpiryTime")?;
    // "2026-12-12T10:00:00Z": só a data; já passou = não pausado
    let d = v.get(..10)?.to_string();
    let st = unsafe { comum::windows::Win32::System::SystemInformation::GetLocalTime() };
    let hoje = format!("{:04}-{:02}-{:02}", st.wYear, st.wMonth, st.wDay);
    if d.as_str() < hoje.as_str() {
        None
    } else {
        Some(format!("{}/{}/{}", &d[8..10], &d[5..7], &d[..4]))
    }
}
fn pausa(semanas: i32) {
    if !wc::confirma("Pausar as atualizações?", "O Windows deixa de instalar atualizações até a data escolhida, inclusive as de segurança. Precisa de permissão de administrador.") {
        return;
    }
    wc::admin_ps(&format!(
        "$k='HKLM:\\{UX}'; $a=(Get-Date).ToUniversalTime(); $b=$a.AddDays({}); $f='yyyy-MM-ddTHH:mm:ssZ'; \
         foreach($n in 'PauseFeatureUpdatesStartTime','PauseQualityUpdatesStartTime','PauseUpdatesStartTime'){{ Set-ItemProperty -Path $k -Name $n -Value $a.ToString($f) }}; \
         foreach($n in 'PauseFeatureUpdatesEndTime','PauseQualityUpdatesEndTime','PauseUpdatesExpiryTime'){{ Set-ItemProperty -Path $k -Name $n -Value $b.ToString($f) }}",
        semanas * 7
    ));
}
fn retoma() {
    if !wc::confirma("Retomar as atualizações?", "Precisa de permissão de administrador.") {
        return;
    }
    wc::admin_ps(&format!("$k='HKLM:\\{UX}'; foreach($n in 'PauseFeatureUpdatesStartTime','PauseQualityUpdatesStartTime','PauseUpdatesStartTime','PauseFeatureUpdatesEndTime','PauseQualityUpdatesEndTime','PauseUpdatesExpiryTime'){{ Remove-ItemProperty -Path $k -Name $n -ErrorAction SilentlyContinue }}"));
}

pub fn historico() -> Page {
    let mut p = Page::default();
    let e = est();
    let mut gr = g0(vec![]);
    for (data, res, titulo) in e.historico.iter() {
        let estado = match res {
            2 => tr("Instalada"),
            3 => tr("Instalada com erros"),
            4 | 5 => tr("Falhou"),
            1 => tr("Em andamento"),
            _ => String::new(),
        };
        let mut r = value_s(titulo, &estado);
        r.detail = data.clone();
        r.literal_value = true;
        gr.rows.push(r);
    }
    if gr.rows.is_empty() {
        gr.rows.push(note("Nenhuma atualização no histórico."));
    }
    p.groups.push(gr);
    p.groups.push(g0(vec![wc::so_windows("Desinstalar atualizações", "ms-settings:windowsupdate-history", "")]));
    p
}

pub fn pagina() -> Page {
    let mut p = Page::default();
    let e = est();
    if e.historico.is_empty() && !e.lendo {
        if crate::modo_foto() {
            muda(|e| e.lendo = true);
            le_agora(); // a foto mostra o estado de verdade
            return pagina();
        }
        le();
    }
    let status = if e.procurando {
        tr("Procurando atualizações…")
    } else if e.reiniciar {
        tr("Reinicie o computador para terminar de instalar as atualizações.")
    } else {
        match &e.pendentes {
            Some(l) if l.is_empty() => tr("O Windows está atualizado."),
            Some(l) => cf!(tr("%d atualizações disponíveis"), l.len() as i32),
            None => tr("Procure atualizações do Windows"),
        }
    };
    let busca = if e.ultima_busca.is_empty() { String::new() } else { format!("{} {}", tr("Última verificação:"), e.ultima_busca) };
    p.groups.push(plain(hero(0xE895, C_GRAY, "Windows Update", "")));
    let mut topo = vec![button(&status, if e.procurando { "Procurando…" } else { "Verificar Agora" }, procura, &busca)];
    topo[0].literal_value = true;
    if let Some(l) = &e.pendentes {
        for t in l {
            let mut r = value_s(t, "");
            r.icon = 0xE896;
            r.icon_color = C_BLUE;
            r.literal_value = true;
            topo.push(r);
        }
        if !l.is_empty() {
            topo.push(wc::so_windows("Baixar e instalar", "ms-settings:windowsupdate-action", "O Windows instala e pode pedir para reiniciar"));
        }
    }
    if e.reiniciar {
        topo.push(wc::so_windows("Reiniciar agora", "ms-settings:windowsupdate-restartoptions", "Escolha quando reiniciar"));
    }
    p.groups.push(g0(topo));
    let mut pausa_rows = vec![];
    match pausado_ate() {
        Some(ate) => pausa_rows.push(button(&format!("{} {}", tr("Pausado até"), ate), "Retomar", retoma, "")),
        None => pausa_rows.push(popup("Pausar atualizações", &["Não pausar", "1 semana", "2 semanas", "3 semanas", "4 semanas", "5 semanas"], || 0, |i| {
            if i > 0 {
                pausa(i);
            }
            rebuild();
        })),
    }
    if let (Some(a), Some(b)) = (wc::dword(HKEY_LOCAL_MACHINE, UX, "ActiveHoursStart"), wc::dword(HKEY_LOCAL_MACHINE, UX, "ActiveHoursEnd")) {
        pausa_rows.push(value_s("Horário ativo", &format!("{a:02}:00 – {b:02}:00")));
    }
    p.groups.push(g0(pausa_rows));
    let n = e.historico.len();
    p.groups.push(g0(vec![
        link_v("Histórico de Atualizações", || crate::paginas::push_page("Histórico de Atualizações", historico), 0xE81C, C_GRAY, move || if n > 0 { n.to_string() } else { String::new() }),
        wc::so_windows("Opções Avançadas", "ms-settings:windowsupdate-options", "Horário ativo, atualizações opcionais, outros produtos da Microsoft e entrega"),
        wc::so_windows("Programa Windows Insider", "ms-settings:windowsinsider", ""),
    ]));
    if !e.ultima_instalacao.is_empty() {
        p.groups.push(g0(vec![value_s("Última instalação", &e.ultima_instalacao)]));
    }
    p
}
