# Raw Power

A fast, GPU-accelerated RAW photo editor, written in Rust with
[egui](https://github.com/emilk/egui) and [wgpu](https://wgpu.rs).

![Raw Power with a folder of photos, the main view and the editing tools](docs/screenshot.png)

The project is at an early stage: there is no export and no crop tool yet.

## Features

- **Library:** opens a folder and shows its RAW photos as thumbnails. They are
  made from the previews inside the files, on several CPU cores, and cached.
- **Main view:** zoom, pan, and compare with the original.
- **Tools:** exposure, brightness, contrast, highlights, shadows, temperature,
  tint, vibrance and saturation, sorted into tabs and searchable. All edits are
  applied on the GPU.
- **Non-destructive:** edits are saved automatically in a small JSON file next to
  each photo (`photo.ARW.rawpower.json`). The photo itself is never changed.

## Build and run

You need [Rust](https://rustup.rs) 1.88 or newer.

```sh
cargo run --release                      # start the app
cargo run --release -- path/to/photos    # open a folder or photo directly
```

So far, the app has only been tested on Linux.

## Controls

| Action | Input |
|---|---|
| Open a folder | Ctrl+O |
| Previous or next photo | Arrow keys |
| Zoom | Mouse wheel, pinch, or Ctrl with + and − |
| Pan | Drag, or two fingers on a touchpad |
| Switch between fit and 100% | Double-click |
| Fit / 100% | Ctrl+0 / Ctrl+1 |
| Compare with the original | B |
| Search the tools | Ctrl+F |
| Fine slider control | Shift while dragging |
| Reset a slider | Double-click it |

## Supported cameras

RAW files are decoded by [rawler](https://github.com/dnglab/dnglab), which
supports many cameras from Sony, Canon, Nikon, Panasonic, Olympus, Pentax, Leica
and others. Raw Power itself has only been tested with files from a Sony A7 III.
Fujifilm cameras with an X-Trans sensor are not supported yet.

## Tests

```sh
cargo test                  # without a GPU
cargo test -- --ignored     # the tests that need a GPU
```

## License

[MIT](LICENSE). The rawler library is licensed under the LGPL 2.1, which has
additional conditions if you distribute compiled versions.
