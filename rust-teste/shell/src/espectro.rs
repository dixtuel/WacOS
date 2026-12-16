//! espectro.cpp: o espectro da música para o visualizador do painel da Ilha (pedido de 01/12/2026: "um visualizer reativo
//! com a música, algo mais premium"). Captura em loopback (WASAPI) o que o PC está tocando na saída padrão, só na memória
//! e sem gravar nada, e a cada ~16 ms tira a FFT das últimas 2048 amostras (janela de Hann) e junta em N faixas
//! logarítmicas de 40 Hz a 16 kHz, com subida rápida e queda suave. Só roda enquanto o visualizador está à vista e a
//! música toca (a ilha liga e desliga em update_timers).
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use comum::windows::core::GUID;
use comum::windows::Win32::Media::Audio::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::SystemInformation::GetTickCount64;

use crate::log;

pub const N: usize = 48;
static QUER: AtomicBool = AtomicBool::new(false);
static QUER_LOCK: AtomicBool = AtomicBool::new(false);
static RODANDO: AtomicBool = AtomicBool::new(false);
static BANDAS: Mutex<([f32; N], u64)> = Mutex::new(([0.0; N], 0));

fn quer_ativo() -> bool {
    QUER.load(Ordering::SeqCst) || QUER_LOCK.load(Ordering::SeqCst)
}

/// radix-2 no lugar (tamanho potência de 2); re e im separados
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -std::f32::consts::TAU / len as f32;
        let (wr, wi) = (ang.cos(), ang.sin());
        for i in (0..n).step_by(len) {
            let (mut cr, mut ci) = (1.0f32, 0.0f32);
            for k in 0..len / 2 {
                let (a, b) = (i + k, i + k + len / 2);
                let (vr, vi) = (re[b] * cr - im[b] * ci, re[b] * ci + im[b] * cr);
                re[b] = re[a] - vr;
                im[b] = im[a] - vi;
                re[a] += vr;
                im[a] += vi;
                let t = cr * wr - ci * wi;
                ci = cr * wi + ci * wr;
                cr = t;
            }
        }
        len <<= 1;
    }
}

const FLOAT: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);

