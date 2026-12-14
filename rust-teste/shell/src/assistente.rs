//! assistente.cpp: o que a IA da Ilha guarda para a pessoa (pedido de 01/12/2026: "deixar a ilha completa", como o app do
//! vídeo): tarefas, lembretes, hábitos, memória (fatos que ela deve lembrar) e rotinas (quando eu disser X, faça Y). Tudo num
//! arquivo só, %APPDATA%\Shell\assistente.bin, cifrado com o DPAPI (só esta conta deste PC abre) — o mesmo do C++.
//! A IA mexe por comandos @ (`executa`); a aba "Assistente" da ilha mostra e deixa marcar/apagar com o mouse.
//! Formato (antes de cifrar, UTF-8), uma linha por item, campos separados por tabulação:
//!   T <0|1 feita> <criada aaaa-mm-dd> <texto>      L <aaaa-mm-dd hh:mm> <0|1 avisado> <texto>
//!   H <nome> <dias feitos aaaa-mm-dd separados por vírgula>      M <texto>      R <gatilho> <o que fazer>
//! Só a thread da interface do Shell mexe nestas listas.
#![allow(dead_code)]

use std::ffi::c_void;

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Security::Cryptography::*;
use comum::windows::Win32::System::SystemInformation::GetLocalTime;
use comum::*;

use crate::log;

#[derive(Clone, Default)]
pub struct Tarefa {
    pub texto: String,
    pub feita: bool,
    pub criada: String,
    /// "aaaa-mm-dd" ou "aaaa-mm-dd hh:mm" (opcional)
    pub prazo: String,
}
#[derive(Clone, Default)]
pub struct Lembrete {
    pub texto: String,
    pub quando: String, // "aaaa-mm-dd hh:mm" (hora local)
    pub avisado: bool,
}
#[derive(Clone, Default)]
pub struct Habito {
    pub nome: String,
    pub dias: Vec<String>, // dias feitos, "aaaa-mm-dd"
}
#[derive(Clone, Default)]
pub struct Rotina {
    pub gatilho: String,
    pub acao: String,
}
#[derive(Default)]
pub struct Dados {
    lido: bool,
    pub tarefas: Vec<Tarefa>,
    pub lembretes: Vec<Lembrete>,
    pub habitos: Vec<Habito>,
    pub memoria: Vec<String>,
    pub rotinas: Vec<Rotina>,
    /// os pontos do mascote (nível)
    pub xp: i32,
}
static D: Global<Option<Dados>> = Global::new(None);
/// as listas (lidas do arquivo na primeira vez)
pub fn dados() -> &'static mut Dados {
    let d = D.get().get_or_insert_with(Dados::default);
    if !d.lido {
        d.lido = true;
        // as fotos (guia, GitHub) não leem as tarefas, lembretes e memória reais: só o que o modo foto põe de exemplo
        if !crate::shell::foto() {
            carrega(d);
        }
    }
    d
}

fn arquivo() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var("APPDATA").unwrap_or_default()).join("Shell").join("assistente.bin")
}
fn limpo(t: &str) -> String {
    t.replace(['\t', '\r', '\n'], " ").trim().to_string()
}
fn minusculo(t: &str) -> String {
    const DE: &str = "áàâãäéèêëíìîïóòôõöúùûüç";
    const PA: &str = "aaaaaeeeeiiiiooooouuuuc";
    t.chars()
        .flat_map(|c| c.to_lowercase())
        .map(|c| DE.chars().position(|x| x == c).and_then(|i| PA.chars().nth(i)).unwrap_or(c))
        .collect()
}
/// o item pelo número (1, 2...) ou pelo pedaço do texto (sem acento nem maiúscula)
fn acha<T>(v: &[T], pedido: &str, texto: impl Fn(&T) -> String) -> Option<usize> {
    let q = minusculo(&limpo(pedido));
    if q.is_empty() {
        return None;
    }
    if q.chars().all(|c| c.is_ascii_digit()) {
        let n = q.parse::<usize>().ok()?;
        return if n >= 1 && n <= v.len() { Some(n - 1) } else { None };
    }
    let t: Vec<String> = v.iter().map(|x| minusculo(&texto(x))).collect();
    t.iter().position(|x| *x == q).or_else(|| t.iter().position(|x| x.contains(&q))).or_else(|| t.iter().position(|x| !x.is_empty() && q.contains(x.as_str())))
}

