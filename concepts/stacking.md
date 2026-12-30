# Concept: Merging photos (panorama, HDR, focus, stars)

> **Status:** all steps are built, see `merge/`,
> `src/merged.rs`, `src/merge_dialog.rs` and the [help](../docs/guide/merge.md). There is no preview
> in the window, no "Show photos", and the symbol has no number. Focus has no options, as none were
> needed in the trial. The ground below the stars is found without a brush to correct it.
> Panoramas needed no SIFT, no library and no warping of near things: corners with small pictures around
> them were enough, and the seams go around what does not fit. Not tested with real photos: several rows,
> and full circles. Decided: HDR first, virtual photos, tone mapping as a tool for all photos, and the
> name "Merge…".

| Question | Answer |
|---|---|
| Does it fit the app? | **Yes, very well.** The app already works with linear light and floating-point numbers, and finds edits, thumbnails and exports by the path of a photo. A merged photo can be just another path. |
| Is it too complicated? | **No, but it is four features, not one.** They share about half of the work. HDR is the easiest, a good panorama the hardest. |
| Is AI needed? | **No.** Classic methods aligned all six test sets. |
| Is there a library that does it? | **Not a suitable one.** I recommend writing it in Rust, with small crates for the math. |

**My recommendation:** the common base and HDR first, then panorama, focus and stars, each as a step
of its own that you can try.

## 1. What I tried

I downloaded six series of RAW photos, and merged them with short Python scripts at half the
resolution. The scripts are only a trial, not a start for the real code.

![Panorama, HDR, focus and stars](stacking.jpg)

*From the top: panorama of 4 photos. Then one photo at the left, and the result at the right: HDR of 5
photos, focus of 31, stars of 10 (a small part, enlarged).*

| Series | Alignment | Result |
|---|---|---|
| **Panorama**, field, 6 photos | Error 0.35 pixels | No visible seam |
| **Panorama**, forest, 4 photos | 3.2 pixels, as the camera also moved sideways and branches are close | Good at this size. Not checked at 100% |
| **HDR**, car, 5 photos one stop apart | 0.6 to 0.7 pixels, after shifts of up to 16 | The sun and its surroundings are back, and half the noise in the shadows |
| **HDR**, trees, 6 photos over 10 stops | 0.4 to 0.9 pixels for five of them. **Wrong for the brightest**, which is mostly white | The sky is back |
| **Focus**, macro, 31 photos | Works, although the size changes by 11% | 98% of the detailed areas are about as sharp as in the best photo, instead of 11% in a single one |
| **Stars**, 10 photos without tracking | About 900 stars each, error 0.6 pixels | Sharp stars, and 3.8 times less noise. A little of that is only the softening from moving the pixels |

Aligning took 2 to 7 seconds per series and merging 1 to 9, without the graphics card. Full
resolution has four times the pixels.

**What went wrong first, and what it teaches:**

- **OpenCV's ready-made stitcher failed for both panoramas** with its default settings: one was
  badly distorted, the other ended with an error. The photos were upright ones that I had not
  rotated. My own version of the same idea worked, once it knew how the camera was held.
- **HDR had a hard line and pink areas in the sky** until overexposed pixels were found in the RAW
  data, before anything else is done, with a soft transition. The app rebuilds highlights early
  (`highlights.rs`), so it has to remember which pixels were lost.
- **Matching details fails between photos with a different focus,** if they are far apart. Comparing the
  whole picture works.
- **An alignment can be wrong without an error.** So each one needs a check, and the app has to say
  "Photo 1 does not fit and was left out" instead of showing a bad result.

**Not tested:** people or leaves that move between the photos, long series of stars, panoramas with
several rows, and series from phones. There is only one series each for focus and stars.

## 2. How it could look

1. **Select photos** in the list with Ctrl and Shift. Today, only one can be selected, so this is new.
   It would also help for rating and export. For a box of "Similar photos", one click could select all.
2. **"Merge…"** in the menu opens a window with four choices. The app suggests one: different
   exposures mean HDR, long exposures at night mean stars.
3. **A small preview** appears, with few options (see below).
4. **"Create"** works in the background, with progress and "Cancel".
5. The result appears in the list next to its first photo, with a **symbol and a number** in the corner,
   such as a panorama symbol and "6". Its menu has "Change…" and "Show photos".

It is then edited like any other photo: exposure, layers, crop, retouch, export.

| Kind | Options |
|---|---|
| **HDR** | Reduce ghosts (off, low, high) |
| **Panorama** | Projection (automatic, flat, cylinder, sphere), crop the borders |
| **Focus** | Smoothness of the transitions |
| **Stars** | Sharp ground (on or off), what to do with satellites (remove or keep) |

**Tone mapping is not part of merging.** It becomes a tool in the "Light" tab, next to "Highlights" and
"Shadows", with "Strength" and "Detail". So it reacts at once, can be changed at any time, and also
helps single photos. The merged photo keeps the full range of light.

## 3. How the virtual photo works

- **A small recipe file** next to the photos, such as `DSC00412-Panorama.rawpower`. It holds the kind,
  the names of the photos, the options and the alignment.
- **The pixels are in the cache,** in the compressed format that noise reduction already uses. If they
  are deleted, the app makes them again from the recipe.
- **`raw::load` gets a third case** next to RAW and JPEG. Edits, rating, thumbnails, layers and export
  then need few changes, as they only know a path.
- **If a photo of the series is missing,** the merged one cannot be made again. The app has to warn
  before it moves such photos to the trash.

The alternative is a **DNG file with all pixels**, like Lightroom. Other apps could read it, and it does not
depend on the photos. But it can have several hundred MB, and would not be virtual. I would offer it
later, as an export.

**Details that matter:**

