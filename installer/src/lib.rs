//! Pose et retrait des fichiers, raccourcis et cles de registre.
//! Tout passe par `Places`, pour que les tests n'aillent jamais dans le vrai
//! dossier Program Files.
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemInformation::*;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, Interface, PCWSTR, w};

/// Le meme code que l'explorateur : ce qu'il ecrit, on sait le retirer.
#[path = "../../src/shell/assoc.rs"]
pub mod assoc;

pub const NAME: &str = "Explorateur RS";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const APP: &str = "explorer-rs.exe";
const REMOVER: &str = "desinstaller.exe";

pub struct Places {
    pub program: PathBuf,
    pub start_menu: PathBuf,
    pub desktop: PathBuf,
    /// Racine et chemin de la cle « Applications installees ».
    pub hive: HKEY,
    pub key: String,
}

type Res<T> = Result<T, String>;

fn known(id: &windows::core::GUID) -> Res<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).map_err(|e| e.to_string())?;
        let s = p.to_string().map_err(|e| e.to_string());
        CoTaskMemFree(Some(p.0 as *const _));
        s.map(PathBuf::from)
    }
}

impl Places {
    /// Pour tous les comptes. Program Files n'est modifiable que par un
    /// administrateur : un logiciel malveillant ne peut pas y remplacer l'exe.
    pub fn real() -> Res<Self> {
        Ok(Places {
            program: known(&FOLDERID_ProgramFiles)?.join(NAME),
            start_menu: known(&FOLDERID_CommonPrograms)?,
            desktop: known(&FOLDERID_PublicDesktop)?,
            hive: HKEY_LOCAL_MACHINE,
            key: r"Software\Microsoft\Windows\CurrentVersion\Uninstall\ExplorateurRS".into(),
        })
    }
    pub fn app(&self) -> PathBuf {
        self.program.join(APP)
    }
    fn link(dir: &Path) -> PathBuf {
        dir.join(format!("{NAME}.lnk"))
    }
}

/// Le setup est souvent lance depuis Telechargements : aucune DLL ne doit
/// etre prise a cote de lui.
pub fn harden() {
    unsafe {
        let _ = SetDllDirectoryW(w!(""));
        let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
        let _ = std::env::set_current_dir(system_dir(false));
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    }
}

fn system_dir(windows: bool) -> PathBuf {
    let mut b = [0u16; 300];
    let n = unsafe { if windows { GetSystemWindowsDirectoryW(Some(&mut b)) } else { GetSystemDirectoryW(Some(&mut b)) } } as usize;
    String::from_utf16_lossy(&b[..n.min(b.len())]).into()
}

/// Libere le nom `p`, meme si le programme est en cours d'execution.
fn set_aside(p: &Path) -> Res<()> {
    if std::fs::symlink_metadata(p).is_err() || std::fs::remove_file(p).is_ok() {
        return Ok(());
    }
    // Un exe lance ne peut pas etre supprime, mais peut etre renomme. Seul ce
    // nouveau nom est promis a la suppression : une reinstallation avant le
    // redemarrage ne risque rien.
    let old = (0..100).map(|i| p.with_extension(format!("ancien{i}"))).find(|o| !o.exists()).ok_or("Trop d'anciennes versions en attente.")?;
    std::fs::rename(p, &old).map_err(|e| format!("{} : {e}", p.display()))?;
    unsafe {
        let _ = MoveFileExW(&HSTRING::from(old.as_os_str()), PCWSTR::null(), MOVEFILE_DELAY_UNTIL_REBOOT);
    }
    Ok(())
}

fn put(p: &Path, data: &[u8]) -> Res<()> {
    let err = |e: std::io::Error| format!("{} : {e}", p.display());
    let new = p.with_extension("nouveau");
    let _ = std::fs::remove_file(&new);
    // D'abord tout ecrire : un disque plein laisse la version precedente intacte.
    std::fs::write(&new, data).map_err(err)?;
    set_aside(p).and_then(|_| std::fs::rename(&new, p).map_err(err)).inspect_err(|_| {
        let _ = std::fs::remove_file(&new);
    })
}

fn shortcut(link: &Path, target: &Path) -> Res<()> {
    let make = || unsafe {
        let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        l.SetPath(&HSTRING::from(target.as_os_str()))?;
        l.SetDescription(&HSTRING::from("Explorateur de fichiers"))?;
        l.cast::<IPersistFile>()?.Save(&HSTRING::from(link.as_os_str()), true)
    };
    make().map_err(|e: windows::core::Error| format!("Raccourci {} : {}", link.display(), e.message()))
}

