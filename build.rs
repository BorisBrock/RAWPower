//! Lets the app find `libwebgpu_dawn`, which removes noise on the graphics card,
//! in its own folder.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let folder = match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("linux") => "$ORIGIN",
        Ok("macos") => "@executable_path",
        // Windows looks there anyway.
        _ => return,
    };
    println!("cargo:rustc-link-arg=-Wl,-rpath,{folder}");
}
