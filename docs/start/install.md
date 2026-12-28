# Install

There are no ready-made downloads yet, so you build the app yourself. This takes
two commands and some patience.

!!! note "Tested on Linux only"

    The app may also work on Windows and macOS, but nobody has tested that so
    far. [Reports are welcome](https://github.com/BorisBrock/RAWPower/issues).

## 1. Prepare your system

Install [Git](https://git-scm.com) and [Rust](https://rustup.rs). With rustup,
the right version of Rust is installed automatically. Without it, you need 1.92 or
newer.

You also need [CMake](https://cmake.org) and a C++ compiler, for the library that
writes JPEG XL files.

On Linux, you also need the development files of OpenSSL. The lens database is
optional, but without it most lenses [cannot be corrected](../guide/lens.md).

=== "Debian and Ubuntu"

    ```sh
    sudo apt install cmake g++ libssl-dev liblensfun-data-v1
    ```

=== "Fedora"

    ```sh
    sudo dnf install cmake gcc-c++ openssl-devel lensfun
    ```

## 2. Build and start

```sh
git clone https://github.com/BorisBrock/RAWPower.git
cd RAWPower
cargo run --release
```

The first build downloads what the app needs and takes a while. After that, the
same command starts the app right away.

To open a folder or a photo directly, add its path:

```sh
cargo run --release -- path/to/photos
```

## Add it to the menu on Linux

This adds Raw Power to the menu of your desktop. With Wayland, it is also needed
for the icon of the window. Run it in the folder `RAWPower`:

```sh
data="${XDG_DATA_HOME:-$HOME/.local/share}"
install -Dm644 assets/icon-512.png "$data/icons/hicolor/512x512/apps/raw-power.png"
install -Dm644 assets/raw-power.desktop "$data/applications/raw-power.desktop"
sed -i "s|^Exec=raw-power|Exec=\"$PWD/target/release/raw-power\"|" "$data/applications/raw-power.desktop"
```

If you [move the app](#move-the-app), change the path after `Exec=` in
`raw-power.desktop` as well.

## Move the app

The finished app is in `target/release`. If you copy it somewhere else, copy the
library `webgpu_dawn` from the same folder as well. The app does not start
without it.

## Update

```sh
git pull
cargo run --release
```

Your edits, ratings and settings are kept.

[Next: First steps](first-steps.md){ .md-button .md-button--primary }
