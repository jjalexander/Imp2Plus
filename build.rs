//! Builds the DLL in `dll/`, which goes into the game, so that the patcher can embed it.
//!
//! The game is a 32-bit Windows program, so the DLL is always built for that, whatever the patcher
//! itself is built for. It needs no libraries and is linked with the linker that comes with Rust, so
//! this works on any system without a C compiler or the Windows SDK.

use std::env;
use std::path::PathBuf;
use std::process::Command;

const TARGET: &str = "i686-pc-windows-msvc";

fn main() {
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR"));
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-changed=dll");

    // No default libraries, and nothing about the build itself, such as its time or folder, in the file: the
    // same source and compiler give the same DLL. The folder of the Rust installation would also tell the name
    // of the Windows user.
    let rustc = env::var_os("RUSTC").expect("cargo sets RUSTC");
    let sysroot =
        Command::new(rustc).args(["--print", "sysroot"]).output().expect("cannot start rustc").stdout;
    let sysroot = String::from_utf8(sysroot).expect("the path of the Rust installation is not UTF-8");
    let flags = format!(
        "-Clink-args=-nodefaultlib -Brepro -debug:none\x1f--remap-path-prefix={}=rust",
        sysroot.trim_end()
    );

    let cargo = env::var_os("CARGO").expect("cargo sets CARGO");
    let status = Command::new(cargo)
        .current_dir(&root)
        .args(["build", "--release", "--package", "imp2plus-dll", "--target", TARGET, "--target-dir"])
        .arg(&out)
        .env("CARGO_TARGET_I686_PC_WINDOWS_MSVC_LINKER", "rust-lld")
        // This replaces the flags of the outer cargo.
        .env("CARGO_ENCODED_RUSTFLAGS", flags)
        // Settings of the outer cargo that are not meant for this one, such as clippy's.
        .env_remove("RUSTC_WORKSPACE_WRAPPER")
        .status()
        .expect("cannot start cargo");
    assert!(
        status.success(),
        "Building the DLL failed; see above. If the target {TARGET} is missing, run: rustup target add {TARGET}"
    );

    let dll = out.join(TARGET).join("release").join("imp2plus.dll");
    println!("cargo:rustc-env=IMP2PLUS_DLL={}", dll.display());
}
