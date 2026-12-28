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
- 🎞️ **Powerful RAW editing:** light, color, crop and lens correction, without ever
  changing the original.
- ✨ **Powerful AI-based denoising:** [one button](#noise-reduction) removes noise and
  keeps the details, on your own computer.
- 👌 **Easy to use:** an intuitive, tidy interface, with a search that also understands
  problems, such as "too dark".

![Raw Power with a folder of photos, the main view and the editing tools](docs/screenshot.png)

The project is at an early stage: there is no export yet.

**[Read the help](https://borisbrock.github.io/RAWPower/)** to get started.

## Features

- **Library:** opens a folder and shows its RAW and JPEG photos as thumbnails.
  They are made from the previews inside RAW files, on several CPU cores, and
  cached. JPEG copies of RAW photos in the same folder are not listed. The
  folder dialog starts in the folder you opened last.
- **Rating:** go through a folder with the keyboard, give photos up to five
  stars or reject them, and filter the list. Rejected photos are only hidden,
  until you move them to the trash with the filter menu.
- **Main view:** zoom, pan, and compare with the original. Photos appear at
  once, thanks to the preview inside the file, and the next one is loaded in
  advance. The zoom stays when switching photos, to compare their sharpness.
- **Natural look:** photos start with a tone curve similar to the one cameras use
  for their JPEGs.
- **Tools:** exposure, brightness, contrast, highlights, shadows, whites, blacks,
  temperature, tint, vibrance, saturation and vignette. All edits are applied on
  the GPU. Tools marked with "Soon" do not work yet.
- **Noise reduction:** removes noise from RAW photos with a neural network, while
  keeping the details. One button, and a slider for the strength.
- **Tidy tool panel:** tools are sorted into a few tabs, can be collapsed, reset
  and added to a tab with favorites. The search also understands problems, such
  as "too dark". The layout is kept in `raw-power/tools.json` in the folder for
  settings of your system.
- **Copy edits:** use the edits of one photo for others, with the toolbar, the
  keyboard or a right-click in the list. The crop is not copied.
- **Navigator:** shows the whole photo and which part of it is visible. Drag the
  frame to move the main view, or click a place to go there.
- **Lens correction:** distortion, dark corners and color fringes are corrected
  automatically, and each can be turned off.
- **Histogram and info:** camera, lens, exposure, file and location of a photo.
- **Crop:** a frame with free or fixed aspect ratios, and straightening by
  slider, by turning the photo, or by drawing a line along the horizon.
- **Settings:** a dark and a light theme, accent colors, and the size of the
  caches, which can be cleaned. The gear next to "Open folder…" opens them, and
  they can be searched. They are kept in `raw-power/settings.json` in the folder
  for settings of your system.
- **Non-destructive:** edits and ratings are saved automatically in a small JSON file next to
  each photo (`photo.ARW.rawpower.json`). The photo itself is never changed.

## Build and run

You need [Rust](https://rustup.rs) 1.92 or newer. With rustup, the right version
is installed automatically. On Linux, the development files of OpenSSL are needed
as well (`libssl-dev` on Debian and Ubuntu, `openssl-devel` on Fedora).

```sh
cargo run --release                      # start the app
cargo run --release -- path/to/photos    # open a folder or photo directly
```

The build downloads [ONNX Runtime](https://onnxruntime.ai), and puts the library
`webgpu_dawn` next to the app in `target/release`. The app needs it to start, so
copy both if you move the app somewhere else.

On Linux, the help explains how to
[add the app to the menu](https://borisbrock.github.io/RAWPower/start/install/#add-it-to-the-menu-on-linux).
With Wayland, this is also needed for the icon of the window.

So far, the app has only been tested on Linux.

## Controls

| Action | Input |
|---|---|
| Open a folder | Ctrl+O |
| Open the settings | Ctrl+, |
| Previous or next photo | Arrow keys |
| Rate with 0 to 5 stars, and go to the next photo | 0 to 5 |
| Reject, and go to the next photo; again to take it back | X |
| Copy the edits of a photo / paste them to another | Ctrl+C / Ctrl+V |
| Undo the last edit, rating or rejection | Ctrl+Z |
| Rate, reject, copy or paste edits with the mouse | Right-click on a photo in the list |
| Zoom | Mouse wheel, pinch, or Ctrl with + and − |
| Pan | Drag, or two fingers on a touchpad |
| Switch between fit and 100% | Double-click |
| Fit / 100% | Ctrl+0 / Ctrl+1 |
| Pan with the navigator | Drag the frame, or click a place |
| Zoom with the navigator | Its slider, mouse wheel, or double-click |
| Compare with the original | B |
| Crop | R, then Enter to finish or Esc to cancel |
| Rotate while cropping | Drag outside of the frame |
| Level the horizon while cropping | Ctrl and drag along it |
| Keep the shape / resize from the middle | Shift / Alt while dragging the frame |
| Swap landscape and portrait while cropping | X |
| Search the tools, or the settings while they are open | Ctrl+F |
| Fine slider control | Shift while dragging |
| Reset a slider | Double-click it |
| Collapse or expand a tool | Click its name |

## Supported cameras

RAW files are decoded by [rawler](https://github.com/dnglab/dnglab), which
supports many cameras from Sony, Canon, Nikon, Panasonic, Olympus, Pentax, Leica
and others. Raw Power itself has only been tested with files from a Sony A7 III.
Fujifilm cameras with an X-Trans sensor are not supported yet.

## Lens correction

The data comes from the photo itself or from the lens database of
[lensfun](https://lensfun.github.io):

- **Distortion:** Sony cameras save it with each photo. This is used for the A7 III
  and A7R IVA, where the result has been compared with JPEGs of the camera. For others, it
  comes from the database.
- **Color fringes:** always from the database.
- **Dark corners:** from the database, except for Sony photos taken with "Shading
  Comp.", as the camera has already corrected the RAW data then.

The database is not part of Raw Power. On Linux, install the package `lensfun`
(or `liblensfun-data-v1` on Debian and Ubuntu). On other systems, copy the XML
files from its [`data/db`](https://github.com/lensfun/lensfun/tree/master/data/db)
to `raw-power/lensfun` in the folder for settings of your system. JPEGs are not
corrected, as cameras have usually done that already.

## Noise reduction

Click "Denoise" in the tab "Detail". This uses
[Okeinla 1.0](https://github.com/AyedaOk/okeinla), a neural network that works on
the data of the sensor. The app asks before downloading it once from Hugging Face
(117 MB). After that, everything happens on your computer.

A photo with 24 megapixels takes about 15 seconds on a Radeon 880M, a graphics
card for laptops. If the graphics card cannot be used, the processor does it,
which takes a few times longer. The result is kept, so the photo opens quickly the
next time. You can go on editing in the meantime.

Denoised photos are kept in `raw-power/denoised` in the folder for caches of your
system, up to 4 GB, and the network in `raw-power/models` in the one for data. Both
can be deleted at any time, the photos also in the settings. JPEGs cannot be denoised.

## JPEG files

JPEGs can be edited with the same tools. Unedited, they look as the camera made
them, as its tone curve is not applied twice. They have less room for strong
edits than RAW files, and overexposed areas cannot be recovered. The colour
spaces sRGB, Adobe RGB and Display P3 are supported; others are shown as sRGB.

## Adding cameras and colour spaces

Tone curves of cameras and the known colour spaces are lists in
[`src/profile.rs`](src/profile.rs). A curve can be for one model, or for all
models of a manufacturer; other cameras use a default curve.

## Tests

```sh
cargo test                  # without a GPU
cargo test -- --ignored     # the tests that need a GPU
```

For every pull request that changes the code, GitHub Actions runs the tests that do
not need a GPU, `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings`.

## Help

The [help](https://borisbrock.github.io/RAWPower/) is made with
[Zensical](https://zensical.org) from the files in [`docs`](docs), and published
when they change on `main`. To see your changes while you write:

```sh
pip install -r requirements-docs.txt
zensical serve
```

## License

[MIT](LICENSE). The lens correction is partly based on
[LightCraft](licenses/LightCraft-MIT.txt), which is also licensed under the MIT
license. The rawler library is licensed under the LGPL 2.1, which has
additional conditions if you distribute compiled versions. The neural network for
noise reduction is not part of Raw Power; it is licensed under the GPL 3.0.
