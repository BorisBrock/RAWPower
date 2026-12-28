# Concept: Layers

> **Steps 1 to 3 are implemented:** layers with linear, radial and painted masks. What
> differs from this concept: the sliders of the mask are among the tools, as the panel was
> too tall otherwise; layers are moved with buttons, not by dragging; and the small values
> of the layers are in the uniform buffer, and only their curves and color edits in a
> texture. Painted masks are drawn by the processor, and only what has changed is sent to
> the GPU.

**Verdict: feasible, but the largest feature so far.** The rendering is the smaller part:
I tried it in a throwaway copy of the shader, and it works in the existing single pass.
Most of the work is in drawing masks, and in the many places that assume that a photo has
exactly one set of values.

![Mockup of the panel, and layers on a drawn scene](layers.png)

The panel is a drawing. The photos come from the prototype shader; only the red overlay
and the handles are drawn on top.

## 1. What I tried

The prototype has up to 8 layers with linear, radial and texture masks. It has no
interface, no brush and no saving.

- **Correct:** a layer with +2 EV and a linear mask gives exactly +2 EV at one end, nothing
  at the other, and +1 EV in the middle. A new layer without edits changes nothing.
- **Nothing broke:** of the 53 existing GPU tests I ran, 51 pass with it. The other two
  test the color picker and "Show selection", which I left out of the prototype. I skipped
  the two speed tests for a folder of photos.
- **Fast enough,** even on an integrated GPU (Radeon 880M). Time per frame, with every layer
  drawn in full:

| Layers above the background | 4K, simple | 4K, heavy | 1440p, simple | 1440p, heavy |
|---|---|---|---|---|
| Today's shader | 2.5 ms | 7.4 ms | 1.1 ms | 3.1 ms |
| 0 | 3.4 ms | 9.4 ms | 1.7 ms | 4.2 ms |
| 1 | 5.0 ms | 12.7 ms | 2.5 ms | 5.6 ms |
| 4 | 10.2 ms | 23.6 ms | 5.0 ms | 10.5 ms |
| 8 | 17.0 ms | 38.1 ms | 8.4 ms | 17.0 ms |

*Simple* is four sliders per layer. *Heavy* adds clarity, haze, sharpening, the whole color
mixer, a curve and five color edits to **every** layer. 60 frames per second need 16.7 ms.

Photos without layers would get slower, as the first two rows show. They should therefore
keep today's shader, as a second pipeline.

## 2. How layers are combined

**Each layer changes the result of the layers below it.** A new layer starts with all
sliders at 0, so it is invisible at first, and later changes to the background still reach
everything above it.

The alternative is that each layer develops the original with its own complete values. Then
a new layer would undo the background edits in its area, unless they are copied, and
the copies would not follow later changes. I advise against it.

At the soft edge of a mask, the *sliders* get weaker: half of +2 EV is +1 EV. Things without
a "half", such as black and white, curves and color edits, are blended as colors instead.

### Which tools work on a layer

| Tools | On a layer |
|---|---|
| Tone, tone curve, white balance, color, mixer, color editor, black and white | Yes, one layer after the other |
| Clarity, haze, sharpening, noise reduction | Yes, but added up over all layers and calculated once |
| Vignette | Possible, but better only on the background: it belongs to the frame |
| Crop, lens correction, perspective | No, they move pixels. Always for the whole photo |

So "all adjustment tools" is nearly possible. The panel should show the last two rows as
"For the whole photo" while a layer is selected.

## 3. Masks

| Mask | Saved as | Effort |
|---|---|---|
| Linear | Two points | Small: a formula in the shader |
| Radial | Center, two radii, angle, feather | Small: the same |
| Drawn | Brush strokes, which become a texture | Large: brush, eraser, texture, undo, saving |

- **Position:** relative to the upright, corrected photo before the crop. Masks then stay
  in place when the crop changes, and also fit the preview of the camera. If the user turns
  the distortion correction off, they shift slightly against the photo.
- **Drawn masks** are kept as strokes, not as pixels: small, sharp enough at any size, and
  each stroke is one undo step. The texture needs one byte per pixel; with 2048 pixels
  on the long edge, that is 2.8 MB per layer.
- **One kind of mask per layer** at first. Capture One can also add, subtract and intersect
  masks within a layer. That can follow later if a mask is saved as a *list* of shapes
  from the start.

## 4. The interface

- **Place:** a section "Layers" above the tabs, like the histogram and the navigator. It
  has to stay visible in every tab, as it decides what the sliders change.
