//! Geral > Atualização de Software. Consultas WUA fora da interface, alterações
//! confirmadas pelo usuário e executadas com elevação somente quando necessário.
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
    pendentes: Option<Vec<Update>>,
    removable: Option<Vec<Update>>,
    delivery: Option<i32>,
    microsoft: Option<bool>,
    loaded: bool,
    hours: Option<[u32; 2]>,
    changing: bool,
    message: &'static str,
    lendo: bool,
    procurando: bool,
}
impl Estado {
    fn busy(&self) -> bool {
        self.procurando || self.changing
    }
}

fn estado() -> Estado {
    let e = est();
    if !e.loaded && !e.lendo {
        if crate::modo_foto() {
            le_agora();
            return est();
        }
        le();
    }
    e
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
try {
    $d=Get-DOConfig -ErrorAction Stop
    if($d.DownloadModeProvider -in 'SettingsProvider','DefaultProvider','Default'){'D'+[char]9+[int]$d.DownloadMode}
} catch {}
try {
    $m=New-Object -ComObject Microsoft.Update.ServiceManager -ErrorAction Stop
    $mu=$m.Services | Where-Object { $_.ServiceID -eq '7971f918-a847-4430-9279-4a52d1efe18d' }
    if(!$mu.IsManaged){'M'+[char]9+[bool]$mu.IsRegisteredWithAU}
} catch {}
"#;

#[derive(Clone, Debug, PartialEq)]
struct Update {
    id: String,
    revision: u32,
    title: String,
    optional: bool,
    interactive: bool,
    terms: String,
}

fn valid_id(id: &str) -> bool {
    id.len() == 36 && id.bytes().enumerate().all(|(i, c)| {
        if matches!(i, 8 | 13 | 18 | 23) { c == b'-' } else { c.is_ascii_hexdigit() }
    })
}

// Nunca interpolar o título, o texto da licença ou outro texto livre no script elevado.
fn parse_updates(out: &str) -> Option<Vec<Update>> {
    if out.lines().last()? != "OK" {
        return None;
    }
    out.lines().filter_map(|l| l.strip_prefix("P\t")).map(|line| {
        let mut fields = line.splitn(6, '\t');
        let id = fields.next()?;
        if !valid_id(id) { return None; }
        Some(Update {
            id: id.into(),
            revision: fields.next()?.parse().ok()?,
            optional: fields.next()? == "1",
            interactive: fields.next()? == "1",
            title: fields.next()?.into(),
            terms: fields.next()?.into(),
        })
    }).collect()
}

const LISTAR: &str = r#"
$ErrorActionPreference='Stop'
$q=(New-Object -ComObject Microsoft.Update.Session).CreateUpdateSearcher()
$q.Online = -not $remove
$criteria=if($remove){'IsInstalled=1'}else{'IsInstalled=0 and IsHidden=0'}
$r=$q.Search($criteria)
if($r.ResultCode -ne 2){exit 1}
foreach($u in $r.Updates){
    if($remove -and !$u.IsUninstallable){continue}
    $behavior=if($remove){$u.UninstallationBehavior}else{$u.InstallationBehavior}
    $optional=$u.BrowseOnly -or $u.Type -eq 2
    $interactive=$behavior.CanRequestUserInput
    $terms=''
    if(!$remove -and !$u.EulaAccepted){
        $terms=$u.EulaText -replace '[\t\r\n]+',' '
        if(!$terms){$interactive=$true}
    }
    'P', $u.Identity.UpdateID, $u.Identity.RevisionNumber, [int]$optional, [int]$interactive, ($u.Title -replace '[\t\r\n]+',' '), $terms -join [char]9
}
'OK'
"#;

fn procura() {
    list_updates(false);
}

fn list_updates(remove: bool) {
    if est().busy() || crate::modo_foto() { return; }
    muda(|e| {
        e.procurando = true;
        e.message = "";
    });
    rebuild();
    std::thread::spawn(move || {
        let script = format!("$remove=${remove}\n{LISTAR}");
        let result = wc::ps_saida(&script, 300_000).and_then(|out| parse_updates(&out));
        muda(|e| {
            e.procurando = false;
            if result.is_none() { e.message = "Falhou"; }
            if remove { e.removable = result; } else { e.pendentes = result; }
        });
        le();
        rebuild();
    });
}

// O instalador só recebe a revisão mostrada ao usuário. Não instalar itens opcionais em lote.
fn update_script(u: &Update, remove: bool) -> String {
    assert!(valid_id(&u.id));
    format!(r#"
$remove=${remove}
$s=New-Object -ComObject Microsoft.Update.Session
$q=$s.CreateUpdateSearcher()
$q.Online=$false
$r=$q.Search("UpdateID='{id}' and RevisionNumber={rev} and IsInstalled={installed}")
if($r.ResultCode -ne 2 -or $r.Updates.Count -ne 1){{exit 1}}
$u=$r.Updates.Item(0)
$items=New-Object -ComObject Microsoft.Update.UpdateColl
[void]$items.Add($u)
$i=$s.CreateUpdateInstaller()
if($i.IsBusy -or $i.RebootRequiredBeforeInstallation){{exit 1}}
$i.AllowSourcePrompts=$false
$i.ForceQuiet=$true
if($remove){{
    if(!$u.IsUninstallable -or $u.UninstallationBehavior.CanRequestUserInput){{exit 1}}
    $i.Updates=$items
    $result=$i.Uninstall()
}}else{{
    if($u.IsHidden -or $u.InstallationBehavior.CanRequestUserInput){{exit 1}}
    if(!$u.EulaAccepted){{
        if(!${accepted}){{exit 1}}
        $u.AcceptEula()
    }}
    if(!$u.IsDownloaded){{
        $d=$s.CreateUpdateDownloader()
        $d.Updates=$items
        if($d.Download().ResultCode -ne 2){{exit 1}}
    }}
    $i.Updates=$items
    $result=$i.Install()
}}
if($result.ResultCode -ne 2 -or $result.GetUpdateResult(0).ResultCode -ne 2){{exit 1}}
if($result.RebootRequired){{exit 3010}}
"#, id=u.id, rev=u.revision, installed=u8::from(remove), accepted=!u.terms.is_empty())
}

fn change(script: &str, invalidate: bool) {
    if crate::modo_foto() || est().busy() { return; }
    muda(|e| {
        e.changing = true;
        e.message = "";
    });
    rebuild();
    let script = format!("$ErrorActionPreference='Stop'\ntry {{\n{script}\nexit 0\n}} catch {{exit 1}}");
    wc::admin_ps_result(&script, u32::MAX, move |result| {
        muda(|e| {
            e.changing = false;
            e.hours = None;
            e.message = match result {
                Some(0) => "Concluído",
                Some(3010) => "Reinicie o computador para terminar de instalar as atualizações.",
                None => "Cancelado",
                _ => "Falhou",
            };
            if invalidate && result.is_some() {
                e.pendentes = None;
                e.removable = None;
            }
        });
        le();
        rebuild();
    });
}

fn update_row(u: &Update, remove: bool) -> Row {
    if u.interactive {
        let uri = if remove { "ms-settings:windowsupdate-history" } else { "ms-settings:windowsupdate" };
        return wc::so_windows(&u.title, uri, "O Windows precisa de confirmação adicional.");
    }
    let action = if remove { "Desinstalar" } else { "Baixar e instalar" };
    let item = u.clone();
    if !item.terms.is_empty() {
        return button(&u.title, action, move || {
            let item = item.clone();
            crate::push("Termos de licença", std::rc::Rc::new(move || {
                let mut p = Page::default();
                let mut rows = status_row(&est());
                rows.push(note(&item.title));
                // Notas curtas para que o Ajustes possa medir e rolar até o fim da licença.
                for part in item.terms.chars().collect::<Vec<_>>().chunks(500) {
                    rows.push(note(&part.iter().collect::<String>()));
                }
                let selected = item.clone();
                rows.push(button("Aceitar os termos e instalar?", "Baixar e instalar", move || {
                    if wc::confirma("Aceitar os termos e instalar?", &selected.title) {
                        change(&update_script(&selected, false), true);
                    }
                }, ""));
                p.groups.push(g0(rows));
                p
            }));
        }, "");
    }
    button(&u.title, action, move || {
        let prompt = format!("{}\n\n{}", item.title, tr("Pode ser necessário reiniciar o computador."));
        if wc::confirma(action, &prompt) {
            change(&update_script(&item, remove), true);
        }
    }, "")
}

fn status_row(e: &Estado) -> Vec<Row> {
    if e.busy() {
        vec![note(&tr("Em andamento"))]
    } else if !e.message.is_empty() {
        vec![note(&tr(e.message))]
    } else {
        vec![]
    }
}

fn update_list(remove: bool) -> Page {
    let e = estado();
    let mut p = Page::default();
    let mut rows = status_row(&e);
    let label = if remove { "Desinstalar atualizações" } else { "Atualizações opcionais" };
    rows.push(button(label, "Verificar Agora", move || list_updates(remove), ""));
    let list = if remove { &e.removable } else { &e.pendentes };
    if let Some(items) = list {
        let mut found = false;
        for u in items.iter().filter(|u| remove || u.optional) {
            found = true;
            rows.push(update_row(u, remove));
        }
        if !found { rows.push(note(&tr("Nenhuma atualização disponível."))); }
    }
    p.groups.push(g0(rows));
    p
}

pub fn opcionais() -> Page {
    update_list(false)
}

fn desinstalar() -> Page {
    update_list(true)
}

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
                Some("D") if c.len() > 1 => n.delivery = c[1].parse().ok(),
                Some("M") if c.len() > 1 => n.microsoft = Some(c[1].eq_ignore_ascii_case("true")),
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
            e.loaded = true;
            e.lendo = false;
            e.delivery = n.delivery;
            e.microsoft = n.microsoft;
        });
        rebuild();
    }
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
    change(&format!(
        "$k='HKLM:\\{UX}'; $a=(Get-Date).ToUniversalTime(); $b=$a.AddDays({}); $f='yyyy-MM-ddTHH:mm:ssZ'; \
         foreach($n in 'PauseFeatureUpdatesStartTime','PauseQualityUpdatesStartTime','PauseUpdatesStartTime'){{ Set-ItemProperty -Path $k -Name $n -Value $a.ToString($f) }}; \
         foreach($n in 'PauseFeatureUpdatesEndTime','PauseQualityUpdatesEndTime','PauseUpdatesExpiryTime'){{ Set-ItemProperty -Path $k -Name $n -Value $b.ToString($f) }}",
        semanas * 7
    ), true);
}
fn retoma() {
    if !wc::confirma("Retomar as atualizações?", "Precisa de permissão de administrador.") {
        return;
    }
    change(&format!("$k='HKLM:\\{UX}'; foreach($n in 'PauseFeatureUpdatesStartTime','PauseQualityUpdatesStartTime','PauseUpdatesStartTime','PauseFeatureUpdatesEndTime','PauseQualityUpdatesEndTime','PauseUpdatesExpiryTime'){{ Remove-ItemProperty -Path $k -Name $n -ErrorAction SilentlyContinue }}"), true);
}

