//! Les protections ne doivent pas faire disparaitre d'entrees du menu
//! classique (extensions d'autres logiciels).
use explorer_lib::shell::{menu::labels, secure::harden};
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
    let (free, safe) = (run("libre"), run("protege"));
    println!("{} entrees : {safe:?}", safe.len());
    assert!(free.len() > 5);
    assert_eq!(free, safe);
}
