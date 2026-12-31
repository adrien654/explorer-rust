//! « Explorateur par defaut » : dossiers, lecteurs et Win+E, pour le seul
//! compte courant. Partage avec le desinstalleur ; ne depend que de `windows`.
//!
//! Rien n'est ecrit dans HKEY_LOCAL_MACHINE : effacer nos cles suffit pour
//! retrouver l'Explorateur de Windows.
use std::path::Path;
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, WIN32_ERROR};
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
use windows::core::{HSTRING, PCWSTR};

pub const CLASSES: &str = r"Software\Classes";
/// Reconnait nos commandes, quel que soit le dossier d'installation.
const OURS: &str = r#"explorer-rs.exe" --open"#;
const BEFORE: &str = "ExplorateurRsAvant";
const KINDS: [&str; 2] = ["Directory", "Drive"];
const WIN_E: &str = r"CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}";

type Res = Result<(), String>;

fn h(s: &str) -> HSTRING {
    HSTRING::from(s)
}

fn check(e: WIN32_ERROR) -> Res {
    e.ok().map_err(|e| format!("Registre : {}", e.message()))
}

fn read(root: HKEY, key: &str, name: &str) -> Option<String> {
    unsafe {
        let mut n = 0u32;
        let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;
        RegGetValueW(root, &h(key), &h(name), flags, None, None, Some(&mut n)).ok().ok()?;
        let mut b = vec![0u16; n as usize / 2 + 1];
        n = b.len() as u32 * 2;
        RegGetValueW(root, &h(key), &h(name), flags, None, Some(b.as_mut_ptr() as *mut _), Some(&mut n)).ok().ok()?;
        let len = b.iter().position(|c| *c == 0).unwrap_or(b.len());
        Some(String::from_utf16_lossy(&b[..len]))
    }
}

fn write(root: HKEY, key: &str, name: &str, v: &str) -> Res {
    let b: Vec<u16> = v.encode_utf16().chain([0]).collect();
    check(unsafe { RegSetKeyValueW(root, &h(key), &h(name), REG_SZ.0, Some(b.as_ptr() as *const _), b.len() as u32 * 2) })
}

/// Efface la cle si plus personne n'y a rien.
fn drop_if_empty(root: HKEY, key: &str) {
    unsafe {
        let mut k = HKEY::default();
        if RegOpenKeyExW(root, &h(key), None, KEY_READ, &mut k).is_err() {
            return;
        }
        let (mut subs, mut vals) = (1, 1);
        let r = RegQueryInfoKeyW(k, None, None, None, Some(&mut subs), None, None, Some(&mut vals), None, None, None, None);
        let _ = RegCloseKey(k);
        if r.is_ok() && subs == 0 && vals == 0 {
            let _ = RegDeleteKeyW(root, &h(key));
        }
    }
}

fn delete_tree(root: HKEY, key: &str) -> Res {
    match unsafe { RegDeleteTreeW(root, &h(key)) } {
        ERROR_FILE_NOT_FOUND => Ok(()),
        e => check(e),
    }
}

/// (cle du verbe, commande) pour chaque cible.
fn entries(classes: &str, exe: &Path) -> Vec<(String, String)> {
    let exe = exe.display();
    let mut v: Vec<_> = KINDS.iter().map(|k| (format!(r"{classes}\{k}\shell\open"), format!("\"{exe}\" --open \"%1\""))).collect();
    v.push((format!(r"{classes}\{WIN_E}\shell\opennewwindow"), format!("\"{exe}\" --open")));
    v
}

fn command(root: HKEY, verb: &str) -> Option<String> {
    read(root, &format!(r"{verb}\command"), "")
}

pub fn is_default(root: HKEY, classes: &str, exe: &Path) -> bool {
    entries(classes, exe).iter().all(|(k, c)| command(root, k).as_deref() == Some(c))
}

pub fn enable(root: HKEY, classes: &str, exe: &Path) -> Res {
    let list = entries(classes, exe);
    if list.iter().any(|(k, _)| command(root, k).is_some_and(|c| !c.contains(OURS))) {
        return Err("Un autre gestionnaire de fichiers est déjà choisi : désactivez d'abord son option.".into());
    }
    let r = (|| {
        for (k, c) in &list {
            write(root, &format!(r"{k}\command"), "", c)?;
            // Vide : sinon Windows prefere son propre composant a la commande.
            write(root, &format!(r"{k}\command"), "DelegateExecute", "")?;
        }
        for kind in KINDS {
            let shell = format!(r"{classes}\{kind}\shell");
            let open = format!(r"{shell}\open");
            if let Some(v) = read(root, &shell, "").filter(|v| v != "open") {
                write(root, &open, BEFORE, &v)?;
            }
            write(root, &shell, "", "open")?;
        }
        Ok(())
    })();
    if r.is_err() {
        // Jamais a moitie : un dossier doit toujours pouvoir s'ouvrir.
        let _ = disable(root, classes);
    }
    refresh();
    r
}

/// Retire nos cles, et seulement elles, puis remet le choix precedent.
pub fn disable(root: HKEY, classes: &str) -> Res {
    let mut out = Ok(());
    for kind in KINDS {
        let shell = format!(r"{classes}\{kind}\shell");
        let open = format!(r"{shell}\open");
        if !command(root, &open).is_some_and(|c| c.contains(OURS)) {
            continue;
        }
        let before = read(root, &open, BEFORE);
        if read(root, &shell, "").as_deref() == Some("open") {
            let r = match before {
                Some(v) => write(root, &shell, "", &v),
                None => check(unsafe { RegDeleteKeyValueW(root, &h(&shell), PCWSTR::null()) }),
            };
            out = out.and(r);
        }
        out = out.and(delete_tree(root, &open));
        drop_if_empty(root, &shell);
        drop_if_empty(root, &format!(r"{classes}\{kind}"));
    }
    let win = format!(r"{classes}\{WIN_E}");
    let verb = format!(r"{win}\shell\opennewwindow");
    if command(root, &verb).is_some_and(|c| c.contains(OURS)) {
        out = out.and(delete_tree(root, &verb));
        drop_if_empty(root, &format!(r"{win}\shell"));
        drop_if_empty(root, &win);
    }
    refresh();
    out
}

fn refresh() {
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) }
}