pub fn historico() -> Page {
    let mut p = Page::default();
    let e = estado();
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
    p.groups.push(g0(vec![link("Desinstalar atualizações", || push_page("Desinstalar atualizações", desinstalar), 0xE74D, C_GRAY)]));
    p
}

pub fn adicionar(p: &mut Page, version: &str) {
    let e = estado();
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
    let mut topo = vec![value_s("Instalado", version)];
    topo.push(button(&status, if e.procurando { "Procurando…" } else { "Verificar Agora" }, procura, &busca));
    topo.extend(status_row(&e));
    if e.reiniciar {
        topo.push(button("Reinicie o computador para terminar de instalar as atualizações.", "Reiniciar agora", || {
            if wc::confirma("Reiniciar agora", "Salve seu trabalho antes de reiniciar. Continuar?") {
                change("Restart-Computer -ErrorAction Stop", true);
            }
        }, ""));
    }
    if let Some(items) = &e.pendentes {
        for u in items.iter().filter(|u| !u.optional) {
            topo.push(update_row(u, false));
        }
        let count = items.iter().filter(|u| u.optional).count();
        if count > 0 {
            topo.push(link_v("Atualizações opcionais", || push_page("Atualizações opcionais", opcionais), 0xE896, C_BLUE, move || count.to_string()));
        }
    }
    p.groups.push(g(topo, "Windows Update", ""));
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
    if managed(&["SetDisablePauseUXAccess", "PauseFeatureUpdates", "PauseQualityUpdates"]) {
        pausa_rows[0].enabled = false;
    }
    p.groups.push(g0(pausa_rows));
    let n = e.historico.len();
    p.groups.push(g0(vec![
        link_v("Histórico de Atualizações", || crate::paginas::push_page("Histórico de Atualizações", historico), 0xE81C, C_GRAY, move || if n > 0 { n.to_string() } else { String::new() }),
        link("Opções Avançadas", || push_page("Opções Avançadas", opcoes), 0xE713, C_GRAY),
        wc::so_windows("Programa Windows Insider", "ms-settings:windowsinsider", "Vincule sua conta Microsoft e escolha um canal no Windows."),
    ]));
    if !e.ultima_instalacao.is_empty() {
        p.groups.push(g0(vec![value_s("Última instalação", &e.ultima_instalacao)]));
    }
}

