pub mod app;
pub mod archive;
pub mod fs;
pub mod icons;
pub mod loc;
pub mod log;
pub mod settings;
pub mod shell;
pub mod sizes;
pub mod supervisor;
pub mod ui;
pub mod update;
#[cfg(feature = "uitest")]
pub mod uitest;

use std::ffi::OsString;

pub fn entry() -> i32 {
    shell::secure::harden();
    let mut args: Vec<OsString> = std::env::args_os().skip(1).collect();
    match args.first().and_then(|a| a.to_str()) {
        Some(role @ ("--worker" | "--types")) => {
            log::install_panic_hook("worker");
            shell::secure::neutral_dir();
            shell::worker::run(role == "--types")
        }
        Some("--op") => {
            log::install_panic_hook("operation");
            shell::secure::neutral_dir();
            shell::ops::run_child()
        }
        Some("--gui") => {
            args.remove(0);
            log::install_panic_hook("interface");
            shell::secure::neutral_dir();
            app::run(args)
        }
        Some("--open") => {
            // Ouvert par Windows (option « par defaut »).
            args.remove(0);
            args.truncate(1);
            let args: Vec<OsString> = args.into_iter().map(app::shell_arg).map(app::absolute_arg).collect();
            shell::secure::neutral_dir();
            if shell::secure::is_elevated() && shell::secure::desktop_is_unelevated() {
                // Un programme administrateur ouvre un dossier : on ne garde
                // pas ses droits, le bureau rouvre le dossier sans eux.
                return shell::secure::reopen_unelevated(args.first());
            }
            supervisor::run(args)
        }
        // Relance apres une mise a jour : rouvre les onglets.
        Some("--updated") => {
            args.truncate(1);
            shell::secure::neutral_dir();
            supervisor::run(args)
        }
        _ => {
            // Chemins relatifs : a resoudre avant de quitter le dossier courant.
            let args = args.into_iter().map(app::absolute_arg).collect();
            shell::secure::neutral_dir();
            supervisor::run(args)
        }
    }
}
