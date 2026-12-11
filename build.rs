// Embeds assets/RoAFK.ico as the .exe icon (Windows targets only).
fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").map(|v| v == "windows").unwrap_or(false) {
        let mut res = winres::WindowsResource::new();
        res.set_icon("assets/RoAFK.ico");
        res.set("ProductName", "RoAFK");
        res.set("FileDescription", "RoAFK - Roblox account manager and anti-AFK");
        res.set("InternalName", "RoAFK");
        res.set("OriginalFilename", "RoAFK.exe");
        res.set("LegalCopyright", "MIT License");
        res.set("Comments", "Open source: https://github.com/nferraiu/RoAFK");
        if let Err(e) = res.compile() {
            println!("cargo:warning=could not embed icon: {e}");
        }
    }
}