- **List:** topmost layer first, with an eye, a small picture of the mask and the name. The
  background is always there and cannot be deleted. Drag to reorder, double-click to rename.
- **Below the list:** kind of mask, opacity, feather, "Invert", "Show mask" (red overlay).
- **In the photo:** handles for the gradients. With the brush, dragging paints instead
  of moving the photo; `Space` + drag still moves it. Zooming stays the same. Cropping
  and picking a color already take over the mouse like this.
- **Always clear what is edited:** a line such as "Changes only the layer 'House'" above
  the tools. Editing the wrong layer will be the most common mistake.

With only the background, the section is a single row and everything works as today.

## 5. Changes in the code

| File | Change |
|---|---|
| `layers.rs` (new) | `Layer`, `Mask`, the list, handles in the photo |
| `brush.rs` (new) | Strokes to texture, for the screen and the export |
| `develop.wgsl` | A loop over the layers; `value()` gets a layer; output of the mask |
| `gpu.rs` | Data of the layers, mask textures, second pipeline |
| `main.rs` | Selected layer, mask mode, undo, copy and paste, compare |
| `tools.rs` | The panel edits the selected layer; hidden tools per layer |
| `sidecar.rs` | List `layers` |
| `export.rs`, `histogram.rs`, `picker.rs`, `navigator.rs` | Pass on the layers instead of one `Values` |
| `docs/`, `tests.rs` | Help and tests |

### What makes it difficult

1. **`Edits` is `Copy`.** One set of values has 4.1 KB, and is copied and compared several
   times per frame and for each undo step. A list with brush strokes cannot be `Copy`. It
   needs shared, unchangeable strokes (`Arc`), so that copies stay cheap. This touches many
   lines, but is mechanical.
2. **Space in the uniform buffer.** It has 6.9 KB now, and each layer needs 5.8 KB more. The
   default limit of 64 KB is enough for 10 layers above the background. On the OpenGL fallback, the
   limit is 16 KB, and storage buffers do not exist there. I recommend a small data texture,
   which works everywhere. I have not measured that variant.
3. **Noise reduction at mask edges.** The shader only reads the denoised photo if the
   slider is above 0. With masks, this differs between neighboring pixels, where
   `textureSample` is not reliable. It needs `textureSampleGrad`, or a decision per photo.
   The noise reduction also has to start if *any* layer uses it, also for the export.
4. **Picker and "Show selection"** have to use the colors that arrive at the selected layer,
   not those of the background.

### Sidecar

The background stays where the edits are today, so old files need no conversion.
`layers` is a new entry. Older versions of the app keep it, but show the photo without
layers. The file is written with one number per line, which would make strokes huge; they
should be saved as one compact text each.

## 6. Steps

Each step leaves a usable app:

1. **Groundwork:** `Edits` without `Copy`, and a list of layers that only has the
   background. Nothing changes for the user.
2. **Layers with gradients:** shader, list, linear and radial masks, opacity, saving, undo,
   export, help. This is already most of the benefit.
3. **Brush:** strokes, eraser, size, softness, overlay.
4. **Later, if wanted:** several shapes per mask, masks from brightness or color (the color
   editor has the formulas), and brushes that follow edges.

**Tests:** a neutral or hidden layer changes nothing; without layers, the result is the same
as today; masks stay in place when cropped and rotated; screen and export match; noise
reduction in only one layer; no visible edges in soft masks; undo for each stroke;
damaged sidecars. Also measure painting with a big brush, the main open performance question.

## 7. Decisions for you

1. **Layers build on each other,** and start neutral? I recommend yes.
2. **Vignette only for the whole photo,** like crop and lens? I recommend yes.
3. **At most 16 layers** including the background, as in Capture One? I recommend yes.
4. **Copy and paste edits:** including the layers? I recommend only the background at
   first, as masks rarely fit another photo, just like the crop.
5. **Start with steps 1 and 2,** and the brush afterwards? I recommend yes.

## Sources

- Capture One: [kinds of masks](https://www.fujifilm-x.com/en-gb/stories/fujifilm-capture-one-pro-layers/)
  (from 2018), [gradients](https://www.captureone.com/blog/linear-and-radial-gradients),
  [combined masks and the limit of 16 layers](https://www.captureone.com/blog/combining-masks-in-capture-one);
  all only as search excerpts
- darktable also builds masks from shapes:
  [mask manager](https://docs.darktable.org/usermanual/5.8/en/module-reference/utility-modules/darkroom/mask-manager/),
  only as a search excerpt
