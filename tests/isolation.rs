//! Verifie les vrais processus enfants, dans un dossier temporaire.
use explorer_lib::shell::{host::*, ops::*, proto::*};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const EXE: &str = env!("CARGO_BIN_EXE_explorer-rs");
const T: Duration = Duration::from_secs(20);

struct Tmp(PathBuf);
impl Tmp {
    fn new(n: &str) -> Self {
        let p = std::env::temp_dir().join(format!("exprs-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Tmp(p)
    }
    fn file(&self, n: &str) -> String {
        let p = self.0.join(n);
        std::fs::write(&p, n).unwrap();
        p.to_string_lossy().into()
    }
    fn dir(&self, n: &str) -> String {
        let p = self.0.join(n);
        std::fs::create_dir_all(&p).unwrap();
        p.to_string_lossy().into()
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn op(o: Op) -> OpResult {
    run_isolated(Path::new(EXE), &o)
}
fn icon(p: &str) -> Req {
    Req::Icon { path: p.into(), size: 20, dir: true }
}

#[test]
fn worker_crash_is_survived() {
    let mut w = Resilient::new(EXE.into());
    assert!(w.call(&icon("C:\\Windows"), T).unwrap().0.ok);
    for _ in 0..2 {
        assert!(w.call(&Req::Crash, T).is_none());
        let (r, d) = w.call(&icon("C:\\Windows"), T).expect("un nouveau processus prend le relais");
        assert!(r.ok && d.len() == (r.w * r.h * 4) as usize);
    }
}

#[test]
fn worker_hang_is_killed() {
    let mut w = Resilient::new(EXE.into());
    let t = Instant::now();
    assert!(w.call(&Req::Hang, Duration::from_millis(500)).is_none());
    assert!(t.elapsed() < Duration::from_secs(5));
    assert!(w.call(&icon("C:\\Windows"), T).unwrap().0.ok);
}

#[test]
fn icons_and_names() {
    let mut w = Resilient::new(EXE.into());
    let (r, d) = w.call(&icon("C:\\Windows"), T).unwrap();
    assert_eq!((r.w, r.h), (20, 20));
    assert!(d.chunks(4).any(|p| p[3] > 0));
    assert!(r.type_name.is_some());
    let r = w.call(&Req::Icon { path: "C:\\inexistant\\a.txt".into(), size: 32, dir: false }, T).unwrap().0;
    assert!(r.ok, "icone generique pour un fichier disparu");
    assert!(!w.call(&Req::Thumb { path: "C:\\inexistant.png".into(), size: 96, cache_only: false }, T).unwrap().0.ok);
    for p in ["", "::", "\\\\?\\", "C:\\a|b", "💥"] {
        w.call(&icon(p), T).expect("chemin absurde sans plantage");
    }
}

#[test]
fn quick_access_is_listed() {
    let mut w = Resilient::new(EXE.into());
    let r = w.call(&Req::Enum { path: explorer_lib::loc::CLSID_QUICK.into() }, T).unwrap().0;
    assert!(r.ok);
    assert!(!w.call(&Req::Enum { path: "shell:::{00000000-0000-0000-0000-000000000000}".into() }, T).unwrap().0.ok);
}

#[test]
fn copy_move_rename_and_new_folder() {
    let t = Tmp::new("ops");
    let (a, d) = (t.file("à copier.txt"), t.dir("dest"));
    let r = op(Op::Copy { src: vec![a.clone()], dest: d.clone() });
    assert!(r.ok, "{r:?}");
    assert_eq!(std::fs::read_to_string(Path::new(&d).join("à copier.txt")).unwrap(), "à copier.txt");
    let r = op(Op::Copy { src: vec![a.clone()], dest: t.0.to_string_lossy().into() });
    let dup = r.done[0].1.clone().unwrap();
    assert!(r.ok && dup != a && Path::new(&dup).exists(), "copie sur place : {r:?}");
    let r = op(Op::Move { src: vec![dup.clone()], dest: d.clone() });
    assert!(r.ok && !Path::new(&dup).exists(), "{r:?}");
    let b = t.0.join("renommé.txt").to_string_lossy().into_owned();
    let r = op(Op::Pairs { pairs: vec![(a.clone(), b.clone())] });
    assert!(r.ok && Path::new(&b).exists() && !Path::new(&a).exists(), "{r:?}");
    let r = op(Op::Pairs { pairs: vec![(b.clone(), format!("{d}\\deplacé.txt"))] });
    assert!(r.ok && Path::new(&d).join("deplacé.txt").exists(), "{r:?}");
    let r = op(Op::NewFolder { dir: d.clone(), name: "Nouveau".into() });
    assert!(r.ok && Path::new(&d).join("Nouveau").is_dir(), "{r:?}");
}

#[test]
fn recycle_then_restore() {
    let t = Tmp::new("bin");
    let a = t.file("corbeille-test.txt");
    let r = op(Op::Delete { src: vec![a.clone()], permanent: false });
    assert!(r.ok && !Path::new(&a).exists(), "{r:?}");
    let binned = r.done[0].1.clone().expect("chemin dans la corbeille");
    let r = op(Op::Restore { binned: vec![binned] });
    assert!(r.ok && Path::new(&a).exists(), "{r:?}");
}

#[test]
fn failures_are_reported_not_fatal() {
    let t = Tmp::new("err");
    let d = t.dir("d");
    let r = op(Op::Copy { src: vec!["C:\\inexistant\\x".into()], dest: d });
    assert!(!r.ok && r.error.is_some(), "{r:?}");
    let r = run_isolated(Path::new("C:\\pas\\la.exe"), &Op::Open { path: "x".into() });
    assert!(!r.ok && r.error.is_some());
}

/// Les noms de types sont ceux de Windows, malgre les droits reduits.
#[test]
fn type_names_match_windows() {
    use windows::Win32::{Storage::FileSystem::*, UI::Shell::*};
    for start in [Worker::spawn_types, Worker::spawn] {
        let mut w = start(Path::new(EXE)).unwrap();
        for e in ["txt", "ini", "png", "zip", "dll", "inconnu"] {
            let mut i = SHFILEINFOW::default();
            unsafe {
                let n = windows::core::HSTRING::from(format!("a.{e}"));
                SHGetFileInfoW(&n, FILE_ATTRIBUTE_NORMAL, Some(&mut i), size_of::<SHFILEINFOW>() as u32, SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES);
            }
            let want = String::from_utf16_lossy(&i.szTypeName);
            let r = w.call(&Req::Ext { ext: e.into(), size: 32 }, T).unwrap().0;
            assert_eq!(r.type_name.as_deref(), Some(want.trim_end_matches('\0')), "{e}");
        }
    }
}
