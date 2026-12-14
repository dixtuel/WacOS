//! voz.cpp: Ditado (o microfone da Siri e do Spotlight): o reconhecimento de fala do próprio Windows
//! (Windows.Media.SpeechRecognition), numa thread. Uma frase por vez: o texto parcial chega enquanto a pessoa fala
//! (HypothesisGenerated) e o final quando ela para (1,2 s de silêncio). Idioma: o do WacOS, se o Windows tiver; senão o de
//! fala do Windows. Precisa do "Reconhecimento de fala online" ligado (Privacidade > Fala); desligado, avisa (Privacidade).
//! Mensagens para a janela que pediu: wParam = Tipo, lParam = Box<String> (quem recebe solta com `texto`).
#![allow(dead_code)]

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::sync::Mutex;

use comum::windows::core::*;
use comum::windows::Foundation::{IAsyncOperation, TimeSpan, TypedEventHandler};
use comum::windows::Globalization::Language;
use comum::windows::Media::SpeechRecognition::*;
use comum::windows::Media::SpeechSynthesis::SpeechSynthesizer;
use comum::windows::Storage::Streams::DataReader;
use comum::siri;
use comum::windows::Win32::Media::Audio::*;
use comum::windows::Win32::Media::MMSYSERR_NOERROR;
use comum::windows::Win32::System::SystemInformation::GetTickCount64;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use comum::windows::Win32::UI::WindowsAndMessaging::{PostMessageW, SW_SHOWNORMAL};
use comum::*;

use crate::{log, shell};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(usize)]
pub enum Tipo {
    Parcial = 0,
    Final = 1,
    Erro = 2,
    Privacidade = 3,
}
impl Tipo {
    pub fn de(w: WPARAM) -> Tipo {
        match w.0 {
            0 => Tipo::Parcial,
            1 => Tipo::Final,
            3 => Tipo::Privacidade,
            _ => Tipo::Erro,
        }
    }
}
static OP: Mutex<Option<IAsyncOperation<SpeechRecognitionResult>>> = Mutex::new(None);
static GEN: AtomicI32 = AtomicI32::new(0);
static ATIVA: AtomicBool = AtomicBool::new(false);
static PAL_GEN: AtomicI32 = AtomicI32::new(0); // a escuta da palavra de ativação (`palavra`): cada uma tem um número
static PAL_ATIVA: AtomicBool = AtomicBool::new(false); // a sessão contínua dela ainda segura o microfone
/// a thread da escuta do nome existe (abrindo, ouvindo ou esperando para tentar de novo); a Ilha confere de vez em quando
/// e liga de novo se ela morreu sem ninguém pedir (issue #561, 02/12/2026: o nome só funcionava na 1ª vez)
static PAL_VIVA: AtomicI32 = AtomicI32::new(0);
pub fn palavra_viva() -> bool {
    PAL_VIVA.load(Ordering::SeqCst) == PAL_GEN.load(Ordering::SeqCst)
}
/// a palavra pedida (a Ilha): o ditado da Siri/Spotlight pausa a escuta e, ao terminar, liga de novo com isto
static PAL_PEDIDO: Mutex<Option<(isize, u32, String)>> = Mutex::new(None);
fn retoma_palavra() {
    let p = PAL_PEDIDO.lock().unwrap().clone();
    if let Some((to, msg, nome)) = p {
        palavra(HWND(to as *mut _), msg, &nome);
    }
}

