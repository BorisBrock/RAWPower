# Install

## Download

Get the newest version from the
[releases](https://github.com/BorisBrock/RawPower/releases):

=== "Windows"

    - **Installer:** open the `.msi` file. It adds Raw Power to the start menu.
    - **Portable:** unpack the `.zip` file and open `raw-power.exe`.

    The app is not signed, so Windows may warn you. Choose "More info" and then
    "Run anyway".

=== "Linux"

    Make the `.AppImage` file executable and open it:

    ```sh
    chmod +x RawPower-*.AppImage
    ./RawPower-*.AppImage
    ```

    Or unpack the `.tar.gz` file and open `raw-power`. Both need a distribution from
    2024 or newer, such as Ubuntu 24.04.

=== "Arch Linux"

    Install [`rawpower-bin`](https://aur.archlinux.org/packages/rawpower-bin) from the
    AUR, for example with `yay -S rawpower-bin`. The package
    [`rawpower`](https://aur.archlinux.org/packages/rawpower) builds the app on your
    computer instead.

The lens database is not included. Without it, most lenses
[cannot be corrected](../guide/lens.md).

!!! note "Tested on Linux only"

    The app may also work on Windows and macOS, but nobody has tested that so
    far. [Reports are welcome](https://github.com/BorisBrock/RawPower/issues).

## Build it yourself

This takes two commands and some patience. If you have downloaded the app, you do
not need it.

### 1. Prepare your system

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

=== "Windows"

    Install [Visual Studio](https://visualstudio.microsoft.com) or its Build Tools,
    with "Desktop development with C++" and "C++ Clang tools for Windows".

### 2. Build and start

```sh
git clone https://github.com/BorisBrock/RawPower.git
cd RawPower
./linux_run.sh
```

On Windows, use `windows_run.cmd` instead. On macOS, use `cargo run --release`.

The first build downloads what the app needs and takes a while. After that, the
same command starts the app right away.

To open a folder or a photo directly, add its path:

```sh
./linux_run.sh path/to/photos
```

### Add it to the menu on Linux

This adds Raw Power to the menu of your desktop. With Wayland, it is also needed
for the icon of the window. Run it in the folder `RawPower`:

```sh
data="${XDG_DATA_HOME:-$HOME/.local/share}"
install -Dm644 assets/icon-512.png "$data/icons/hicolor/512x512/apps/raw-power.png"
install -Dm644 assets/raw-power.desktop "$data/applications/raw-power.desktop"
sed -i "s|^Exec=raw-power|Exec=\"$PWD/.build/linux/release/raw-power\"|" "$data/applications/raw-power.desktop"
```

If you [move the app](#move-the-app), change the path after `Exec=` in
`raw-power.desktop` as well.

### Move the app

The finished app is in `.build/linux/release` or `.build\windows\release`. If you copy it somewhere else, copy the
library `webgpu_dawn` from the same folder as well, and on Windows also
`dxcompiler.dll`. The app does not start without `webgpu_dawn`.

### Update

```sh
git pull
./linux_run.sh
```

Your edits, ratings and settings are kept.

[Next: First steps](first-steps.md){ .md-button .md-button--primary }
