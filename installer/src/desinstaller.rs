#![windows_subsystem = "windows"]
use installateur::*;

fn main() {
    harden();
    std::process::exit(match run() {
        Ok(()) => 0,
        Err(e) => {
            if !quiet() {
                ask("La désinstallation a échoué", &e, None, None, true);
            }
            1
        }
    });
}

fn run() -> Result<(), String> {
    let p = Places::real()?;
    if !quiet() {
        let (go, settings) = ask("Désinstaller Explorateur RS ?", "Vos fichiers ne sont pas concernés.", Some("Désinstaller"), Some("Supprimer aussi mes réglages"), false);
        if !go {
            return Ok(());
        }
        while running(&p) {
            if !ask("Explorateur RS est ouvert", "Fermez toutes ses fenêtres, puis réessayez.", Some("Réessayer"), None, false).0 {
                return Ok(());
            }
        }
        if settings {
            forget_settings();
        }
    }
    // D'abord : sans l'exe, un dossier encore associe ne s'ouvrirait plus.
    restore_default()?;
    uninstall(&p)?;
    if !quiet() {
        ask("Explorateur RS a été désinstallé", "", None, None, false);
    }
    // En dernier : tant que ce message est ouvert, notre fichier est verrouille.
    finish_later(&p);
    Ok(())
}
