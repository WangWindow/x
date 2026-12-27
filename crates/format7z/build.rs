#![doc = "Builds the private C++ ABI bridge and embedded Format7zF provider."]

use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
};

const SDK_WARNING_FLAGS: &str = "-Werror -Wall -Wextra -Wno-error=array-bounds";

fn main() {
    println!("cargo:rerun-if-changed=native/bridge.cpp");
    println!("cargo:rerun-if-changed=native/bridge.h");
    println!("cargo:rerun-if-changed=native/static.mk");
    println!("cargo:rerun-if-changed=native/sdk");
    println!("cargo:rerun-if-env-changed=AR");
    println!("cargo:rerun-if-env-changed=CC");
    println!("cargo:rerun-if-env-changed=CXX");

    let target_os = env::var("CARGO_CFG_TARGET_OS").expect("Cargo must provide the target OS");
    assert_eq!(
        target_os, "linux",
        "format7z currently embeds the Linux Format7zF build only"
    );
    let target_arch =
        env::var("CARGO_CFG_TARGET_ARCH").expect("Cargo must provide the target architecture");
    let sdk_makefile = match target_arch.as_str() {
        "x86_64" => "cmpl_gcc.mak",
        "aarch64" => "cmpl_gcc_arm64.mak",
        other => panic!("format7z does not support the Linux {other} target"),
    };

    let sdk = Path::new("native/sdk");
    let bundle = sdk.join("CPP/7zip/Bundles/Format7zF");
    for required in [
        sdk.join("CPP/7zip").join(sdk_makefile),
        sdk.join("CPP/7zip/Archive/IArchive.h"),
        sdk.join("CPP/7zip/IStream.h"),
        bundle.join("makefile.gcc"),
    ] {
        assert!(
            required.exists(),
            "the 7-Zip SDK submodule is missing {}; initialize crates/format7z/native/sdk",
            required.display()
        );
    }

    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo must provide OUT_DIR"));
    let sdk_out = out_dir.join("7zip-sdk");
    build_sdk(&bundle, &sdk_out, sdk_makefile);

    cc::Build::new()
        .cpp(true)
        .std("c++17")
        .file("native/bridge.cpp")
        .include("native")
        .include("native/sdk")
        .warnings(true)
        .compile("format7z_bridge");

    println!("cargo:rustc-link-search=native={}", sdk_out.display());
    // These are the native dependencies used by the Linux SDK bundle. The C++
    // standard library is emitted by cc for the C++ bridge itself.
    println!("cargo:rustc-link-lib=dylib=pthread");
    println!("cargo:rustc-link-lib=dylib=dl");
}

fn build_sdk(bundle: &Path, output: &Path, makefile: &str) {
    let jobs = env::var("NUM_JOBS")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|jobs| *jobs > 0)
        .unwrap_or(1);
    let cc = env::var("CC").unwrap_or_else(|_| "cc".to_owned());
    let cxx = env::var("CXX").unwrap_or_else(|_| "c++".to_owned());

    let status = Command::new("make")
        .current_dir(bundle)
        .arg(format!("-j{jobs}"))
        .arg("-f")
        .arg(format!("../../{makefile}"))
        .arg("-f")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("native/static.mk"))
        .arg(format!("O={}", output.display()))
        .arg(format!("CC={cc}"))
        .arg(format!("CXX={cxx}"))
        .arg(format!("CFLAGS_WARN_WALL={SDK_WARNING_FLAGS}"))
        .arg("format7z-static")
        .status()
        .unwrap_or_else(|error| panic!("failed to run the 7-Zip SDK build: {error}"));

    assert!(
        status.success(),
        "the official 7-Zip Format7zF build failed with status {status}"
    );
}
