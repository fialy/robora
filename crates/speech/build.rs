//! Builds `swift/Analyzer.swift` (SpeechAnalyzer, macOS 26+) into a static
//! library with swiftc, on macOS only. If swiftc is missing or fails, the
//! crate is built without it (no `lsk_analyzer` cfg) and dictation uses
//! SFSpeechRecognizer, as before; a cargo warning says why.
//!
//! `LSK_SWIFTC` names the swiftc to use (tests: a missing one, or one that
//! fails); unset, `xcrun swiftc`.

use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rustc-check-cfg=cfg(lsk_analyzer)");
    println!("cargo:rerun-if-changed=swift/Analyzer.swift");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=LSK_SWIFTC");
    println!("cargo:rerun-if-env-changed=MACOSX_DEPLOYMENT_TARGET");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    match build() {
        Ok(()) => println!("cargo:rustc-cfg=lsk_analyzer"),
        Err(why) => println!("cargo:warning=SpeechAnalyzer not built ({why}); dictation uses SFSpeechRecognizer"),
    }
}

fn run(cmd: &mut Command) -> Result<String, String> {
    let out = cmd.output().map_err(|e| format!("{:?}: {e}", cmd.get_program()))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let first = err.lines().find(|l| l.contains("error")).or(err.lines().next()).unwrap_or("failed");
        return Err(format!("{:?}: {}", cmd.get_program(), first.trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn build() -> Result<(), String> {
    let out = PathBuf::from(std::env::var("OUT_DIR").map_err(|e| e.to_string())?);
    let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        Ok("x86_64") => "x86_64",
        other => return Err(format!("no Swift target for {other:?}")),
    };
    // 13: Swift's concurrency runtime is the system's own there, so the
    // app needs no copy of it (and no rpath to one).
    let min = std::env::var("MACOSX_DEPLOYMENT_TARGET").ok().filter(|v| v.split('.').next().and_then(|m| m.parse::<u32>().ok()).is_some_and(|m| m >= 13)).unwrap_or_else(|| "13.0".into());
    let sdk = run(Command::new("xcrun").args(["--show-sdk-path"]))?;
    let mut swiftc = match std::env::var("LSK_SWIFTC") {
        Ok(path) => Command::new(path),
        Err(_) => {
            let mut c = Command::new("xcrun");
            c.arg("swiftc");
            c
        }
    };
    let lib = out.join("liblsk_analyzer.a");
    run(swiftc
        .args(["-parse-as-library", "-emit-library", "-static", "-O", "-swift-version", "5", "-module-name", "LskAnalyzer"])
        .arg("-target")
        .arg(format!("{arch}-apple-macos{min}"))
        .arg("-sdk")
        .arg(&sdk)
        .arg("-o")
        .arg(&lib)
        .arg("swift/Analyzer.swift"))?;
    if !lib.exists() {
        return Err("swiftc made no library".into());
    }
    // The Swift runtime: linked against the SDK's (the system's own,
    // /usr/lib/swift, at run time); the toolchain's for what's autolinked.
    let found = run(Command::new("xcrun").args(["--find", "swiftc"]))?;
    let toolchain = PathBuf::from(found).parent().and_then(|b| b.parent()).map(|u| u.join("lib/swift/macosx")).ok_or("no toolchain")?;
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-search=native={sdk}/usr/lib/swift");
    println!("cargo:rustc-link-search=native={}", toolchain.display());
    println!("cargo:rustc-link-lib=static=lsk_analyzer");
    // This crate's own tests; the app's build.rs adds it for the app.
    println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
    for f in ["Speech", "AVFAudio", "AVFoundation", "CoreMedia", "Foundation"] {
        println!("cargo:rustc-link-lib=framework={f}");
    }
    Ok(())
}