/// o texto de uma mensagem de voz (solta a memória)
pub unsafe fn texto(l: LPARAM) -> String {
    if l.0 == 0 {
        return String::new();
    }
    *Box::from_raw(l.0 as *mut String)
}
fn manda(to: isize, msg: u32, gen: i32, t: Tipo, s: String) {
    if gen != GEN.load(Ordering::SeqCst) {
        return; // de uma escuta que já foi parada
    }
    let p = Box::into_raw(Box::new(s));
    unsafe {
        if PostMessageW(HWND(to as *mut _), msg, WPARAM(t as usize), LPARAM(p as isize)).is_err() {
            drop(Box::from_raw(p)); // a janela sumiu: o texto se perde
        }
    }
}
/// o idioma do WacOS entre os que o Windows reconhece (pt-BR, en-US...); vazio = o de fala do Windows
fn idioma_de_fala() -> String {
    let codigo = comum::idioma::code().to_lowercase();
    if let Ok(v) = SpeechRecognizer::SupportedTopicLanguages() {
        for l in v {
            if let Ok(tag) = l.LanguageTag() {
                let tag = tag.to_string();
                if tag.to_lowercase().starts_with(&codigo) {
                    return tag;
                }
            }
        }
    }
    String::new()
}
pub fn ouvindo() -> bool {
    ATIVA.load(Ordering::SeqCst)
}
fn para_ditado() {
    GEN.fetch_add(1, Ordering::SeqCst);
    if let Some(op) = OP.lock().unwrap().as_ref() {
        let _ = op.Cancel();
    }
    ATIVA.store(false, Ordering::SeqCst);
}
pub fn parar() {
    let era = ATIVA.load(Ordering::SeqCst);
    para_ditado();
    if era {
        retoma_palavra(); // a escuta da palavra de ativação (se houver) volta
    }
}
fn escuta(to: isize, msg: u32, gen: i32, tag: &str) -> Result<()> {
    let rec = if tag.is_empty() { SpeechRecognizer::new()? } else { SpeechRecognizer::Create(&Language::CreateLanguage(&HSTRING::from(tag))?)? };
    let t = rec.Timeouts()?;
    t.SetInitialSilenceTimeout(TimeSpan { Duration: 6 * 10_000_000 })?;
    t.SetEndSilenceTimeout(TimeSpan { Duration: 12 * 1_000_000 })?;
    rec.HypothesisGenerated(&TypedEventHandler::<SpeechRecognizer, SpeechRecognitionHypothesisGeneratedEventArgs>::new(move |_, a| {
        if let Some(a) = a.as_ref() {
            manda(to, msg, gen, Tipo::Parcial, a.Hypothesis()?.Text()?.to_string());
        }
        Ok(())
    }))?;
    let c = rec.CompileConstraintsAsync()?.get()?;
    if c.Status()? != SpeechRecognitionResultStatus::Success {
        log!("voz: não preparou o reconhecimento ({:?}, {tag})", c.Status()?);
        manda(to, msg, gen, Tipo::Erro, tr("O reconhecimento de fala do Windows não está disponível neste idioma."));
        return Ok(());
    }
    log!("voz: ouvindo ({})", if tag.is_empty() { "idioma de fala do Windows" } else { tag });
    let op = {
        let mut g = OP.lock().unwrap();
        if gen != GEN.load(Ordering::SeqCst) {
            return Ok(());
        }
        let op = rec.RecognizeAsync()?;
        *g = Some(op.clone());
        op
    };
    let r = op.get()?;
    let t = r.Text()?.to_string();
    log!("voz: {} letras (estado {:?})", t.chars().count(), r.Status()?);
    manda(to, msg, gen, Tipo::Final, t);
    Ok(())
}
/// começa a ouvir; o texto vai para `to` com a mensagem `msg`
// ---- a escuta pela nuvem (01/12/2026: no PC do usuário o reconhecimento do Windows voltava vazio, estados 0 e 6). O
// Shell grava o microfone (16 kHz mono), corta quando a pessoa para de falar e manda o áudio para transcrever na OpenAI
// (gpt-4o-mini-transcribe) ou no Gemini, com a chave já colada para a Siri (a do motor da voz primeiro). Sem nenhuma
// chave, ou com ilha_ia_ouvir=windows, fica o reconhecimento do Windows. (O mesmo do C++.)
#[allow(dead_code)]
fn provedor_de_ouvir() -> usize {
    if shell::setting("ilha_ia_ouvir", "auto") == "windows" {
        return 0;
    }
    let oa = !siri::le_chave(3).is_empty();
    let ge = !siri::le_chave(1).is_empty();
    let m = shell::setting("ilha_ia_motor", "windows");
    if m == "gemini" && ge {
        return 1;
    }
    if m == "openai" && oa {
        return 3;
    }
    if oa {
        3
    } else if ge {
        1
    } else {
        0
    }
}
fn base64(b: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut o = String::with_capacity(b.len() * 4 / 3 + 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        o.push(T[(n >> 18) as usize & 63] as char);
        o.push(T[(n >> 12) as usize & 63] as char);
        o.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        o.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    o
}
/// grava até a pessoa parar de falar (1,2 s de silêncio depois da fala; 7 s sem fala nenhuma; 20 s no máximo).
/// Err = o microfone não abriu; vazio = ninguém falou
fn grava(gen: i32) -> std::result::Result<Vec<u8>, ()> {
    unsafe {
        let wf = WAVEFORMATEX { wFormatTag: WAVE_FORMAT_PCM as u16, nChannels: 1, nSamplesPerSec: 16000, nAvgBytesPerSec: 32000, nBlockAlign: 2, wBitsPerSample: 16, cbSize: 0 };
        let mut wi = HWAVEIN::default();
        let mr = waveInOpen(Some(&mut wi), WAVE_MAPPER, &wf, 0, 0, CALLBACK_NULL);
        if mr != MMSYSERR_NOERROR {
            log!("voz: o microfone não abriu (waveInOpen {mr})");
            return Err(());
        }
        const N: usize = 8;
        const B: usize = 3200; // 100 ms cada
        let tam = std::mem::size_of::<WAVEHDR>() as u32;
        let mut mem: Vec<Vec<u8>> = (0..N).map(|_| vec![0u8; B]).collect();
        let mut hd: Vec<WAVEHDR> = (0..N).map(|_| WAVEHDR::default()).collect();
        for i in 0..N {
            hd[i].lpData = PSTR(mem[i].as_mut_ptr());
            hd[i].dwBufferLength = B as u32;
            waveInPrepareHeader(wi, &mut hd[i], tam);
            waveInAddBuffer(wi, &mut hd[i], tam);
        }
        waveInStart(wi);
        let mut pcm: Vec<u8> = Vec::new();
        let (mut idx, mut pedacos, mut seguidos, mut silencio) = (0usize, 0, 0, 0);
        let (mut piso, mut pico) = (1.0f64, 0.0f64);
        let mut falou = false;
        let t0 = agora();
        while gen == GEN.load(Ordering::SeqCst) {
            std::sync::atomic::compiler_fence(Ordering::SeqCst);
            let flags = std::ptr::addr_of!((*hd.as_ptr().add(idx)).dwFlags).read_unaligned();
            if flags & WHDR_DONE == 0 {
                if agora() - t0 > 27000 {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
                continue;
            }
            let n = hd[idx].dwBytesRecorded as usize;
            let a = std::slice::from_raw_parts(mem[idx].as_ptr() as *const i16, n / 2);
            let soma: f64 = a.iter().map(|&x| x as f64 * x as f64).sum();
            let rms = if a.is_empty() { 0.0 } else { (soma / a.len() as f64).sqrt() / 32768.0 };
            pcm.extend_from_slice(&mem[idx][..n]);
            hd[idx].dwFlags &= !WHDR_DONE;
            waveInAddBuffer(wi, &mut hd[idx], tam);
            idx = (idx + 1) % N;
            pedacos += 1;
            // o ruído da sala: o menor nível visto até agora (01/12/2026: medido só nos primeiros 0,4 s, pegava a própria
            // voz de quem já fala logo depois da palavra de ativação; o limiar subia e a gravação cortava a frase)
            piso = piso.min(rms.max(0.0002));
            pico = pico.max(rms);
            let lim = (piso * 3.0).max(0.004);
            if rms > lim {
                seguidos += 1;
                silencio = 0;
                if seguidos >= 2 {
                    falou = true;
                }
            } else {
                seguidos = 0;
                if falou {
                    silencio += 1;
                }
            }
            // 1,1 s de silêncio depois da fala (02/12/2026: era 1,6 s; "tem como ser mais rápido?"), 7 s sem fala, 25 s
            if (falou && silencio >= 11) || (!falou && pedacos >= 70) || pedacos >= 250 {
                break;
            }
        }
        waveInStop(wi);
        waveInReset(wi);
        for h in hd.iter_mut() {
            waveInUnprepareHeader(wi, h, tam);
        }
        waveInClose(wi);
        log!("voz: gravou {:.1} s (fala: {}, ruído {:.4}, pico {:.4})", pcm.len() as f64 / 32000.0, falou as i32, piso, pico);
        // sem passar do limiar mas com algum som (microfone baixo): manda mesmo assim; a transcrição vem vazia se não for fala
        if (!falou && !(pico > 0.003 && pico > piso * 2.0)) || gen != GEN.load(Ordering::SeqCst) {
            return Ok(Vec::new());
        }
        Ok(pcm)
    }
}
/// Ok(texto) ou Err(mensagem para a pessoa)
fn transcreve(pcm: &[u8], p: usize) -> std::result::Result<String, String> {
    let mut wav: Vec<u8> = Vec::with_capacity(pcm.len() + 44);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + pcm.len() as u32).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    for v in [16u32] {
        wav.extend_from_slice(&v.to_le_bytes());
    }
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&16000u32.to_le_bytes());
    wav.extend_from_slice(&32000u32.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    wav.extend_from_slice(pcm);
    let pv = &siri::PROVEDORES[p];
    let chave = siri::le_chave(p);
    let t0 = agora();
    let r = if p == 3 {
        let bd = format!("WacOSVoz{}", agora());
        let mut corpo: Vec<u8> = Vec::new();
        for (nome, v) in [("model", "gpt-4o-mini-transcribe"), ("response_format", "json")] {
            corpo.extend_from_slice(format!("--{bd}\r\nContent-Disposition: form-data; name=\"{nome}\"\r\n\r\n{v}\r\n").as_bytes());
        }
        corpo.extend_from_slice(format!("--{bd}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"fala.wav\"\r\nContent-Type: audio/wav\r\n\r\n").as_bytes());
        corpo.extend_from_slice(&wav);
        corpo.extend_from_slice(format!("\r\n--{bd}--\r\n").as_bytes());
        let cab = format!("Authorization: Bearer {chave}\r\nContent-Type: multipart/form-data; boundary={bd}\r\n");
        siri::http(pv, "POST", "/v1/audio/transcriptions", &cab, &corpo, 30000)
    } else {
        let corpo = format!(
            "{{\"contents\":[{{\"parts\":[{{\"text\":{}}},{{\"inline_data\":{{\"mime_type\":\"audio/wav\",\"data\":\"{}\"}}}}]}}],\"generationConfig\":{{\"temperature\":0}}}}",
            siri::jstr(&format!(
                "Transcribe this speech exactly as spoken. The speaker most likely talks in {} (the language of their computer) to a voice assistant called \"{}\"; keep the language that was really spoken. Reply with only the transcription and nothing else. If there is no speech, reply with an empty text.",
                comum::idioma::locale(),
                shell::setting("ilha_ia_nome", "Jarvis")
            )),
            base64(&wav)
        );
        siri::http(pv, "POST", "/v1beta/models/gemini-flash-lite-latest:generateContent", &siri::cabecalhos(pv, &chave), corpo.as_bytes(), 30000)
    };
    drop(chave);
    if r.status != 200 {
        let e = siri::erro_do_servico(&r.corpo).chars().take(160).collect::<String>();
        log!("voz: transcrição no {} falhou ({})", pv.nome, if r.status == 0 { "sem conexão".to_string() } else { format!("HTTP {} {e}", r.status) });
        return Err(if r.status == 0 { tr("Sem conexão para entender a fala.") } else { format!("{} {}", tr("O serviço não transcreveu o áudio:"), e.chars().take(120).collect::<String>()) });
    }
    let de = if p == 3 { 0 } else { r.corpo.find("\"candidates\"").unwrap_or(0) };
    let t = siri::jle(&r.corpo, "text", de).map(|x| x.0).unwrap_or_default().trim().to_string();
    log!("voz: {} transcreveu {} letras em {} ms", pv.nome, t.chars().count(), agora() - t0);
    Ok(t)
}

pub fn ouvir(to: HWND, msg: u32) {
    para_ditado();
    let gen = GEN.fetch_add(1, Ordering::SeqCst) + 1;
    ATIVA.store(true, Ordering::SeqCst);
    PAL_GEN.fetch_add(1, Ordering::SeqCst); // a palavra de ativação larga o microfone antes; volta no fim
    let to = to.0 as isize;
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        for _ in 0..40 {
            if !PAL_ATIVA.load(Ordering::SeqCst) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50)); // até 2 s para a escuta da palavra fechar
        }
        // 02/12/2026: a cadeia grátis (Whisper local -> Groq; OpenAI/Gemini só quando escolhidos), em voz_ouvir.rs
        let cad = cadeia();
        if !cad.is_empty() {
            // a gravação própria e a transcrição; o Whisper já abre enquanto a pessoa fala
            whisper_prepara();
            log!("voz: ouvindo (gravação; transcrição: {})", cad.iter().map(|f| f.nome()).collect::<Vec<_>>().join(" -> "));
            match grava(gen) {
                Err(()) => manda(to, msg, gen, Tipo::Erro, tr("Não deu para ouvir agora. Confira se há um microfone ligado.")),
                Ok(pcm) if pcm.is_empty() => manda(to, msg, gen, Tipo::Final, String::new()),
                Ok(pcm) => {
                    manda(to, msg, gen, Tipo::Parcial, tr("Entendendo…"));
                    match transcreve_cadeia(&pcm, &cad) {
                        Ok(t) => manda(to, msg, gen, Tipo::Final, t),
                        Err(e) => manda(to, msg, gen, Tipo::Erro, e),
                    }
                }
            }
            if gen == GEN.load(Ordering::SeqCst) {
                ATIVA.store(false, Ordering::SeqCst);
                retoma_palavra();
            }
            return;
        }
        let tag = idioma_de_fala();
        let mut res = escuta(to, msg, gen, &tag);
        // Discord (kuronamii): o idioma do WacOS sem o pacote de fala certo no Windows dava "Não deu para ouvir";
        // tenta de novo no idioma de fala do próprio Windows antes de mostrar o erro
        if let Err(e) = &res {
            let hr = e.code().0 as u32;
            if !tag.is_empty() && ![0x8007_04C7, 0x8004_5509, 0x8007_0005].contains(&hr) && gen == GEN.load(Ordering::SeqCst) {
                log!("voz: erro 0x{hr:08X} em {tag}; tentando no idioma de fala do Windows");
                res = escuta(to, msg, gen, "");
            }
        }
        if let Err(e) = res {
            let hr = e.code().0 as u32;
            // 0x800704C7: cancelada pela pessoa (clicou no microfone de novo, fechou o painel)
            if hr != 0x8007_04C7 {
                log!("voz: erro 0x{hr:08X} {}", e.message());
                if hr == 0x8004_5509 {
                    // o reconhecimento online está desligado: abre a página do Windows onde se liga (Privacidade > Fala)
                    if gen == GEN.load(Ordering::SeqCst) {
                        shell::abrir(Some("open"), "ms-settings:privacy-speech", "", "", SW_SHOWNORMAL);
                    }
                    manda(to, msg, gen, Tipo::Privacidade, tr("Para ditar, ligue o \"Reconhecimento de fala online\" em Configurações do Windows > Privacidade > Fala."));
                } else if hr == 0x8007_0005 {
                    manda(to, msg, gen, Tipo::Erro, tr("O Windows não deixou usar o microfone. Libere em Configurações > Privacidade > Microfone."));
                } else {
                    manda(to, msg, gen, Tipo::Erro, tr("Não deu para ouvir agora. Confira se há um microfone ligado."));
                }
            }
        }
        {
            let mut g = OP.lock().unwrap();
            if gen == GEN.load(Ordering::SeqCst) {
                *g = None;
                ATIVA.store(false, Ordering::SeqCst);
            }
        }
        if gen == GEN.load(Ordering::SeqCst) {
            retoma_palavra();
        }
    });
}

