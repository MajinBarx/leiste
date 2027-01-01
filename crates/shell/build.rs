//! Gives the program its icon, its manifest and what Explorer says about it.
fn main() {
    println!("cargo:rerun-if-changed=res");
    // Some editions of Windows come without them, and the program must start there too. `record::possible` asks first.
    for d in ["mfplat.dll", "mfreadwrite.dll"] {
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{d}");
    }
    println!("cargo:rustc-link-arg-bins=delayimp.lib");
    let mut r = winresource::WindowsResource::new();
    r.set_icon("res/lasur.ico")
        .set_manifest_file("res/smooth.manifest")
        .set("ProductName", "Lasur")
        .set("FileDescription", "Lasur")
        .set("CompanyName", "Smooth contributors")
        .set("OriginalFilename", "lasur.exe")
        .set("InternalName", "lasur")
        .set("LegalCopyright", "Smooth contributors, GPL-3.0");
    if let Err(e) = r.compile() {
        // The program works without it, for those who build without the resource compiler.
        println!("cargo:warning=no icon: {e}");
    }
}