const POLICY: &str = r"SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate";

fn managed(names: &[&str]) -> bool {
    names.iter().any(|name| {
        wc::dword(HKEY_LOCAL_MACHINE, POLICY, name).is_some()
            || wc::dword(HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\PolicyManager\current\device\Update", &format!("{name}_ProviderSet")) == Some(1)
    })
}

fn confirm_setting(label: &str, script: &str) {
    if !est().busy() && wc::confirma(label, "Precisa de permissão de administrador.") {
        change(script, false);
    } else {
        rebuild();
    }
}

fn ux_toggle(label: &'static str, key: &'static str, policies: &[&str]) -> Row {
    let mut row = toggle(label,
        move || wc::dword(HKEY_LOCAL_MACHINE, UX, key) == Some(1),
        move |on| {
            confirm_setting(label, &format!(
                "Set-ItemProperty -Path 'HKLM:\\{UX}' -Name '{key}' -Type DWord -Value {}", u8::from(on)
            ));
        }, "");
    row.enabled = !managed(policies);
    row
}

fn valid_hours(start: u32, end: u32, limit: u32) -> bool {
    start < 24 && end < 24 && (1..=limit).contains(&((end + 24 - start) % 24))
}

fn active_hours() -> Vec<Row> {
    let locked = managed(&["SetActiveHours", "ActiveHoursStart", "ActiveHoursEnd"]);
    let automatic = wc::dword(HKEY_LOCAL_MACHINE, UX, "SmartActiveHoursState") == Some(1);
    let mut rows = vec![ux_toggle("Ajustar automaticamente", "SmartActiveHoursState", &["SetActiveHours", "ActiveHoursStart", "ActiveHoursEnd"])];
    let start = wc::dword_or(HKEY_LOCAL_MACHINE, UX, "ActiveHoursStart", 8);
    let end = wc::dword_or(HKEY_LOCAL_MACHINE, UX, "ActiveHoursEnd", 17);
    let limit = wc::dword_or(HKEY_LOCAL_MACHINE, POLICY, "ActiveHoursMaxRange", 18).min(18);
    // Edite as duas pontas antes de validar para permitir horários que cruzam a meia-noite.
    let draft = est().hours.unwrap_or([start, end]);
    for (idx, label) in ["Hora de início", "Hora de término"].into_iter().enumerate() {
        let mut row = popup_v(label, (0..24).map(|h| format!("{h:02}:00")).collect(),
            move || draft[idx] as i32,
            move |i| {
                let mut hours = draft;
                hours[idx] = i as u32;
                muda(|e| e.hours = Some(hours));
            });
        row.enabled = !automatic && !locked;
        rows.push(row);
    }
    if !automatic && !locked {
        rows.push(button("Horário ativo", "Aplicar", move || {
            let [a, b] = draft;
            if !valid_hours(a, b, limit) {
                muda(|e| e.message = "Horário ativo inválido.");
                rebuild();
                return;
            }
            muda(|e| e.hours = None);
            let range = format!("{a:02}:00 – {b:02}:00");
            confirm_setting(&range, &format!(
                "$k='HKLM:\\{UX}'; Set-ItemProperty -Path $k -Name ActiveHoursStart -Type DWord -Value {a}; \
                 Set-ItemProperty -Path $k -Name ActiveHoursEnd -Type DWord -Value {b}"
            ));
        }, &format!("{} {limit} h", tr("Duração máxima:"))));
    }
    rows
}

const MU: &str = r#"
$m=New-Object -ComObject Microsoft.Update.ServiceManager
$id='7971f918-a847-4430-9279-4a52d1efe18d'
$mu=$m.Services | Where-Object { $_.ServiceID -eq $id }
if($mu.IsManaged){exit 1}
if($enable){[void]$m.AddService2($id,7,'')}elseif($mu){$m.RemoveService($id)}
"#;

pub fn opcoes() -> Page {
    let e = estado();
    let mut p = Page::default();
    let mut rows = status_row(&e);
    let label = "Atualizações de outros produtos Microsoft";
    let mut mu = toggle(label, move || e.microsoft.unwrap_or(false), move |on| {
        confirm_setting(label, &format!("$enable=${on}\n{MU}"));
    }, "");
    mu.enabled = e.microsoft.is_some() && !managed(&["AllowMUUpdateService"]);
    rows.extend([
        mu,
        ux_toggle("Receber as atualizações mais recentes assim que disponíveis", "IsContinuousInnovationOptedIn", &["AllowOptionalContent"]),
        ux_toggle("Reiniciar assim que possível", "IsExpedited", &["SetAutoRestartDeadline"]),
        ux_toggle("Baixar em conexões limitadas", "AllowAutoWindowsUpdateDownloadOverMeteredNetwork", &["AllowAutoWindowsUpdateDownloadOverMeteredNetwork"]),
        ux_toggle("Avisar quando for necessário reiniciar", "RestartNotificationsAllowed2", &["SetAutoRestartNotificationDisable", "UpdateNotificationLevel"]),
        link("Atualizações opcionais", || push_page("Atualizações opcionais", opcionais), 0xE896, C_BLUE),
    ]);
    p.groups.push(g0(rows));
    p.groups.push(g(active_hours(), "Horário ativo", ""));
    let delivery = match e.delivery {
        Some(mode @ (0 | 1 | 3)) => popup("Otimização de Entrega", &["Somente Microsoft", "Rede local", "Rede local e Internet"],
            move || if mode == 3 { 2 } else { mode }, |i| {
                let Some(mode) = ["CdnOnly", "Lan", "Internet"].get(i as usize) else { return };
                confirm_setting("Otimização de Entrega", &format!("Set-DODownloadMode -DownloadMode {mode}"));
            }),
        _ => value_s("Otimização de Entrega", &tr(if e.lendo { "Procurando…" } else { "Indisponível" })),
    };
    p.groups.push(g0(vec![delivery]));
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "12345678-1234-5678-abcd-0123456789ab";

    #[test]
    fn partial_or_invalid_scans_never_report_up_to_date() {
        assert!(parse_updates("").is_none());
        assert!(parse_updates(&format!("P\t{ID}\t4\t0\t0\tTest\t\n")).is_none());
        assert!(parse_updates("P\tbad'id\t4\t0\t0\tTest\t\nOK\n").is_none());
        assert_eq!(parse_updates("OK\r\n"), Some(Vec::new()));
    }

    #[test]
    fn only_identity_and_revision_go_to_the_installer() {
        let items = parse_updates(&format!("P\t{ID}\t4\t1\t0\tTitle ' $x\tSpecial terms\r\nOK\r\n")).unwrap();
        let update = &items[0];
        assert!(update.optional && !update.interactive);
        for remove in [true, false] {
            let script = update_script(update, remove);
            assert!(script.contains(&format!("UpdateID='{ID}' and RevisionNumber=4 and IsInstalled={}", u8::from(remove))));
            assert!(!script.contains(&update.title));
            assert!(!script.contains(&update.terms));
            assert!(!script.contains("Restart-Computer"));
            assert!(script.contains("$i.ForceQuiet=$true"));
        }
    }

    #[test]
    fn active_hours_support_overnight_and_respect_limit() {
        assert!(valid_hours(8, 2, 18));
        assert!(valid_hours(23, 1, 12));
        assert!(!valid_hours(8, 2, 12));
        assert!(!valid_hours(5, 5, 18));
        assert!(!valid_hours(5, 24, 18));
        assert!(!valid_hours(6, 1, 18));
    }

    #[test]
    fn old_update_routes_keep_their_destination_under_software_update() {
        use crate::w_mapa::{resolve, Sub};
        for route in ["windowsupdate", "ms-settings:windowsupdate", "ms-settings:windowsupdate-action"] {
            assert!(matches!(resolve(route), Some(("geral", Sub::Pagina("Atualização de Software", _)))));
        }
        for route in ["historicowu", "ms-settings:windowsupdate-history?x=y"] {
            assert!(matches!(resolve(route), Some(("geral", Sub::HistoricoWU))));
        }
        for route in ["ms-settings:windowsupdate-options", "ms-settings:delivery-optimization"] {
            assert!(matches!(resolve(route), Some(("geral", Sub::OpcoesWU))));
        }
        assert!(matches!(resolve("ms-settings:windowsupdate-optionalupdates"), Some(("geral", Sub::OpcionaisWU))));
    }
}
