fn main() {
    println!("cargo:rerun-if-changed=assets/daymark.rc");
    println!("cargo:rerun-if-changed=assets/icons/logo.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("assets/daymark.rc", embed_resource::NONE)
            .manifest_required()
            .expect("could not embed Windows app icon");
    }
    // The GPUI editor builds a large element tree on the main thread in debug builds.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        println!("cargo:rustc-link-arg-bin=daymark=/STACK:8388608");
    }
}
