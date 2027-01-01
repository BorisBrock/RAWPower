# Raw Power

A free RAW photo editor for Linux and Windows. It is written in Rust, and your graphics card
applies the edits, so you see each change at once.

**[Website](https://borisbrock.de/rawpower/)** ·
**[Download](https://github.com/BorisBrock/RawPower/releases/latest)** ·
**[Help](https://borisbrock.github.io/RawPower/)**

[![A bay in Thailand in Raw Power, with the color grading wheels at the right](docs/images/readme/window.webp)](https://borisbrock.de/rawpower/)

On the [website](https://borisbrock.de/rawpower/), you can try some of the sliders in your browser.

## What it does

### Masks that find the subject

![A monkey, selected in red by the app, and the same monkey with a warmer forest behind it](docs/images/readme/monkey.webp)

Raw Power found this monkey by itself, and a second click made the mask for the forest. You can also
click any object, draw a gradient or paint. A photo can have up to 15
[layers](https://borisbrock.github.io/RawPower/guide/layers/), each with its own light, color and detail tools.

### Any color, changed to another

![An old pink car, and the same car in turquoise](docs/images/readme/car.webp)

The car is pink in real life. Besides this color editor, there are grading wheels, a color
mixer, black and white with color filters, and LUTs. See [Color tools](https://borisbrock.github.io/RawPower/guide/color/).

### Things that should not be there

![A beach with a person walking at the water, and the same beach without that person](docs/images/readme/beach.webp)

Drag a rectangle around a person or an object, and a neural network fills in what is behind it. Dust
and pimples vanish with a click. See [Remove spots and objects](https://borisbrock.github.io/RawPower/guide/retouch/).

### One folder, or all your years

Raw Power does not force a workflow on you, and you can change it at any time:

- **[Folder by folder](https://borisbrock.github.io/RawPower/workflows/folders/):** open a folder, edit, export,
  done. Like a session in other apps, fully local and with nothing to set up
- **[A library](https://borisbrock.github.io/RawPower/workflows/library/):** all your folders in one list, like a
  catalog, but without importing them
- **[An archive](https://borisbrock.github.io/RawPower/workflows/archive/):** the app moves finished folders to a
  USB disk or a NAS, checks every file, and brings them back when you need them
- **[Several computers](https://borisbrock.github.io/RawPower/workflows/computers/):** all that open the same
  network folder see the same edits

Edits are always next to the photos, so no catalog can break or get lost.
[Compare the workflows](https://borisbrock.github.io/RawPower/workflows/).

### And the rest

- [The look of your camera](https://borisbrock.github.io/RawPower/guide/light/#the-look-of-your-camera): each RAW photo starts with the brightness, contrast and colors of the camera's own JPEG
- [Light](https://borisbrock.github.io/RawPower/guide/light/): exposure, highlights, shadows, tone curves and tone mapping
- [Detail](https://borisbrock.github.io/RawPower/guide/detail/): noise reduction for RAW photos, texture, clarity and haze removal
- [Shape](https://borisbrock.github.io/RawPower/guide/crop/): crop, straighten and perspective, and [lens correction](https://borisbrock.github.io/RawPower/guide/lens/)
- [Merging](https://borisbrock.github.io/RawPower/guide/merge/): HDR, focus stacks, stars, panoramas, fireworks, and places without the people in front of them
- [Sorting](https://borisbrock.github.io/RawPower/guide/rate/): stars, filters and groups of similar photos
- [Variants](https://borisbrock.github.io/RawPower/guide/variants/): several edits of one photo, without copying the file
- [Export](https://borisbrock.github.io/RawPower/guide/export/): JPEG, JPEG XL, AVIF, TIFF and PNG, one photo or all of them, also to your own [Immich](https://immich.app) server
- [AI agents](https://borisbrock.github.io/RawPower/guide/ai-agents/): an MCP server, with which Claude, Codex and others can edit a folder

Your originals are never changed: the edits are in a small file next to each photo. The neural
networks are downloaded when you first need them, and run on your own computer. Raw Power never
uploads your photos, unless you export them to your own Immich server. Only if you connect an AI
agent, it sends small pictures to its provider.

## Install

- **Windows:** the `.msi` installer or the portable `.zip` from the
  [latest release](https://github.com/BorisBrock/RawPower/releases/latest).
  [Windows warns about the app](https://borisbrock.github.io/RawPower/start/install/#windows-warns-about-the-app):
  choose "More info", and then "Run anyway"
- **Linux:** the `.AppImage` or the `.tar.gz` from the same page, for distributions from 2024 or newer
- **Arch Linux:** [`rawpower-bin`](https://aur.archlinux.org/packages/rawpower-bin) from the AUR

It may also work on macOS, but nobody has tested that yet.

### Build it yourself

You need [Rust](https://rustup.rs) 1.92 or newer, CMake, a C++ compiler, and on Linux the
development files of OpenSSL. The help lists
[the packages for each system](https://borisbrock.github.io/RawPower/start/install/#build-it-yourself).

```sh
git clone https://github.com/BorisBrock/RawPower.git
cd RawPower
./linux_run.sh    # On Windows: windows_run.cmd
```

The interface uses [egui](https://github.com/emilk/egui), and the graphics card is used through
[wgpu](https://wgpu.rs). To work on the app or the help, see [CONTRIBUTING.md](CONTRIBUTING.md).

Something does not work? See [Troubleshooting](https://borisbrock.github.io/RawPower/reference/troubleshooting/),
or [report it](https://github.com/BorisBrock/RawPower/issues).

## License

Raw Power is free software under the [GNU AGPL 3.0](LICENSE): you may use, change and share it, but if
you share a changed version, or let others use it over a network, you must offer them its source under the
same license. The crates in `demosaic`, `jxl` and `merge` are under the
[MIT license](licenses/RawPower-crates-MIT.txt), so that other projects can use them more freely. Versions up to
0.6.0 were released under the MIT license.

The lens correction, clarity, haze removal and the search for dust are partly based on
[LightCraft](licenses/LightCraft-MIT.txt), which is licensed under the MIT license.
The rawler library is licensed under the LGPL 2.1, which has
additional conditions if you distribute compiled versions. JPEG XL files are written
by [libjxl](https://github.com/libjxl/libjxl), under the BSD license. The neural networks
are not part of Raw Power, and have their own licenses: the GPL 3.0 for noise reduction, MIT and
Meta's DINOv3 License for finding the subject, Apache 2.0 and Meta's SAM License for finding the sky,
Apache 2.0 for selecting objects, and the CreativeML Open RAIL++-M for removing them.

The photos on this page are by Boris Brock, and are not under the license of Raw Power.
