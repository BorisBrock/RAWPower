# Install

## Download

Get the newest version from the
[releases](https://github.com/BorisBrock/RawPower/releases):

=== "Windows"

    - **Installer:** open the `.msi` file. It adds Raw Power to the start menu.
    - **Portable:** unpack the `.zip` file and open `raw-power.exe`.

    Windows may warn you, as it does not know the app yet. See
    [Windows warns about the app](#windows-warns-about-the-app).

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

AI noise reduction, automatic masks and AI object removal need a processor with AVX2. Most
processors since about 2013 have it. Without it, the rest of the app still works, also noise reduction
with the method "Classic".

The lens database is not included. Without it, most lenses
[cannot be corrected](../guide/lens.md).

!!! note "Tested on Linux and Windows"

    The app may also work on macOS, but nobody has tested that so far.
    [Reports are welcome](https://github.com/BorisBrock/RawPower/issues).

## Windows warns about the app

Raw Power has no paid signature that tells Windows who made it. Windows therefore warns you, even
if nothing is wrong. Only continue if you got the file from the
[releases](https://github.com/BorisBrock/RawPower/releases) of Raw Power.

1.  **The browser holds back the download.** Open the list of downloads, point at the file, and
    choose "Keep". It may be in the menu "…" of the file, and the browser may ask once more.
2.  **"Windows protected your PC"** appears when you open the file. Click "More info", and then
    "Run anyway". This button is hidden until you click "More info".
3.  **"Do you want to allow this app to make changes?"** appears for the installer, with an unknown
    publisher. Click "Yes". The portable version does not need this.

The names can differ a little, depending on your browser and the version of Windows. You may see
the warnings again when you install a new version.

There is no "Run anyway"
:   On a computer from work or school, the administrator may have blocked unknown apps. Ask them.

"Smart App Control" blocks the app
:   Some computers with Windows 11 have this protection, and it allows no exceptions for a single
    app. Raw Power only runs if you turn it off under Windows Security > App & browser control.
    That makes your computer less safe for all apps, so think twice.

## Build it yourself

This takes two commands and some patience. If you have downloaded the app, you do
not need it.

### 1. Prepare your system

Install [Git](https://git-scm.com) and [Rust](https://rustup.rs). With rustup,
the right version of Rust is installed automatically. Without it, you need 1.92 or
newer.

You also need [CMake](https://cmake.org) and a C++ compiler, for the library that
writes JPEG XL files, and `curl`, which Windows already has.

On Linux, you also need the development files of OpenSSL. The lens database is
optional, but without it most lenses [cannot be corrected](../guide/lens.md).

=== "Debian and Ubuntu"

    ```sh
    sudo apt install cmake curl g++ libssl-dev liblensfun-data-v1
    ```

=== "Fedora"

    ```sh
    sudo dnf install cmake curl gcc-c++ openssl-devel lensfun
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
library from the same folder as well. It is `libonnxruntime.so.1` on Linux, and `onnxruntime.dll` and
`dxcompiler.dll` on Windows. Without it, the AI features do not work.

### Update

```sh
git pull
./linux_run.sh
```

Your edits, ratings and settings are kept.

[Next: First steps](first-steps.md){ .md-button .md-button--primary }
