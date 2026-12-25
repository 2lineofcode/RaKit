fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // AppKit picks its control sizes from the SDK version stamped in the binary. 15.0
    // keeps the 12pt window buttons RaKit has; newer stamps draw them at 14pt.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-arg-bins=-Wl,-platform_version,macos,11.0,15.0");
    }
}
