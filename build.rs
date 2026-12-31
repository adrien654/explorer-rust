fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=assets/app.manifest");
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/icon.ico");
    res.set_manifest_file("assets/app.manifest");
    res.set("FileDescription", "Explorateur de fichiers");
    res.set("ProductName", "Explorateur de fichiers");
    if let Err(e) = res.compile() {
        println!("cargo:warning=ressources Windows non integrees : {e}");
    }
}
