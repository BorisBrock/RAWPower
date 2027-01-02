//! Fetches ONNX Runtime, which runs neural networks, and puts it next to the app. Also lets the app
//! find libraries in its own folder, and gives it its icon on Windows.

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

use sha2::{Digest, Sha256};

/// Made by Microsoft. The `ort` crate needs at least the same minor version.
const VERSION: &str = "1.31.1";
const SHA256: &str = "d7a3de2b1bba92614abc74af909cc0ba4f4dd5347735418794edeb58cfef2d22";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    add_runtime();
    let folder = match env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("linux") => "$ORIGIN",
        Ok("macos") => "@executable_path",
        // Windows looks there anyway.
        Ok("windows") => return add_icon(),
        _ => return,
    };
    println!("cargo:rustc-link-arg=-Wl,-rpath,{folder}");
}

/// The app loads it when it needs it, see `network.rs`.
fn add_runtime() {
    let variable = |name| env::var(name).unwrap_or_default();
    let (system, processor) = (
        variable("CARGO_CFG_TARGET_OS"),
        variable("CARGO_CFG_TARGET_ARCH"),
    );
    let (folder, files): (_, &[&str]) = match (system.as_str(), processor.as_str()) {
        ("linux", "x86_64") => ("linux/x64", &["libonnxruntime.so.1"]),
        ("linux", "aarch64") => ("linux/arm64", &["libonnxruntime.so.1"]),
        // The second one is for the graphics card.
        ("windows", "x86_64") => ("win32/x64", &["onnxruntime.dll", "dxcompiler.dll"]),
        ("windows", "aarch64") => ("win32/arm64", &["onnxruntime.dll", "dxcompiler.dll"]),
        ("macos", "aarch64") => ("darwin/arm64", &["libonnxruntime.1.dylib"]),
        _ => {
            println!("cargo:warning=AI features will not work, as there is no ONNX Runtime");
            return;
        }
    };
    let cache = dirs::cache_dir().expect("there is a folder for caches");
    let cache = cache.join(format!("raw-power-build/onnxruntime-{VERSION}/{folder}"));
    if !files.iter().all(|file| cache.join(file).exists()) {
        fetch(folder, files, &cache);
    }
    // `OUT_DIR` is in the folder `build`, which is next to the app.
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let build = out.ancestors().find(|folder| folder.ends_with("build"));
    let target = build.and_then(Path::parent).expect("OUT_DIR is as usual");
    for file in files {
        let (from, to) = (cache.join(file), target.join(file));
        let _ = fs::remove_file(&to);
        // Keeps the old date of the file, so that Cargo sees no change.
        #[cfg(unix)]
        std::os::unix::fs::symlink(&from, &to).expect("ONNX Runtime can be linked");
        #[cfg(not(unix))]
        fs::copy(&from, &to).expect("ONNX Runtime can be copied");
        println!("cargo:rerun-if-changed={}", to.display());
    }
}

/// Only what is needed stays in `cache`.
fn fetch(folder: &str, files: &[&str], cache: &Path) {
    // Another build may do the same.
    let temporary = cache.with_extension(format!("{}.tmp", std::process::id()));
    fs::create_dir_all(&temporary).expect("the cache is writable");
    let run = |command: &mut Command| {
        let status = command.current_dir(&temporary).status();
        let is_done = status.as_ref().is_ok_and(|status| status.success());
        assert!(is_done, "{command:?} failed: {status:?}");
    };
    let url =
        format!("https://registry.npmjs.org/onnxruntime-node/-/onnxruntime-node-{VERSION}.tgz");
    run(Command::new("curl").args(["-fsSL", "--retry", "3", "-o", "all.tgz", &url]));
    let archive = fs::read(temporary.join("all.tgz")).expect("the download is readable");
    let hash: String = Sha256::digest(&archive)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(hash, SHA256, "the download of ONNX Runtime is damaged");
    let inside = files
        .iter()
        .map(|file| format!("package/bin/napi-v6/{folder}/{file}"));
    run(Command::new("tar")
        .args(["-xzf", "all.tgz", "--strip-components=5"])
        .args(inside));
    fs::create_dir_all(cache).expect("the cache is writable");
    for file in files {
        fs::rename(temporary.join(file), cache.join(file)).expect("the cache is writable");
    }
    let _ = fs::remove_dir_all(&temporary);
}

#[cfg(windows)]
fn add_icon() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    let mut resource = winresource::WindowsResource::new();
    resource
        .set("ProductName", "Raw Power")
        .set_icon("assets/icon.ico");
    resource.compile().expect("the icon can be added");
}

/// Needs tools that only exist on Windows.
#[cfg(not(windows))]
fn add_icon() {}
