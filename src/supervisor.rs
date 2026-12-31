//! Processus parent, volontairement minuscule : il lance l'interface et la
//! relance avec ses onglets si elle tombe.
use std::ffi::OsString;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::time::{Duration, Instant};

const MAX_RESTARTS: usize = 3;
const WINDOW: Duration = Duration::from_secs(60);
const CREATE_DEFAULT_ERROR_MODE: u32 = 0x0400_0000;

/// Un code de sortie traduit-il un plantage (et non une fermeture voulue) ?
pub fn is_crash(code: Option<i32>) -> bool {
    match code.map(|c| c as u32) {
        Some(101) => true,         // panique Rust sur le fil principal
        Some(0xC000_013A) => false, // Ctrl+C / fermeture de session
        Some(0xC000_026B) => false, // arret de Windows
        Some(c) => c >= 0xC000_0000,
        None => false,
    }
}

pub fn run(args: Vec<OsString>) -> i32 {
    let Ok(exe) = std::env::current_exe() else { return 1 };
    let mut crashes: Vec<Instant> = Vec::new();
    let mut restore = false;
    loop {
        let mut cmd = Command::new(&exe);
        cmd.arg("--gui").creation_flags(CREATE_DEFAULT_ERROR_MODE);
        if restore {
            cmd.arg("--restore");
        } else {
            cmd.args(&args);
        }
        let code = match cmd.status() {
            Ok(s) => s.code(),
            Err(e) => {
                crate::log::write(&format!("lancement impossible : {e}"));
                return 1;
            }
        };
        if !is_crash(code) {
            return code.unwrap_or(0);
        }
        crate::log::write(&format!("interface interrompue (code {code:?}), relance"));
        crashes.retain(|t| t.elapsed() < WINDOW);
        crashes.push(Instant::now());
        if crashes.len() > MAX_RESTARTS {
            crate::log::write("trop de plantages rapproches, abandon");
            return 1;
        }
        restore = true;
    }
}

#[cfg(test)]
mod tests {
    use super::is_crash;
    #[test]
    fn exit_codes() {
        assert!(!is_crash(Some(0)));
        assert!(!is_crash(Some(1)), "fin de tache depuis le gestionnaire");
        assert!(is_crash(Some(101)));
        assert!(is_crash(Some(0xC000_0005u32 as i32)), "violation d'acces");
        assert!(is_crash(Some(0xC000_00FDu32 as i32)), "pile saturee");
        assert!(!is_crash(Some(0xC000_013Au32 as i32)));
    }
}
