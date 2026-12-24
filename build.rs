use std::env;

fn main() {
    // Avoid decoding a 1024px PNG and sending 4 MiB to X11 at every launch.
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        println!("cargo:rerun-if-changed=assets/logo.png");
        let out = std::path::PathBuf::from(env::var_os("OUT_DIR").unwrap());
        let icon = image::open("assets/logo.png").expect("read Glyph logo")
            .resize_exact(128, 128, image::imageops::FilterType::Lanczos3)
            .into_rgba8();
        std::fs::write(out.join("window-icon.rgba"), icon.as_raw()).unwrap();
    }

    // Embed icon and version info into the Windows binary
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=assets/glyph.ico");
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/glyph.ico");
        res.set("FileDescription", "Glyph Terminal");
        res.set("ProductName", "Glyph Terminal");
        res.set("CompanyName", "Maalfer");
        res.compile().expect("failed to compile Windows resources");
    }
}