// ---------------------------------------------------------------- fala (a resposta da IA da Ilha em voz alta)
// Motor "windows": as vozes do próprio Windows (Windows.Media.SpeechSynthesis), no PC, sem internet e sem custo; o texto
// vira um WAV na memória e toca pelo PlaySound. Motores "gemini" e "openai" (pedido de 01/12/2026: "voz mais realista, em
// tempo real"): um pedido só, com a chave já colada para a Siri, lido aos pedaços (Gemini por SSE, OpenAI pelo corpo em
// partes); o PCM (16 bits, 24 kHz, mono) vai para o waveOut assim que chega. Falhou antes de tocar: a voz do Windows lê.
static FALA_MX: Mutex<Vec<u8>> = Mutex::new(Vec::new()); // o som tocando agora (o PlaySound lê daqui até acabar)
static FALA_FIM: AtomicU64 = AtomicU64::new(0); // quando termina (GetTickCount64); 0 = calada
static FALA_GEN: AtomicI32 = AtomicI32::new(0);
/// o waveOut das vozes da nuvem: o aparelho, os buffers na fila e quando a fila termina de tocar
struct Wo {
    h: isize,
    /// a taxa do aparelho aberto (nuvem 24 kHz; Piper 22,05 kHz)
    taxa: u32,
    bufs: Vec<(Box<WAVEHDR>, Vec<u8>)>,
    fim: u64,
}
unsafe impl Send for Wo {}
static WO: Mutex<Wo> = Mutex::new(Wo { h: 0, taxa: 24000, bufs: Vec::new(), fim: 0 });

