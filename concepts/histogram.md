# Concept: A more useful histogram

> **Implemented.** What differs from this concept: the left triangle is only lit where all three
> colors are black, as strong colors often have one that is 0. The triangles need about 8 of the
> 786,432 pixels in the larger copy, so that a single reflection does not light them; for 24
> megapixels, that is an area of about 16 × 16 pixels. The larger copy is always used: on the
> development computer, making the histogram of 24 megapixels takes about 3 ms. The help is in
> `docs/guide/view.md`.

| Question | Answer |
|---|---|
| Is it required? | **Yes, in parts.** Camera data and clipping warnings are common in other apps. The warnings are the bigger gap: today, small lost highlights can go unnoticed. |
| Does it fit the app? | **Yes**, if it stays one graph with one line below it. |
| Is it possible? | **Yes, all of it.** The app already reads the camera data, and can already read colors back from the graphics card. |

**My recommendation:** build the camera data, a better scale, clipping warnings and the color
below the pointer. Leave out other kinds of graphs, and editing by dragging the histogram.

![Mockup: today, with camera data and warnings, and with the pointer on the photo](histogram.png)

The mockup is a drawing with invented data.

## 1. What other tools offer

✔ = found in a source, ? = not found, which does not mean that it is missing. Details are under
[Sources](#sources).

| App | Camera data | Color below the pointer | Clipping warnings | Drag to edit | Other graphs |
|---|---|---|---|---|---|
| Lightroom Classic | ? (I know it from there, but found no source) | ✔ | ✔ Triangles in the corners; red and blue in the photo; key `J` | ✔ | ? |
| Capture One | ✔ ISO, shutter, aperture | ✔ A line in the graph | ✔ In the photo | ? | ? |
| DxO PhotoLab | ? | ✔ Below the histogram | ✔ In the photo | ? | ? |
| darktable | ? | ? | ✔ Red and blue in the photo; a separate one for the RAW data | ✔ Exposure and black level | ✔ Waveform, RGB parade, vectorscope |
| RawTherapee | ? | ✔ In its navigator | ✔ In the photo | ? | ✔ The same, and a RAW histogram |

## 2. What makes sense here

| Idea | Benefit | Effort | Recommendation |
|---|---|---|---|
| Camera data below the graph | Medium: explains noise and blur without going to the tab "Info" | Small | **Yes** |
| Better scale | High: one tall bar no longer flattens the rest | Small | **Yes** |
| Clipping warnings: triangles, and colors in the photo | High: shows *where* details are lost | Medium | **Yes** |
| Color below the pointer | Medium: checks whether gray is neutral, or how bright skin is | Medium | **Yes**, last |
| Warning for the RAW data | Medium: tells whether "Highlights" can bring anything back | Medium | Later |
| Drag the histogram to edit | Low: the sliders are right below, and it is hard to discover | Small to medium | No |
| Waveform, RGB parade, vectorscope | Low for this app: they need experience, and a menu to switch | Medium | No |
| Logarithmic scale, single channels | Low: more buttons, few users | Small | No |

## 3. The proposal

- **Camera data:** shutter, aperture, ISO and focal length in one line. Unknown values are left
  out. Pointing at the line shows the camera, lens and exposure compensation.
- **Triangles in the upper corners:** left for black, right for white. They are outlines while all
  is well. Otherwise, they are filled with the color of the affected channel, or white if it
  is all three.
- **Colors in the photo:** pointing at a triangle marks the lost areas, red for highlights and blue
  for shadows. A click keeps them on, and `J` switches both, as in Lightroom. The key is still free.
- **Color below the pointer:** the values of red, green and blue from 0 to 255 replace the camera
  data, and three lines mark them in the graph. The height stays the same, so nothing jumps.

## 4. How it works inside

**Camera data.** `InfoLoader` already reads it for every selected photo, in the background.
It only has to reach the histogram. No extra file access is needed.

**Scale.** The highest bar now sets the height, except for pure black and white. Instead, let about
the highest 1.5% of the bars run into the top. The mockup does this.

**Clipping needs more than the current data.** Two problems:

1. The histogram counts a copy of only 256 × 192 pixels. For a photo with 24 megapixels, each of
   them stands for about 490. A glint of 10 × 10 pixels is blended with its surroundings and is
   no longer white.
2. The last of the 128 bars holds the values 254 *and* 255.

So 0 and 255 have to be counted separately, in a larger copy. 1024 × 768 pixels would be about
31 for each, and 3 MB to read back after each change instead of 0.2 MB. If that slows
down dragging a slider, the large copy can wait until the slider rests. Very small spots can still
be missed. A compute shader could count every pixel, but the app also supports OpenGL, where
these are not always available.

**Colors in the photo.** A new `Output::Clipping` for the shader, like the mask of a layer. It checks
the final color of each pixel on the screen. Zoomed out, tiny spots are blended there as well,
so 100% is the most exact.

**Color below the pointer.** `Picker` does nearly this for the color editor, but returns the color
*before* the edits of a layer. This needs the final one, with `Output::Photo` in the same small area.

**Limits:**

- The values are those of the edited photo in sRGB, not of the sensor. "White" in the histogram can
  often be recovered.
- A RAW warning would have to count while loading, before `limit_highlights` in `raw.rs` cuts off
  the bright values. JPEG files have no such data.

## 5. Changes in the code

| File | Change |
|---|---|
| `info.rs` | The values for the line, besides the finished rows of the tab |
| `histogram.rs` | Scale, line, triangles, separate counts for 0 and 255 |
| `gpu.rs`, `develop.wgsl` | Size of the copy, `Output::Clipping`, final color at a place |
| `picker.rs` | Also for the final color |
| `main.rs`, `tools.rs` | Key `J`, the state of the warnings, passing on the data |
| `docs/`, `tests.rs` | Help and tests |

**Tests:** a photo without camera data; a tall bar leaves the others visible; a small white spot
lights the triangle; the marked areas match; values below the pointer match the photo, also
when it is cropped or rotated; exports never contain the marks.

## 6. Steps

Each one is useful on its own.

1. **Camera data and scale.** Small, with hardly any risk.
2. **Clipping warnings.** Measure the speed of the larger copy first.
3. **Color below the pointer.**

## 7. Decisions for you

1. **All three steps, or only the first?** I recommend all three. If only two, then 1 and 2.
2. **Swap the camera data for the color, or show both in two lines?** I recommend swapping, as
   the panel is already full.
3. **No other graphs?** I recommend leaving them out. A waveform could be added later from the same
   small copy.

## Sources

- Lightroom Classic: [ExpertPhotography](https://expertphotography.com/lightroom-histogram),
  [Tuts+](https://photography.tutsplus.com/tutorials/mastering-the-histogram-in-adobe-photoshop-lightroom--photo-4278),
  [Adobe's forum](https://community.adobe.com/bug-reports-674/p-lrc-15-4-persistent-rgb-lab-readouts-in-histogram-not-working-in-develop-1630063)
  for the color values (only as search excerpts). Adobe's own help could not be opened.
- Capture One: [Image Alchemist](https://imagealchemist.net/histograms-in-capture-one/). The official
  help could not be opened.
- DxO PhotoLab: [TutKit](https://www.tutkit.com/en/text-tutorials/8626-master-the-histogram-in-dxo-photolab-for-optimal-image-editing)
- darktable: [scopes](https://docs.darktable.org/usermanual/5.8/en/module-reference/utility-modules/shared/scopes/),
  [clipping](https://docs.darktable.org/usermanual/5.8/en/module-reference/utility-modules/darkroom/clipping/),
  [RAW warning](https://docs.darktable.org/usermanual/5.8/en/module-reference/utility-modules/darkroom/raw-overexposed/)
- RawTherapee: [editor](https://rawpedia.pixls.us/editor/),
  [clipping](https://rawpedia.pixls.us/clipping_indication/)
