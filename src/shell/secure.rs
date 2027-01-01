//! Durcissement des processus et regles de confiance envers les fichiers.
//!
//! Hypothese : tout fichier affiche peut etre piege. Le simple fait d'ouvrir
//! un dossier ne doit donc ni executer de code, ni contacter un serveur.
use super::util::*;
use std::path::{Component, Path, PathBuf, Prefix};
use windows::Win32::Foundation::*;
use windows::Win32::Security::*;
use windows::Win32::System::JobObjects::*;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::Win32::System::Threading::*;
use windows::core::{PCWSTR, w};

// ------------------------------------------------------------- processus

/// `C:\Windows\System32`, demande au systeme : une variable se falsifie.
pub fn system32() -> PathBuf {
    let mut b = [0u16; 260];
    let n = unsafe { GetSystemDirectoryW(Some(&mut b)) } as usize;
    if n == 0 || n > b.len() { PathBuf::from("C:\\Windows\\System32") } else { PathBuf::from(String::from_utf16_lossy(&b[..n])) }
}

fn mitigate(p: PROCESS_MITIGATION_POLICY, flags: u32) {
    // Toutes ces structures sont un simple champ de 32 bits.
    unsafe {
        let _ = SetProcessMitigationPolicy(p, &flags as *const u32 as *const _, 4);
    }
}

/// A appeler en tout premier, dans chaque processus.
pub fn harden() {
    unsafe {
        // Cette variable desactiverait l'avertissement « venu d'Internet ».
        // Aucun autre fil n'existe encore.
        std::env::remove_var("SEE_MASK_NOZONECHECKS");
        // Ni le dossier courant, ni celui du programme : une DLL deposee dans
        // Telechargements ne doit pas etre chargee.
        let _ = SetDllDirectoryW(w!(""));
        let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32 | LOAD_LIBRARY_SEARCH_USER_DIRS);
    }
}

/// Le dossier courant sert de repli a bien des recherches de fichiers.
pub fn neutral_dir() {
    let _ = std::env::set_current_dir(system32());
}

/// Cloisonne definitivement le processus appelant : integrite basse (il ne
/// peut plus rien ecrire chez l'utilisateur ni piloter les autres fenetres),
/// aucun privilege, aucun processus enfant. Sans `low`, l'integrite reste normale.
pub fn sandbox_self(low: bool) -> windows::core::Result<()> {
    unsafe {
        if low && let Some(h) = std::env::var_os("USERPROFILE") {
            let t = Path::new(&h).join("AppData\\LocalLow\\Temp");
            if t.is_dir() {
                std::env::set_var("TEMP", &t);
                std::env::set_var("TMP", &t);
            }
        }
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY | TOKEN_ADJUST_DEFAULT | TOKEN_ADJUST_PRIVILEGES, &mut token)?;
        let r = (|| {
            // 23 = SeChangeNotifyPrivilege : tout compte l'a, et sans lui des
            // ressources de Windows deviennent introuvables.
            for p in privileges(token)?.into_iter().filter(|p| (p.LowPart, p.HighPart) != (23, 0)) {
                let t = TOKEN_PRIVILEGES { PrivilegeCount: 1, Privileges: [LUID_AND_ATTRIBUTES { Luid: p, Attributes: SE_PRIVILEGE_REMOVED }] };
                AdjustTokenPrivileges(token, false, Some(&t), 0, None, None)?;
            }
            if !low {
                return Ok(());
            }
            let mut sid = [0u8; SECURITY_MAX_SID_SIZE as usize];
            let mut n = sid.len() as u32;
            let psid = PSID(sid.as_mut_ptr() as *mut _);
            CreateWellKnownSid(WinLowLabelSid, None, Some(psid), &mut n)?;
            let l = TOKEN_MANDATORY_LABEL { Label: SID_AND_ATTRIBUTES { Sid: psid, Attributes: 0x20 } }; // SE_GROUP_INTEGRITY
            SetTokenInformation(token, TokenIntegrityLevel, &l as *const _ as *const _, size_of_val(&l) as u32 + n)
        })();
        let _ = CloseHandle(token);
        // Reserve aux processus cloisonnes : Windows transmet ces limites aux
        // enfants, donc aux programmes que l'utilisateur ouvrirait ensuite.
        // Ni code venu du reseau ou d'un processus cloisonne, ni AppInit_DLLs
        // ou crochets globaux, ni descendance.
        mitigate(ProcessImageLoadPolicy, 0b011);
        mitigate(ProcessExtensionPointDisablePolicy, 1);
        mitigate(ProcessChildProcessPolicy, 1);
        r
    }
}

