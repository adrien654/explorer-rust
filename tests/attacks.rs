//! Fichiers pieges contre les vrais processus.
use explorer_lib::archive;
use explorer_lib::shell::{host::*, ops::*, proto::*, secure::*};
use std::path::{Path, PathBuf};
use std::time::Duration;
use windows::Win32::System::Threading::*;

const EXE: &str = env!("CARGO_BIN_EXE_explorer-rs");
const T: Duration = Duration::from_secs(20);

struct Tmp(PathBuf);
impl Tmp {
    fn new(n: &str) -> Self {
        let p = std::env::temp_dir().join(format!("exprs-sec-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Tmp(p)
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Faux serveur : un tube joint par un vrai chemin reseau (`\\localhost\...`).
/// Toute ouverture du chemin, meme en lecture, compte comme une fuite.
struct Trap {
    name: String,
    hits: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}
impl Trap {
    fn new() -> Self {
        use windows::Win32::{Foundation::*, Storage::FileSystem::*, System::Pipes::*};
        let name = format!("exprs-piege-{}", std::process::id());
        let hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (h, n) = (hits.clone(), windows::core::HSTRING::from(format!("\\\\.\\pipe\\{name}.ico")));
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || unsafe {
            loop {
                let p = CreateNamedPipeW(&n, PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, 64, 64, 0, None);
                let _ = tx.send(());
                if p.is_invalid() {
                    return;
                }
                let r = ConnectNamedPipe(p, None);
                if r.is_ok() || GetLastError() == ERROR_PIPE_CONNECTED {
                    h.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
                let _ = DisconnectNamedPipe(p);
                let _ = CloseHandle(p);
            }
        });
        rx.recv().unwrap();
        Trap { name, hits }
    }
    fn icon(&self) -> String {
        format!("\\\\localhost\\pipe\\{}.ico", self.name)
    }
    fn hits(&self) -> usize {
        std::thread::sleep(Duration::from_millis(400));
        self.hits.load(std::sync::atomic::Ordering::SeqCst)
    }
}

/// Ce que ferait un explorateur sans precaution.
fn naive_icon(path: &Path) {
    use windows::Win32::{Foundation::SIZE, System::Com::*, UI::Shell::*};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if let Ok(f) = SHCreateItemFromParsingName::<_, _, IShellItemImageFactory>(&windows::core::HSTRING::from(path), None) {
            let _ = f.GetImage(SIZE { cx: 32, cy: 32 }, SIIGBF_ICONONLY);
        }
    }
}

// ------------------------------------------------------------ cloisonnement

#[test]
fn workers_run_at_low_integrity_and_die_with_us() {
    let mut w = Worker::spawn(Path::new(EXE)).unwrap();
    let r = w.call(&Req::Icon { path: system32().join("cmd.exe").to_string_lossy().into(), size: 32, dir: false }, T).unwrap().0;
    assert!(r.ok, "les icones marchent dans la cloison");
    assert_eq!(integrity(w.process()), Some(0x1000));
    assert_eq!(integrity(unsafe { GetCurrentProcess() }), Some(0x2000), "le test lui-meme n'est pas cloisonne");
    let mut child = 0u32;
    unsafe { GetProcessMitigationPolicy(w.process(), ProcessChildProcessPolicy, &mut child as *mut u32 as *mut _, 4).unwrap() };
    assert_eq!(child & 1, 1, "aucun processus enfant");

    // Celui des types a des droits normaux : il ne doit toucher aucun fichier.
    let mut t = Worker::spawn_types(Path::new(EXE)).unwrap();
    assert!(t.call(&Req::Ext { ext: "txt".into(), size: 32 }, T).unwrap().0.ok);
    let win = system32().to_string_lossy().into_owned();
    for r in [Req::Icon { path: win.clone(), size: 32, dir: true }, Req::Thumb { path: win.clone(), size: 32, cache_only: false }, Req::Enum { path: win.clone() }] {
        assert!(!t.call(&r, T).unwrap().0.ok, "{r:?}");
    }
}

#[test]
fn opened_programs_are_not_restricted_by_us() {
    // Les limites de nos processus ne doivent pas deteindre sur ce qu'on lance.
    harden();
    let mut c = std::process::Command::new(system32().join("ping.exe")).args(["-n", "4", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
    let mut v = 0u32;
    use std::os::windows::io::AsRawHandle;
    let r = unsafe { GetProcessMitigationPolicy(windows::Win32::Foundation::HANDLE(c.as_raw_handle()), ProcessImageLoadPolicy, &mut v as *mut u32 as *mut _, 4) };
    let _ = c.kill();
    r.unwrap();
    assert_eq!(v, 0);
}

// ----------------------------------------------------- fuite vers un serveur

#[test]
fn browsing_never_contacts_a_server() {
    let (t, trap) = (Tmp::new("net"), Trap::new());
    let u = trap.icon();
    let w16 = |s: &str| s.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
    let f = |n: &str, b: &[u8]| std::fs::write(t.0.join(n), b).unwrap();
    f("a.url", format!("[InternetShortcut]\r\nURL=file://{u}\r\nIconFile={u}\r\nIconIndex=0\r\n").as_bytes());
    f("b.url", format!("[InternetShortcut]\r\nURL=https://exemple.fr\r\nIconFile=http://127.0.0.1:9/a.ico\r\nIconIndex=0\r\n").as_bytes());
    f("c.library-ms", format!("<?xml version=\"1.0\"?><libraryDescription xmlns=\"http://schemas.microsoft.com/windows/2009/library\"><iconReference>{u}</iconReference><searchConnectorDescriptionList><searchConnectorDescription><simpleLocation><url>{u}</url></simpleLocation></searchConnectorDescription></searchConnectorDescriptionList></libraryDescription>").as_bytes());
    f("d.scf", format!("[Shell]\r\nIconFile={u}\r\n").as_bytes());
    f("e.htm", b"<img src=\"http://127.0.0.1:9/x.png\">");
    f("f.lnk", &{
        // Raccourci minimal : HasIconLocation | IsUnicode, icone distante.
        let mut b = vec![0x4C, 0, 0, 0, 0x01, 0x14, 0x02, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
        b.extend(0x0000_00C0u32.to_le_bytes());
        b.resize(0x4C, 0);
        b[0x3C] = 1;
        let icon = format!("{u}");
        b.extend((icon.encode_utf16().count() as u16).to_le_bytes());
        b.extend(w16(&icon));
        b.extend([0; 4]);
        b
    });
    let d = t.0.join("Dossier");
    std::fs::create_dir(&d).unwrap();
    std::fs::write(d.join("desktop.ini"), format!("[.ShellClassInfo]\r\nIconResource={u},0\r\nLocalizedResourceName=@{u},-1\r\n")).unwrap();
    let _ = std::process::Command::new("attrib").arg("+r").arg(&d).status();

    let mut w = Resilient::new(EXE.into());
    for e in std::fs::read_dir(&t.0).unwrap().flatten() {
        let (path, dir) = (e.path().to_string_lossy().into_owned(), e.path().is_dir());
        w.call(&Req::Icon { path: path.clone(), size: 32, dir }, T).unwrap_or_else(|| panic!("{path}"));
        w.call(&Req::Thumb { path: path.clone(), size: 96, cache_only: false }, T).unwrap_or_else(|| panic!("{path}"));
    }
    assert_eq!(trap.hits(), 0, "un simple affichage a contacte le serveur");
    for n in ["a.url", "b.url", "c.library-ms", "d.scf", "f.lnk"] {
        assert!(!safe_to_touch(&t.0.join(n).to_string_lossy(), false), "{n}");
    }
    assert!(!safe_to_touch(&d.to_string_lossy(), true));
    // Le piege fonctionne-t-il vraiment ? Sans quoi ce test ne prouve rien.
    let _ = std::fs::File::open(&u);
    assert!(trap.hits() > 0, "le piege ne detecte rien");
    for n in ["a.url", "c.library-ms", "d.scf", "f.lnk", "Dossier"] {
        let before = trap.hits();
        naive_icon(&t.0.join(n));
        println!("sans protection, {n} : {} connexion(s)", trap.hits() - before);
    }
    let _ = std::process::Command::new("attrib").arg("-r").arg(&d).status();
}

// ---------------------------------------------------------------- archives

/// Fabrique un .tar entree par entree : `tar.exe` refuserait ces noms.
fn tarball(items: &[(&str, u8, &str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, kind, link, data) in items {
        let mut h = [0u8; 512];
        h[..name.len()].copy_from_slice(name.as_bytes());
        h[100..108].copy_from_slice(b"0000644\0");
        h[108..116].copy_from_slice(b"0000000\0");
        h[116..124].copy_from_slice(b"0000000\0");
        h[124..136].copy_from_slice(format!("{:011o}\0", data.len()).as_bytes());
        h[136..148].copy_from_slice(b"14000000000\0");
        h[148..156].copy_from_slice(b"        ");
        h[156] = *kind;
        h[157..157 + link.len()].copy_from_slice(link.as_bytes());
        h[257..265].copy_from_slice(b"ustar\x0000");
        let sum: u32 = h.iter().map(|b| *b as u32).sum();
        h[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        out.extend(h);
        out.extend(*data);
        out.resize(out.len().div_ceil(512) * 512, 0);
    }
    out.resize(out.len() + 1024, 0);
    out
}

fn tree(d: &Path) -> Vec<String> {
    let mut v = Vec::new();
    let mut todo = vec![d.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            if e.file_type().unwrap().is_dir() {
                todo.push(e.path());
            }
            v.push(e.path().to_string_lossy().into_owned());
        }
    }
    v
}

#[test]
fn archives_cannot_escape() {
    let t = Tmp::new("tar");
    let victim = t.0.join("victime.txt");
    let abs = victim.to_string_lossy().replace('\\', "/");
    let root = t.0.to_string_lossy().replace('\\', "/");
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("parent", tarball(&[("../victime.txt", b'0', "", b"PIRATE")])),
        ("parent2", tarball(&[("a/../../victime.txt", b'0', "", b"PIRATE")])),
        ("barres", tarball(&[("..\\victime.txt", b'0', "", b"PIRATE")])),
        ("absolu", tarball(&[(&abs, b'0', "", b"PIRATE")])),
        ("lien", tarball(&[("l", b'2', &root, b""), ("l/victime.txt", b'0', "", b"PIRATE")])),
        ("lienrel", tarball(&[("l", b'2', "..", b""), ("l/victime.txt", b'0', "", b"PIRATE")])),
        ("dur", tarball(&[("h", b'1', &abs, b""), ("h", b'0', "", b"PIRATE")])),
        ("durrel", tarball(&[("h", b'1', "../victime.txt", b""), ("h", b'0', "", b"PIRATE")])),
        ("flux", tarball(&[("x.txt:cache", b'0', "", b"PIRATE")])),
    ];
    for (n, data) in cases {
        std::fs::write(&victim, "intact").unwrap();
        let a = t.0.join(format!("{n}.tar"));
        std::fs::write(&a, data).unwrap();
        let (tmp, out) = (t.0.join(format!("~{n}")), t.0.join(format!("sortie-{n}")));
        let before: Vec<String> = tree(&t.0);
        let r = archive::extract(&a, &tmp, &out);
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "intact", "{n} : {r:?}");
        assert!(!tmp.exists(), "{n} : dossier temporaire oublie");
        for p in tree(&t.0).into_iter().filter(|p| !before.contains(p)) {
            assert!(Path::new(&p).starts_with(&out), "{n} : {p} est sorti du dossier");
            assert!(!std::fs::symlink_metadata(&p).unwrap().file_type().is_symlink(), "{n} : lien laisse");
        }
        println!("{n} : {r:?}");
    }
}

#[test]
fn extraction_keeps_the_internet_mark() {
    let t = Tmp::new("motw");
    let src = t.0.join("src");
    std::fs::create_dir_all(src.join("sous")).unwrap();
    std::fs::write(src.join("prog.exe"), "MZ").unwrap();
    std::fs::write(src.join("sous\\é lecture.txt"), "x").unwrap();
    let zip = t.0.join("venu du web.zip");
    archive::create(&src, &["prog.exe".into(), "sous".into()], &t.0.join("~z.zip"), &zip).unwrap();

    archive::extract(&zip, &t.0.join("~1"), &t.0.join("local")).unwrap();
    assert_eq!(archive::zone_of(&t.0.join("local\\prog.exe")), None, "archive locale : pas de marque inventee");

    std::fs::write(format!("{}:Zone.Identifier", zip.display()), "[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=https://exemple.fr/a.zip\r\n").unwrap();
    archive::extract(&zip, &t.0.join("~2"), &t.0.join("web")).unwrap();
    for f in ["web\\prog.exe", "web\\sous\\é lecture.txt"] {
        assert_eq!(archive::zone_of(&t.0.join(f)), Some(3), "{f}");
    }
    assert_eq!(std::fs::read_to_string(t.0.join("web\\sous\\é lecture.txt")).unwrap(), "x");
}

// ------------------------------------------------------- mauvaise cible

#[test]
fn trailing_dot_never_hits_the_neighbour() {
    let t = Tmp::new("dot");
    let good = t.0.join("important.txt");
    std::fs::write(&good, "x").unwrap();
    let evil = format!("\\\\?\\{}.", good.display());
    std::fs::write(&evil, "y").unwrap();
    let p = format!("{}.", good.display());
    for o in [Op::Delete { src: vec![p.clone()], permanent: false }, Op::Pairs { pairs: vec![(p.clone(), format!("{}2", good.display()))] }, Op::Open { path: p.clone() }] {
        let r = run_isolated(Path::new(EXE), &o);
        assert!(!r.ok && r.error.is_some(), "{r:?}");
        assert!(good.exists(), "le voisin a ete touche");
    }
    std::fs::remove_file(&evil).unwrap();
}

#[test]
fn only_known_programs_can_be_run() {
    for f in ["calc", "C:\\Windows\\System32\\calc.exe", "file:///C:/Windows/System32/calc.exe", "ms-settings:", "wt.exe"] {
        let r = run_isolated(Path::new(EXE), &Op::Run { file: f.into(), dir: String::new() });
        assert!(!r.ok && r.error.is_some(), "{f} : {r:?}");
    }
}

/// Titres des fenetres visibles d'un processus.
fn windows_of(pid: u32) -> Vec<String> {
    use windows::Win32::{Foundation::*, UI::WindowsAndMessaging::*};
    unsafe extern "system" fn f(h: HWND, lp: LPARAM) -> windows::core::BOOL {
        let (want, v) = unsafe { &mut *(lp.0 as *mut (u32, Vec<String>)) };
        let (mut pid, mut b) = (0, [0u16; 200]);
        unsafe {
            GetWindowThreadProcessId(h, Some(&mut pid));
            if pid == *want && IsWindowVisible(h).as_bool() {
                let n = GetWindowTextW(h, &mut b);
                v.push(String::from_utf16_lossy(&b[..n as usize]));
            }
        }
        TRUE
    }
    let mut c = (pid, vec![]);
    let _ = unsafe { EnumWindows(Some(f), LPARAM(&mut c as *mut _ as isize)) };
    c.1
}

/// Affiche brievement le vrai avertissement de Windows : a lancer avec
/// `cargo test --test attacks -- --ignored`.
#[test]
#[ignore]
fn windows_still_warns_about_downloaded_files() {
    use std::io::Write;
    let t = Tmp::new("zone");
    let (cmd, proof) = (t.0.join("telecharge.cmd"), t.0.join("lance.txt"));
    std::fs::write(&cmd, format!("@echo oui> \"{}\"\r\n", proof.display())).unwrap();
    for marked in [true, false] {
        if marked {
            std::fs::write(format!("{}:Zone.Identifier", cmd.display()), "[ZoneTransfer]\r\nZoneId=3\r\n").unwrap();
        } else {
            std::fs::remove_file(format!("{}:Zone.Identifier", cmd.display())).unwrap();
        }
        // Cette variable ferait taire l'avertissement : elle doit etre ignoree.
        let mut c = std::process::Command::new(EXE)
            .arg("--op")
            .env("SEE_MASK_NOZONECHECKS", "1")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let op = Op::Open { path: cmd.to_string_lossy().into() };
        c.stdin.take().unwrap().write_all(&serde_json::to_vec(&op).unwrap()).unwrap();
        let from = std::time::Instant::now();
        let mut seen = vec![];
        while from.elapsed() < Duration::from_secs(6) && seen.is_empty() && !proof.exists() {
            std::thread::sleep(Duration::from_millis(100));
            seen = windows_of(c.id());
        }
        let ran = proof.exists();
        let _ = c.kill();
        let _ = c.wait();
        println!("marque={marked} : lance={ran}, fenetres={seen:?}");
        assert_eq!((ran, !seen.is_empty()), (!marked, marked));
    }
}
