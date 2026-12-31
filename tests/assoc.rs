//! Option « par defaut », sur une cle de registre de test.
use explorer_lib::shell::assoc::*;
use std::path::Path;
use windows::Win32::System::Registry::*;
use windows::core::HSTRING;

fn set(key: &str, name: &str, v: &str) {
    let b: Vec<u16> = v.encode_utf16().chain([0]).collect();
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name), REG_SZ.0, Some(b.as_ptr() as *const _), b.len() as u32 * 2).ok().unwrap() }
}
fn get(key: &str) -> Option<String> {
    let mut b = [0u16; 400];
    let mut n = 800;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(key), None, RRF_RT_REG_SZ, None, Some(b.as_mut_ptr() as *mut _), Some(&mut n)) };
    r.is_ok().then(|| String::from_utf16_lossy(&b[..n as usize / 2 - 1]))
}
fn exists(key: &str) -> bool {
    let mut k = HKEY::default();
    unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(key), None, KEY_READ, &mut k).is_ok() && RegCloseKey(k).is_ok() }
}

#[test]
fn enable_then_disable_leaves_nothing() {
    let base = format!("Software\\ExplorateurRS-assoc-{}", std::process::id());
    let c = format!("{base}\\Classes");
    let exe = Path::new(r"C:\Program Files\Explorateur RS\explorer-rs.exe");
    let u = HKEY_CURRENT_USER;
    enable(u, &c, exe).unwrap();
    assert!(is_default(u, &c, exe));
    assert_eq!(get(&format!("{c}\\Directory\\shell\\open\\command")).unwrap(), r#""C:\Program Files\Explorateur RS\explorer-rs.exe" --open "%1""#);
    // Deux fois de suite, puis retrait : aucune trace.
    enable(u, &c, exe).unwrap();
    disable(u, &c).unwrap();
    assert!(!is_default(u, &c, exe));
    for k in ["Directory", "Drive", "CLSID\\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}"] {
        assert!(!exists(&format!("{c}\\{k}")), "{k}");
    }

    // Les verbes d'autres logiciels et le choix d'avant sont conserves.
    let shell = format!("{c}\\Directory\\shell");
    set(&shell, "", "none");
    set(&format!("{shell}\\editeur\\command"), "", "editeur.exe");
    enable(u, &c, exe).unwrap();
    enable(u, &c, exe).unwrap();
    disable(u, &c).unwrap();
    assert_eq!(get(&shell).as_deref(), Some("none"));
    assert_eq!(get(&format!("{shell}\\editeur\\command")).as_deref(), Some("editeur.exe"));
    assert!(!exists(&format!("{shell}\\open")));

    // Un concurrent deja choisi n'est ni ecrase, ni efface.
    let other = format!("{shell}\\open\\command");
    set(&other, "", "autre.exe \"%1\"");
    assert!(enable(u, &c, exe).is_err());
    disable(u, &c).unwrap();
    assert_eq!(get(&other).as_deref(), Some("autre.exe \"%1\""));
    assert!(!exists(&format!("{c}\\Drive")));
    unsafe { RegDeleteTreeW(u, &HSTRING::from(&base)).ok().unwrap() };
}

/// Windows lance lui-meme la commande, lue dans la cle de test : le dossier
/// ouvert doit etre exactement celui demande.
#[cfg(feature = "uitest")]
#[test]
fn windows_opens_the_right_folder() {
    use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::WaitForSingleObject;
    use windows::Win32::UI::Shell::*;
    use windows::core::{PCWSTR, w};

    let c = format!("Software\\ExplorateurRS-ouvre-{}", std::process::id());
    let u = HKEY_CURRENT_USER;
    enable(u, &c, Path::new(env!("CARGO_BIN_EXE_explorer-rs"))).unwrap();
    let root = std::env::temp_dir().join(format!("exprs-ouvre-{}", std::process::id()));
    let odd = root.join("a b, c & é;%TEMP% --gui ^x");
    std::fs::create_dir_all(&odd).unwrap();
    let script = root.join("s.txt");
    std::fs::write(&script, "wait 800\nquit\n").unwrap();
    unsafe {
        std::env::set_var("EXPLORER_RS_SCRIPT", &script);
        std::env::set_var("EXPLORER_RS_INACTIVE", "1");
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
    for (i, (kind, dir)) in [("Directory", odd.to_str().unwrap()), ("Drive", "C:\\")].into_iter().enumerate() {
        let data = root.join(format!("d{i}"));
        std::fs::create_dir(&data).unwrap();
        unsafe {
            std::env::set_var("EXPLORER_RS_DATA", &data);
            let mut k = HKEY::default();
            RegOpenKeyExW(u, &HSTRING::from(format!("{c}\\{kind}")), None, KEY_READ, &mut k).ok().unwrap();
            let f = HSTRING::from(dir);
            let mut s = SHELLEXECUTEINFOW {
                cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
                fMask: SEE_MASK_CLASSKEY | SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
                lpFile: PCWSTR(f.as_ptr()),
                lpVerb: w!("open"),
                hkeyClass: k,
                nShow: 4,
                ..Default::default()
            };
            ShellExecuteExW(&mut s).unwrap();
            let _ = RegCloseKey(k);
            assert_eq!(WaitForSingleObject(s.hProcess, 30_000), WAIT_OBJECT_0, "toujours ouvert");
            let _ = CloseHandle(s.hProcess);
        }
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(data.join("state.json")).unwrap()).unwrap();
        let tabs = v["tabs"].as_array().unwrap();
        assert_eq!(tabs.last().unwrap().as_str().unwrap().to_lowercase(), dir.to_lowercase(), "{tabs:?}");
    }
    disable(u, &c).unwrap();
    unsafe {
        let _ = RegDeleteTreeW(u, &HSTRING::from(&c));
    }
    std::fs::remove_dir_all(&root).unwrap();
}