unsafe fn privileges(token: HANDLE) -> windows::core::Result<Vec<LUID>> {
    unsafe {
        let mut n = 0;
        let _ = GetTokenInformation(token, TokenPrivileges, None, 0, &mut n);
        let mut b = vec![0u32; (n as usize).div_ceil(4).max(4)];
        GetTokenInformation(token, TokenPrivileges, Some(b.as_mut_ptr() as *mut _), n, &mut n)?;
        let t = b.as_ptr() as *const TOKEN_PRIVILEGES;
        let first = std::ptr::addr_of!((*t).Privileges) as *const LUID_AND_ATTRIBUTES;
        Ok((0..(*t).PrivilegeCount as usize).map(|i| first.add(i).read_unaligned().Luid).collect())
    }
}

/// Niveau d'integrite d'un processus : 0x1000 = basse, 0x2000 = moyenne.
pub fn integrity(process: HANDLE) -> Option<u32> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(process, TOKEN_QUERY, &mut token).ok()?;
        let mut b = [0u64; 16];
        let mut n = 0;
        let r = GetTokenInformation(token, TokenIntegrityLevel, Some(b.as_mut_ptr() as *mut _), size_of_val(&b) as u32, &mut n);
        let _ = CloseHandle(token);
        r.ok()?;
        let l = &*(b.as_ptr() as *const TOKEN_MANDATORY_LABEL);
        let last = (*GetSidSubAuthorityCount(l.Label.Sid)).checked_sub(1)?;
        Some(*GetSidSubAuthority(l.Label.Sid, last as u32))
    }
}

/// Confie le dossier a l'Explorateur de Windows, qui tourne sans droits eleves.
pub fn reopen_unelevated(dir: Option<&std::ffi::OsString>) -> i32 {
    let exe = system32().parent().map(|w| w.join("explorer.exe")).unwrap_or_default();
    let mut c = std::process::Command::new(exe);
    if let Some(d) = dir {
        // Entre guillemets : explorer.exe couperait le chemin a une virgule.
        let mut a = std::ffi::OsString::from("\"");
        a.push(d);
        a.push("\"");
        std::os::windows::process::CommandExt::raw_arg(&mut c, a);
    }
    c.spawn().map_or(1, |_| 0)
}

/// Le bureau tourne-t-il sans droits eleves ? Sinon lui confier un dossier ne
/// servirait a rien, et il nous le renverrait sans fin.
pub fn desktop_is_unelevated() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId};
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(GetShellWindow(), Some(&mut pid));
        if pid == 0 {
            return false;
        }
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
        let i = integrity(p);
        let _ = CloseHandle(p);
        i.is_some_and(|i| i < 0x3000)
    }
}

/// Lance « en tant qu'administrateur » par un compte qui ne l'est pas toujours.
pub fn is_elevated() -> bool {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut t = TOKEN_ELEVATION_TYPE::default();
        let mut n = 0;
        let r = GetTokenInformation(token, TokenElevationType, Some(&mut t as *mut _ as *mut _), 4, &mut n);
        let _ = CloseHandle(token);
        r.is_ok() && t == TokenElevationTypeFull
    }
}

/// Enclos des processus `--worker` : memoire bornee, pas de descendance, pas
/// d'acces au presse-papiers ; ils meurent avec l'interface.
pub struct Jail(HANDLE);
unsafe impl Send for Jail {}