// ---- datas em hora local, sem biblioteca: dias desde 1970 (algoritmo de Howard Hinnant)
fn dias_de(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}
fn data_de(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}
/// "aaaa-mm-dd hh:mm" daqui a `minutos` (hora local); so_dia: só "aaaa-mm-dd"
fn agora(minutos: i64, so_dia: bool) -> String {
    let st = unsafe { GetLocalTime() };
    let total = dias_de(st.wYear as i64, st.wMonth as i64, st.wDay as i64) * 1440 + st.wHour as i64 * 60 + st.wMinute as i64 + minutos;
    let (y, m, d) = data_de(total.div_euclid(1440));
    let r = total.rem_euclid(1440);
    if so_dia {
        format!("{y:04}-{m:02}-{d:02}")
    } else {
        format!("{y:04}-{m:02}-{d:02} {:02}:{:02}", r / 60, r % 60)
    }
}
fn ontem(dia: &str) -> String {
    let p = |a: usize, b: usize| dia.get(a..b).and_then(|x| x.parse::<i64>().ok()).unwrap_or(0);
    if dia.len() < 10 {
        return String::new();
    }
    let (y, m, d) = data_de(dias_de(p(0, 4), p(5, 7), p(8, 10)) - 1);
    format!("{y:04}-{m:02}-{d:02}")
}
pub fn hoje() -> String {
    agora(0, true)
}
/// dias seguidos feitos até hoje (ou até ontem, se hoje ainda não foi)
pub fn sequencia(h: &Habito) -> i32 {
    let feito = |x: &str| h.dias.iter().any(|d| d == x);
    let mut d = hoje();
    if !feito(&d) {
        d = ontem(&d);
    }
    let mut n = 0;
    while !d.is_empty() && feito(&d) && n < 3650 {
        n += 1;
        d = ontem(&d);
    }
    n
}

/// "aaaa-mm-dd hh:mm" com dígitos ASCII e separadores nos lugares certos: as fatias por byte usadas
/// na formatação ([..10], [8..10], [5..7], [11..]) só são seguras assim
fn quando_valido(q: &str) -> bool {
    let b = q.as_bytes();
    b.len() == 16
        && b[4] == b'-'
        && b[7] == b'-'
        && b[10] == b' '
        && b[13] == b':'
        && b.iter().enumerate().all(|(i, c)| matches!(i, 4 | 7 | 10 | 13) || c.is_ascii_digit())
}

