<img src="docs/images/icon.png" alt="" width="128" align="right">

# Raw Power

**Powerful RAW development, lightning fast**

[![CI](https://github.com/BorisBrock/RAWPower/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/BorisBrock/RAWPower/actions/workflows/ci.yml)
[![Help](https://github.com/BorisBrock/RAWPower/actions/workflows/docs.yml/badge.svg?branch=main)](https://borisbrock.github.io/RAWPower/)
[![Rust 1.92 or newer](https://img.shields.io/badge/rust-1.92%2B-orange?logo=rust)](https://rustup.rs)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](LICENSE)

A GPU-accelerated RAW photo editor, written in Rust with
[egui](https://github.com/emilk/egui) and [wgpu](https://wgpu.rs).

- 🆓 **Free and open source:** no subscription and no account, under the
  [MIT license](LICENSE).
- ⚡ **Small and blazingly fast:** a lean native app. Edits are applied on the
  graphics card, and photos appear at once.
- 🎞️ **Powerful RAW editing:** light, color, color grading, clarity, haze, layers, crop, perspective and lens correction, without ever
  changing the original.
- 🎭 **Masks with one click:** [finds](https://borisbrock.github.io/RAWPower/guide/layers/#let-the-app-find-the-mask)
  the subject, its surroundings or any object you click, on your own computer.
- 🩹 **Spots gone with a click:** [removes](https://borisbrock.github.io/RAWPower/guide/retouch/)
  dust, pimples and scratches, and finds the dust on its own.
- ✨ **Powerful AI-based denoising:** [one button](https://borisbrock.github.io/RAWPower/guide/detail/#remove-noise)
  removes noise and keeps the details, on your own computer.
- 📤 **Flexible export:** JPEG, JPEG XL, AVIF, TIFF and PNG, for one photo or all of
  them, in the background.
- 🤖 **Ready for AI agents:** let Claude, Codex and others
  [develop a whole folder](https://borisbrock.github.io/RAWPower/guide/ai-agents/), and
  check the result.
- 👌 **Easy to use:** an intuitive, tidy interface, with a search that also understands
  problems, such as "too dark".

![Raw Power with a folder of photos, the main view and the editing tools](docs/screenshot.png)

The project is at an early stage.

## Get started

Download it for Windows or Linux from the
[releases](https://github.com/BorisBrock/RAWPower/releases), or install `rawpower-bin` from the
AUR.

To build it yourself, with [Rust](https://rustup.rs) 1.92 or newer:

```sh
git clone https://github.com/BorisBrock/RAWPower.git
cd RAWPower
./linux_run.sh    # On Windows: windows_run.cmd
```

You also need CMake and a C++ compiler, and on Linux the development files of
OpenSSL. The help explains
[how to install everything](https://borisbrock.github.io/RAWPower/start/install/).
So far, the app has only been tested on Linux.

## Help

The **[help](https://borisbrock.github.io/RAWPower/)** explains everything else, such as:

- [First steps](https://borisbrock.github.io/RAWPower/start/first-steps/)
- [Keyboard and mouse](https://borisbrock.github.io/RAWPower/reference/shortcuts/)
- [Supported cameras and photos](https://borisbrock.github.io/RAWPower/reference/photos/)
- [Files and folders](https://borisbrock.github.io/RAWPower/reference/files/)
- [Troubleshooting](https://borisbrock.github.io/RAWPower/reference/troubleshooting/)

To work on the app or the help, see [CONTRIBUTING.md](CONTRIBUTING.md).

## License

[MIT](LICENSE). The lens correction, clarity, haze removal and the search for dust are partly based on
[LightCraft](licenses/LightCraft-MIT.txt), which is also licensed under the MIT
license. The rawler library is licensed under the LGPL 2.1, which has
additional conditions if you distribute compiled versions. JPEG XL files are written
by [libjxl](https://github.com/libjxl/libjxl), under the BSD license. The neural networks
are not part of Raw Power, and have their own licenses: the GPL 3.0 for noise reduction, MIT and
Meta's DINOv3 License for finding the subject, and Apache 2.0 for selecting objects.