impl Jail {
    pub fn around(process: HANDLE) -> windows::core::Result<Jail> {
        unsafe {
            let j = Jail(CreateJobObjectW(None, PCWSTR::null())?);
            let mut l = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            l.BasicLimitInformation.LimitFlags =
                JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_ACTIVE_PROCESS | JOB_OBJECT_LIMIT_PROCESS_MEMORY | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
            l.BasicLimitInformation.ActiveProcessLimit = 1;
            l.ProcessMemoryLimit = 1536 * 1024 * 1024;
            SetInformationJobObject(j.0, JobObjectExtendedLimitInformation, &l as *const _ as *const _, size_of_val(&l) as u32)?;
            let u = JOBOBJECT_BASIC_UI_RESTRICTIONS {
                UIRestrictionsClass: JOB_OBJECT_UILIMIT_READCLIPBOARD
                    | JOB_OBJECT_UILIMIT_WRITECLIPBOARD
                    | JOB_OBJECT_UILIMIT_HANDLES
                    | JOB_OBJECT_UILIMIT_GLOBALATOMS
                    | JOB_OBJECT_UILIMIT_DESKTOP
                    | JOB_OBJECT_UILIMIT_DISPLAYSETTINGS
                    | JOB_OBJECT_UILIMIT_EXITWINDOWS
                    | JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS,
            };
            SetInformationJobObject(j.0, JobObjectBasicUIRestrictions, &u as *const _ as *const _, size_of_val(&u) as u32)?;
            AssignProcessToJobObject(j.0, process)?;
            Ok(j)
        }
    }
}

impl Drop for Jail {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

// -------------------------------------------------- contenu des fichiers

/// Un chemin qui ferait sortir de la machine : le contacter suffit a envoyer
/// l'empreinte du mot de passe Windows (NTLM).
pub fn is_remote(p: &Path) -> bool {
    match p.components().next() {
        Some(Component::Prefix(x)) => !matches!(x.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)),
        _ => p.to_string_lossy().starts_with(['\\', '/']) && p.to_string_lossy()[1..].starts_with(['\\', '/']),
    }
}

/// Lien symbolique qui mene hors de la machine ?
pub fn leads_away(p: &Path) -> bool {
    if is_remote(p) {
        return false; // l'utilisateur y est deja alle de lui-meme
    }
    match std::fs::symlink_metadata(p) {
        Ok(m) if m.file_type().is_symlink() => target_leaves(p, &mut 32),
        _ => false,
    }
}

/// Suit le lien `p` a la main, un dossier a la fois : interroger d'un coup le
/// chemin vise traverserait un autre lien, et contacterait deja le serveur.
fn target_leaves(p: &Path, budget: &mut u32) -> bool {
    *budget = budget.saturating_sub(1);
    let Ok(t) = std::fs::read_link(p) else { return true };
    // Formes internes de Windows (\??\GLOBALROOT\Device\Mup\serveur...).
    let s = t.to_string_lossy().to_lowercase();
    if *budget == 0 || s.contains("globalroot") || s.contains("device\\") || s.starts_with("unc\\") {
        return true;
    }
    let t = p.parent().unwrap_or(Path::new("")).join(t);
    if is_remote(&t) {
        return true;
    }
    let mut at = PathBuf::new();
    for c in t.components() {
        match c {
            Component::ParentDir => {
                at.pop();
                continue;
            }
            c => at.push(c),
        }
        match std::fs::symlink_metadata(&at) {
            Ok(m) if m.file_type().is_symlink() && target_leaves(&at, budget) => return true,
            // Absent : rien a contacter. Toute autre erreur reste suspecte.
            Err(e) if !matches!(c, Component::Prefix(_)) => return e.kind() != std::io::ErrorKind::NotFound,
            _ => {}
        }
    }
    false
}

fn slash(b: u8) -> bool {
    b == b'\\' || b == b'/'
}