- **The same colors for all photos.** The app now matches each RAW file with its own JPEG (`Look` in
  `colors.rs`). In a series, all have to use the look and white balance of one photo, or the
  seams become visible.
- **Lens correction first.** Now it happens at the end, on the graphics card. For panoramas and stars, it
  has to be done before aligning, and must not be applied twice.
- **Memory:** a photo with 24 megapixels needs 290 MB while it is processed. A series of 30 does
  not fit, so photos have to be read one after the other.
- **Size of panoramas:** the graphics card limits the length of a side, often to 16,384 pixels. Larger
  ones have to be made smaller at first. Tiles would be a big change.

## 4. Methods

| Step | Method |
|---|---|
| Find the same points | SIFT, on a copy with even brightness. Its patent has expired |
| Drop wrong pairs | RANSAC, or its newer version MAGSAC |
| **Panorama** | One rotation per photo and a common focal length, improved together ("bundle adjustment"). Then equal brightness, a seam where the photos differ least, and blending in several sizes (Burt and Adelson; Brown and Lowe, as in AutoStitch) |
| **HDR** | Average of the linear light. Longer exposures count more, as they have less noise, and lost pixels do not count. For ghosts, compare each photo with a reference |
| **Tone mapping** | Reduces large differences and keeps the small ones. Local Laplacian filters are the best known quality; the app's existing "Surroundings" for highlights and shadows are a faster start |
| **Focus** | Compares whole pictures (ECC) from neighbour to neighbour, with a change of size. Then takes the sharpest photo for each place and size of detail, as the free program focus-stack does with wavelets |
| **Stars** | Finds stars as points, matches their pattern, and allows for the wide angle. Then an average that leaves out outliers, such as satellites and planes. The ground is averaged without alignment, with a mask |

For the mask of the ground, the app's network for "Subject" is probably not right, as it looks for
objects. I would first try to find the sky from the movement of the stars, with a brush to correct it.

## 5. Libraries

| Library | Verdict |
|---|---|
| [OpenCV](https://github.com/twistedfall/opencv-rust) (Rust bindings, MIT) | Has nearly everything, but is a large C++ library that every build and package would need. Its stitcher failed here. **No** |
| [Hugin](https://hugin.sourceforge.io) and its tools | Very good, but separate programs under the GPL. **No**, only to compare |
| [focus-stack](https://github.com/PetteriAimonen/focus-stack) (MIT) | Good **template** for the method. C++ with OpenCV |
| [astroalign](https://github.com/quatrope/astroalign) (MIT) | Good **template** for matching stars. Python |
| [seiza](https://crates.io/crates/seiza) (Rust, Apache 2.0 and others) | Finds stars. **Worth a look**, but the simple search in my trial was enough |
| [lowe-sift](https://crates.io/crates/lowe-sift) (MIT), [kornia-imgproc](https://crates.io/crates/kornia-imgproc) (Apache 2.0) | **To try first** for finding points, before writing it. Not tested yet |
| [nalgebra](https://crates.io/crates/nalgebra), [levenberg-marquardt](https://crates.io/crates/levenberg-marquardt) (MIT, Apache 2.0) | **Yes**, for the math of the panorama |

## 6. AI models

| Model | For | Verdict |
|---|---|---|
| [LightGlue](https://github.com/cvg/LightGlue) (Apache 2.0) with [ALIKED](https://github.com/Shiaoming/ALIKED) (BSD) | Matching points | About 50 MB for the matcher, and there is an ONNX version, which the app can run. **Later**, if SIFT fails too often |
| [XFeat](https://github.com/verlab/accelerated_features) (Apache 2.0) | Same, smaller | Alternative to it |
| [LoMa](https://github.com/davnords/LoMa) (2026, MIT) | Same, for very difficult pairs | Its authors report better results than LightGlue. Made for harder cases than a normal series |
| [VAEEDOF](https://arxiv.org/abs/2510.19581) (2025) | Focus | Merges up to seven photos at once. I did not check its license. It can invent details, so **no** |
| Okeinla, already in the app | Noise | Could clean the photos **before** merging. To test later, as stacking already reduces noise |

## 7. Steps

Sizes are rough guesses, for code without tests. For comparison: `heal.rs` has 1,500 lines.

| Step | Contents | Lines | Risk |
|---|---|---|---|
| **1. Base and HDR** | Select several photos, window, recipe, cache, symbol, alignment, merging, tone mapping | 2,500 | Low. Ghosts need care |
| **2. Panorama** | Rotations, projections, seams, blending, borders | 1,500 | **High:** near objects, large sizes |
| **3. Focus** | Alignment of whole pictures, choice of the sharpest | 600 | Medium: halos at edges |
| **4. Stars** | Find and match stars, average without outliers, ground | 900 | Medium: border between sky and ground |

**Left out at first:** darks, flats and bias for stars, HDR panoramas, filling the borders of a panorama, and
higher resolution from several photos.

## 8. Decisions for you

1. **Is the order right?** I recommend HDR first, as it needs the least and builds the base for all others.
2. **Virtual, as you described, or a DNG file?** I recommend virtual, with DNG as an export later.
3. **Tone mapping as a tool for all photos?** I recommend it, instead of an option of merging.
4. **Name:** "Merge…", as in Lightroom, or "Stack…"? I recommend "Merge…", as it fits all four.

## 9. Test photos

They are in `~/Downloads/TESTPHOTOS/stacking`, about 1.9 GB, with sources and licenses in `README.md`.
The app can already open a photo of each series.

Photos in the picture above: forest by stefan.chirila, car by zhopudey, stars by Sébastien Guyader (all CC
BY-SA), macro by [jjjsood](https://huggingface.co/datasets/jjjsood/focus-stack-sample) (CC BY 4.0). All were
merged and changed.
