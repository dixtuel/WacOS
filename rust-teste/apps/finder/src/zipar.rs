//! GitLab #11 (05/12/2026): Comprimir e Expandir do Finder sem o tar.exe do Windows. O tar caía (access violation)
//! com emoji no nome, desistia do zip inteiro por um arquivo em uso ou sem permissão e entrava em junções (pastas que
//! apontam para outro lugar). Aqui: zip com nomes em UTF-8, hora local de cada arquivo, junções e links de pasta
//! entram vazios (como no Mac), arquivos que não abrem ficam de fora e são contados. O zip é escrito num nome
//! temporário ao lado e só ganha o nome final pronto.

use std::fs::{self, File};
use std::io;
use std::os::windows::fs::MetadataExt;
use std::path::Path;

use comum::windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use comum::windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

const REPARSE: u32 = 0x400;

fn hora_local(ticks: u64) -> Option<zip::DateTime> {
    let ft = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        FileTimeToSystemTime(&ft, &mut utc).ok()?;
        SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).ok()?;
    }
    zip::DateTime::from_date_and_time(local.wYear, local.wMonth as u8, local.wDay as u8, local.wHour as u8, local.wMinute as u8, local.wSecond as u8).ok()
}

fn opcoes(md: &fs::Metadata) -> SimpleFileOptions {
    let mut o = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated).large_file(md.len() >= u32::MAX as u64);
    if let Some(d) = hora_local(md.last_write_time()) {
        o = o.last_modified_time(d);
    }
    o
}

fn junta(w: &mut ZipWriter<File>, caminho: &Path, nome: &str, fora: &mut usize) -> zip::result::ZipResult<()> {
    let Ok(md) = fs::symlink_metadata(caminho) else {
        *fora += 1;
        return Ok(());
    };
    if md.is_dir() || (md.file_attributes() & REPARSE != 0 && caminho.is_dir()) {
        w.add_directory(format!("{nome}/"), opcoes(&md))?;
        if md.file_attributes() & REPARSE != 0 {
            return Ok(()); // junção ou link de pasta: não segue (o tar entrava e às vezes dava a volta no disco)
        }
        let Ok(rd) = fs::read_dir(caminho) else {
            *fora += 1;
            return Ok(());
        };
        let mut itens: Vec<_> = rd.flatten().collect();
        itens.sort_by_key(|e| e.file_name().to_string_lossy().to_lowercase());
        for e in itens {
            let n = format!("{nome}/{}", e.file_name().to_string_lossy());
            junta(w, &e.path(), &n, fora)?;
        }
        return Ok(());
    }
    // arquivo (link de arquivo: o conteúdo de quem ele aponta)
    let Ok(mut f) = File::open(caminho) else {
        *fora += 1; // em uso ou sem permissão: fica de fora
        return Ok(());
    };
    let md = f.metadata().unwrap_or(md);
    w.start_file(nome, opcoes(&md))?;
    io::copy(&mut f, w)?;
    Ok(())
}

/// comprime `paths` (itens da mesma pasta) em `zip`; Ok(quantos ficaram de fora)
pub fn comprime(paths: &[String], zip: &str) -> Result<usize, String> {
    let tmp = format!("{zip}.parcial");
    let r = (|| -> zip::result::ZipResult<usize> {
        let mut w = ZipWriter::new(File::create(&tmp)?);
        let mut fora = 0;
        for p in paths {
            let nome = Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if !nome.is_empty() {
                junta(&mut w, Path::new(p), &nome, &mut fora)?;
            }
        }
        w.finish()?;
        Ok(fora)
    })();
    match r {
        Ok(fora) => fs::rename(&tmp, zip).map(|_| fora).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            e.to_string()
        }),
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(e.to_string())
        }
    }
}

/// extrai `zip` dentro da pasta `dest` (que já existe); nomes perigosos (".." ou caminho absoluto) são ignorados
pub fn extrai(zip: &str, dest: &str) -> Result<(), String> {
    let f = File::open(zip).map_err(|e| e.to_string())?;
    let mut a = ZipArchive::new(f).map_err(|e| e.to_string())?;
    for i in 0..a.len() {
        let mut e = a.by_index(i).map_err(|e| e.to_string())?;
        let Some(rel) = e.enclosed_name() else { continue };
        let alvo = Path::new(dest).join(rel);
        if e.is_dir() {
            fs::create_dir_all(&alvo).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(p) = alvo.parent() {
            fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        let mut out = File::create(&alvo).map_err(|e| e.to_string())?;
        io::copy(&mut e, &mut out).map_err(|e| e.to_string())?;
    }
    Ok(())
}