fn agora() -> u64 {
    unsafe { GetTickCount64() }
}
pub fn falando() -> bool {
    agora() < FALA_FIM.load(Ordering::SeqCst) || FLUXO_ABERTO.load(Ordering::SeqCst)
}
fn wo_fecha(w: &mut Wo) {
    if w.h == 0 {
        return;
    }
    let h = HWAVEOUT(w.h as *mut _);
    unsafe {
        let _ = waveOutReset(h);
        for (hdr, _) in w.bufs.iter_mut() {
            let _ = waveOutUnprepareHeader(h, &mut **hdr, std::mem::size_of::<WAVEHDR>() as u32);
        }
        w.bufs.clear();
        let _ = waveOutClose(h);
    }
    w.h = 0;
}
fn wo_toca(pcm: &[u8], gen: i32) -> bool {
    wo_toca_taxa(pcm, gen, 24000)
}
fn wo_toca_taxa(pcm: &[u8], gen: i32, taxa: u32) -> bool {
    let mut w = WO.lock().unwrap();
    if gen != FALA_GEN.load(Ordering::SeqCst) || pcm.len() < 2 {
        return false;
    }
    if w.h != 0 && w.taxa != taxa {
        wo_fecha(&mut w);
    }
    unsafe {
        if w.h == 0 {
            let f = WAVEFORMATEX { wFormatTag: WAVE_FORMAT_PCM as u16, nChannels: 1, nSamplesPerSec: taxa, nAvgBytesPerSec: taxa * 2, nBlockAlign: 2, wBitsPerSample: 16, cbSize: 0 };
            w.taxa = taxa;
            let mut h = HWAVEOUT::default();
            if waveOutOpen(Some(&mut h), WAVE_MAPPER, &f, 0, 0, CALLBACK_NULL) != MMSYSERR_NOERROR {
                return false;
            }
            w.h = h.0 as isize;
            w.fim = 0;
        }
        let h = HWAVEOUT(w.h as *mut _);
        let mut dados = pcm[..pcm.len() & !1].to_vec();
        escala_pcm(&mut dados, volume_voz());
        let mut hdr = Box::new(WAVEHDR { lpData: PSTR(dados.as_mut_ptr()), dwBufferLength: dados.len() as u32, ..Default::default() });
        let tam = std::mem::size_of::<WAVEHDR>() as u32;
        if waveOutPrepareHeader(h, &mut *hdr, tam) != MMSYSERR_NOERROR || waveOutWrite(h, &mut *hdr, tam) != MMSYSERR_NOERROR {
            return false;
        }
        let ms = dados.len() as u64 * 1000 / (taxa as u64 * 2);
        w.bufs.push((hdr, dados)); // o Vec não muda de lugar ao entrar na lista: o ponteiro do cabeçalho continua valendo
        w.fim = w.fim.max(agora()) + ms;
    }
    true
}
include!("voz_azure.rs");
include!("voz_ouvir.rs");
include!("voz_fish_eleven.rs");
/// o volume da voz do assistente (Ajustes da Ilha, ilha_ia_volume 0..100)
pub fn volume_voz() -> f32 {
    shell::setting("ilha_ia_volume", "100").parse::<f32>().unwrap_or(100.0).clamp(0.0, 100.0) / 100.0
}
/// multiplica amostras de 16 bits por k (o volume)
pub fn escala_pcm(d: &mut [u8], k: f32) {
    if (k - 1.0).abs() < 0.001 {
        return;
    }
    for c in d.chunks_exact_mut(2) {
        let v = (i16::from_le_bytes([c[0], c[1]]) as f32 * k).round().clamp(-32768.0, 32767.0) as i16;
        c.copy_from_slice(&v.to_le_bytes());
    }
}
pub fn calar() {
    FALA_GEN.fetch_add(1, Ordering::SeqCst);
    // o fluxo de frases também acaba
    *FLUXO.lock().unwrap() = None;
    FLUXO_ABERTO.store(false, Ordering::SeqCst);
    let _g = FALA_MX.lock().unwrap();
    if FALA_FIM.load(Ordering::SeqCst) != 0 {
        unsafe {
            let _ = PlaySoundW(PCWSTR::null(), None, SND_FLAGS(0));
        }
    }
    wo_fecha(&mut WO.lock().unwrap());
    FALA_FIM.store(0, Ordering::SeqCst);
}
fn sintetiza(texto: &str, nome_voz: &str) -> Result<(Vec<u8>, String)> {
    let s = SpeechSynthesizer::new()?;
    // automática: a voz padrão do Windows (a resposta vem na língua que a pessoa falou, não na da interface);
    // escolhida no Ajustes: a de mesmo nome
    if !nome_voz.is_empty() {
        for v in SpeechSynthesizer::AllVoices()? {
            if v.DisplayName()?.to_string() == nome_voz {
                s.SetVoice(&v)?;
                break;
            }
        }
    }
    let st = s.SynthesizeTextToStreamAsync(&HSTRING::from(texto))?.get()?;
    let n = st.Size()?;
    if !(64..=(64u64 << 20)).contains(&n) {
        return Err(Error::from(E_FAIL));
    }
    let rd = DataReader::CreateDataReader(&st.GetInputStreamAt(0)?)?;
    rd.LoadAsync(n as u32)?.get()?;
    let mut b = vec![0u8; n as usize];
    rd.ReadBytes(&mut b)?;
    Ok((b, s.Voice()?.DisplayName()?.to_string()))
}
fn fala_windows(texto: &str, nome_voz: &str, gen: i32) {
    match sintetiza(texto, nome_voz) {
        Ok((mut b, voz)) => {
            // a duração pelo cabeçalho do WAV: bytes por segundo (offset 28) e o tamanho do bloco "data"
            let rd32 = |b: &[u8], i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
            let por_seg = rd32(&b, 28);
            let mut dados = b.len() as u32 - 44;
            let mut i = 12usize;
            while i + 8 <= b.len() {
                let tam = rd32(&b, i + 4);
                if &b[i..i + 4] == b"data" {
                    dados = tam;
                    break;
                }
                i += 8 + tam as usize + (tam & 1) as usize;
            }
            let ms = if por_seg > 0 { dados as u64 * 1000 / por_seg as u64 } else { 0 };
            if i + 8 <= b.len() && rd32(&b, 32) >> 16 == 16 {
                let fim = (i + 8 + dados as usize).min(b.len());
                escala_pcm(&mut b[i + 8..fim], volume_voz()); // o volume da voz (16 bits)
            }
            let mut g = FALA_MX.lock().unwrap();
            if gen != FALA_GEN.load(Ordering::SeqCst) {
                return; // calada (ou outra fala) enquanto preparava
            }
            unsafe {
                let _ = PlaySoundW(PCWSTR::null(), None, SND_FLAGS(0));
            }
            std::mem::swap(&mut *g, &mut b);
            let ok = unsafe { PlaySoundW(PCWSTR(g.as_ptr() as *const u16), None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT).as_bool() };
            FALA_FIM.store(if ok { agora() + ms + 150 } else { 0 }, Ordering::SeqCst);
            log!("voz: falando {ms} ms ({voz})");
        }
        Err(e) => {
            log!("voz: não falou (0x{:08X} {})", e.code().0 as u32, e.message());
            if gen == FALA_GEN.load(Ordering::SeqCst) {
                FALA_FIM.store(0, Ordering::SeqCst);
            }
        }
    }
}
fn de_base64(t: &str) -> Vec<u8> {
    let mut o = Vec::with_capacity(t.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in t.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => continue,
        } as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            o.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    o
}
/// o pedido com a resposta lida aos pedaços: `cada(pedaço)` assim que chega. Devolve o status (0 = sem conexão)
fn http_aos_pedacos(pv: &siri::Provedor, caminho: &str, cab: &str, corpo: &[u8], cada: &mut dyn FnMut(&[u8]) -> bool, erro_corpo: &mut Vec<u8>) -> u32 {
    http_aos_pedacos_em(pv.host, pv.porta, caminho, cab, corpo, cada, erro_corpo)
}
fn http_aos_pedacos_em(host: &str, porta: u16, caminho: &str, cab: &str, corpo: &[u8], cada: &mut dyn FnMut(&[u8]) -> bool, erro_corpo: &mut Vec<u8>) -> u32 {
    use comum::windows::Win32::Networking::WinHttp::*;
    let mut status = 0u32;
    unsafe {
        let s = WinHttpOpen(w!("WacOS-Voz/1.0"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0);
        let hz = wz(host);
        let c = if s.is_null() { std::ptr::null_mut() } else { WinHttpConnect(s, pc(&hz), porta, 0) };
        let cz = wz(caminho);
        let q = if c.is_null() { std::ptr::null_mut() } else { WinHttpOpenRequest(c, w!("POST"), pc(&cz), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE) };
        if !s.is_null() {
            let _ = WinHttpSetTimeouts(s, 10000, 10000, 15000, 45000);
        }
        let cabw: Vec<u16> = cab.encode_utf16().collect();
        let ok = !q.is_null()
            && WinHttpSendRequest(q, Some(&cabw), Some(corpo.as_ptr() as *const std::ffi::c_void), corpo.len() as u32, corpo.len() as u32, 0).is_ok()
            && WinHttpReceiveResponse(q, std::ptr::null_mut()).is_ok();
        if ok {
            let mut sz = 4u32;
            let _ = WinHttpQueryHeaders(q, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut status as *mut _ as *mut std::ffi::c_void), &mut sz, std::ptr::null_mut());
            let mut b = vec![0u8; 64 * 1024];
            loop {
                let mut n = 0u32;
                if WinHttpQueryDataAvailable(q, &mut n).is_err() || n == 0 {
                    break;
                }
                let mut lido = 0u32;
                if WinHttpReadData(q, b.as_mut_ptr() as *mut std::ffi::c_void, n.min(b.len() as u32), &mut lido).is_err() || lido == 0 {
                    break;
                }
                let pedaco = &b[..lido as usize];
                if status != 200 {
                    if erro_corpo.len() < 65536 {
                        erro_corpo.extend_from_slice(pedaco);
                    }
                    continue;
                }
                if !cada(pedaco) {
                    break; // calada no meio: para de ler
                }
            }
        }
        for h in [q, c, s] {
            if !h.is_null() {
                let _ = WinHttpCloseHandle(h);
            }
        }
    }
    status
}
/// o modelo de voz do Gemini desta conta (da lista do serviço: o "flash lite" de voz mais novo; 01/12/2026: começou a falar
/// em 0,6 s, o flash em 1,8 s); guardado até reiniciar. ilha_ia_gemini_modelo escolhe um à mão
/// (01/12/2026: devolve a lista inteira, o preferido primeiro; cada modelo tem a sua cota no plano grátis, e com um sem
/// cota (HTTP 429) a voz tenta o próximo antes de cair na voz local)
fn modelos_tts_gemini(pv: &siri::Provedor, cab: &str) -> Vec<String> {
    let mao = shell::setting("ilha_ia_gemini_modelo", "");
    static ACHADO: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let mut a = ACHADO.lock().unwrap();
    if a.is_empty() {
        *a = lista_tts_gemini(pv, cab);
    }
    let mut v = a.clone();
    if !mao.is_empty() {
        v.retain(|m| *m != mao);
        v.insert(0, mao);
    }
    v
}
fn lista_tts_gemini(pv: &siri::Provedor, cab: &str) -> Vec<String> {
    let r = siri::http(pv, "GET", pv.caminho_modelos, cab, b"", 20000);
    let mut v = Vec::new();
    let mut at = 0;
    while let Some((n, fim)) = siri::jle(&r.corpo, "name", at) {
        at = fim + 1;
        if let Some(m) = n.strip_prefix("models/") {
            if m.contains("tts") {
                v.push(m.to_string());
            }
        }
    }
    // o "flash lite" primeiro (começa a falar mais rápido), o "pro" por último (a cota grátis dele é a menor)
    let peso = |m: &str| (if m.contains("pro") { 4 } else { 0 }) + (if m.contains("preview") { 2 } else { 0 }) + (if m.contains("lite") { 0 } else { 1 });
    v.sort_by(|a, b| peso(a).cmp(&peso(b)).then(b.cmp(a)));
    if v.is_empty() {
        v.push("gemini-2.5-flash-preview-tts".into());
    }
    log!("voz: modelos de voz do Gemini: {}", v.join(", "));
    v
}
/// os modelos do Gemini sem cota agora e até quando (o "retryDelay" do erro 429, ou 60 s)
static SEM_COTA: Mutex<Vec<(String, u64)>> = Mutex::new(Vec::new());
/// a fala que passou do prazo (a nuvem larga) e a que já começou a tocar (o prazo não vale mais)
static DESISTE: AtomicI32 = AtomicI32::new(0);
static COMECOU: AtomicI32 = AtomicI32::new(0);
/// os modelos sem cota sobrevivem ao reinício (%APPDATA%\Shell\voz-sem-cota.txt, "modelo	segundos-unix"): senão cada
/// Shell novo gastava um 429 por modelo antes de achar um que fala
fn sem_cota_arq() -> String {
    crate::menubar::known_folder(&comum::windows::Win32::UI::Shell::FOLDERID_RoamingAppData) + "\\Shell\\voz-sem-cota.txt"
}
fn unix_s() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}
fn sem_cota_le() {
    static LIDO: AtomicBool = AtomicBool::new(false);
    if LIDO.swap(true, Ordering::SeqCst) {
        return;
    }
    let (agora_u, agora_t) = (unix_s(), agora());
    let mut g = SEM_COTA.lock().unwrap();
    for l in std::fs::read_to_string(sem_cota_arq()).unwrap_or_default().lines() {
        if let Some((m, s)) = l.split_once('\t') {
            if let Ok(ate) = s.trim().parse::<u64>() {
                if ate > agora_u {
                    g.push((m.to_string(), agora_t + (ate - agora_u) * 1000));
                }
            }
        }
    }
}
fn sem_cota_grava() {
    let (agora_u, agora_t) = (unix_s(), agora());
    let t: String = SEM_COTA.lock().unwrap().iter().filter(|x| x.1 > agora_t).map(|(m, ate)| format!("{m}\t{}\n", agora_u + (ate - agora_t) / 1000)).collect();
    let _ = std::fs::write(sem_cota_arq(), t);
}
/// o tempo que o 429 pede para esperar ("retryDelay": "12s")
fn espera_do_429(corpo: &str) -> Option<u64> {
    let i = corpo.find("retryDelay")?;
    let r = &corpo[i + 10..];
    let n: String = r.chars().skip_while(|c| !c.is_ascii_digit()).take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    n.parse::<f64>().ok().map(|s| (s * 1000.0) as u64)
}
/// a voz realista. No Gemini, um 429 (cota) não troca a voz de vez (01/12/2026: "a voz do Jarvis não fixa"): tenta os
/// outros modelos de voz do Gemini e, se a espera pedida for curta (até 6 s), espera e tenta de novo; só então cai nas
/// outras vozes desta resposta, e a próxima resposta tenta o Gemini outra vez. true = falou
fn fala_nuvem(texto: &str, motor: &str, nome_voz: &str, gen: i32) -> bool {
    if motor == "azure" {
        return fala_azure(texto, nome_voz, gen);
    }
    if motor == "fish" {
        return fala_fish(texto, nome_voz, gen);
    }
    if motor == "eleven" {
        return fala_eleven(texto, nome_voz, gen);
    }
    if motor != "gemini" {
        return fala_nuvem_um(texto, motor, nome_voz, gen, "").unwrap_or(false);
    }
    let pv = &siri::PROVEDORES[1];
    let chave = siri::le_chave(1);
    if chave.is_empty() {
        log!("voz: gemini sem a chave do {}; outra voz", pv.nome);
        return false;
    }
    sem_cota_le();
    let modelos = modelos_tts_gemini(pv, &siri::cabecalhos(pv, &chave));
    drop(chave);
    let mut motivo = String::new();
    for rodada in 0..2 {
        let mut menor = u64::MAX;
        for m in &modelos {
            let ate = SEM_COTA.lock().unwrap().iter().find(|x| x.0 == *m).map(|x| x.1).unwrap_or(0);
            if ate > agora() {
                menor = menor.min(ate - agora());
                continue;
            }
            match fala_nuvem_um(texto, motor, nome_voz, gen, m) {
                Ok(b) => {
                    SEM_COTA.lock().unwrap().retain(|x| x.0 != *m);
                    return b;
                }
                Err((429, corpo)) => {
                    let d = espera_do_429(&corpo).unwrap_or(60_000).clamp(1000, 24 * 3600 * 1000);
                    {
                        let mut g = SEM_COTA.lock().unwrap();
                        g.retain(|x| x.0 != *m);
                        g.push((m.clone(), agora() + d));
                    }
                    sem_cota_grava();
                    menor = menor.min(d);
                    motivo = format!("sem cota no {m} (espera {} s)", d / 1000);
                    log!("voz: gemini {motivo}; tenta outro modelo");
                }
                Err((st, corpo)) => {
                    motivo = format!("HTTP {st} {}", corpo.chars().take(120).collect::<String>());
                    log!("voz: gemini {m} não falou ({motivo})");
                    if st == 0 {
                        break; // sem conexão: os outros modelos também não
                    }
                }
            }
            if gen != FALA_GEN.load(Ordering::SeqCst) {
                return true;
            }
        }
        if DESISTE.load(Ordering::SeqCst) == gen {
            return false; // passou do prazo: a voz local já fala
        }
        if rodada == 0 && menor <= 6000 {
            log!("voz: gemini pede {menor} ms; espera e tenta de novo");
            std::thread::sleep(std::time::Duration::from_millis(menor + 150));
            if gen != FALA_GEN.load(Ordering::SeqCst) {
                return true;
            }
            continue;
        }
        break;
    }
    if motivo.is_empty() {
        // nenhum pedido feito: todos os modelos de voz estão sem cota (guardados) até a hora que o Google disse
        let ate = SEM_COTA.lock().unwrap().iter().map(|x| x.1).min().unwrap_or(0).saturating_sub(agora()) / 60000;
        motivo = format!("todos os modelos de voz sem cota; o primeiro volta em ~{} h {} min", ate / 60, ate % 60);
    }
    log!("voz: gemini não falou nesta resposta ({motivo}); tenta de novo na próxima");
    nao_falou("gemini", &motivo);
    false
}
/// um pedido de voz (Gemini no `modelo` dado, ou OpenAI). Ok(true) = falou; Err((status, erro)) = não falou
fn fala_nuvem_um(texto: &str, motor: &str, nome_voz: &str, gen: i32, modelo: &str) -> std::result::Result<bool, (u32, String)> {
    let gemini = motor == "gemini";
    let p = if gemini { 1 } else { 3 }; // os índices de PROVEDORES: Google Gemini e OpenAI
    let pv = &siri::PROVEDORES[p];
    let chave = siri::le_chave(p);
    if chave.is_empty() {
        log!("voz: {motor} sem a chave do {} (cole a chave em Ajustes > Apple Intelligence e Siri)", pv.nome);
        return Err((0, "sem chave".into()));
    }
    let cab = siri::cabecalhos(pv, &chave);
    drop(chave);
    let t0 = agora();
    let mut pend: Vec<u8> = Vec::new();
    let mut sse = String::new();
    let mut tocou = false;
    let mut parar = false;
    // o primeiro pedaço sai com 0,15 s (começar logo); os outros com 0,4 s (menos buffers no waveOut)
    let solta = |pend: &mut Vec<u8>, fim: bool, tocou: &mut bool, parar: &mut bool| {
        let min = if *tocou { 19200 } else { 7200 };
        if pend.len() < 2 || (!fim && pend.len() < min) {
            return;
        }
        let n = pend.len() & !1;
        // o prazo passou e a voz local já fala: esta não toca mais
        if DESISTE.load(Ordering::SeqCst) == gen || !wo_toca(&pend[..n], gen) {
            *parar = true;
            return;
        }
        if !*tocou {
            COMECOU.store(gen, Ordering::SeqCst);
            log!("voz: {motor} começou a falar em {} ms", agora() - t0);
        }
        *tocou = true;
        pend.drain(..n);
        let fim_wo = WO.lock().unwrap().fim;
        FALA_FIM.store(fim_wo.max(agora() + 30000), Ordering::SeqCst); // ainda vem mais
    };
    let voz = |padrao: &str| if nome_voz.is_empty() { padrao.to_string() } else { nome_voz.to_string() };
    let mut erro_corpo = Vec::new();
    let st = if gemini {
        let caminho = format!("/v1beta/models/{modelo}:streamGenerateContent?alt=sse");
        let body = format!(
            "{{\"contents\":[{{\"parts\":[{{\"text\":{}}}]}}],\"generationConfig\":{{\"responseModalities\":[\"AUDIO\"],\"speechConfig\":{{\"voiceConfig\":{{\"prebuiltVoiceConfig\":{{\"voiceName\":{}}}}}}}}}}}",
            siri::jstr(texto),
            siri::jstr(&voz("Kore"))
        );
        http_aos_pedacos(pv, &caminho, &cab, body.as_bytes(), &mut |d: &[u8]| {
            sse.push_str(&String::from_utf8_lossy(d));
            loop {
                let (e, pulo) = match (sse.find("\r\n\r\n"), sse.find("\n\n")) {
                    (Some(a), Some(b)) if a <= b => (a, 4),
                    (_, Some(b)) => (b, 2),
                    (Some(a), None) => (a, 4),
                    (None, None) => break,
                };
                let ev: String = sse.drain(..e + pulo).collect();
                let mut at = 0;
                while let Some(i) = ev[at..].find("\"inlineData\"") {
                    match siri::jle(&ev, "data", at + i) {
                        Some((b64, fim)) => {
                            pend.extend(de_base64(&b64));
                            at = fim + 1;
                        }
                        None => break,
                    }
                }
                solta(&mut pend, false, &mut tocou, &mut parar);
            }
            !parar && gen == FALA_GEN.load(Ordering::SeqCst) && DESISTE.load(Ordering::SeqCst) != gen
        }, &mut erro_corpo)
    } else {
        let body = format!(
            "{{\"model\":\"gpt-4o-mini-tts\",\"voice\":{},\"input\":{},\"response_format\":\"pcm\",\"instructions\":\"Speak naturally and warmly, at a lively conversational pace, like a helpful voice assistant.\"}}",
            siri::jstr(&voz("marin")),
            siri::jstr(texto)
        );
        http_aos_pedacos(pv, "/v1/audio/speech", &cab, body.as_bytes(), &mut |d: &[u8]| {
            pend.extend_from_slice(d);
            solta(&mut pend, false, &mut tocou, &mut parar);
            !parar && gen == FALA_GEN.load(Ordering::SeqCst) && DESISTE.load(Ordering::SeqCst) != gen
        }, &mut erro_corpo)
    };
    drop(cab);
    if gen != FALA_GEN.load(Ordering::SeqCst) {
        return Ok(true);
    }
    solta(&mut pend, true, &mut tocou, &mut parar);
    if !tocou {
        let bruto = String::from_utf8_lossy(&erro_corpo).to_string();
        if !gemini {
            let e = if st == 0 { "sem conexão".to_string() } else { format!("HTTP {st} {}", siri::erro_do_servico(&bruto).chars().take(160).collect::<String>()) };
            log!("voz: {motor} não falou ({e}); outra voz");
        }
        // o 429 leva o corpo inteiro (o retryDelay); os outros, a mensagem do serviço
        return Err((st, if st == 429 { bruto } else { siri::erro_do_servico(&bruto) }));
    }
    FALA_FIM.store(WO.lock().unwrap().fim + 250, Ordering::SeqCst);
    log!("voz: {motor} ({}) terminou de receber em {} ms", if modelo.is_empty() { "-" } else { modelo }, agora() - t0);
    Ok(true)
}
/// as vozes novas do Piper (feitas para o piper1) trazem no phoneme_id_map fonemas de mais de um caractere ("aɪ"), que o
/// piper.exe de 2023 recusa ("is not a single codepoint") e sai sem falar. A cópia <voz>.piper.json fica sem essas entradas
/// (o espeak dele nunca produz esses fonemas mesmo) e é a que vai no --config
fn config_limpa(modelo: &std::path::Path) -> std::path::PathBuf {
    let orig = std::path::PathBuf::from(format!("{}.json", modelo.display()));
    let limpa = modelo.with_extension("piper.json");
    let quando = |p: &std::path::Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    if let (Some(b), Some(a)) = (quando(&limpa), quando(&orig)) {
        if b >= a {
            return limpa;
        }
    }
    let Ok(j) = std::fs::read(&orig) else { return orig };
    let achar = |de: usize, pred: &dyn Fn(u8) -> bool| j[de.min(j.len())..].iter().position(|&c| pred(c)).map(|x| x + de);
    let Some(m) = j.windows(16).position(|w| w == b"\"phoneme_id_map\"") else { return orig };
    let Some(abre) = achar(m, &|c| c == b'{') else { return orig };
    let mut o: Vec<u8> = j[..=abre].to_vec();
    let (mut i, mut primeiro, mut tirados) = (abre + 1, true, 0);
    loop {
        let Some(q) = achar(i, &|c| c == b'"' || c == b'}') else { return orig };
        if j[q] == b'}' {
            o.extend_from_slice(&j[q..]);
            break;
        }
        // a chave: conta os caracteres (\uXXXX e \x contam um; UTF-8 conta um por letra)
        let (mut k, mut cps) = (q + 1, 0);
        while k < j.len() && j[k] != b'"' {
            k += if j[k] == b'\\' {
                if j.get(k + 1) == Some(&b'u') { 6 } else { 2 }
            } else if j[k] < 0x80 {
                1
            } else if j[k] < 0xE0 {
                2
            } else if j[k] < 0xF0 {
                3
            } else {
                4
            };
            cps += 1;
        }
        let Some(fim) = achar(k, &|c| c == b']') else { return orig };
        if cps == 1 {
            if !primeiro {
                o.push(b',');
            }
            o.extend_from_slice(&j[q..=fim]);
            primeiro = false;
        } else {
            tirados += 1;
        }
        i = fim + 1;
    }
    if std::fs::write(&limpa, &o).is_err() {
        return orig;
    }
    log!("voz: configuração do Piper limpa ({tirados} fonemas de vários caracteres tirados)");
    limpa
}
/// o Piper aberto e reaproveitado (02/12/2026, pedido: "carregue o modelo num processo reutilizável"): o piper.exe com
/// --output_dir lê uma frase por linha e devolve, pela saída, o caminho do WAV pronto. Abrir o Piper e carregar o modelo
/// leva ~0,7 s; com ele aberto, uma frase de 4,5 s sai em ~0,26 s. Um por vez (a voz em uso); trocar de voz abre o novo
/// antes de fechar o velho. Fica num Job Object que fecha o piper.exe junto com o Shell.
struct PiperW {
    modelo: String,
    ch: std::process::Child,
    entrada: std::process::ChildStdin,
    rx: std::sync::mpsc::Receiver<String>,
    pend: usize, // frases mandadas e ainda sem resposta (de uma fala interrompida)
}
static PIPER_W: Mutex<Option<PiperW>> = Mutex::new(None);
static PIPER_JOB: Mutex<isize> = Mutex::new(0);
fn piper_abre(exe: &std::path::Path, modelo: &std::path::Path, dir: &std::path::Path) -> Option<PiperW> {
    use std::io::BufRead;
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::CommandExt;
    let _ = std::fs::create_dir_all(dir);
    let mut ch = std::process::Command::new(exe)
        .args(["--model", &modelo.to_string_lossy(), "--config", &config_limpa(modelo).to_string_lossy(), "--output_dir", &dir.to_string_lossy(), "--quiet"])
        .current_dir(exe.parent()?)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .creation_flags(0x0800_0000)
        .spawn()
        .ok()?;
    unsafe {
        use comum::windows::Win32::System::JobObjects::*;
        let mut j = PIPER_JOB.lock().unwrap();
        if *j == 0 {
            if let Ok(h) = CreateJobObjectW(None, PCWSTR::null()) {
                let mut li = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
                li.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let _ = SetInformationJobObject(h, JobObjectExtendedLimitInformation, &li as *const _ as *const std::ffi::c_void, std::mem::size_of_val(&li) as u32);
                *j = h.0 as isize;
            }
        }
        if *j != 0 {
            let _ = AssignProcessToJobObject(HANDLE(*j as *mut std::ffi::c_void), HANDLE(ch.as_raw_handle()));
        }
    }
    let entrada = ch.stdin.take()?;
    let saida = ch.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for l in std::io::BufReader::new(saida).lines() {
            let Ok(l) = l else { break };
            let l = l.trim().to_string();
            if !l.is_empty() && tx.send(l).is_err() {
                break;
            }
        }
    });
    Some(PiperW { modelo: modelo.to_string_lossy().into_owned(), ch, entrada, rx, pend: 0 })
}
/// o texto em frases (a primeira sai logo; as curtas vão juntas)
fn frases(t: &str) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    let mut cur = String::new();
    let cs: Vec<char> = t.chars().collect();
    for (i, &c) in cs.iter().enumerate() {
        if c == '\n' || c == '\r' {
            cur.push(' ');
        } else {
            cur.push(c);
        }
        let fim = matches!(c, '.' | '!' | '?' | '…' | ';' | '\n') && cs.get(i + 1).map_or(true, |n| n.is_whitespace());
        if (fim && cur.trim().chars().count() >= 40) || (cur.chars().count() > 280 && c == ',') {
            v.push(cur.trim().to_string());
            cur.clear();
        }
    }
    if !cur.trim().is_empty() {
        v.push(cur.trim().to_string());
    }
    v.retain(|x| x.chars().any(|c| c.is_alphanumeric()));
    v
}
/// o PCM e a taxa de um WAV
fn wav_pcm(b: &[u8]) -> Option<(&[u8], u32)> {
    let f = b.windows(4).position(|w| w == b"fmt ")?;
    let taxa = u32::from_le_bytes(b.get(f + 12..f + 16)?.try_into().ok()?);
    let d = b.windows(4).position(|w| w == b"data")?;
    Some((b.get(d + 8..)?, taxa.clamp(8000, 48000)))
}
/// fala pelo Piper aberto; None = o processo não serviu (aí abre um por fala, como antes)
fn fala_piper_aberto(texto: &str, exe: &std::path::Path, modelo: &std::path::Path, gen: i32, t0: u64) -> Option<bool> {
    use std::io::Write;
    use std::sync::mpsc::RecvTimeoutError;
    let dir = std::env::temp_dir().join("WacOS-piper");
    let mut g = PIPER_W.lock().unwrap();
    let vivo = |w: &mut PiperW| w.ch.try_wait().map(|x| x.is_none()).unwrap_or(false);
    let serve = g.as_mut().is_some_and(|w| w.modelo == modelo.to_string_lossy() && vivo(w));
    if !serve {
        // a voz nova abre antes de a velha fechar
        let novo = piper_abre(exe, modelo, &dir)?;
        if let Some(mut velho) = g.replace(novo) {
            let _ = velho.ch.kill();
            let _ = velho.ch.wait();
        }
        log!("voz: Piper aberto para {}", modelo.file_stem().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default());
    }
    let w = g.as_mut()?;
    // as respostas de uma fala interrompida ainda chegando: descarta
    while w.pend > 0 {
        match w.rx.recv_timeout(std::time::Duration::from_secs(8)) {
            Ok(p) => {
                let _ = std::fs::remove_file(p);
                w.pend -= 1;
            }
            Err(_) => {
                let _ = w.ch.kill();
                *g = None;
                return None;
            }
        }
    }
    let mut tocou = false;
    for (k, f) in frases(texto).iter().enumerate() {
        if gen != FALA_GEN.load(Ordering::SeqCst) {
            break;
        }
        if w.entrada.write_all(format!("{f}\n").as_bytes()).and_then(|_| w.entrada.flush()).is_err() {
            *g = None;
            return if tocou { Some(true) } else { None };
        }
        w.pend += 1;
        let ini = agora();
        let caminho = loop {
            match w.rx.recv_timeout(std::time::Duration::from_millis(50)) {
                Ok(p) => {
                    w.pend -= 1;
                    break Some(p);
                }
                Err(RecvTimeoutError::Timeout) if gen == FALA_GEN.load(Ordering::SeqCst) && agora() - ini < 30000 => continue,
                Err(RecvTimeoutError::Timeout) if gen != FALA_GEN.load(Ordering::SeqCst) => break None, // a resposta fica pendente
                _ => {
                    let _ = w.ch.kill();
                    *g = None;
                    return if tocou { Some(true) } else { None };
                }
            }
        };
        let Some(caminho) = caminho else { break };
        let b = std::fs::read(&caminho).unwrap_or_default();
        let _ = std::fs::remove_file(&caminho);
        let Some((pcm, taxa)) = wav_pcm(&b) else { continue };
        if gen != FALA_GEN.load(Ordering::SeqCst) || pcm.len() < 2 {
            break;
        }
        if !wo_toca_taxa(&pcm[..pcm.len() & !1], gen, taxa) {
            break;
        }
        if k == 0 {
            log!("voz: Piper começou a falar em {} ms (processo aberto)", agora() - t0);
        }
        tocou = true;
        let fim_wo = WO.lock().unwrap().fim;
        FALA_FIM.store(fim_wo.max(agora() + 30000), Ordering::SeqCst);
    }
    if tocou && gen == FALA_GEN.load(Ordering::SeqCst) {
        FALA_FIM.store(WO.lock().unwrap().fim + 250, Ordering::SeqCst);
    }
    Some(tocou || gen != FALA_GEN.load(Ordering::SeqCst))
}
/// a voz local (Piper, baixado pelo Ajustes em %LOCALAPPDATA%\WacOS\voz-local): o piper.exe recebe o texto pela entrada e
/// devolve o áudio cru (16 bits mono) pela saída; cada pedaço toca assim que chega. true = falou
fn fala_local(texto: &str, voz: &str, gen: i32) -> bool {
    use std::io::{Read, Write};
    use std::os::windows::process::CommandExt;
    let d = std::path::PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_default()).join("WacOS").join("voz-local");
    let exe = d.join("piper").join("piper.exe");
    let mut modelo = d.join("vozes").join(format!("{}.onnx", if voz.is_empty() { "pt_BR-faber-medium" } else { voz }));
    if !modelo.exists() {
        // a escolhida não está: qualquer uma baixada
        if let Some(m) = std::fs::read_dir(d.join("vozes")).ok().and_then(|it| it.flatten().map(|e| e.path()).find(|p| p.extension().map(|x| x == "onnx").unwrap_or(false))) {
            modelo = m;
        }
    }
    if !exe.exists() || !modelo.exists() {
        log!("voz: a voz local não está instalada; voz do Windows");
        return false;
    }
    // a taxa do modelo (no .onnx.json)
    let mut taxa = 22050u32;
    if let Ok(j) = std::fs::read_to_string(format!("{}.json", modelo.display())) {
        if let Some(k) = j.find("\"sample_rate\"") {
            let n: String = j[k + 13..].chars().take(40).skip_while(|c| !c.is_ascii_digit()).take_while(|c| c.is_ascii_digit()).collect();
            taxa = n.parse::<u32>().unwrap_or(22050).clamp(8000, 48000);
        }
    }
    let t0 = agora();
    if let Some(ok) = fala_piper_aberto(texto, &exe, &modelo, gen, t0) {
        if !ok {
            log!("voz: o Piper não devolveu áudio");
        }
        return ok;
    }
    let Ok(mut ch) = std::process::Command::new(&exe)
        .args(["--model", &modelo.to_string_lossy(), "--config", &config_limpa(&modelo).to_string_lossy(), "--output_raw", "--quiet"])
        .current_dir(d.join("piper"))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .spawn()
    else {
        log!("voz: o Piper não abriu");
        return false;
    };
    if let Some(mut entrada) = ch.stdin.take() {
        let t: String = texto.chars().map(|c| if matches!(c, '\r' | '\n' | '\t') { ' ' } else { c }).collect();
        let _ = entrada.write_all(format!("{t}\n").as_bytes());
    }
    let mut saida = ch.stdout.take().unwrap();
    let (mut pend, mut tocou) = (Vec::<u8>::new(), false);
    let mut b = vec![0u8; 16384];
    loop {
        let n = match saida.read(&mut b) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        if gen != FALA_GEN.load(Ordering::SeqCst) {
            break;
        }
        pend.extend_from_slice(&b[..n]);
        let min = if tocou { taxa as usize * 2 * 4 / 10 } else { taxa as usize * 2 * 15 / 100 }; // o primeiro com 0,15 s; os outros com 0,4 s
        if pend.len() >= min {
            let k = pend.len() & !1;
            if !wo_toca_taxa(&pend[..k], gen, taxa) {
                break;
            }
            if !tocou {
                log!("voz: Piper começou a falar em {} ms", agora() - t0);
            }
            tocou = true;
            pend.drain(..k);
            let fim_wo = WO.lock().unwrap().fim;
            FALA_FIM.store(fim_wo.max(agora() + 30000), Ordering::SeqCst);
        }
    }
    if gen == FALA_GEN.load(Ordering::SeqCst) && pend.len() >= 2 && wo_toca_taxa(&pend[..pend.len() & !1], gen, taxa) {
        tocou = true;
    }
    if gen != FALA_GEN.load(Ordering::SeqCst) {
        let _ = ch.kill();
        let _ = ch.wait();
        return true;
    }
    let _ = ch.wait();
    if !tocou {
        log!("voz: o Piper não devolveu áudio; voz do Windows");
        return false;
    }
    FALA_FIM.store(WO.lock().unwrap().fim + 250, Ordering::SeqCst);
    true
}
/// lê só com o Piper e a voz `id` (a amostra da biblioteca de vozes da Ilha): sem cair em outra voz se esta não falar
pub fn falar_piper(texto: &str, id: &str) {
    calar();
    if texto.is_empty() {
        return;
    }
    let gen = FALA_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    FALA_FIM.store(agora() + 30000, Ordering::SeqCst);
    let (texto, id) = (texto.to_string(), id.to_string());
    std::thread::spawn(move || {
        if !fala_local(&texto, &id, gen) && gen == FALA_GEN.load(Ordering::SeqCst) {
            FALA_FIM.store(0, Ordering::SeqCst);
        }
    });
}
/// lê o texto em voz alta. motor: "windows" (no PC), "gemini" ou "openai" (realistas, com a chave da Siri; falhou: lê com
/// a do Windows). nome_voz vazio = a padrão do motor (Windows: a padrão do Windows; Gemini: Kore; OpenAI: marin)
/// as vozes de reserva para o motor escolhido (ver falar)
fn reservas_de(motor: &str) -> (bool, Vec<(String, String)>) {
    // a escolhida pode não falar (sem chave, sem cota, sem internet, voz local não baixada): antes da voz do Windows,
    // as outras naturais (01/12/2026: com a OpenAI sem chave, a pessoa ouvia a do Windows e achava que a troca não pegava)
    // (01/12/2026: "sem voz local, elas são péssimas") com uma voz da nuvem escolhida, a reserva é só a outra da nuvem; sem
    // nenhuma falar, a resposta fica em texto (a próxima tenta de novo). O Piper e a voz do Windows só quando escolhidos
    let nuvem = matches!(motor, "gemini" | "openai" | "azure" | "fish" | "eleven");
    let alternativas: Vec<(String, String)> = if motor == "windows" {
        Vec::new()
    } else {
        ["eleven", "fish", "azure", "gemini", "openai", "piper"].iter().filter(|m| **m != motor && (!nuvem || **m != "piper")).map(|m| (m.to_string(), shell::setting(&format!("ilha_ia_voz_{m}"), ""))).collect()
    };
    (nuvem, alternativas)
}
/// fala um texto com o motor (e as reservas), esperando o áudio chegar; false = nenhuma voz falou
fn fala_bloqueante(texto: &str, motor: &str, nome_voz: &str, gen: i32, nuvem: bool, alternativas: &[(String, String)]) -> bool {
    if nuvem && fala_nuvem(texto, motor, nome_voz, gen) {
        return true;
    }
    if motor == "piper" && fala_local(texto, nome_voz, gen) {
        return true;
    }
    for (alt, voz) in alternativas {
        if gen != FALA_GEN.load(Ordering::SeqCst) {
            return true;
        }
        let ok = if alt == "piper" { fala_local(texto, voz, gen) } else { fala_nuvem(texto, alt, voz, gen) };
        if ok {
            log!("voz: {motor} não falou; {alt} falou no lugar");
            return true;
        }
    }
    if nuvem {
        log!("voz: nenhuma voz da nuvem falou; resposta só em texto");
        // o aviso diz qual voz (a escolhida) falhou e por quê (02/12/2026: dizia "Gemini sem cota" com o Fish escolhido)
        let (nome, motivo) = (nome_motor(motor), motivo_de(motor));
        if gen == FALA_GEN.load(Ordering::SeqCst) {
            shell::na_interface(Box::new(move || crate::ilha::voz_aviso(nome, &motivo)));
        }
        FALA_FIM.store(0, Ordering::SeqCst);
        return false;
    }
    if gen == FALA_GEN.load(Ordering::SeqCst) {
        fala_windows(texto, if motor == "windows" { nome_voz } else { "" }, gen);
    }
    true
}
/// lê o texto em voz alta. motor: "windows" (no PC), "gemini" ou "openai" (realistas, com a chave da Siri; falhou: lê com
/// a do Windows). nome_voz vazio = a padrão do motor (Windows: a padrão do Windows; Gemini: Kore; OpenAI: marin)
pub fn falar(texto: &str, motor: &str, nome_voz: &str) {
    limpa_temporarios();
    calar();
    if texto.is_empty() {
        return;
    }
    let gen = FALA_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    FALA_FIM.store(agora() + 30000, Ordering::SeqCst); // "falando" já enquanto prepara
    let (texto, motor, nome_voz) = (texto.to_string(), motor.to_string(), nome_voz.to_string());
    let (nuvem, alternativas) = reservas_de(&motor);
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        fala_bloqueante(&texto, &motor, &nome_voz, gen, nuvem, &alternativas);
    });
}

