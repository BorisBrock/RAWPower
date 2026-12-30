<div align="center">

<img src="docs/images/icon.png" alt="" width="128">

# Raw Power

**Powerful RAW development, lightning fast**

[![CI](https://github.com/BorisBrock/RawPower/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/BorisBrock/RawPower/actions/workflows/ci.yml)
[![Help](https://github.com/BorisBrock/RawPower/actions/workflows/docs.yml/badge.svg?branch=main)](https://borisbrock.github.io/RawPower/)
[![Rust 1.92 or newer](https://img.shields.io/badge/rust-1.92%2B-orange?logo=rust)](https://rustup.rs)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](LICENSE)

</div>

A GPU-accelerated RAW photo editor, written in Rust with
[egui](https://github.com/emilk/egui) and [wgpu](https://wgpu.rs).

![Raw Power with a folder of photos, the main view and the editing tools](docs/screenshot.jpg)

## Features

<table>
<tr>
<td width="50%" valign="top">
<a href="https://borisbrock.github.io/RawPower/guide/light-and-color/"><img src="docs/images/features/editing.jpg" alt="The Grand Canyon with its histogram and tone curve"></a>
<h3>🎞️ State-of-the-art editing tools</h3>
Light, tone curve, clarity, haze, layers, crop, perspective and lens correction. Your originals are never changed.
</td>
<td width="50%" valign="top">
<a href="https://borisbrock.github.io/RawPower/guide/detail/#remove-noise"><img src="docs/images/features/denoise.jpg" alt="The head of an egret at ISO 8000: noisy at the left, clean at the right"></a>
<h3>✨ Cutting-edge noise reduction</h3>
One button removes the noise and keeps the details. Here at ISO 8000, before and after.
</td>
</tr>
<tr>
<td width="50%" valign="top">
<a href="https://borisbrock.github.io/RawPower/guide/color/"><img src="docs/images/features/color.jpg" alt="A forest in warm light next to the wheels for color grading"></a>
<h3>🎨 Powerful color editing and grading</h3>
Wheels for shadows, midtones and highlights, a color mixer, and edits for any color you pick.
</td>
<td width="50%" valign="top">
<a href="https://borisbrock.github.io/RawPower/guide/retouch/"><img src="docs/images/features/spots.jpg" alt="Three circles in a blue sky mark dust that was found and removed"></a>
<h3>🩹 Spots and objects gone with a click</h3>
Heal dust, pimples and scratches with a click or a brush. The app also finds dust on its own, and a neural network removes whole objects.
</td>
</tr>
<tr>
<td width="50%" valign="top">
<a href="https://borisbrock.github.io/RawPower/guide/layers/#let-the-app-find-the-mask"><img src="docs/images/features/selection.jpg" alt="A squirrel, which the app has selected in red, down to the fur"></a>
<h3>🎭 AI-powered selection</h3>
Finds the subject, the background or any object you click. It all happens on your own computer.
</td>
<td width="50%" valign="top">
<a href="https://borisbrock.github.io/RawPower/start/window/"><img src="docs/images/features/interface.jpg" alt="The whole window in the light theme"></a>
<h3>👌 Modern, clean and intuitive</h3>
A tidy interface, dark or light, with a search that also understands problems, such as "too dark".
</td>
</tr>
<tr>
<td width="50%" valign="top">
<h3>⚡ Super fast and efficient</h3>
A lean native app, written in Rust. Your graphics card applies the edits, and the interface never waits.
</td>
<td width="50%" valign="top">
<h3>🤖 Full AI support</h3>
With the integrated MCP server, Claude, Codex and others can <a href="https://borisbrock.github.io/RawPower/guide/ai-agents/">develop a whole folder</a> and check the result.
</td>
</tr>
<tr>
<td width="50%" valign="top">
<h3>🐧 Cross-platform</h3>
Runs on Windows and Linux.
</td>
<td width="50%" valign="top">
<h3>🆓 Free and open source</h3>
No subscription and no account, under the <a href="LICENSE">MIT license</a>.
</td>
</tr>
</table>

You can export one photo or all of them as JPEG, JPEG XL, AVIF, TIFF and PNG, in the background.

## Get started

Download it for Windows or Linux from the
[releases](https://github.com/BorisBrock/RawPower/releases), or install `rawpower-bin` from the
AUR.

To build it yourself, with [Rust](https://rustup.rs) 1.92 or newer:

```sh
git clone https://github.com/BorisBrock/RawPower.git
cd RawPower
./linux_run.sh    # On Windows: windows_run.cmd
```

You also need CMake and a C++ compiler, and on Linux the development files of
OpenSSL. The help explains
[how to install everything](https://borisbrock.github.io/RawPower/start/install/).

## Help

The **[help](https://borisbrock.github.io/RawPower/)** explains everything else, such as:

- [First steps](https://borisbrock.github.io/RawPower/start/first-steps/)
- [Keyboard and mouse](https://borisbrock.github.io/RawPower/reference/shortcuts/)
- [Supported cameras and photos](https://borisbrock.github.io/RawPower/reference/photos/)
- [Files and folders](https://borisbrock.github.io/RawPower/reference/files/)
- [Troubleshooting](https://borisbrock.github.io/RawPower/reference/troubleshooting/)

To work on the app or the help, see [CONTRIBUTING.md](CONTRIBUTING.md).

## License

[MIT](LICENSE). The lens correction, clarity, haze removal and the search for dust are partly based on
[LightCraft](licenses/LightCraft-MIT.txt), which is also licensed under the MIT
license. The rawler library is licensed under the LGPL 2.1, which has
additional conditions if you distribute compiled versions. JPEG XL files are written
by [libjxl](https://github.com/libjxl/libjxl), under the BSD license. The neural networks
are not part of Raw Power, and have their own licenses: the GPL 3.0 for noise reduction, MIT and
Meta's DINOv3 License for finding the subject, Apache 2.0 for selecting objects, and the CreativeML
Open RAIL++-M for removing them.

The photos in the pictures are not under the MIT license. See the
[photo credits](https://borisbrock.github.io/RawPower/reference/credits/).
