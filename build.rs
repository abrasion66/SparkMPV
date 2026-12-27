fn main() {
    #[cfg(target_os = "linux")]
    {
        println!("cargo:rerun-if-changed=src/wl_dnd_fix.c");
        println!("cargo:rerun-if-changed=src/wl_pip_egl.c");
        cc::Build::new()
            .file("src/wl_dnd_fix.c")
            .compile("wl_dnd_fix");
        cc::Build::new()
            .file("src/wl_pip_egl.c")
            .compile("wl_pip_egl");
        println!("cargo:rustc-link-arg=-Wl,--export-dynamic");
    }
}
