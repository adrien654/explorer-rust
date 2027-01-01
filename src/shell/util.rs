use std::path::PathBuf;
use windows::Win32::Foundation::*;
use windows::Win32::Globalization::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Time::*;
use windows::Win32::UI::Shell::*;
use windows::core::{GUID, HSTRING, PCWSTR, PWSTR};

/// Convertit puis libere une chaine allouee par COM.
pub fn take_pwstr(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    unsafe {
        let s = String::from_utf16_lossy(p.as_wide());
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn known_dir(id: &GUID) -> Option<PathBuf> {
    unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok().map(|p| PathBuf::from(take_pwstr(p))) }
}

#[derive(Clone, Default)]
pub struct KnownDirs {
    /// (libelle francais, chemin), dans l'ordre du volet de navigation.
    pub list: Vec<(&'static str, PathBuf)>,
    pub pictures: Option<PathBuf>,
    pub downloads: Option<PathBuf>,
    pub onedrive: Option<PathBuf>,
    pub home: Option<PathBuf>,
}

impl KnownDirs {
    pub fn load() -> Self {
        let mut k = KnownDirs {
            pictures: known_dir(&FOLDERID_Pictures),
            downloads: known_dir(&FOLDERID_Downloads),
            onedrive: std::env::var_os("OneDrive").map(PathBuf::from).filter(|p| !p.as_os_str().is_empty()),
            home: known_dir(&FOLDERID_Profile),
            ..Default::default()
        };
        for (n, id) in [
            ("Bureau", &FOLDERID_Desktop),
            ("Téléchargements", &FOLDERID_Downloads),
            ("Documents", &FOLDERID_Documents),
            ("Images", &FOLDERID_Pictures),
            ("Musique", &FOLDERID_Music),
            ("Vidéos", &FOLDERID_Videos),
        ] {
            if let Some(p) = known_dir(id) {
                k.list.push((n, p));
            }
        }
        k
    }
}

/// Cle de tri Windows : ordre naturel (2 < 10), insensible a la casse.
/// Comparer des octets garantit un ordre total, ce que StrCmpLogicalW ne fait
/// pas toujours et que le tri de Rust exige.
pub fn sort_key(s: &str) -> Vec<u8> {
    let w: Vec<u16> = s.encode_utf16().collect();
    if w.is_empty() {
        return Vec::new();
    }
    let flags = LCMAP_SORTKEY | SORT_DIGITSASNUMBERS.0 | NORM_IGNORECASE.0 | SORT_STRINGSORT.0;
    unsafe {
        // Un seul appel suffit a presque tous les noms.
        let mut small = [0u16; 1024];
        let n = LCMapStringEx(PCWSTR::null(), flags, &w, Some(&mut small), None, None, LPARAM(0));
        if n > 0 {
            return small.iter().flat_map(|u| u.to_le_bytes()).take(n as usize).collect();
        }
        let n = LCMapStringEx(PCWSTR::null(), flags, &w, None, None, None, LPARAM(0));
        if n > 0 {
            // Pour LCMAP_SORTKEY la taille est en octets, pas en caracteres.
            let mut buf = vec![0u16; n as usize];
            let n2 = LCMapStringEx(PCWSTR::null(), flags, &w, Some(&mut buf), None, None, LPARAM(0));
            if n2 > 0 {
                return buf.iter().flat_map(|u| u.to_le_bytes()).take(n2 as usize).collect();
            }
        }
    }
    s.to_lowercase().into_bytes()
}

fn local_time(ft: u64) -> Option<SYSTEMTIME> {
    if ft == 0 {
        return None;
    }
    let f = FILETIME { dwLowDateTime: ft as u32, dwHighDateTime: (ft >> 32) as u32 };
    let mut utc = SYSTEMTIME::default();
    let mut loc = SYSTEMTIME::default();
    unsafe {
        FileTimeToSystemTime(&f, &mut utc).ok()?;
        SystemTimeToTzSpecificLocalTime(None, &utc, &mut loc).ok()?;
    }
    Some(loc)
}

pub fn format_date(ft: u64) -> String {
    match local_time(ft) {
        Some(t) => format!("{:02}/{:02}/{:04} {:02}:{:02}", t.wDay, t.wMonth, t.wYear, t.wHour, t.wMinute),
        None => String::new(),
    }
}

/// (annee, mois, jour) en heure locale.
pub fn ymd(ft: u64) -> Option<(i32, u32, u32)> {
    local_time(ft).map(|t| (t.wYear as i32, t.wMonth as u32, t.wDay as u32))
}

pub fn now_filetime() -> u64 {
    let f = unsafe { windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
    (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64
}

pub fn reg_dword(path: &str, name: &str) -> Option<u32> {
    let mut v = 0u32;
    let mut n = 4u32;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(path),
            &HSTRING::from(name),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut u32 as *mut _),
            Some(&mut n),
        )
        .is_ok()
        .then_some(v)
    }
}

#[derive(Clone, Debug)]
pub struct DriveInfo {
    pub root: String,
    pub label: String,
    pub total: u64,
    pub free: u64,
}

fn drive_info(root: &str) -> DriveInfo {
    let h = HSTRING::from(root);
    let mut name = [0u16; 261];
    let (mut total, mut free) = (0u64, 0u64);
    unsafe {
        let kind = GetDriveTypeW(&h);
        let named = GetVolumeInformationW(&h, Some(&mut name), None, None, None, None).is_ok();
        let _ = GetDiskFreeSpaceExW(&h, Some(&mut free), Some(&mut total), None);
        let len = name.iter().position(|c| *c == 0).unwrap_or(0);
        let label = if named && len > 0 {
            String::from_utf16_lossy(&name[..len])
        } else {
            default_label(kind).to_string()
        };
        DriveInfo { root: root.into(), label, total, free }
    }
}

/// Ce chemin mene-t-il a un serveur, lecteurs reseau compris ? Repond sans
/// contacter personne.
pub fn on_network(path: &str) -> bool {
    use std::path::{Component, Path, Prefix};
    match Path::new(path).components().next() {
        Some(Component::Prefix(x)) => match x.kind() {
            Prefix::Disk(d) | Prefix::VerbatimDisk(d) => unsafe { GetDriveTypeW(&HSTRING::from(format!("{}:\\", d as char))) == 4 },
            _ => true,
        },
        _ => path.starts_with("\\\\"),
    }
}

fn default_label(kind: u32) -> &'static str {
    match kind {
        2 => "Lecteur USB",
        4 => "Lecteur réseau",
        5 => "Lecteur de CD",
        _ => "Disque local",
    }
}