/// Ce fichier binaire ou texte mentionne-t-il un chemin reseau ? Volontairement
/// large : au pire, on affiche une icone generique.
pub fn mentions_remote(b: &[u8]) -> bool {
    // Voisinage reseau, ancien et nouveau, et dossiers Web dans un raccourci.
    const NET: [[u8; 16]; 3] = [
        [0x0D, 0x1A, 0x2C, 0xF0, 0x21, 0xBE, 0x50, 0x43, 0x88, 0xB0, 0x73, 0x67, 0xFC, 0x96, 0xEF, 0x3C],
        [0x60, 0x2C, 0x8D, 0x20, 0xEA, 0x3A, 0x69, 0x10, 0xA2, 0xD7, 0x08, 0x00, 0x2B, 0x30, 0x30, 0x9D],
        [0x00, 0xDF, 0xEA, 0xBD, 0x65, 0xC2, 0xD0, 0x11, 0xBC, 0xED, 0x00, 0xA0, 0xC9, 0x0A, 0xB5, 0x0F],
    ];
    if NET.iter().any(|g| b.windows(16).any(|w| w == g)) {
        return true;
    }
    // Octets simples, puis UTF-16 aux deux alignements possibles.
    let wide = |o: usize| b.get(o..).unwrap_or_default().chunks_exact(2).map(|c| if c[1] == 0 { c[0] } else { 0xFF }).collect::<Vec<u8>>();
    text_is_remote(b) || text_is_remote(&wide(0)) || text_is_remote(&wide(1))
}

fn text_is_remote(b: &[u8]) -> bool {
    let has = |n: &[u8]| b.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n));
    // %LOGONSERVER% vaut « \\MACHINE » : suivi de « .pirate.com\x », il sort.
    if has(b"file:") || has(b"logonserver") || has(b"homeshare") {
        return true;
    }
    b.windows(2).enumerate().any(|(i, w)| {
        if !slash(w[0]) || !slash(w[1]) {
            return false;
        }
        // « https:// » dans un argument n'est pas un chemin.
        if w == b"//" && i > 0 && b[i - 1] == b':' {
            return false;
        }
        // « \\?\C:\ » reste local.
        !matches!(b.get(i + 2..i + 6), Some([b'?', s, d, b':']) if slash(*s) && d.is_ascii_alphabetic())
    })
}

/// Une adresse Internet (.url) peut porter sa propre icone, si elle est locale.
fn url_is_safe(b: &[u8]) -> bool {
    let t: Vec<u8> = b.iter().copied().filter(|c| *c != 0).collect();
    let t = String::from_utf8_lossy(&t).to_lowercase();
    !t.contains("\\\\")
        && !t.contains("file:")
        && !t.contains("logonserver")
        // Section « .W » : ses valeurs sont en UTF-7, ou « \\ » s'ecrit « +AFwAXA- ».
        && !(t.contains("internetshortcut.w") && t.contains('+'))
        && t.lines().filter_map(|l| l.split_once('=')).filter(|(k, _)| k.trim() == "iconfile").all(|(_, v)| {
            let v = v.trim();
            v.is_empty() || v.starts_with("%systemroot%\\") || matches!(v.as_bytes(), [d, b':', b'\\', ..] if d.is_ascii_alphabetic())
        })
}

fn read_small(p: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    const MAX: u64 = 1 << 20;
    let mut v = Vec::new();
    std::fs::File::open(p).ok()?.take(MAX + 1).read_to_end(&mut v).ok()?;
    (v.len() as u64 <= MAX).then_some(v)
}

