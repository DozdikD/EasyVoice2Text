//! Embed the app icon (assets\app.ico) as a Win32 resource so Explorer,
//! the taskbar and alt-tab show it instead of the default one. The runtime
//! tray/window icons are drawn separately in win32.rs (make_mic_icon).

fn main() {
    // Re-run the resource step when the icon changes (without it cargo
    // caches the build script and a new app.ico never lands in the exe).
    println!("cargo:rerun-if-changed=assets/app.ico");
    #[cfg(windows)]
    {
        let mut res = winres::WindowsResource::new();
        res.set_icon("assets/app.ico");
        if let Err(e) = res.compile() {
            eprintln!("winres: {e}");
            std::process::exit(1);
        }
    }
}