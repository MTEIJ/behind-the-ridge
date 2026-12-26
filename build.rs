fn main() {
    // The night photo is not in the public repository, because its licence is unknown. With the file in place
    // (and night.png, night_small.jpg next to it) it is built in as the first wallpaper.
    println!("cargo:rustc-check-cfg=cfg(night)");
    if std::path::Path::new("assets/scenes/night.jpg").exists() { println!("cargo:rustc-cfg=night"); }
    println!("cargo:rerun-if-changed=assets");
    slint_build::compile_with_config("ui/settings.slint", slint_build::CompilerConfiguration::new().with_style("fluent-dark".into())).expect("settings window");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut r = winresource::WindowsResource::new();
        r.set_icon("assets/icon.ico").set("FileDescription", "Behind the Ridge").set("ProductName", "Behind the Ridge");
        // supportedOS is required for layered child windows; dpiAware keeps the picture sharp.
        r.set_manifest(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
<compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1"><application><supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/></application></compatibility>
<trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges><requestedExecutionLevel level="asInvoker" uiAccess="false"/></requestedPrivileges></security></trustInfo>
<application xmlns="urn:schemas-microsoft-com:asm.v3"><windowsSettings><dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness></windowsSettings></application>
</assembly>"#);
        r.compile().expect("could not embed the icon and manifest");
    }
}
