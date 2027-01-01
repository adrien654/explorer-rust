//! Les protections ne doivent pas faire disparaitre d'entrees du menu
//! classique (extensions d'autres logiciels).
use explorer_lib::shell::{menu::labels, secure::harden};
use std::collections::BTreeSet;
use windows::Win32::System::Com::*;

#[test]
fn hardening_keeps_every_menu_entry() {
    if let Ok(mode) = std::env::var("EXPLORER_RS_MENU") {
        if mode == "protege" {
            harden();
        }
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).unwrap() };
        labels(&std::env::args().next().unwrap()).unwrap().iter().for_each(|l| println!("@{l}"));
        return;
    }
    let run = |mode: &str| {
        let o = std::process::Command::new(std::env::current_exe().unwrap()).args(["--nocapture"]).env("EXPLORER_RS_MENU", mode).output().unwrap();
        String::from_utf8_lossy(&o.stdout).lines().filter(|l| l.starts_with('@')).map(String::from).collect::<Vec<_>>()
    };
    // Windows charge certaines entrees (« Modifier dans Bloc-notes ») en differe :
    // elles manquent parfois, protections ou non. On cumule donc les essais ;
    // une entree qui ne vient jamais sous protection fait echouer le test.
    let (mut free, mut safe) = (BTreeSet::new(), BTreeSet::new());
    for _ in 0..6 {
        free.extend(run("libre"));
        safe.extend(run("protege"));
        if free == safe {
            break;
        }
    }
    println!("{} entrees : {safe:?}", safe.len());
    assert!(free.len() > 5);
    assert_eq!(free, safe);
}
