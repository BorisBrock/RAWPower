# Concept: Color masks

> **Steps 1 and 2 are implemented.** What differs from this concept: simple smoothing was not
> enough at ISO 12800, where the mask was full of speckles. The mask now uses the average of
> *similar* colors around each pixel, which also keeps edges sharp. Ranges are saved and passed on
> as a `ColorEdit` without its changes, instead of a type of their own. The wheel is hidden while
> painting, but cannot be collapsed otherwise. The help is in `docs/guide/layers.md`.

| Question | Answer |
|---|---|
| Is it possible? | **Yes.** Layers, brush and the formulas for color ranges exist already. |
| Can the controls of the color editor be used again? | **Yes:** picker, wheel, "All saturations" and "Smoothness". Its sliders for hue, saturation and lightness are not part of a mask. |
| Can the user paint in the mask? | **Yes,** add and remove, also with "Select" for whole objects. The color range can still be changed afterwards. |
| What is the main risk? | **Noise,** mostly in dark areas. It needs a slightly smoothed copy of the photo. |

**My recommendation:** a new kind of mask, "Color", next to "Linear", "Radial" and "Brush".

![Original, mask, black and white, and corrected with the brush](color-masks.jpg)

*From a prototype in Python, with the formulas of the color editor and the range of a new edit.
One click on the door, then a few strokes.*

## 1. What it is for

- Keep a red balloon or a yellow raincoat in color, and turn the rest into black and white.
- Use **any** tool on a color: exposure, contrast or clarity for everything blue.

The first one is possible today with "Invert" in the color editor, but without a brush, without
the filters for black and white, and not for two separate colors. The second one is not possible.

## 2. What I tried

- **The color range works as it is.** One click selects most of the car.
- **The brush is needed.** The shiny hood is too pale, the rust has another color, and there are
  spots on the dark ground. No range fixes all of this, but a few strokes do.
- **Brush and color can be combined exactly** (section 4). In 8 bits, the result was at most 2 of
  255 steps off after 40 random strokes.
- **Noise matters.** With strong artificial noise, 14% of the dark road was selected, and 4% after
  smoothing by two pixels. Without noise, it was 0%.

The prototype used one small, finished JPEG of 800 × 533 pixels. I did not test RAW photos,
speed, or anything in the app itself.

## 3. The interface

**Add a layer:** "+ Add layer" gets the entry "Color range". The picker starts at once, so the next
click in the photo makes the mask.

**Settings of the layer,** from top to bottom:

1. Kind of mask: Linear, Radial, Brush, **Color**
2. "Pick color", and a small swatch for each picked color
3. The wheel, "All saturations" and "Smoothness", for the selected swatch
4. "Paint", "Erase" and "Select", with the sliders of the brush
5. Opacity, "Invert mask" and "Show mask", as today

The details:

- **Several colors:** `Shift` + click adds more, up to 8. The mask covers all of them. This helps
  for a coat in sun and shade, and solves the case of two separate colors.
- **Picking or painting:** both need clicks in the photo, so only one is active. "Pick color"
  turns itself off after a click, as today. Then the photo can be moved until "Paint" or "Erase" is
  chosen.
- **`P` stays with the color editor,** which also works within the layer.
- **Only one "Invert":** the one of the mask. The one of the color range is left out here, as two of
  them would be confusing. As today, painting adds to the mask *before* it is inverted.
- **"Show mask" needs another look.** Red on a red balloon is invisible. For color masks, I would
  show everything else darker and in gray.
- **Space:** the wheel is large. It should be collapsible, and closed while painting.
- **"Clear mask" becomes "Clear strokes"** here, and keeps the colors.
- **Switching** between "Brush" and "Color" keeps the strokes.

**The balloon** then takes: add "Color range", click the balloon, correct it with the brush, turn on
"Invert mask", and convert the layer to black and white.

## 4. How it works

### Color and brush together

The color range is calculated in the shader for each pixel. So it follows the wheel at once, and
is as sharp as the photo. The strokes lie on top: painting brings the mask closer to 1,
erasing closer to 0.

The strokes cannot simply be added or subtracted, as their order matters. But each one only
multiplies the mask and adds something. So two drawings of the same strokes are enough for any
mask below them: one that starts empty (`a`), and one that starts full (`b`).

    mask = a + (b - a) × color range

Both come from today's `Raster`, which only needs a start value. They use two places in the
existing texture for brushes. Changing the color does not draw any stroke again.

"Select" works without extra effort, as found objects are already saved as strokes.

### Which colors it looks at

**Those of the photo before all edits,** with the corrected lens and the white balance of the
camera. The alternative is the colors that arrive at the layer, as in the color editor.

- The mask then stays the same when the exposure, the white balance or a layer below changes.
- It still works if the background is black and white.
- Clarity, haze and noise reduction need all masks *before* the colors of a layer are known.

The disadvantage: if the white balance of the camera is far off, the wheel shows those wrong colors.
Picking still works, as it reads the same colors.

### Noise and grays

- The mask reads a slightly smoothed copy of the photo, always by the same amount in the photo, so
  that screen and export match. Too much makes edges soft. The right amount has to be found with
  real photos at high ISO.
- Grays have no reliable hue. They only count if a range contains all hues. The shader
  already does this for the lightness of the color editor.
- If dark spots remain a problem, a lower limit for the brightness could follow later.

## 5. Changes in the code

| File | Change |
|---|---|
| `color_editor.rs` | Split the range from `ColorEdit`, and the wheel with its buttons from the rest of the tool, so that both can use them |
| `layers.rs` | `Shape::Color` with ranges and strokes, its settings, switching, swatches instead of the small picture |
| `brush.rs` | A start value for `Raster` |
| `develop.wgsl` | A fourth kind in `mask()`, which then also needs the color; the new "Show mask"; an output for the picker |
| `gpu.rs` | Two places per layer in the brush texture; the ranges in the texture `tables` |
| `main.rs`, `picker.rs` | Picking for a mask; painting in color masks |
| `sidecar.rs` | The type `color`, with a list of ranges and the strokes |
| `docs/`, `tests.rs` | Help with the balloon as an example, and tests |

- **Speed:** the formula is small, and only runs for layers with a color mask. Without layers, the
  shader stays as it is. Still to be measured, with 15 layers of 8 colors as the worst case.
- **Sidecar:** old files stay valid. Older versions of the app skip a layer with an unknown mask,
  and **lose it** when they save the photo again.
- **Until the RAW photo is loaded,** the preview has slightly other colors, so the mask may change
  a bit at that moment. Picking is off until then, as in the color editor.

## 6. Steps

Each step leaves a usable app:

1. **Color mask:** data, shader, saving, export, picker, wheel, new "Show mask", and the help.
2. **Brush on top:** the second drawing, "Paint", "Erase" and "Select".
3. **Later, if wanted:** a range of brightness, "only within this object or gradient", and copying
   layers with color masks to other photos. They would fit there, unlike painted ones.

Noise comes first within step 1: if smoothing is not enough, the rest is not worth it.

**Tests:** only the chosen color is in the mask; gray is not; several colors add up; edits of the
background do not change the mask; the strokes give the same as drawn directly; changing the color
keeps them; undo; cropped and rotated photos; screen and export match; damaged sidecars.

## 7. Decisions for you

1. **Look at the colors before all edits?** I recommend yes.
2. **Several colors per mask** from the start? I recommend yes, up to 8.
3. **Show the rest in dark gray** instead of the mask in red, only for color masks? I recommend yes.
4. **Both steps in one go?** I recommend yes. As the picture shows, the color alone is often not
   enough.
