//! Lets the app find `libwebgpu_dawn`, which removes noise on the graphics card,
//! in its own folder. Also gives the app its icon on Windows.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let folder = match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("linux") => "$ORIGIN",
        Ok("macos") => "@executable_path",
        // Windows looks there anyway.
        Ok("windows") => return add_icon(),
        _ => return,
    };
    println!("cargo:rustc-link-arg=-Wl,-rpath,{folder}");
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
