fn main() {
    // The GPUI editor builds a large element tree on the main thread in debug builds.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        println!("cargo:rustc-link-arg-bin=daymark=/STACK:8388608");
    }
}
