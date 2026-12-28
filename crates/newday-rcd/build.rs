fn main() {
    println!("cargo:rerun-if-changed=vendor/rcd_demosaicing.c");

    cc::Build::new()
        .file("vendor/rcd_demosaicing.c")
        .flag_if_supported("-std=c11")
        .warnings(false)
        .compile("newday_rcd");

    if std::env::var("CARGO_CFG_TARGET_FAMILY").as_deref() == Ok("unix") {
        println!("cargo:rustc-link-lib=m");
    }
}
