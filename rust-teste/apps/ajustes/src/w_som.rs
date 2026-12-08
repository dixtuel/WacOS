//! Som: o volume de cada app (o Mixer de Volume do Windows, Sistema > Som > Mixer de volume), pelas sessões de áudio
//! do dispositivo de saída padrão (IAudioSessionManager2 + ISimpleAudioVolume).
#![allow(dead_code)]

use std::ffi::c_void;

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Media::Audio::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::Threading::*;
use comum::*;

use crate::modelo::*;
use crate::paginas::*;
use crate::w_comum as wc;

#[derive(Clone)]
pub struct Sessao {
    pub chave: String,
    pub nome: String,
    pub sistema: bool,
}
fn sessoes_com() -> Vec<(String, IAudioSessionControl2)> {
    let mut r = Vec::new();
    unsafe {
        let Ok(e) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else { return r };
        let Ok(d) = e.GetDefaultAudioEndpoint(eRender, eConsole) else { return r };
        let Ok(m) = d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { return r };
        let Ok(en) = m.GetSessionEnumerator() else { return r };
        for i in 0..en.GetCount().unwrap_or(0) {
            let Ok(s) = en.GetSession(i) else { continue };
            let Ok(s2) = s.cast::<IAudioSessionControl2>() else { continue };
            if s2.GetState().map(|x| x == AudioSessionStateExpired).unwrap_or(true) {
                continue;
            }
            let chave = s2.GetSessionInstanceIdentifier().ok().map(|p| {
                let t = from_w(p.as_wide());
                CoTaskMemFree(Some(p.0 as *const c_void));
                t
            });
            if let Some(k) = chave {
                r.push((k, s2));
            }
        }
    }
    r
}
fn exe_do_pid(pid: u32) -> String {
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut b = [0u16; 1024];
        let mut n = b.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(h);
        if ok {
            String::from_utf16_lossy(&b[..n as usize])
        } else {
            String::new()
        }
    }
}
/// os apps tocando (ou que tocaram) som agora, um por programa
pub fn sessoes() -> Vec<Sessao> {
    let mut r: Vec<Sessao> = Vec::new();
    for (k, s) in sessoes_com() {
        unsafe {
            let sistema = s.IsSystemSoundsSession() == S_OK;
            let nome = if sistema {
                tr("Sons do Sistema")
            } else {
                let dn = s.GetDisplayName().ok().map(|p| {
                    let t = from_w(p.as_wide());
                    CoTaskMemFree(Some(p.0 as *const c_void));
                    t
                });
                match dn.filter(|x| !x.is_empty() && !x.starts_with('@')) {
                    Some(n) => n,
                    None => {
                        let exe = exe_do_pid(s.GetProcessId().unwrap_or(0));
                        if exe.is_empty() {
                            continue;
                        }
                        wc::nome_exe(&exe)
                    }
                }
            };
            if r.iter().any(|x| x.nome == nome) {
                continue;
            }
            r.push(Sessao { chave: k, nome, sistema });
        }
    }
    r.sort_by(|a, b| b.sistema.cmp(&a.sistema).then(a.nome.to_lowercase().cmp(&b.nome.to_lowercase())));
    r
}
fn com_volume<T>(chave: &str, f: impl FnOnce(&ISimpleAudioVolume) -> T) -> Option<T> {
    let (_, s) = sessoes_com().into_iter().find(|(k, _)| k == chave)?;
    let v = s.cast::<ISimpleAudioVolume>().ok()?;
    Some(f(&v))
}
pub fn volume(chave: &str) -> f32 {
    com_volume(chave, |v| unsafe { v.GetMasterVolume().unwrap_or(1.0) }).unwrap_or(0.0)
}
pub fn set_volume(chave: &str, f: f32) {
    com_volume(chave, |v| unsafe {
        let _ = v.SetMasterVolume(f.clamp(0.0, 1.0), std::ptr::null());
        if f > 0.0 {
            let _ = v.SetMute(false, std::ptr::null());
        }
    });
}

/// o grupo "Volume dos Aplicativos" da página Som
pub fn grupo() -> Group {
    let mut gr = g(vec![], "Volume dos Aplicativos", "");
    let lista = if crate::modo_foto() { vec![Sessao { chave: String::new(), nome: tr("Sons do Sistema"), sistema: true }] } else { sessoes() };
    for s in lista {
        let (k1, k2) = (s.chave.clone(), s.chave.clone());
        let mut r = slider(&s.nome, 0.0, 1.0, move || if k1.is_empty() { 1.0 } else { volume(&k1) }, move |v| set_volume(&k2, v), &g1(0xE993), &g1(0xE995));
        r.literal_value = true;
        gr.rows.push(r);
    }
    if gr.rows.is_empty() {
        gr.rows.push(note("Nenhum aplicativo está usando o som agora."));
    }
    gr.rows.push(wc::so_windows("Saída e entrada por aplicativo", "ms-settings:apps-volume", "Escolha um alto-falante ou microfone diferente para cada app"));
    gr
}
