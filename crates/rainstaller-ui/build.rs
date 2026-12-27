fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/icon.ico");

    #[cfg(windows)]
    {
        // gpui embeds the PerMonitorV2 + SegmentHeap RT_MANIFEST (ID 24/1); omit it here to avoid duplicates.
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico")
            .set("ProductName", "Rainstaller")
            .set(
                "FileDescription",
                "Rainstaller — Curated PC Game Mod Installer",
            )
            .set("CompanyName", "renreirin")
            .set("OriginalFilename", "Rainstaller.exe")
            .set("InternalName", "Rainstaller");
        res.compile().expect("failed to compile Windows resources");
    }
}