// ---- falar em partes enquanto a IA escreve (02/12/2026: "como fazer ficar mais rápido?"). O Claude Code manda a
// resposta aos pedaços; cada frase completa entra aqui (fluxo_trecho) e é falada em fila, a primeira já enquanto ele
// escreve o resto. Enquanto o fluxo está aberto a Ilha conta como "falando" (não fecha nem volta a ouvir no meio)
struct Fluxo {
    tx: std::sync::mpsc::Sender<String>,
}
static FLUXO: Mutex<Option<Fluxo>> = Mutex::new(None);
static FLUXO_ABERTO: AtomicBool = AtomicBool::new(false);
static FLUXO_FALOU: AtomicBool = AtomicBool::new(false);
/// começa a falar em partes com o motor e a voz
pub fn fluxo_comeca(motor: &str, nome_voz: &str) {
    limpa_temporarios();
    calar();
    let gen = FALA_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    FALA_FIM.store(agora() + 30000, Ordering::SeqCst);
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    *FLUXO.lock().unwrap() = Some(Fluxo { tx });
    FLUXO_ABERTO.store(true, Ordering::SeqCst);
    FLUXO_FALOU.store(false, Ordering::SeqCst);
    let (motor, nome_voz) = (motor.to_string(), nome_voz.to_string());
    let (nuvem, alternativas) = reservas_de(&motor);
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        for t in rx {
            if gen != FALA_GEN.load(Ordering::SeqCst) {
                break;
            }
            let f = FALA_FIM.load(Ordering::SeqCst);
            FALA_FIM.store(f.max(agora() + 30000), Ordering::SeqCst);
            if !fala_bloqueante(&t, &motor, &nome_voz, gen, nuvem, &alternativas) {
                break; // nenhuma voz falou: o resto fica só em texto
            }
        }
        if gen == FALA_GEN.load(Ordering::SeqCst) {
            FLUXO_ABERTO.store(false, Ordering::SeqCst);
        }
    });
}
/// uma frase pronta para o fluxo aberto; false = não há fluxo
pub fn fluxo_trecho(t: &str) -> bool {
    match FLUXO.lock().unwrap().as_ref() {
        Some(f) => {
            FLUXO_FALOU.store(true, Ordering::SeqCst);
            f.tx.send(t.to_string()).is_ok()
        }
        None => false,
    }
}
/// não vem mais frase: o fluxo termina depois da última
pub fn fluxo_fim() {
    *FLUXO.lock().unwrap() = None;
}
/// a resposta já foi (ou está sendo) falada pelo fluxo: a Ilha não fala de novo
pub fn fluxo_tomou() -> bool {
    FLUXO_FALOU.swap(false, Ordering::SeqCst)
}

