fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // Match Linux/macOS's 8 MiB default main-thread stack on Windows MSVC so
    // clap subcommand parsing and Drive operations never hit Windows' 1 MiB
    // default stack limit (especially in debug builds).
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        println!("cargo:rustc-link-arg-bins=/STACK:8388608");
    }
}
