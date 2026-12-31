fn main() {
    println!("cargo:rerun-if-changed=installer.manifest");
    println!("cargo:rerun-if-changed=../assets/icon.ico");
    let mut res = winresource::WindowsResource::new();
    res.set_icon("../assets/icon.ico");
    // Manifeste « administrateur » pour les seuls executables, pas les tests.
    let m = std::path::absolute("installer.manifest").expect("manifeste");
    for a in ["/MANIFEST:EMBED".into(), "/MANIFESTUAC:NO".into(), format!("/MANIFESTINPUT:{}", m.display())] {
        println!("cargo:rustc-link-arg-bins={a}");
    }
    res.set("FileDescription", "Installation d'Explorateur RS");
    res.set("ProductName", "Explorateur RS");
    res.compile().expect("ressources Windows");
}