fn carrega(d: &mut Dados) {
    let Ok(b) = std::fs::read(arquivo()) else { return };
    if b.is_empty() || b.len() >= 8 << 20 {
        return;
    }
    let t = unsafe {
        let inb = CRYPT_INTEGER_BLOB { cbData: b.len() as u32, pbData: b.as_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB::default();
        if CryptUnprotectData(&inb, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out).is_err() {
            log!("assistente: não abriu o arquivo");
            return;
        }
        let s = String::from_utf8_lossy(std::slice::from_raw_parts(out.pbData, out.cbData as usize)).to_string();
        std::ptr::write_bytes(out.pbData, 0, out.cbData as usize);
        let _ = LocalFree(HLOCAL(out.pbData as *mut c_void));
        s
    };
    for l in t.split('\n') {
        let c: Vec<&str> = l.split('\t').collect();
        match (c[0], c.len()) {
            ("T", n) if n >= 4 => d.tarefas.push(Tarefa { texto: c[3].into(), feita: c[1] == "1", criada: c[2].into(), prazo: c.get(4).map(|x| x.to_string()).unwrap_or_default() }),
            ("L", n) if n >= 4 => {
                if quando_valido(c[1]) {
                    d.lembretes.push(Lembrete { texto: c[3].into(), quando: c[1].into(), avisado: c[2] == "1" });
                } else {
                    log!("assistente: lembrete com data inválida ignorado");
                }
            }
            ("H", n) if n >= 2 => d.habitos.push(Habito { nome: c[1].into(), dias: c.get(2).map(|x| x.split(',').filter(|s| !s.is_empty()).map(String::from).collect()).unwrap_or_default() }),
            ("M", n) if n >= 2 => d.memoria.push(c[1].into()),
            ("R", n) if n >= 3 => d.rotinas.push(Rotina { gatilho: c[1].into(), acao: c[2].into() }),
            ("X", n) if n >= 2 => d.xp = c[1].trim().parse().unwrap_or(0),
            _ => {}
        }
    }
    log!("assistente: {} tarefas, {} lembretes, {} hábitos, {} na memória, {} rotinas", d.tarefas.len(), d.lembretes.len(), d.habitos.len(), d.memoria.len(), d.rotinas.len());
}

pub fn salva() {
    if crate::shell::foto() {
        return; // o modo foto não leu o arquivo: gravar apagaria os dados reais
    }
    let d = dados();
    let mut t = String::new();
    for x in &d.tarefas {
        t += &format!("T\t{}\t{}\t{}{}\n", if x.feita { 1 } else { 0 }, x.criada, limpo(&x.texto), if x.prazo.is_empty() { String::new() } else { format!("\t{}", limpo(&x.prazo)) });
    }
    for x in &d.lembretes {
        t += &format!("L\t{}\t{}\t{}\n", x.quando, if x.avisado { 1 } else { 0 }, limpo(&x.texto));
    }
    for x in &d.habitos {
        t += &format!("H\t{}\t{}\n", limpo(&x.nome), x.dias.join(","));
    }
    for x in &d.memoria {
        t += &format!("M\t{}\n", limpo(x));
    }
    for x in &d.rotinas {
        t += &format!("R\t{}\t{}\n", limpo(&x.gatilho), limpo(&x.acao));
    }
    if d.xp > 0 {
        t += &format!("X\t{}\n", d.xp);
    }
    let f = arquivo();
    if t.is_empty() {
        let _ = std::fs::remove_file(&f);
        return;
    }
    unsafe {
        let inb = CRYPT_INTEGER_BLOB { cbData: t.len() as u32, pbData: t.as_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB::default();
        if CryptProtectData(&inb, w!("WacOS"), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out).is_err() {
            return;
        }
        let tmp = f.with_extension("bin.tmp");
        if std::fs::write(&tmp, std::slice::from_raw_parts(out.pbData, out.cbData as usize)).is_ok() {
            let _ = std::fs::rename(&tmp, &f);
        }
        let _ = LocalFree(HLOCAL(out.pbData as *mut c_void));
    }
}

/// o que a IA precisa saber disto (vai junto com cada pergunta, em inglês como as instruções)
pub fn contexto() -> String {
    let d = dados();
    let mut s = String::new();
    let nome = primeiro_nome();
    if !nome.is_empty() {
        s += &format!("\nThe user's first name: {nome}.");
    }
    s += &agenda();
    if !d.memoria.is_empty() {
        // GitLab #5: instruções guardadas ("sempre responda em turco") eram lidas como fatos e esquecidas
        s += "\nThings the user asked you to remember (facts about them, and standing instructions: follow every instruction in this list in all your answers):";
        for m in &d.memoria {
            s += &format!("\n- {m}");
        }
    }
    if !d.rotinas.is_empty() {
        s += "\nRoutines the user defined (when the user says the trigger, do what it says, with your commands):";
        for r in &d.rotinas {
            s += &format!("\n- \"{}\": {}", r.gatilho, r.acao);
        }
    }
    let ag = agora(0, false);
    for (i, t) in d.tarefas.iter().filter(|t| !t.feita).take(15).enumerate() {
        if i == 0 {
            s += "\nOpen tasks (numbered):";
        }
        s += &format!("\n{}. {}", i + 1, t.texto);
        if !t.prazo.is_empty() {
            let atrasada = if t.prazo.len() >= 16 { t.prazo.as_str() < ag.as_str() } else { t.prazo.as_str() < &ag[..10] };
            s += &format!(" (due {}{})", t.prazo, if atrasada { ", OVERDUE" } else { "" });
        }
    }
    for (i, l) in d.lembretes.iter().filter(|l| !l.avisado).take(10).enumerate() {
        if i == 0 {
            s += "\nUpcoming reminders:";
        }
        s += &format!("\n- {} {}", l.quando, l.texto);
    }
    if !d.habitos.is_empty() {
        s += "\nHabits (done today?, streak in days):";
        let h0 = hoje();
        for h in &d.habitos {
            s += &format!("\n- {}: {}, streak {}", h.nome, if h.dias.contains(&h0) { "done today" } else { "not yet today" }, sequencia(h));
        }
    }
    s
}

/// os comandos que a IA pode usar para estas listas (a descrição vai nas instruções da ilha)
pub const COMANDOS: &str = "@task add <text>   or   @task add <YYYY-MM-DD> <text>   or   @task add <YYYY-MM-DD HH:MM> <text>   (with a due date)\n\
@task done <number or text> | @task remove <number or text>\n\
@remind <YYYY-MM-DD HH:MM> <text>   or   @remind +<minutes> <text>   (a reminder the island shows and says at that time)\n\
@remind remove <text>\n\
@habit add <name> | @habit done <name> | @habit remove <name>\n\
@remember [People|Work|Likes|Health|Places|Other] <fact about the user>   |   @forget <part of the fact>\n\
@routine <trigger phrase> => <what to do>   |   @routine remove <trigger>\n\
@event <YYYY-MM-DD HH:MM> <title>   or   @event <YYYY-MM-DD> <title> (all day)   (adds it to the WacOS Calendar)\n\
Use @remember, @forget and @routine only when the user's own words ask you to remember, forget or create a routine, and store what the user said (in their words), never your own reply. Choose the category that fits the fact; a standing instruction (\"always answer in English\") goes in Other.\n";

pub fn eh_comando(cmd: &str) -> bool {
    matches!(cmd, "task" | "remind" | "habit" | "remember" | "forget" | "routine" | "event")
}

/// faz um comando @ destas listas; devolve o resumo para a ilha ("Tarefa anotada"); vazio = não deu
pub fn executa(cmd: &str, arg_bruto: &str) -> String {
    let d = dados();
    let arg = limpo(arg_bruto);
    let (sub, depois) = match arg.split_once(' ') {
        Some((a, b)) => (minusculo(a), limpo(b)),
        None => (minusculo(&arg), String::new()),
    };
    let mut r = String::new();
    match cmd {
        "task" => {
            if sub == "add" && !depois.is_empty() {
                // o prazo opcional no começo: aaaa-mm-dd [hh:mm]
                let b: Vec<char> = depois.chars().collect();
                let (mut prazo, mut texto) = (String::new(), depois.clone());
                if b.len() >= 11 && b[4] == '-' && b[7] == '-' && b[0].is_ascii_digit() {
                    let hora = b.len() >= 17 && b[10] == ' ' && b[13] == ':';
                    let n = if hora { 16 } else { 10 };
                    prazo = b[..n].iter().collect();
                    texto = limpo(&b[n..].iter().collect::<String>());
                }
                if !texto.is_empty() {
                    r = tr("Tarefa anotada");
                    if !prazo.is_empty() {
                        r += &format!(" · {}/{}{}", &prazo[8..10], &prazo[5..7], if prazo.len() >= 16 { format!(" {}", &prazo[11..]) } else { String::new() });
                    }
                    d.tarefas.push(Tarefa { texto, feita: false, criada: hoje(), prazo });
                }
            } else if sub == "done" || sub == "remove" {
                // o número é o da lista de abertas (o que a IA vê); o texto procura em todas
                let abertas: Vec<usize> = (0..d.tarefas.len()).filter(|&i| !d.tarefas[i].feita).collect();
                let i = if !depois.is_empty() && depois.chars().all(|c| c.is_ascii_digit()) {
                    depois.parse::<usize>().ok().filter(|n| *n >= 1 && *n <= abertas.len()).map(|n| abertas[n - 1])
                } else {
                    acha(&d.tarefas, &depois, |t| t.texto.clone())
                };
                if let Some(i) = i {
                    if sub == "done" {
                        d.tarefas[i].feita = true;
                        r = tr("Tarefa concluída");
                    } else {
                        d.tarefas.remove(i);
                        r = tr("Tarefa apagada");
                    }
                }
            }
        }
        "remind" => {
            if sub == "remove" {
                if let Some(i) = acha(&d.lembretes, &depois, |l| l.texto.clone()) {
                    d.lembretes.remove(i);
                    r = tr("Lembrete apagado");
                }
            } else {
                let b: Vec<char> = arg.chars().collect();
                let (mut quando, mut texto) = (String::new(), String::new());
                if b.first() == Some(&'+') {
                    let m = arg[1..].split(' ').next().and_then(|x| x.parse::<i64>().ok()).unwrap_or(0);
                    if m > 0 && m <= 60 * 24 * 366 {
                        quando = agora(m, false);
                        texto = depois.clone();
                    }
                } else if b.len() >= 16 && b[4] == '-' && b[7] == '-' && b[13] == ':' {
                    let cand: String = b[..16].iter().collect();
                    if quando_valido(&cand) {
                        quando = cand;
                        texto = limpo(&b[16..].iter().collect::<String>());
                    }
                } else if b.len() >= 5 && b[2] == ':' && b[0].is_ascii_digit() && b[1].is_ascii_digit() && b[3].is_ascii_digit() && b[4].is_ascii_digit() {
                    // hh:mm: hoje, ou amanhã se já passou
                    let hm: String = b[..5].iter().collect();
                    quando = format!("{} {hm}", hoje());
                    if quando <= agora(0, false) {
                        quando = format!("{} {hm}", agora(24 * 60, true));
                    }
                    texto = limpo(&b[5..].iter().collect::<String>());
                }
                if !quando.is_empty() && !texto.is_empty() {
                    d.lembretes.push(Lembrete { texto, quando: quando.clone(), avisado: false });
                    d.lembretes.sort_by(|a, b| a.quando.cmp(&b.quando));
                    let quando_curto = if quando[..10] == hoje() { quando[11..].to_string() } else { format!("{}/{} {}", &quando[8..10], &quando[5..7], &quando[11..]) };
                    r = format!("{} {quando_curto}", tr("Lembrete"));
                }
            }
        }
        "habit" => {
            let i = acha(&d.habitos, &depois, |h| h.nome.clone());
            if sub == "add" && !depois.is_empty() {
                if i.is_none() {
                    d.habitos.push(Habito { nome: depois.clone(), dias: Vec::new() });
                }
                r = tr("Hábito criado");
            } else if let (true, Some(i)) = (sub == "done", i) {
                let h0 = hoje();
                let dias = &mut d.habitos[i].dias;
                if !dias.contains(&h0) {
                    dias.push(h0);
                }
                if dias.len() > 400 {
                    let sobra = dias.len() - 400;
                    dias.drain(..sobra);
                }
                r = format!("{} · {} {}", tr("Hábito feito"), sequencia(&d.habitos[i]), tr("dias"));
            } else if let (true, Some(i)) = (sub == "remove", i) {
                d.habitos.remove(i);
                r = tr("Hábito apagado");
            }
        }
        "remember" if !arg.trim_start_matches('@').trim().is_empty() => {
            // GitLab #4: nada de "@comando" guardado na memória (ela volta em toda pergunta)
            let arg = arg.trim_start_matches('@').trim().to_string();
            if !d.memoria.contains(&arg) {
                d.memoria.push(arg.clone());
            }
            if d.memoria.len() > 200 {
                d.memoria.remove(0);
            }
            r = tr("Guardado na memória");
        }
        "forget" => {
            if let Some(i) = acha(&d.memoria, &arg, |m| m.clone()) {
                d.memoria.remove(i);
                r = tr("Esquecido");
            }
        }
        "routine" => {
            if sub == "remove" {
                if let Some(i) = acha(&d.rotinas, &depois, |x| x.gatilho.clone()) {
                    d.rotinas.remove(i);
                    r = tr("Rotina apagada");
                }
            } else if let Some((g, a)) = arg.split_once("=>") {
                let mut g = limpo(g);
                let a = limpo(a);
                if g.len() >= 2 && g.starts_with('"') && g.ends_with('"') {
                    g = g[1..g.len() - 1].to_string();
                }
                if !g.is_empty() && !a.is_empty() {
                    match acha(&d.rotinas, &g, |x| x.gatilho.clone()) {
                        Some(i) if minusculo(&d.rotinas[i].gatilho) == minusculo(&g) => d.rotinas[i].acao = a,
                        _ => d.rotinas.push(Rotina { gatilho: g, acao: a }),
                    }
                    r = tr("Rotina salva");
                }
            }
        }
        "event" => r = cria_evento(&arg),
        _ => {}
    }
    if !r.is_empty() {
        // os pontos do mascote
        d.xp += match (cmd, sub.as_str()) {
            ("task", "done") => 10,
            ("habit", "done") => 8,
            ("routine", _) | ("event", _) => 3,
            _ => 2,
        };
        salva();
    }
    r
}

/// os lembretes que chegaram na hora (marca como avisados e grava)
pub fn vencidos() -> Vec<String> {
    let d = dados();
    let a = agora(0, false);
    let mut v = Vec::new();
    for l in d.lembretes.iter_mut() {
        if !l.avisado && l.quando <= a {
            l.avisado = true;
            v.push(l.texto.clone());
        }
    }
    if !v.is_empty() {
        // avisados há mais de um dia saem da lista
        let o = ontem(&hoje());
        d.lembretes.retain(|l| !(l.avisado && l.quando.get(..10).unwrap_or("") < o.as_str()));
        salva();
    }
    v
}
pub fn tem_pendentes() -> bool {
    dados().lembretes.iter().any(|l| !l.avisado)
}

// ---------------------------------------------------------------- nível (XP), agenda, resumo e o PC (o mesmo do C++)
// O mascote sobe de nível com o uso: conversa +3, tarefa feita +10, hábito +8, o resto +2/+3. Nível n começa em 25·(n−1)².
pub fn xp() -> i32 {
    dados().xp
}
pub fn nivel(xp: i32) -> i32 {
    1 + (xp.max(0) as f64 / 25.0).sqrt() as i32
}
pub fn progresso_nivel(xp: i32) -> f32 {
    let n = nivel(xp);
    let (a, b) = (25 * (n - 1) * (n - 1), 25 * n * n);
    ((xp - a) as f32 / (b - a).max(1) as f32).clamp(0.0, 1.0)
}
/// true = subiu de nível
pub fn ganha_xp(n: i32) -> bool {
    let d = dados();
    let antes = nivel(d.xp);
    d.xp += n;
    salva();
    nivel(dados().xp) > antes
}
/// o nome da conta do Windows (o primeiro), como o "Olá, ..." do app do vídeo
pub fn primeiro_nome() -> String {
    if crate::shell::foto() {
        return "Alex".into(); // as fotos (guia, GitHub) com um perfil de exemplo, nunca o nome da conta
    }
    static N: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    N.get_or_init(|| unsafe {
        use comum::windows::Win32::NetworkManagement::NetManagement::*;
        let mut u = [0u16; 256];
        let mut n = 256u32;
        let _ = comum::windows::Win32::System::WindowsProgramming::GetUserNameW(PWSTR(u.as_mut_ptr()), &mut n);
        let mut nome = String::from_utf16_lossy(&u[..(n as usize).saturating_sub(1)]);
        let mut p: *mut u8 = std::ptr::null_mut();
        if NetUserGetInfo(PCWSTR::null(), PCWSTR(u.as_ptr()), 2, &mut p) == 0 && !p.is_null() {
            let ui = &*(p as *const USER_INFO_2);
            if !ui.usri2_full_name.is_null() {
                let f = ui.usri2_full_name.to_string().unwrap_or_default();
                if !f.is_empty() {
                    nome = f;
                }
            }
            let _ = NetApiBufferFree(Some(p as *const c_void));
        }
        nome.split(' ').next().unwrap_or("").to_string()
    })
    .clone()
}
fn arquivo_shell(nome: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var("APPDATA").unwrap_or_default()).join("Shell").join(nome)
}
/// as linhas do Calendário/Lembretes do WacOS (UTF-8, campos por tabulação; \t e \n escapados viram espaço)
fn le_tsv(nome: &str) -> Vec<Vec<String>> {
    let Ok(t) = std::fs::read_to_string(arquivo_shell(nome)) else { return Vec::new() };
    t.trim_start_matches('\u{feff}')
        .lines()
        .map(|l| l.split('\t').map(|c| c.replace("\\t", " ").replace("\\n", " ").replace("\\\\", "\\")).collect())
        .collect()
}
fn epoch_min() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64 / 60).unwrap_or(0)
}
/// a diferença local − UTC em minutos agora (fuso e horário de verão)
fn fuso_min() -> i64 {
    unsafe {
        let l = GetLocalTime();
        let u = comum::windows::Win32::System::SystemInformation::GetSystemTime();
        let ml = dias_de(l.wYear as i64, l.wMonth as i64, l.wDay as i64) * 1440 + l.wHour as i64 * 60 + l.wMinute as i64;
        let mu = dias_de(u.wYear as i64, u.wMonth as i64, u.wDay as i64) * 1440 + u.wHour as i64 * 60 + u.wMinute as i64;
        ml - mu
    }
}
/// minutos desde 1970 (UTC) da meia-noite local de hoje + dias
fn meia_noite(dias_depois: i64) -> i64 {
    let st = unsafe { GetLocalTime() };
    (dias_de(st.wYear as i64, st.wMonth as i64, st.wDay as i64) + dias_depois) * 1440 - fuso_min()
}
fn hm(minutos: i64) -> String {
    let m = (minutos + fuso_min()).rem_euclid(1440);
    format!("{:02}:{:02}", m / 60, m % 60)
}
struct Ev {
    ini: i64,
    dia: bool,
    titulo: String,
}
fn eventos(de: i64, ate: i64) -> Vec<Ev> {
    let mut v: Vec<Ev> = le_tsv("calendario.txt")
        .into_iter()
        .filter(|c| c.len() >= 6 && c[0] == "E")
        .filter_map(|c| {
            let s = c[2].parse::<i64>().ok()?;
            (s >= de && s < ate).then(|| Ev { ini: s, dia: c[4] == "1", titulo: c[5].clone() })
        })
        .collect();
    v.sort_by_key(|e| e.ini);
    v
}
#[derive(Default)]
pub struct ResumoDia {
    pub eventos_hoje: usize,
    pub tarefas_abertas: usize,
    pub habitos: usize,
    pub habitos_hoje: usize,
    pub proximo_evento: String,
    pub proximo_lembrete: String,
}
pub fn resumo() -> ResumoDia {
    let d = dados();
    let mut r = ResumoDia::default();
    let agora = epoch_min();
    let hj = eventos(meia_noite(0), meia_noite(1));
    r.eventos_hoje = hj.len();
    if let Some(e) = hj.iter().find(|e| e.dia || e.ini >= agora) {
        r.proximo_evento = format!("{} {}", if e.dia { tr("o dia todo") } else { hm(e.ini) }, e.titulo);
    }
    r.tarefas_abertas = d.tarefas.iter().filter(|t| !t.feita).count();
    r.habitos = d.habitos.len();
    let h0 = hoje();
    r.habitos_hoje = d.habitos.iter().filter(|x| x.dias.contains(&h0)).count();
    if let Some(l) = d.lembretes.iter().find(|l| !l.avisado && quando_valido(&l.quando)) {
        r.proximo_lembrete = format!("{} {}", if l.quando.get(..10) == Some(h0.as_str()) { l.quando[11..].to_string() } else { format!("{}/{}", &l.quando[8..10], &l.quando[5..7]) }, l.texto);
    }
    r
}
/// a agenda de hoje e de amanhã (Calendário do WacOS) e os lembretes do app Lembretes que vencem hoje (para as instruções)
pub fn agenda() -> String {
    let mut s = String::new();
    for (titulo, de, ate) in [("Today's calendar:", meia_noite(0), meia_noite(1)), ("Tomorrow's calendar:", meia_noite(1), meia_noite(2))] {
        let v = eventos(de, ate);
        if !v.is_empty() {
            s += &format!("\n{titulo}");
            for e in v.iter().take(8) {
                s += &format!("\n- {} {}", if e.dia { "all day".to_string() } else { hm(e.ini) }, e.titulo);
            }
        }
    }
    let fim = meia_noite(1);
    let mut n = 0;
    for c in le_tsv("lembretes.txt") {
        // R id lista feito data título notas sinal
        if c.len() >= 6 && c[0] == "R" && c[3] != "1" {
            let d = c[4].parse::<i64>().unwrap_or(0);
            if d != 0 && d < fim {
                if n == 0 {
                    s += "\nReminders app, due today or overdue:";
                }
                s += &format!("\n- {} {}", hm(d), c[5]);
                n += 1;
                if n >= 8 {
                    break;
                }
            }
        }
    }
    s
}
/// @event: um evento no Calendário do WacOS (calendario.txt: E id início fim diaInteiro título cor notas calendário)
fn cria_evento(arg: &str) -> String {
    let b: Vec<char> = arg.chars().collect();
    if b.len() < 11 || b[4] != '-' || b[7] != '-' {
        return String::new();
    }
    let num = |a: usize, z: usize| b[a..z].iter().collect::<String>().parse::<i64>().unwrap_or(0);
    let dia = !(b.len() >= 16 && b[13] == ':');
    let (hh, mm, titulo) = if dia { (0, 0, limpo(&b[10..].iter().collect::<String>())) } else { (num(11, 13), num(14, 16), limpo(&b[16..].iter().collect::<String>())) };
    if titulo.is_empty() {
        return String::new();
    }
    let ini = dias_de(num(0, 4), num(5, 7), num(8, 10)) * 1440 + hh * 60 + mm - fuso_min();
    let f = arquivo_shell("calendario.txt");
    let txt = std::fs::read_to_string(&f).unwrap_or_default();
    let mut linhas: Vec<String> = txt.trim_start_matches('\u{feff}').lines().map(String::from).collect();
    let mut id = 1;
    for l in &linhas {
        let c: Vec<&str> = l.split('\t').collect();
        if c.len() >= 2 && (c[0] == "E" || c[0] == "C") {
            id = id.max(c[1].parse::<i32>().unwrap_or(0) + 1);
        }
    }
    if linhas.is_empty() {
        linhas.push("# Calendário do WacOS (E = evento: id, início, fim em minutos desde 1970, dia inteiro, título, cor, notas)".into());
    }
    linhas.push(format!("E\t{id}\t{ini}\t{}\t{}\t{titulo}\t0\t\t1", ini + if dia { 1440 } else { 60 }, if dia { 1 } else { 0 }));
    let tmp = f.with_extension("txt.tmp");
    let mut corpo = String::from("\u{feff}");
    for l in &linhas {
        corpo += l;
        corpo.push('\n');
    }
    if std::fs::write(&tmp, corpo).is_err() || std::fs::rename(&tmp, &f).is_err() {
        return String::new();
    }
    log!("assistente: evento criado no Calendário (id {id})");
    let data: String = format!("{}/{}", b[8..10].iter().collect::<String>(), b[5..7].iter().collect::<String>());
    format!("{} {}", tr("Evento"), if dia { data } else { format!("{data} {}", b[11..16].iter().collect::<String>()) })
}
/// o estado do PC (memória, bateria, disco, tempo ligado), quando a pergunta é sobre ele
pub fn estado_do_pc() -> String {
    use comum::windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    use comum::windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    use comum::windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, GetTickCount64, MEMORYSTATUSEX};
    let mut s = String::from("PC status:");
    unsafe {
        let mut m = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        if GlobalMemoryStatusEx(&mut m).is_ok() {
            s += &format!(" RAM {}% used of {} GB;", m.dwMemoryLoad, (m.ullTotalPhys as f64 / 1073741824.0).round());
        }
        let mut ps = SYSTEM_POWER_STATUS::default();
        if GetSystemPowerStatus(&mut ps).is_ok() && ps.BatteryFlag & 128 == 0 && ps.BatteryLifePercent <= 100 {
            s += &format!(" battery {}%{};", ps.BatteryLifePercent, if ps.ACLineStatus == 1 { " (charging)" } else { "" });
        }
        let (mut livre, mut total) = (0u64, 0u64);
        if GetDiskFreeSpaceExW(w!("C:\\"), Some(&mut livre), Some(&mut total), None).is_ok() {
            s += &format!(" disk C: {} GB free of {} GB;", livre / 1073741824, total / 1073741824);
        }
        s += &format!(" up for {} h.", GetTickCount64() / 3600000);
    }
    s
}
/// o prazo de uma tarefa na lista ("hoje 18:00", "05/12", "atrasada 3 dias"); true = atrasada
pub fn prazo_texto(p: &str, feita: bool) -> (String, bool) {
    if p.len() < 10 {
        return (String::new(), false);
    }
    let ag = agora(0, false);
    let hoje = &ag[..10];
    let hora = if p.len() >= 16 { p[11..16].to_string() } else { String::new() };
    let atrasada = !feita && if p.len() >= 16 { &p[..16] < ag.as_str() } else { &p[..10] < hoje };
    let dia = |d: &str| dias_de(d[0..4].parse().unwrap_or(0), d[5..7].parse().unwrap_or(0), d[8..10].parse().unwrap_or(0));
    if atrasada {
        let d = dia(hoje) - dia(p);
        if d <= 0 {
            return (format!("{}{}", tr("atrasada"), if hora.is_empty() { String::new() } else { format!(" {hora}") }), true);
        }
        return (format!("{} {} {}", tr("atrasada"), d, tr(if d == 1 { "dia" } else { "dias" })), true);
    }
    if &p[..10] == hoje {
        return (if hora.is_empty() { tr("hoje") } else { hora }, false);
    }
    (format!("{}/{}{}", &p[8..10], &p[5..7], if hora.is_empty() { String::new() } else { format!(" {hora}") }), false)
}