/// Lecteurs montes. Chaque lecteur est interroge sur son propre fil : un
/// partage reseau mort apparait sans sa capacite au lieu de tout bloquer.
pub fn drives() -> Vec<DriveInfo> {
    let mask = unsafe { GetLogicalDrives() };
    let roots: Vec<String> = (0..26u8).filter(|i| mask >> i & 1 == 1).map(|i| format!("{}:\\", (b'A' + i) as char)).collect();
    let (tx, rx) = std::sync::mpsc::channel();
    for (i, r) in roots.iter().enumerate() {
        let (tx, r) = (tx.clone(), r.clone());
        std::thread::spawn(move || {
            let _ = tx.send((i, drive_info(&r)));
        });
    }
    drop(tx);
    let mut out: Vec<DriveInfo> = roots
        .iter()
        .map(|r| DriveInfo { root: r.clone(), label: "Lecteur".into(), total: 0, free: 0 })
        .collect();
    let end = std::time::Instant::now() + std::time::Duration::from_millis(1500);
    while let Ok((i, d)) = rx.recv_timeout(end.saturating_duration_since(std::time::Instant::now())) {
        out[i] = d;
    }
    out
}

/// Developpe les variables %NOM%.
pub fn expand_env(s: &str) -> String {
    use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
    let h = HSTRING::from(s);
    unsafe {
        let n = ExpandEnvironmentStringsW(&h, None);
        let mut buf = vec![0u16; n as usize];
        let n = ExpandEnvironmentStringsW(&h, Some(&mut buf)) as usize;
        if n == 0 || n > buf.len() {
            return s.into();
        }
        String::from_utf16_lossy(&buf[..n - 1])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_order() {
        let mut v = vec!["fichier10.txt", "fichier2.txt", "Fichier1.txt", "élan", "zebre", "_OBS", "anypad", "École"];
        v.sort_by_key(|s| sort_key(s));
        assert_eq!(v, ["_OBS", "anypad", "École", "élan", "Fichier1.txt", "fichier2.txt", "fichier10.txt", "zebre"]);
    }

    #[test]
    fn sort_key_survives_odd_names() {
        for s in ["", " ", "\u{0}", "💥", "a\u{301}", &"9".repeat(5000), "\u{feff}", "\u{202e}abc"] {
            let _ = sort_key(s);
        }
    }

    #[test]
    fn dates() {
        assert_eq!(format_date(0), "");
        assert_eq!(format_date(u64::MAX), "", "date invalide sans panique");
        assert!(format_date(now_filetime()).contains('/'));
    }

    #[test]
    fn network_paths() {
        assert!(on_network(r"\\srv\partage\a.png") && on_network(r"\\srv"));
        assert!(!on_network(r"C:\Windows") && !on_network("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}") && !on_network(""));
    }

    #[test]
    fn env() {
        assert!(!expand_env("%SystemRoot%\\x").contains('%'));
        assert_eq!(expand_env("C:\\abc"), "C:\\abc");
    }

    #[test]
    fn lists_system_drive() {
        assert!(drives().iter().any(|d| d.total > 0));
    }
}
