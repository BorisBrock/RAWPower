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
select the skin of each person, brighten their eyes, click any object, draw a gradient or paint. A photo can have up to 15
[layers](https://borisbrock.github.io/RawPower/guide/layers/), each with its own light, color and detail tools.

### Any color, changed to another

![An old pink car, and the same car in turquoise](docs/images/readme/car.webp)

The car is pink in real life. Besides this color editor, there are grading wheels, a color
mixer, black and white with color filters, and LUTs. See [Color tools](https://borisbrock.github.io/RawPower/guide/color/).

### Things that should not be there

![A beach with a person walking at the water, and the same beach without that person](docs/images/readme/beach.webp)

Drag a rectangle around a person or an object, and a neural network fills in what is behind it. Dust
and pimples vanish with a click, and the app can find them by itself. See [Remove spots and objects](https://borisbrock.github.io/RawPower/guide/retouch/).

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

- [A natural look](https://borisbrock.github.io/RawPower/guide/light/#raw-look): RAW photos start with clear contrast, crisp details and the colors of your camera
- [Light](https://borisbrock.github.io/RawPower/guide/light/): exposure, highlights, shadows, tone curves and tone mapping
- [Detail](https://borisbrock.github.io/RawPower/guide/detail/): noise reduction for RAW photos, texture, clarity, haze and purple fringe removal
- [Shape](https://borisbrock.github.io/RawPower/guide/crop/): crop, straighten and perspective, and [lens correction](https://borisbrock.github.io/RawPower/guide/lens/)
- [Merging](https://borisbrock.github.io/RawPower/guide/merge/): HDR, focus stacks, stars, panoramas, fireworks, and places without the people in front of them
- [Sorting](https://borisbrock.github.io/RawPower/guide/rate/): stars, filters and groups of similar photos
- [Variants](https://borisbrock.github.io/RawPower/guide/variants/): several edits of one photo, without copying the file
- [Export](https://borisbrock.github.io/RawPower/guide/export/): JPEG, JPEG XL, AVIF, TIFF and PNG, one photo or all of them, also to your own [Immich](https://immich.app) server
- [AI agents](https://borisbrock.github.io/RawPower/guide/ai-agents/): an MCP server, with which Claude, Codex and others can edit a folder

Your originals are never changed: the edits are in a small file next to each photo. Raw Power never
uploads your photos, unless you export them to your own Immich server.

## Why I made it

The big photo editors do not run on Linux, and more and more apps are only available as a subscription.
That was a no-go for me. There are free and open alternatives, but I found many of them too technical and
too complicated to use.

So I decided to make the editor I was missing: incredibly powerful, but still super easy to use. It
supports every kind of workflow and runs on your own computer, without a cloud in the background. And it
is free and open source.

## AI is optional

You can edit a photo from start to finish without AI. Light, color, crop, healing, gradients and brushes
are normal algorithms.

Five tools can use neural networks: "Auto adjust", noise reduction, automatic masks, object selection and object
removal. The one for "Auto adjust" is tiny and part of the app. It only sets the normal sliders.

- **Nothing without your consent:** the app asks before it downloads a network
- **On your computer:** the networks run locally, and you need no account or subscription
- **Only one tool invents things:** object removal. To stay with what the camera saw, do not use it

Noise reduction also has a classic method without AI, which works on any computer. An
[AI agent](https://borisbrock.github.io/RawPower/guide/ai-agents/) can only edit your photos if you set it
up yourself. It then sends small pictures to its provider, unless its model runs on your computer.

Raw Power itself is developed with the help of an AI, [Claude Code](https://claude.com/claude-code).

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

## Thank you

- **My friends and family**, for testing and for their sample photos
- **[rawler](https://github.com/dnglab/dnglab)**, which reads the RAW files, and
  **[lensfun](https://lensfun.github.io)**, for its lens database
- **[egui](https://github.com/emilk/egui)**, **[wgpu](https://wgpu.rs)**,
  **[ONNX Runtime](https://onnxruntime.ai)**, **[ort](https://ort.pyke.io)** and
  **[libjxl](https://github.com/libjxl/libjxl)**, on which the app is built
- **[LightCraft](https://github.com/storytold/lightcraft)**, for the basis of several tools
- **[RapidRAW](https://github.com/CyberTimon/RapidRAW)**, for ideas and for hosting networks that Raw Power uses
- The makers of **[Okeinla](https://github.com/AyedaOk/okeinla)**,
  **[BiRefNet](https://github.com/ZhengPeng7/BiRefNet)**,
  **[SAM 2](https://github.com/facebookresearch/sam2)**,
  **[EfficientSAM3](https://github.com/SimonZeng7108/efficientsam3)**,
  **[MediaPipe](https://github.com/google-ai-edge/mediapipe)**,
  **[YuNet](https://github.com/ShiqiYu/libfacedetection)** and
  **[OSOR](https://github.com/Zhouqm-Git/osor)**, for the neural networks
- **You**, for using Raw Power, and for every bug report and idea

## License

Raw Power is free software under the [GNU AGPL 3.0](LICENSE): you may use, change and share it, but if
you share a changed version, or let others use it over a network, you must offer them its source under the
same license. The crates in `demosaic`, `denoise`, `jxl` and `merge` are under the
[MIT license](licenses/RawPower-crates-MIT.txt), so that other projects can use them more freely. Versions up to
0.6.0 were released under the MIT license.

The lens correction, clarity, haze removal and the search for dust are partly based on
[LightCraft](licenses/LightCraft-MIT.txt), which is licensed under the MIT license.
The rawler library is licensed under the LGPL 2.1, which has
additional conditions if you distribute compiled versions. JPEG XL files are written
by [libjxl](https://github.com/libjxl/libjxl), under the BSD license. The lens database is from
[lensfun](https://lensfun.github.io), under
[CC BY-SA 3.0](licenses/lensfun-database-CC-BY-SA-3.0.txt). The downloaded neural networks
are not part of Raw Power, and have their own licenses: the GPL 3.0 for AI noise reduction, MIT and
Meta's DINOv3 License for finding the subject, Apache 2.0 and Meta's SAM License for finding the sky,
Apache 2.0 and MIT for finding skin and eyes,
Apache 2.0 for selecting objects, and the CreativeML Open RAIL++-M for removing them.

The photos on this page are by Boris Brock, and are not under the license of Raw Power.
