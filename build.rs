fn main() {
    println!("cargo:rerun-if-changed=assets/glint.rc");
    println!("cargo:rerun-if-changed=assets/glint.manifest");
    for icon in ["glint", "tray-light", "tray-dark", "tray-rec"] {
        println!("cargo:rerun-if-changed=assets/{icon}.ico");
    }
    // The properties of the file show the version of the package.
    let part = |n: &str| format!("VERSION_{n}={}", std::env::var(format!("CARGO_PKG_VERSION_{n}")).unwrap());
    embed_resource::compile("assets/glint.rc", [part("MAJOR"), part("MINOR"), part("PATCH")]).manifest_required().unwrap();

    // The tray agent uses only user32 and shell32. Delay loading keeps the graphics,
    // media and OLE libraries out of that process until a worker needs them.
    for dll in [
        "d3d11", "d2d1", "dwrite", "dcomp", "dxgi", "mf", "mfplat", "mfreadwrite", "comdlg32", "gdi32",
        "dwmapi", "ole32", "oleaut32", "comctl32", "imm32", "propsys", "winmm", "psapi", "uxtheme", "avrt",
        "winhttp", "ws2_32", "crypt32", "bcrypt",
    ] {
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{dll}.dll");
    }
    println!("cargo:rustc-link-arg-bins=delayimp.lib");
    println!("cargo:rustc-link-arg-bins=/IGNORE:4199");
}