// ---------------------------------------------------------------- palavra de ativação ("Sexta-feira")
// Uma sessão contínua do reconhecimento do Windows com uma gramática de lista (só o nome, "ei <nome>", "ok <nome>"): roda
// no PC e só aceita confiança média ou alta. O microfone fica em uso o tempo todo: por isso é um ajuste à parte,
// desligado por padrão. Enquanto a Ilha ouve o comando (`ouvir`) ela para; a Ilha liga de novo quando termina.
fn idioma_de_gramatica() -> String {
    let codigo = comum::idioma::code().to_lowercase();
    if let Ok(v) = SpeechRecognizer::SupportedGrammarLanguages() {
        for l in v {
            if let Ok(tag) = l.LanguageTag() {
                let tag = tag.to_string();
                if tag.to_lowercase().starts_with(&codigo) {
                    return tag;
                }
            }
        }
    }
    String::new()
}
pub fn palavra_parar() {
    *PAL_PEDIDO.lock().unwrap() = None;
    PAL_GEN.fetch_add(1, Ordering::SeqCst);
}
fn escuta_palavra(to: isize, msg: u32, nome: &str, gen: i32) -> Result<u32> {
    let tag = idioma_de_gramatica();
    let rec = if tag.is_empty() { SpeechRecognizer::new()? } else { SpeechRecognizer::Create(&Language::CreateLanguage(&HSTRING::from(&tag))?)? };
    // o nome que a pessoa escolheu ("Hey Siri" por padrão) e as variações com "hey", "ei" e "ok" na frente
    let baixo = nome.to_lowercase();
    let mut base = baixo.as_str();
    for pre in ["hey ", "ei ", "ok ", "oi "] {
        if let Some(r) = base.strip_prefix(pre) {
            if !r.is_empty() {
                base = r;
                break;
            }
        }
    }
    let mut frases: Vec<HSTRING> = Vec::new();
    for f in [baixo.clone(), format!("hey {base}"), format!("ei {base}"), format!("ok {base}"), if base.chars().count() >= 6 { base.to_string() } else { String::new() }] {
        if !f.is_empty() && !frases.iter().any(|x| x.to_string() == f) {
            frases.push(HSTRING::from(f));
        }
    }
    let lista: comum::windows::Foundation::Collections::IIterable<HSTRING> = comum::windows::Foundation::Collections::IIterable::<HSTRING>::try_from(frases)?;
    rec.Constraints()?.Append(&SpeechRecognitionListConstraint::CreateWithTag(&lista, &HSTRING::from("palavra"))?)?;
    let c = rec.CompileConstraintsAsync()?.get()?;
    if c.Status()? != SpeechRecognitionResultStatus::Success {
        log!("voz: a palavra de ativação não compilou ({:?}, {tag})", c.Status()?);
        return Ok(60000);
    }
    let fim = std::sync::Arc::new(AtomicI32::new(-1));
    let ses = rec.ContinuousRecognitionSession()?;
    ses.SetAutoStopSilenceTimeout(TimeSpan { Duration: 24 * 3600 * 10_000_000 })?;
    ses.ResultGenerated(&TypedEventHandler::<SpeechContinuousRecognitionSession, SpeechContinuousRecognitionResultGeneratedEventArgs>::new(move |_, a| {
        if let Some(a) = a.as_ref() {
            let r = a.Result()?;
            if r.Status()? != SpeechRecognitionResultStatus::Success {
                return Ok(());
            }
            let conf = r.Confidence()?;
            if conf != SpeechRecognitionConfidence::High && conf != SpeechRecognitionConfidence::Medium {
                return Ok(());
            }
            log!("voz: palavra de ativação (\"{}\", confiança {:?})", r.Text()?, conf);
            if gen == PAL_GEN.load(Ordering::SeqCst) {
                unsafe {
                    let _ = PostMessageW(HWND(to as *mut _), msg, WPARAM(0), LPARAM(0));
                }
            }
        }
        Ok(())
    }))?;
    let f2 = fim.clone();
    ses.Completed(&TypedEventHandler::<SpeechContinuousRecognitionSession, SpeechContinuousRecognitionCompletedEventArgs>::new(move |_, a| {
        if let Some(a) = a.as_ref() {
            f2.store(a.Status()?.0, Ordering::SeqCst);
        }
        Ok(())
    }))?;
    ses.StartAsync()?.get()?;
    let inicio = std::time::Instant::now();
    log!("voz: esperando a palavra \"{nome}\" ({})", if tag.is_empty() { "idioma de fala do Windows" } else { &tag });
    let mut t = 0u32;
    let mut troca = false;
    while gen == PAL_GEN.load(Ordering::SeqCst) && fim.load(Ordering::SeqCst) < 0 {
        std::thread::sleep(std::time::Duration::from_millis(150));
        // a cada ~5 s: se o Whisper ficou pronto (a pessoa usou o assistente), a escuta do nome volta para ele.
        // Antes ela ficava no reconhecimento do Windows até o Shell reiniciar
        t += 1;
        if t % 34 == 0 && palavra_pelo_whisper() {
            log!("voz: o Whisper ficou pronto; a escuta do nome volta para ele");
            troca = true;
            break;
        }
    }
    if fim.load(Ordering::SeqCst) < 0 {
        if let Ok(op) = ses.CancelAsync() {
            let _ = op.get();
        }
        return Ok(if troca { 1000 } else { 0 });
    }
    // parou sozinha: se foi logo depois de começar, cada nova tentativa espera o dobro (até 5 min). Antes voltava a cada
    // 3 s para sempre: o microfone abria e fechava e o SpeechRuntime subia de novo a cada vez, e o som e os vídeos
    // (YouTube) davam trancos (10/12/2026)
    let falhas = if inicio.elapsed().as_secs() < 60 { PAL_FALHAS.fetch_add(1, Ordering::SeqCst) + 1 } else { PAL_FALHAS.store(0, Ordering::SeqCst); 0 };
    let espera = (3000u32 << falhas.min(7)).min(300_000);
    log!("voz: a escuta da palavra parou sozinha ({}); de novo em {} s", fim.load(Ordering::SeqCst), espera / 1000);
    Ok(espera)
}
static PAL_FALHAS: AtomicU32 = AtomicU32::new(0);
/// escuta contínua só do nome (gramática local): `msg` para `to` ao ouvir
pub fn palavra(to: HWND, msg: u32, nome: &str) {
    limpa_temporarios();
    let to = to.0 as isize;
    *PAL_PEDIDO.lock().unwrap() = Some((to, msg, nome.to_string()));
    let gen = PAL_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    if nome.is_empty() {
        return;
    }
    let nome = nome.to_string();
    PAL_VIVA.store(gen, Ordering::SeqCst);
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        for _ in 0..40 {
            if !PAL_ATIVA.load(Ordering::SeqCst) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50)); // a sessão anterior ainda fechando
        }
        if gen != PAL_GEN.load(Ordering::SeqCst) || ATIVA.load(Ordering::SeqCst) {
            let _ = PAL_VIVA.compare_exchange(gen, 0, Ordering::SeqCst, Ordering::SeqCst);
            return; // parada de novo, ou o ditado está com o microfone
        }
        PAL_ATIVA.store(true, Ordering::SeqCst);
        // (02/12/2026) com o Whisper pronto, o nome é ouvido por ele (o reconhecimento do Windows errava muito)
        let espera = if palavra_pelo_whisper() { Ok(escuta_palavra_whisper(to, msg, &nome, gen)) } else { escuta_palavra(to, msg, &nome, gen) };
        let espera = match espera {
            Ok(e) => e,
            Err(e) => {
                log!("voz: palavra de ativação: erro 0x{:08X} {}", e.code().0 as u32, e.message());
                60000
            }
        };
        PAL_ATIVA.store(false, Ordering::SeqCst);
        if espera > 0 {
            let mut t = 0;
            while t < espera && gen == PAL_GEN.load(Ordering::SeqCst) {
                std::thread::sleep(std::time::Duration::from_millis(200));
                t += 200;
            }
            if gen == PAL_GEN.load(Ordering::SeqCst) && !ATIVA.load(Ordering::SeqCst) {
                palavra(HWND(to as *mut _), msg, &nome);
                return;
            }
        }
        let _ = PAL_VIVA.compare_exchange(gen, 0, Ordering::SeqCst, Ordering::SeqCst);
    });
}
