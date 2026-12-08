//! Bateria/Energia: o que vinha de Sistema > Energia e bateria e das Opções de Energia: o que a tampa e o botão de
//! ligar fazem, a Economia de Bateria e a hibernação. Tudo no plano de energia ativo (PowerWrite*ValueIndex, sem
//! administrador), na tomada e na bateria separados, como o Mac.
#![allow(dead_code)]

use std::ffi::c_void;

use comum::windows::core::GUID;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::System::Power::*;

use comum::tr;
use crate::modelo::*;
use crate::paginas::*;
use crate::rebuild;
use crate::w_comum as wc;

const SUB_BUTTONS: GUID = GUID::from_u128(0x4f971e89_eebd_4455_a8de_9e59040e7347);
const LIDACTION: GUID = GUID::from_u128(0x5ca83367_6e45_459f_a27b_476b1d01c936);
const PBUTTONACTION: GUID = GUID::from_u128(0x7648efa3_dd9c_4e3e_b566_50f929386280);
const SUB_ENERGYSAVER: GUID = GUID::from_u128(0xde830923_a562_41af_a086_e3a2c6bad2da);
const ESBATTTHRESHOLD: GUID = GUID::from_u128(0xe69653ca_cf7f_4f05_aa73_cb833fa90ad4);
const ESBRIGHTNESS: GUID = GUID::from_u128(0x13d09884_f74e_474a_a852_b6bde8ad03a8);
const SUB_SLEEP: GUID = GUID::from_u128(0x238c9fa8_0aad_41ed_83f4_97be242c8f20);
const HIBERNATEIDLE: GUID = GUID::from_u128(0x9d7815a6_7ee4_497e_8888_515a05f02364);

/// (tomada, bateria)
pub fn le(sub: &GUID, set: &GUID) -> Option<(u32, u32)> {
    unsafe {
        let mut scheme: *mut GUID = std::ptr::null_mut();
        if PowerGetActiveScheme(None, &mut scheme).is_err() {
            return None;
        }
        let (mut ac, mut dc) = (0u32, 0u32);
        let a = PowerReadACValueIndex(None, Some(scheme), Some(sub), Some(set), &mut ac);
        let d = PowerReadDCValueIndex(None, Some(scheme), Some(sub), Some(set), &mut dc);
        let _ = LocalFree(HLOCAL(scheme as *mut c_void));
        if a != WIN32_ERROR(0) && d != 0 {
            None
        } else {
            Some((ac, dc))
        }
    }
}
pub fn grava(sub: &GUID, set: &GUID, bateria: bool, v: u32) {
    unsafe {
        let mut scheme: *mut GUID = std::ptr::null_mut();
        if PowerGetActiveScheme(None, &mut scheme).is_err() {
            return;
        }
        if bateria {
            let _ = PowerWriteDCValueIndex(None, scheme, Some(sub), Some(set), v);
        } else {
            let _ = PowerWriteACValueIndex(None, scheme, Some(sub), Some(set), v);
        }
        let _ = PowerSetActiveScheme(None, Some(scheme));
        let _ = LocalFree(HLOCAL(scheme as *mut c_void));
    }
}
fn acao(label: &str, set: &'static GUID, bateria: bool, opts: &[&str]) -> Row {
    let n = opts.len() as i32;
    popup(label, opts, move || le(&SUB_BUTTONS, set).map(|(a, d)| if bateria { d } else { a } as i32).unwrap_or(0).min(n - 1), move |i| {
        grava(&SUB_BUTTONS, set, bateria, i.max(0) as u32);
        rebuild();
    })
}
const LIMIARES: [u32; 7] = [0, 10, 20, 30, 40, 50, 100];
const HIB: [u32; 8] = [0, 30, 60, 120, 180, 360, 720, 1440];
fn hib_labels() -> Vec<String> {
    HIB.iter().map(|m| if *m == 0 { tr("Nunca") } else if *m < 60 { format!("{}{m} min", tr("Após ")) } else { format!("{}{} h", tr("Após "), m / 60) }).collect()
}
fn hibernar(label: &str, bateria: bool) -> Row {
    popup_v(label, hib_labels(), move || {
        let s = le(&SUB_SLEEP, &HIBERNATEIDLE).map(|(a, d)| if bateria { d } else { a }).unwrap_or(0) / 60;
        HIB.iter().position(|m| *m == s).map(|x| x as i32).unwrap_or(0)
    }, move |i| {
        grava(&SUB_SLEEP, &HIBERNATEIDLE, bateria, HIB[i.clamp(0, 7) as usize] * 60);
        rebuild();
    })
}

/// os grupos novos da página Energia/Bateria
pub fn grupos() -> Vec<Group> {
    let mut gs = Vec::new();
    let bateria = crate::sistema::has_battery().is_some();
    const ACOES: [&str; 5] = ["Não fazer nada", "Repousar", "Hibernar", "Desligar", "Desligar a tela"];
    let mut b = vec![];
    if le(&SUB_BUTTONS, &PBUTTONACTION).is_some() {
        b.push(acao("Botão de ligar (na tomada)", &PBUTTONACTION, false, &ACOES));
        if bateria {
            b.push(acao("Botão de ligar (na bateria)", &PBUTTONACTION, true, &ACOES));
        }
    }
    if bateria && le(&SUB_BUTTONS, &LIDACTION).is_some() {
        b.push(acao("Fechar a tampa (na tomada)", &LIDACTION, false, &ACOES[..4]));
        b.push(acao("Fechar a tampa (na bateria)", &LIDACTION, true, &ACOES[..4]));
    }
    if le(&SUB_SLEEP, &HIBERNATEIDLE).is_some() {
        b.push(hibernar("Hibernar (na tomada)", false));
        if bateria {
            b.push(hibernar("Hibernar (na bateria)", true));
        }
    }
    if !b.is_empty() {
        gs.push(g(b, "Botões e Tampa", ""));
    }
    if bateria {
        let opts: Vec<String> = LIMIARES.iter().map(|p| match p {
            0 => tr("Nunca"),
            100 => tr("Sempre"),
            _ => format!("{}{p}%", tr("Com ")),
        }).collect();
        gs.push(g(vec![
            popup_v("Ligar a Economia de Bateria", opts, || {
                let v = le(&SUB_ENERGYSAVER, &ESBATTTHRESHOLD).map(|x| x.1).unwrap_or(20);
                LIMIARES.iter().position(|p| *p == v).map(|x| x as i32).unwrap_or(2)
            }, |i| {
                grava(&SUB_ENERGYSAVER, &ESBATTTHRESHOLD, true, LIMIARES[i.clamp(0, 6) as usize]);
                rebuild();
            }),
            toggle("Diminuir o brilho na Economia de Bateria", || le(&SUB_ENERGYSAVER, &ESBRIGHTNESS).map(|x| x.1 < 100).unwrap_or(true), |on| {
                grava(&SUB_ENERGYSAVER, &ESBRIGHTNESS, true, if on { 70 } else { 100 });
            }, ""),
            wc::so_windows("Uso da bateria por app", "ms-settings:batterysaver-usagedetails", ""),
        ], "Economia de Bateria", ""));
    }
    gs
}
