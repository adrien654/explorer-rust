//! Compression et extraction par le `tar.exe` de Windows, dans son propre
//! processus. L'archive est supposee hostile.
use crate::shell::host::CREATE_NO_WINDOW;
use crate::shell::secure::{Jail, system32};
use std::ffi::OsString;
use std::io::Read;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::core::HSTRING;

/// En dessous, on arrete : une « bombe » de 40 Ko peut contenir des teraoctets.
const KEEP_FREE: u64 = 1 << 30;

fn free_space(p: &Path) -> Option<u64> {
    let mut n = 0;
    unsafe { GetDiskFreeSpaceExW(&HSTRING::from(p.as_os_str()), Some(&mut n), None, None).ok()? };
    Some(n)
}

fn tar(args: Vec<OsString>, cwd: &Path) -> Result<(), String> {
    let mut child = Command::new(system32().join("tar.exe"))
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| e.to_string())?;
    // Aucun programme lance par une archive piegee, et rien ne lui survit.
    use std::os::windows::io::AsRawHandle;
    let _jail = match Jail::around(windows::Win32::Foundation::HANDLE(child.as_raw_handle())) {
        Ok(j) => j,
        // Deja termine : il n'y a plus rien a enfermer.
        Err(e) if !matches!(child.try_wait(), Ok(Some(_))) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e.message());
        }
        Err(_) => return if child.wait().is_ok_and(|s| s.success()) { Ok(()) } else { Err("Archive illisible.".into()) },
    };
    let err = child.stderr.take();
    let log = std::thread::spawn(move || {
        let mut v = Vec::new();
        if let Some(mut e) = err {
            let _ = (&mut e).take(16 * 1024).read_to_end(&mut v);
            // Vider la suite, sinon tar attendrait indefiniment.
            let _ = std::io::copy(&mut e, &mut std::io::sink());
        }
        String::from_utf8_lossy(&v).lines().next().unwrap_or("Archive illisible.").to_string()
    });
    let roomy = free_space(cwd).is_some_and(|n| n > KEEP_FREE);
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) => {}
            Err(e) => return Err(e.to_string()),
        }
        if roomy && free_space(cwd).is_some_and(|n| n < KEEP_FREE) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Arrêté : l'archive allait remplir tout le disque.".into());
        }
        std::thread::sleep(Duration::from_millis(60));
    };
    let msg = log.join().unwrap_or_default();
    if status.success() { Ok(()) } else { Err(msg) }
}

/// Cree `out` avec les elements `names` de `dir`.
pub fn create(dir: &Path, names: &[OsString], tmp: &Path, out: &Path) -> Result<(), String> {
    let mut a: Vec<OsString> = ["-a", "-c", "--options", "hdrcharset=UTF-8", "-f"].map(Into::into).into();
    a.push(tmp.into());
    // Prefixe « ./ » : un nom commencant par @ ou - serait interprete par tar.
    a.extend(names.iter().map(|n| {
        let mut s = OsString::from("./");
        s.push(n);
        s
    }));
    let r = tar(a, dir).and_then(|_| std::fs::rename(tmp, out).map_err(|e| e.to_string()));
    if r.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    r
}

/// Extrait dans `tmp`, controle le resultat, puis seulement le nomme `out`.
/// `tmp` ne doit pas exister ; il est supprime en cas d'echec.
pub fn extract(archive: &Path, tmp: &Path, out: &Path) -> Result<(), String> {
    let dir = tmp.parent().ok_or("Dossier de destination invalide.")?;
    let zone = zone_of(archive);
    std::fs::create_dir(tmp).map_err(|e| e.to_string())?;
    let a: Vec<OsString> = vec!["-x".into(), "-f".into(), archive.into(), "-C".into(), tmp.into()];
    let r = tar(a, dir).and_then(|_| settle(tmp, archive, zone)).and_then(|_| std::fs::rename(tmp, out).map_err(|e| e.to_string()));
    if r.is_err() {
        // remove_dir_all ne suit pas les liens.
        let _ = std::fs::remove_dir_all(tmp);
    }
    r
}

/// Retire les liens et recopie sur chaque fichier la marque de l'archive.
fn settle(root: &Path, archive: &Path, zone: Option<u8>) -> Result<(), String> {
    let mark = zone.map(|z| format!("[ZoneTransfer]\r\nZoneId={z}\r\nReferrerUrl={}\r\n", archive.display()));
    let mut todo = vec![root.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).map_err(|e| e.to_string())? {
            let e = e.map_err(|e| e.to_string())?;
            let (p, t) = (e.path(), e.file_type().map_err(|e| e.to_string())?);
            if t.is_symlink() {
                // Un lien ferait ecrire ou lire ailleurs que dans ce dossier.
                std::fs::remove_file(&p).or_else(|_| std::fs::remove_dir(&p)).map_err(|e| e.to_string())?;
            } else if t.is_dir() {
                todo.push(p);
            } else if let Some(m) = &mark {
                set_stream(&p, m).map_err(|e| format!("Extraction annulée : la marque « venu d'Internet » n'a pas pu être posée ({e})."))?;
            }
        }
    }
    Ok(())
}

fn stream(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(":Zone.Identifier");
    s.into()
}

fn set_stream(p: &Path, text: &str) -> std::io::Result<()> {
    let write = || std::fs::write(stream(p), text);
    write().or_else(|e| {
        let mut perm = std::fs::metadata(p)?.permissions();
        if !perm.readonly() {
            return Err(e);
        }
        #[allow(clippy::permissions_set_readonly_false)] // Windows : simple attribut
        perm.set_readonly(false);
        std::fs::set_permissions(p, perm.clone())?;
        let r = write();
        perm.set_readonly(true);
        std::fs::set_permissions(p, perm)?;
        r
    })
}

/// Zone Internet (3) ou sensible (4) inscrite par le navigateur.
pub fn zone_of(p: &Path) -> Option<u8> {
    let mut v = Vec::new();
    std::fs::OpenOptions::new().read(true).share_mode(7).open(stream(p)).ok()?.take(64 * 1024).read_to_end(&mut v).ok()?;
    let t = String::from_utf8_lossy(&v).to_lowercase();
    let z = t.lines().find_map(|l| l.trim().strip_prefix("zoneid=")?.trim().parse::<u8>().ok());
    // Marque illisible : on suppose le pire.
    match z {
        Some(z @ (3 | 4)) => Some(z),
        Some(0..=2) => None,
        _ => Some(3),
    }
}
