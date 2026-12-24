//! crates/speech links a Swift library (SpeechAnalyzer). The Swift runtime
//! is the system's (/usr/lib/swift); for macOS targets below 12 the linker
//! names its concurrency library @rpath/…, so the binary needs that path,
//! as Xcode adds it. A dependency's build script can't add it here.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
    }
}
