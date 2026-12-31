#![windows_subsystem = "windows"]
use installateur::*;

const APP: &[u8] = include_bytes!("../../target/release/explorer-rs.exe");
const REMOVER: &[u8] = include_bytes!("../target/release/desinstaller.exe");

fn main() {
    harden();
    std::process::exit(match run() {
        Ok(()) => 0,
        Err(e) => {
            if !quiet() {
                ask("L'installation a échoué", &e, None, None, true);
            }
            1
        }
    });
}

fn run() -> Result<(), String> {
    let p = Places::real()?;
    if quiet() {
        return install(&p, APP, REMOVER, false);
    }
    let text = format!(
        "Version {VERSION}, pour tous les comptes de ce PC, dans :\n{}\n\nL'Explorateur de Windows n'est ni remplacé ni modifié.",
        p.program.display()
    );
    let (go, desktop) = ask("Installer Explorateur RS ?", &text, Some("Installer"), Some("Ajouter un raccourci sur le Bureau"), false);
    if !go {
        return Ok(());
    }
    let was_open = running(&p);
    install(&p, APP, REMOVER, desktop)?;
    let note = if was_open { "Fermez puis rouvrez l'explorateur pour passer à la nouvelle version." } else { "Vous le trouverez dans le menu Démarrer." };
    if ask("Explorateur RS est installé", note, Some("Lancer"), None, false).0 {
        launch(&p);
    }
    Ok(())
}
