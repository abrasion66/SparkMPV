fn main() {
    #[cfg(target_os = "linux")]
    {
        println!("cargo:rerun-if-changed=src/wl_dnd_fix.c");
        cc::Build::new()
            .file("src/wl_dnd_fix.c")
            .compile("wl_dnd_fix");
        println!("cargo:rustc-link-arg=-Wl,--export-dynamic");
    }
}