fn register(p: &Places, size: usize) -> Res<()> {
    let q = |s: &Path| format!("\"{}\"", s.display());
    let un = p.program.join(REMOVER);
    let text = [
        ("DisplayName", NAME.into()),
        ("DisplayVersion", VERSION.into()),
        ("DisplayIcon", p.app().display().to_string()),
        ("Publisher", NAME.into()),
        ("InstallLocation", p.program.display().to_string()),
        ("UninstallString", q(&un)),
        ("QuietUninstallString", format!("{} /S", q(&un))),
    ];
    let numbers = [("NoModify", 1), ("NoRepair", 1), ("EstimatedSize", (size / 1024) as u32)];
    let run = || unsafe {
        let mut k = HKEY::default();
        RegCreateKeyExW(p.hive, &HSTRING::from(&p.key), None, None, REG_OPTION_NON_VOLATILE, KEY_WRITE, None, &mut k, None).ok()?;
        let r = (|| {
            for (n, v) in &text {
                let b: Vec<u8> = v.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
                RegSetValueExW(k, &HSTRING::from(*n), None, REG_SZ, Some(&b)).ok()?;
            }
            for (n, v) in numbers {
                RegSetValueExW(k, &HSTRING::from(n), None, REG_DWORD, Some(&v.to_le_bytes())).ok()?;
            }
            Ok(())
        })();
        let _ = RegCloseKey(k);
        r
    };
    run().map_err(|e: windows::core::Error| format!("Registre : {}", e.message()))
}

pub fn install(p: &Places, app: &[u8], remover: &[u8], desktop: bool) -> Res<()> {
    std::fs::create_dir_all(&p.program).map_err(|e| format!("{} : {e}", p.program.display()))?;
    if std::fs::symlink_metadata(&p.program).map_err(|e| e.to_string())?.file_type().is_symlink() {
        return Err(format!("{} est un lien vers un autre dossier : installation refusée.", p.program.display()));
    }
    put(&p.app(), app)?;
    put(&p.program.join(REMOVER), remover)?;
    shortcut(&Places::link(&p.start_menu), &p.app())?;
    if desktop {
        shortcut(&Places::link(&p.desktop), &p.app())?;
    }
    register(p, app.len() + remover.len())
}

/// L'explorateur installe est-il ouvert ?
pub fn running(p: &Places) -> bool {
    let r = std::fs::OpenOptions::new().write(true).open(p.app());
    // 32 : fichier utilise ; 1224 / 5 selon la facon dont il est charge.
    r.is_err_and(|e| e.kind() != std::io::ErrorKind::NotFound)
}

/// Ne retire que ce que l'installation a pose, nom par nom.
pub fn uninstall(p: &Places) -> Res<()> {
    for l in [&p.start_menu, &p.desktop] {
        let _ = std::fs::remove_file(Places::link(l));
    }
    set_aside(&p.app())?;
    set_aside(&p.program.join(REMOVER))?;
    if let Ok(rd) = std::fs::read_dir(&p.program) {
        for e in rd.flatten().filter(|e| leftover(&e.path())) {
            let _ = std::fs::remove_file(e.path());
        }
    }
    unsafe {
        let _ = RegDeleteKeyExW(p.hive, &HSTRING::from(&p.key), KEY_WOW64_64KEY.0, None);
    }
    // Echoue s'il reste des fichiers qui ne sont pas a nous : on les garde.
    let _ = std::fs::remove_dir(&p.program);
    Ok(())
}

fn leftover(p: &Path) -> bool {
    p.extension().is_some_and(|x| x.to_string_lossy().starts_with("ancien"))
}

/// Le desinstalleur tourne encore : une commande differee efface son fichier,
/// en reessayant une trentaine de secondes s'il tarde a se fermer.
pub fn finish_later(p: &Places) {
    let Ok(rd) = std::fs::read_dir(&p.program) else { return };
    let dels: String = rd.flatten().map(|e| e.path()).filter(|e| leftover(e)).map(|e| format!("del /f /q \"{}\" & ", e.display())).collect();
    let sys = system_dir(false);
    let (ping, dir) = (sys.join("ping.exe"), p.program.display());
    // `rd` ne retire qu'un dossier vide : une reinstallation ne risque rien.
    let line = format!("/d /c \"for /l %i in (1,1,30) do @if exist \"{dir}\" (\"{}\" -n 2 127.0.0.1 >nul & {dels}rd \"{dir}\")\"", ping.display());
    let _ = std::process::Command::new(sys.join("cmd.exe")).raw_arg(line).creation_flags(0x0800_0000).spawn();
}