/// Peut-on demander au Shell de lire cet element pour en tirer une icone ?
/// Sinon, on se contente de l'icone de son extension.
pub fn safe_to_touch(path: &str, dir: bool) -> bool {
    if path.starts_with("::") || path.to_lowercase().starts_with("shell:") {
        return true;
    }
    let p = Path::new(path);
    if leads_away(p) {
        return false;
    }
    if dir {
        let ini = p.join("desktop.ini");
        if leads_away(&ini) {
            return false;
        }
        return match std::fs::metadata(&ini) {
            Ok(_) => read_small(&ini).is_some_and(|b| !mentions_remote(&b)),
            Err(_) => true,
        };
    }
    match ext_of(path).as_str() {
        "lnk" => read_small(p).is_some_and(|b| !mentions_remote(&b)),
        "url" => read_small(p).is_some_and(|b| url_is_safe(&b)),
        "exe" | "ico" | "cur" | "ani" | "scr" | "cpl" => true,
        _ => false,
    }
}

/// Types dont la « miniature » suivrait un lien ou chargerait une page.
pub fn safe_to_thumbnail(path: &str, dir: bool) -> bool {
    const NO: [&str; 29] = [
        "lnk", "url", "website", "library-ms", "searchconnector-ms", "search-ms", "settingcontent-ms", "htm", "html", "mht", "mhtml", "xht", "xhtml", "svg",
        "theme", "themepack", "deskthemepack", "contact", "group", "scf", "rdp", "wsz", "xbap", "appref-ms", "jnlp", "asx", "m3u", "wax", "pls",
    ];
    if dir { safe_to_touch(path, true) } else { !leads_away(Path::new(path)) && !NO.contains(&ext_of(path).as_str()) }
}

pub fn ext_of(path: &str) -> String {
    let n = path.rsplit(['\\', '/']).next().unwrap_or("");
    n.rsplit_once('.').map(|x| x.1.trim_end().to_lowercase()).unwrap_or_default()
}

// ------------------------------------------------------------ noms trompeurs

/// Types qui executent du code des l'ouverture.
fn runs_code(ext: &str) -> bool {
    const X: [&str; 43] = [
        "exe", "scr", "com", "pif", "bat", "cmd", "vbs", "vbe", "js", "jse", "wsf", "wsh", "wsc", "hta", "msi", "msp", "mst", "msix", "appx", "ps1", "psm1",
        "cpl", "jar", "reg", "lnk", "url", "scf", "inf", "msc", "chm", "hlp", "appref-ms", "application", "gadget", "settingcontent-ms", "xll",
        "appinstaller", "msixbundle", "appxbundle", "diagcab", "ws", "py", "pyw",
    ];
    X.contains(&ext)
}

