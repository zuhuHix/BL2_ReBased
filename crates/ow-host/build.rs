//! Build script for `ow-host`: raise the Windows main-thread stack size to 8 MiB (matching Linux
//! defaults) so deep startup / UI / scene call chains on MSVC and GNU toolchains do not overflow
//! the 1 MiB default Windows stack.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_os == "windows" {
        if target_env == "msvc" {
            println!("cargo:rustc-link-arg-bin=ow-host=/STACK:8388608");
        } else if target_env == "gnu" {
            println!("cargo:rustc-link-arg-bin=ow-host=-Wl,--stack,8388608");
        }
    }
}