/// uma sessão de captura até desligarem (ou a saída de som mudar e a captura falhar)
unsafe fn captura() {
    let Ok(en) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else { return };
    let Ok(dev) = en.GetDefaultAudioEndpoint(eRender, eConsole) else { return };
    let Ok(ac) = dev.Activate::<IAudioClient>(CLSCTX_ALL, None) else { return };
    let Ok(wf) = ac.GetMixFormat() else { return };
    let ok = ac.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, 2_000_000, 0, wf, None).is_ok();
    let cap = if ok { ac.GetService::<IAudioCaptureClient>().ok() } else { None };
    let Some(cap) = cap.filter(|_| ac.Start().is_ok()) else {
        log!("espectro: a captura do som não abriu");
        CoTaskMemFree(Some(wf as *const _));
        return;
    };
    let f = std::ptr::read_unaligned(wf);
    let tag = f.wFormatTag;
    let flutua = tag == 3 || (tag == 0xFFFE && std::ptr::read_unaligned(std::ptr::addr_of!((*(wf as *const WAVEFORMATEXTENSIBLE)).SubFormat)) == FLOAT);
    let canais = (f.nChannels as usize).max(1);
    let bits = f.wBitsPerSample;
    let hz = f.nSamplesPerSec;
    let taxa = hz as f32;
    log!("espectro: capturando ({hz} Hz, {canais} canais, {bits} bits{})", if flutua { ", float" } else { "" });
    const NF: usize = 2048;
    const NR: usize = 4096;
    let mut anel = vec![0.0f32; NR];
    let hann: Vec<f32> = (0..NF).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / (NF - 1) as f32).cos()).collect();
    let mut faixas = [(0usize, 0usize); N];
    for (k, fx) in faixas.iter_mut().enumerate() {
        // 40 Hz a 16 kHz em escala logarítmica, pelo menos um bin cada
        let f0 = 40.0 * 400f32.powf(k as f32 / N as f32);
        let f1 = 40.0 * 400f32.powf((k + 1) as f32 / N as f32);
        let lo = ((f0 * NF as f32 / taxa) as usize).clamp(1, NF / 2 - 1);
        let hi = ((f1 * NF as f32 / taxa) as usize).clamp(lo + 1, NF / 2);
        *fx = (lo, hi);
    }
    let mut suave = [0.0f32; N];
    let mut pos = 0usize;
    let (mut ultimo, mut chegou) = (0u64, GetTickCount64());
    let (mut re, mut im) = (vec![0.0f32; NF], vec![0.0f32; NF]);
    'fora: while quer_ativo() {
        std::thread::sleep(std::time::Duration::from_millis(8));
        while let Ok(n) = cap.GetNextPacketSize() {
            if n == 0 {
                break;
            }
            let (mut d, mut fr, mut fl) = (std::ptr::null_mut::<u8>(), 0u32, 0u32);
            if cap.GetBuffer(&mut d, &mut fr, &mut fl, None, None).is_err() {
                break 'fora;
            }
            let silencio = fl & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
            for i in 0..fr as usize {
                let mut m = 0.0f32;
                if !silencio && !d.is_null() {
                    for c in 0..canais {
                        let at = i * canais + c;
                        m += if flutua && bits == 32 {
                            *(d as *const f32).add(at)
                        } else if bits == 16 {
                            *(d as *const i16).add(at) as f32 / 32768.0
                        } else if bits == 32 {
                            *(d as *const i32).add(at) as f32 / 2147483648.0
                        } else {
                            0.0
                        };
                    }
                    m /= canais as f32;
                }
                anel[pos % NR] = m;
                pos += 1;
            }
            let _ = cap.ReleaseBuffer(fr);
            chegou = GetTickCount64();
        }
        let agora = GetTickCount64();
        if agora - chegou > 150 {
            anel.iter_mut().for_each(|x| *x = 0.0); // nada tocando: o loopback não manda pacotes
        }
        if agora - ultimo < 16 {
            continue;
        }
        ultimo = agora;
        for i in 0..NF {
            re[i] = anel[(pos + NR - NF + i) % NR] * hann[i];
            im[i] = 0.0;
        }
        fft(&mut re, &mut im);
        let mut b = [0.0f32; N];
        for k in 0..N {
            let (lo, hi) = faixas[k];
            let mx = (lo..hi).map(|j| (re[j] * re[j] + im[j] * im[j]).sqrt()).fold(0.0f32, f32::max);
            let db = 20.0 * (mx * 4.0 / NF as f32 + 1e-9).log10();
            let v = ((db + 58.0) / 44.0).clamp(0.0, 1.0) * (0.75 + 0.25 * k as f32 / N as f32); // os agudos ganham um tiquinho
            suave[k] = if v > suave[k] { suave[k] + (v - suave[k]) * 0.65 } else { suave[k] * 0.82 + v * 0.18 };
            b[k] = suave[k];
        }
        *BANDAS.lock().unwrap() = (b, agora);
    }
    let _ = ac.Stop();
    CoTaskMemFree(Some(wf as *const _));
}

fn thread() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    loop {
        unsafe { captura() };
        if quer_ativo() {
            std::thread::sleep(std::time::Duration::from_millis(1000)); // falhou com o visualizador à vista: tenta de novo
            continue;
        }
        RODANDO.store(false, Ordering::SeqCst);
        if !quer_ativo() || RODANDO.swap(true, Ordering::SeqCst) {
            break; // religaram enquanto fechava: segue
        }
    }
    BANDAS.lock().unwrap().0 = [0.0; N];
}

/// liga enquanto o visualizador está à vista
pub fn liga(on: bool) {
    if !on {
        QUER.store(false, Ordering::SeqCst);
        return;
    }
    QUER.store(true, Ordering::SeqCst);
    if !RODANDO.swap(true, Ordering::SeqCst) {
        std::thread::spawn(thread);
    }
}
/// liga enquanto o visualizador da tela de bloqueio está visível
pub fn liga_lock(on: bool) {
    if !on {
        QUER_LOCK.store(false, Ordering::SeqCst);
        return;
    }
    QUER_LOCK.store(true, Ordering::SeqCst);
    if !RODANDO.swap(true, Ordering::SeqCst) {
        std::thread::spawn(thread);
    }
}
/// as N faixas (0..1); false = sem dados recentes (nada tocando ou desligado)
pub fn bandas(out: &mut [f32; N]) -> bool {
    let g = BANDAS.lock().unwrap();
    *out = g.0;
    quer_ativo() && unsafe { GetTickCount64() } - g.1 < 400
}
