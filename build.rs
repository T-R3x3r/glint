fn main() {
    println!("cargo:rerun-if-changed=assets/glint.rc");
    println!("cargo:rerun-if-changed=assets/glint.manifest");
    println!("cargo:rerun-if-changed=assets/glint.ico");
    let _ = embed_resource::compile("assets/glint.rc", embed_resource::NONE);

    // The tray agent uses only user32 and shell32. Delay loading keeps the graphics,
    // media and OLE libraries out of that process until a worker needs them.
    for dll in [
        "d3d11", "d2d1", "dwrite", "dcomp", "dxgi", "mf", "mfplat", "mfreadwrite", "comdlg32", "gdi32",
        "dwmapi", "ole32", "oleaut32", "comctl32", "imm32", "propsys", "winmm", "psapi", "uxtheme", "avrt",
    ] {
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{dll}.dll");
    }
    println!("cargo:rustc-link-arg-bins=delayimp.lib");
    println!("cargo:rustc-link-arg-bins=/IGNORE:4199");
}