fn invisible(c: char) -> bool {
    matches!(c, '\u{0}'..='\u{1f}' | '\u{7f}'..='\u{9f}' | '\u{ad}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{180e}' | '\u{200b}' | '\u{200e}' | '\u{200f}'
        | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{feff}' | '\u{ffa0}')
}

/// Programme deguise en document : « facture.pdf.exe », texte retourne, ou
/// longue suite d'espaces qui repousse la vraie extension hors de la vue.
pub fn is_disguised(name: &str) -> bool {
    const DOC: [&str; 34] = [
        "pdf", "doc", "docx", "odt", "rtf", "txt", "xls", "xlsx", "ods", "csv", "ppt", "pptx", "jpg", "jpeg", "png", "gif", "bmp", "webp", "heic", "mp3", "wav",
        "flac", "mp4", "mkv", "avi", "mov", "zip", "rar", "7z", "html", "htm", "eml", "epub", "svg",
    ];
    let ext = ext_of(name);
    if !runs_code(&ext) {
        return false;
    }
    let stem = &name[..name.len() - name.rsplit_once('.').map_or(0, |x| x.1.len() + 1)];
    let blank = |c: char| c.is_whitespace() || invisible(c);
    let inner = stem.trim_end_matches(blank).rsplit_once('.').map(|x| x.1.to_lowercase()).unwrap_or_default();
    DOC.contains(&inner.as_str()) || stem.chars().any(|c| matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')) || has_gap(stem)
}

fn has_gap(s: &str) -> bool {
    let mut n = 0;
    s.chars().any(|c| {
        n = if c.is_whitespace() || invisible(c) { n + 1 } else { 0 };
        n >= 6
    })
}

/// Nom tel qu'on peut l'afficher sans tromper l'oeil.
pub fn visible_name(s: &str) -> std::borrow::Cow<'_, str> {
    if !s.chars().any(invisible) && !has_gap(s) {
        return s.into();
    }
    let mut o = String::new();
    let mut gap = 0;
    for c in s.chars() {
        if c.is_whitespace() {
            gap += 1;
            match gap {
                1..=5 => o.push(c),
                6 => o.push_str("[…] "),
                _ => {}
            }
            continue;
        }
        gap = 0;
        o.push(if invisible(c) { '\u{fffd}' } else { c });
    }
    o.into()
}

// ----------------------------------------------------------- cibles exactes

/// Win32 supprime les points et espaces finaux : « a.txt. » designerait
/// « a.txt », et l'operation toucherait un autre fichier que celui choisi.
pub fn check_exact(path: &str) -> windows::core::Result<()> {
    // Tout le chemin : « C:\x.\a » designerait aussi « C:\x\a ».
    let vague = path.split(['\\', '/']).any(|n| n.ends_with(['.', ' ']));
    if vague && !path.starts_with("::") && !path.starts_with("shell:") {
        return Err(windows::core::Error::new(E_INVALIDARG, "Le nom de cet élément finit par un point ou un espace : Windows le confondrait avec un autre."));
    }
    Ok(())
}

/// Programmes que l'interface peut lancer par leur nom, toujours par un
/// chemin complet : un faux `wt.exe` du dossier affiche serait sinon choisi.
pub fn program_path(name: &str) -> Option<PathBuf> {
    let sys = system32();
    let apps = known_dir(&windows::Win32::UI::Shell::FOLDERID_LocalAppData).map(|p| p.join("Microsoft\\WindowsApps"));
    let pf = known_dir(&windows::Win32::UI::Shell::FOLDERID_ProgramFiles);
    let v = match name {
        "cmd" => vec![Some(sys.join("cmd.exe"))],
        "powershell" => vec![Some(sys.join("WindowsPowerShell\\v1.0\\powershell.exe"))],
        "pwsh" => vec![pf.map(|p| p.join("PowerShell\\7\\pwsh.exe")), apps.map(|a| a.join("pwsh.exe"))],
        "wt" => vec![apps.map(|a| a.join("wt.exe")), Some(sys.join("WindowsPowerShell\\v1.0\\powershell.exe"))],
        _ => vec![],
    };
    // symlink_metadata : les alias de WindowsApps ne se laissent pas suivre.
    v.into_iter().flatten().find(|p| std::fs::symlink_metadata(p).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn w(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    #[test]
    fn spots_remote_paths() {
        for s in [r"\\pirate.com\a\x.ico", "//pirate.com/a", r"\/pirate\a", r"\\?\UNC\pirate\a", r"\\?\GLOBALROOT\Device\Mup\p\a", r"\\.\UNC\p\a", "file://p/a", "%LogonServer%.p.com\\a"] {
            assert!(mentions_remote(s.as_bytes()), "{s}");
            assert!(mentions_remote(&w(s)), "{s} (UTF-16)");
            let mut odd = vec![7u8];
            odd.extend(w(s));
            assert!(mentions_remote(&odd), "{s} (UTF-16 decale)");
        }
        for s in [r"C:\Program Files\a.exe", r"\\?\C:\long\a.exe", "%SystemRoot%\\system32\\imageres.dll", "--app=https://exemple.fr/x"] {
            assert!(!mentions_remote(s.as_bytes()), "{s}");
            assert!(!mentions_remote(&w(s)), "{s}");
        }
    }

    #[test]
    fn url_icons() {
        assert!(url_is_safe(b"[InternetShortcut]\r\nURL=https://a.fr/\r\nIconFile=C:\\x\\a.ico\r\n"));
        assert!(!url_is_safe(b"[InternetShortcut]\r\nURL=https://a.fr/\r\n[InternetShortcut.W]\r\nIconFile=+AFwAXA-p+AFw-a.ico\r\n"));
        for s in ["IconFile=\\\\p\\a.ico", "IconFile=//p/a.ico", "ICONFILE = http://p/a.ico", "URL=file://p/a"] {
            assert!(!url_is_safe(format!("[InternetShortcut]\r\n{s}\r\n").as_bytes()), "{s}");
            assert!(!url_is_safe(&w(&format!("[InternetShortcut]\r\n{s}\r\n"))), "{s}");
        }
    }

    #[test]
    fn disguises() {
        for s in ["facture.pdf.exe", "Facture.PDF   .scr", "a\u{202e}fdp.exe", "photo.jpg.lnk", "releve            .exe", "x.docx.js"] {
            assert!(is_disguised(s), "{s}");
        }
        for s in ["setup.exe", "Mon Raccourci.lnk", "facture.pdf", "archive.tar.gz", "v1.2.exe", "", ".", "é.exe", "a      b.txt"] {
            assert!(!is_disguised(s), "{s}");
        }
        assert_eq!(visible_name("normal é 👨‍👩‍👧.txt"), "normal é 👨‍👩‍👧.txt");
        assert_eq!(visible_name("a\u{202e}fdp.exe"), "a\u{fffd}fdp.exe");
        assert!(visible_name(&format!("a.pdf{}.exe", " ".repeat(200))).chars().count() < 25);
    }

    /// Un lien local qui passe par un second lien, lui vers le reseau.
    #[test]
    fn chained_links() {
        use std::os::windows::fs::symlink_dir;
        let d = std::env::temp_dir().join(format!("exprs-liens-{}", std::process::id()));
        std::fs::create_dir_all(d.join("vrai\\sous")).unwrap();
        let ok = std::process::Command::new(system32().join("cmd.exe")).args(["/d", "/c", "mklink", "/J"]).args([d.join("j"), d.join("vrai")]).output().unwrap();
        assert!(ok.status.success());
        assert!(!leads_away(&d.join("vrai")) && !leads_away(&d.join("j")));
        // Sans mode developpeur, Windows refuse les liens symboliques.
        if symlink_dir("\\\\127.0.0.1\\rien", d.join("net")).is_ok() {
            symlink_dir(d.join("net\\sous"), d.join("a")).unwrap();
            symlink_dir("j\\sous", d.join("b")).unwrap();
            symlink_dir("c", d.join("c")).unwrap();
            assert!(leads_away(&d.join("net")) && leads_away(&d.join("a")) && leads_away(&d.join("c")));
            assert!(!leads_away(&d.join("b")));
        } else {
            eprintln!("liens symboliques refuses : partie reseau non testee");
        }
        for l in ["a", "b", "c", "net", "j"] {
            let _ = std::fs::remove_dir(d.join(l));
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn exact_names() {
        assert!(check_exact("C:\\a\\b.txt").is_ok() && check_exact("C:\\").is_ok() && check_exact("C:\\a\\").is_ok());
        assert!(check_exact("C:\\a\\b.txt.").is_err() && check_exact("C:\\a\\b ").is_err());
        assert!(check_exact("C:\\a.\\b").is_err() && check_exact("C:\\a \\b.txt").is_err() && check_exact("C:\\.a\\b").is_ok());
    }

    #[test]
    fn remote_or_not() {
        for s in [r"\\s\p", r"\\?\UNC\s\p", r"\\.\pipe\x", "//s/p"] {
            assert!(is_remote(Path::new(s)), "{s}");
        }
        for s in [r"C:\a", r"\\?\C:\a", "relatif", ""] {
            assert!(!is_remote(Path::new(s)), "{s}");
        }
    }

    #[test]
    fn programs_are_absolute() {
        for n in ["cmd", "powershell", "wt"] {
            assert!(program_path(n).unwrap().is_absolute());
        }
        assert!(program_path("calc").is_none());
    }
}
