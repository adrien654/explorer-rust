//! Installation, mise a jour et retrait complets, dans un dossier temporaire
//! et une cle de registre de test.
use installateur::*;
use std::path::PathBuf;
use windows::Win32::System::Registry::*;
use windows::core::HSTRING;

fn value(p: &Places, name: &str) -> Option<String> {
    let mut b = [0u16; 600];
    let mut n = 1200u32;
    let r = unsafe { RegGetValueW(p.hive, &HSTRING::from(&p.key), &HSTRING::from(name), RRF_RT_REG_SZ, None, Some(b.as_mut_ptr() as *mut _), Some(&mut n)) };
    r.is_ok().then(|| String::from_utf16_lossy(&b[..n as usize / 2 - 1]))
}

#[test]
fn install_update_remove() {
    harden();
    let root = std::env::temp_dir().join(format!("exprs-setup-{}", std::process::id()));
    let d = |n: &str| -> PathBuf {
        let p = root.join(n);
        std::fs::create_dir_all(&p).unwrap();
        p
    };
    let p = Places {
        start_menu: d("menu"),
        desktop: d("bureau"),
        program: root.join("Program Files\\Explorateur RS"),
        hive: HKEY_CURRENT_USER,
        key: format!("Software\\ExplorateurRS-test-{}", std::process::id()),
    };
    // Un vrai programme, pour pouvoir le remplacer pendant qu'il tourne.
    let ping = std::fs::read("C:\\Windows\\System32\\ping.exe").unwrap();
    install(&p, &ping, b"retrait 1", true).unwrap();
    assert_eq!(std::fs::read(p.app()).unwrap(), ping);
    assert!(p.start_menu.join("Explorateur RS.lnk").exists() && p.desktop.join("Explorateur RS.lnk").exists());
    assert_eq!(value(&p, "DisplayVersion").as_deref(), Some(VERSION));
    let un = p.program.join("desinstaller.exe");
    assert_eq!(value(&p, "QuietUninstallString").unwrap(), format!("\"{}\" /S", un.display()));
    assert!(!running(&p));

    let mut c = std::process::Command::new(p.app()).args(["-n", "30", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
    assert!(running(&p));
    install(&p, b"version 2", b"retrait 2", false).unwrap();
    assert_eq!(std::fs::read(p.app()).unwrap(), b"version 2");
    c.kill().unwrap();
    c.wait().unwrap();

    // Un fichier etranger est conserve, et empeche donc de retirer le dossier.
    std::fs::write(p.program.join("a moi.txt"), "x").unwrap();
    uninstall(&p).unwrap();
    let left: Vec<_> = std::fs::read_dir(&p.program).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(left, ["a moi.txt"]);
    assert_eq!(value(&p, "DisplayName"), None);
    assert_eq!(std::fs::read_dir(&p.desktop).unwrap().count() + std::fs::read_dir(&p.start_menu).unwrap().count(), 0);

    std::fs::remove_file(p.program.join("a moi.txt")).unwrap();
    install(&p, b"3", b"3", false).unwrap();
    uninstall(&p).unwrap();
    assert!(!p.program.exists());

    // Retrait differe : ce qui est encore verrouille part juste apres.
    install(&p, b"4", b"4", false).unwrap();
    uninstall(&p).unwrap();
    std::fs::create_dir_all(&p.program).unwrap();
    let old = p.program.join("desinstaller.ancien0");
    std::fs::write(&old, &ping).unwrap();
    // Le desinstalleur reste ouvert plus longtemps que la premiere attente.
    let mut c = std::process::Command::new(&old).args(["-n", "6", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
    finish_later(&p);
    c.wait().unwrap();
    assert!(old.exists(), "encore verrouille jusqu'ici");
    let t = std::time::Instant::now();
    while p.program.exists() && t.elapsed().as_secs() < 10 {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert!(!p.program.exists(), "dossier oublie");
    std::fs::remove_dir_all(&root).unwrap();
}