/// Rend les dossiers a l'Explorateur de Windows. Le desinstalleur peut tourner
/// sous un autre compte (administrateur) : on passe tous les comptes ouverts.
pub fn restore_default() -> Res<()> {
    let mut out = assoc::disable(HKEY_CURRENT_USER, assoc::CLASSES);
    for i in 0.. {
        let mut b = [0u16; 256];
        let mut n = b.len() as u32;
        if unsafe { RegEnumKeyExW(HKEY_USERS, i, Some(windows::core::PWSTR(b.as_mut_ptr())), &mut n, None, None, None, None) }.is_err() {
            break;
        }
        let sid = String::from_utf16_lossy(&b[..n as usize]);
        if (sid.starts_with("S-1-5-21-") || sid.starts_with("S-1-12-1-")) && !sid.ends_with("_Classes") {
            out = out.and(assoc::disable(HKEY_USERS, &format!(r"{sid}\{}", assoc::CLASSES)));
        }
    }
    out
}

/// Reglages du compte courant : les fichiers connus, rien d'autre.
pub fn forget_settings() {
    if let Ok(d) = known(&FOLDERID_LocalAppData) {
        let d = d.join("ExplorerRs");
        for f in ["state.json", "state.bak", "explorer.log", "explorer.old.log"] {
            let _ = std::fs::remove_file(d.join(f));
        }
        let _ = std::fs::remove_file(d.join(r"maj\Explorateur-RS-Setup.exe"));
        let _ = std::fs::remove_dir(d.join("maj"));
        let _ = std::fs::remove_dir(d);
    }
}

/// Lance l'explorateur sans lui transmettre nos droits d'administrateur :
/// c'est le bureau de l'utilisateur qui l'ouvre.
pub fn launch(p: &Places) {
    let _ = std::process::Command::new(system_dir(true).join("explorer.exe")).arg(p.app()).spawn();
}

pub fn quiet() -> bool {
    std::env::args().skip(1).any(|a| a.eq_ignore_ascii_case("/S"))
}

/// Boite de dialogue de Windows ; renvoie (bouton principal, case cochee).
pub fn ask(title: &str, text: &str, yes: Option<&str>, check: Option<&str>, error: bool) -> (bool, bool) {
    let caption = HSTRING::from(NAME);
    let (title, text, yes_h, check_h) = (HSTRING::from(title), HSTRING::from(text), HSTRING::from(yes.unwrap_or("")), HSTRING::from(check.unwrap_or("")));
    const GO: i32 = 100;
    let buttons = [TASKDIALOG_BUTTON { nButtonID: GO, pszButtonText: PCWSTR(yes_h.as_ptr()) }];
    let mut c = TASKDIALOGCONFIG {
        cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
        dwFlags: TDF_ALLOW_DIALOG_CANCELLATION | TDF_SIZE_TO_CONTENT,
        dwCommonButtons: if yes.is_some() && !error { TDCBF_CANCEL_BUTTON } else { TDCBF_CLOSE_BUTTON },
        pszWindowTitle: PCWSTR(caption.as_ptr()),
        pszMainInstruction: PCWSTR(title.as_ptr()),
        pszContent: PCWSTR(text.as_ptr()),
        ..Default::default()
    };
    if yes.is_some() {
        c.cButtons = 1;
        c.pButtons = buttons.as_ptr();
        c.nDefaultButton = GO;
    }
    if check.is_some() {
        c.pszVerificationText = PCWSTR(check_h.as_ptr());
    }
    c.Anonymous1.pszMainIcon = if error { TD_ERROR_ICON } else { TD_INFORMATION_ICON };
    let (mut b, mut v) = (0, windows::core::BOOL(0));
    let r = unsafe { TaskDialogIndirect(&c, Some(&mut b), None, Some(&mut v)) };
    if r.is_err() {
        let flags = if yes.is_some() { MB_OKCANCEL } else { MB_OK };
        return (unsafe { MessageBoxW(None, &text, &title, flags) } == IDOK && yes.is_some(), false);
    }
    (b == GO, v.as_bool())
}
