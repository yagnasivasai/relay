fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
            // A dock renders the terminal and SFTP together on the Windows UI thread.
            println!("cargo:rustc-link-arg=/STACK:8388608");
        }
    }
}
