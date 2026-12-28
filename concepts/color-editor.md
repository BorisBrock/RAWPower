# Concept: Color editor

> **Implemented.** What differs from this concept: "+" is called "Add all colors",
> each edit has ten numbers instead of nine, a gray color gets a range of all
> hues, and the hue can change by ±180° instead of ±30°.

**Verdict: feasible, and a good fit.** The tool is a per-pixel operation, so it fits
into the existing shader pass without new textures or passes. The shader already has
Oklab, the reading back of pixels and the smooth blending it needs. The really new
parts are the wheel and the color picker in the photo.

![Mockup of the tool](color-editor.png)

## 1. How Capture One does it

The official help blocks automated access, so this comes from search excerpts of it and
from tutorials (see [Sources](#sources)). ✔ = found in a source, ? = not documented.

| | Behavior |
|---|---|
| ✔ Picking | The list starts empty. Each click with the picker adds a selection. "+" adds one with the whole wheel. |
| ✔ Wheel | Angle is hue, radius is saturation. The slice has draggable borders, a center point and three handles on the circle. |
| ✔ Smoothness | 1 to 30, default 20. How softly the selection ends; drawn on the wheel. |
| ✔ Adjustments | Hue, saturation (-100 to 200 according to one source), lightness (-100 to 100). |
| ✔ Span full saturation | Extends the slice to all saturations. |
| ✔ Invert slice | Selects everything else, e.g. all but skin. |
| ✔ View selected range | Shows everything else in gray. Never affects the export. |
| ✔ List | Up to 30 (24 in version 10), each with a checkbox, two swatches (before/after), and "-" to delete. |
| ? Internals | The color space, the shape of the falloff, how overlapping edits combine, the size of a new slice, and whether the picker averages. |

The last row is not public, so section 2 is **our own design**, which gives
the same behavior. It will not produce identical pixels for identical numbers.

Not part of this: skin tone uniformity, masked layers (we have no layers), saving as ICC
profile, presets.

## 2. How it works inside

### Selecting

Each pixel gets a hue and a saturation, and from them a weight from 0 to 1 per edit:

- **Hue:** angle in Oklab, as in the color mixer.
- **Saturation:** `1 - (lowest / highest)^(1/2.2)` of red, green and blue. It is 0 for
  gray and exactly 1 at the edge of sRGB for *every* hue, so the wheel is always
  filled. Oklab's own chroma/lightness would end at 0.17 for cyan, but 0.69 for blue.

Neither changes when a color only gets brighter or darker. I checked this with 200,000
random colors at 0.03× and 30× the light: the differences are rounding errors. So
**exposure, highlights, shadows and contrast never move a selection.**

```wgsl
// Simplified. `middle` and `half` describe the slice.
let hue_away = max(abs(wrap(hue - middle)) - half, 0.0);      // also right across 0°
let saturation_away = max(max(low - saturation, saturation - high), 0.0);
var weight = (1.0 - smoothstep(0.0, feather, hue_away))
    * (1.0 - smoothstep(0.0, 0.28 * feather / 45.0, saturation_away));
```

Inside the slice, the weight is 1. Smoothness sets the feather *outside* of it: from 1°
at 0 to 45° at 100. It never reaches 0, as hard edges would turn noise into speckles.

### Changing

- **Hue:** turns the Oklab hue by up to ±30° × weight.
- **Saturation:** scales the chroma, from gray to twice as much.
- **Lightness:** up to ±1.5 stops, like the mixer. Fades out near gray, whose hue is
  only noise. With "Invert", grays count as selected and do change.

### Several edits

All weights come from the **same original color**, and the changes are added up.
The alternative, one after the other, has an ugly effect: turning orange to yellow
would push it into, or out of, the next edit. This way, order does not matter,
no edit breaks another, and the list needs no sorting.

### Place in the pipeline

Right after contrast and **before the color mixer**: precise changes first, then broad
ones. It also comes before saturation, so lightness controls black and white photos.

White balance and haze removal come earlier and do shift colors: at temperature +25, hues
move by about 3° (median), at +50 by about 7°. Normal slices tolerate that, but the help
should say "white balance first".

### Limits to know

- A strong hue shift with little smoothness makes neighboring hues swap their order and
  amplifies noise. The order is safe if the feather is at least 1.5 × the shift
  (45° for ±30°). I would not enforce it, as precision is the point of the tool; the
  default of 50 is safe up to about ±15°.
- It selects by color only. A blue car in front of a blue sky needs masks.

## 3. User interface

A new tool "Color editor" in the tab "Color", below "Color mixer", collapsed at first.
The mixer stays: it is the quick version, like Capture One's "Basic".

**Picker**

1. "Pick color" or `P` (still free) turns the pointer into an eyedropper, with a small
   swatch of the color next to it.
2. A click averages about 5×5 screen points, adds an edit and selects it. The picker
   then turns itself off; with `Shift` it stays on. `Esc` cancels.
3. Dragging and the wheel still move and zoom the photo.
4. It always reads the color *before* the color editor, so already changed areas can be
   picked again. It is off until the RAW photo is loaded, as the preview has other colors.

**Wheel**

- Drag the four handles or borders: hue to the left and right (independently), lowest and
  highest saturation. Drag the center to move the whole slice.
- The solid line is the full selection, the dashed one the end of the feather. Unselected
  colors are dimmed.
- A second dot shows where the picked color ends up.
- A new slice: 20° to both sides, ±0.25 saturation, smoothness 50. To be tuned on photos.

**Below it**

- "All saturations", "Invert" and "Show selection" (others in gray; only on screen, off
  for another photo or tool).
- Smoothness, then hue, saturation, lightness: our normal sliders, with colored tracks
  made from the picked color.
- The list: checkbox, before/after swatches, name of the closest mixer color, changes,
  remove. A click selects. At 30, "Pick color" is disabled and says why.

Undo, autosave, copy and paste, "Hide the effect", reset and search work as for any tool.

## 4. Changes in the code

| File | Change |
|---|---|
| `color_editor.rs` (new) | `ColorEdit`, `ColorEdits`, the wheel, the list. Modeled on `curve.rs`. |
| `tools.rs` | `Values::color_edits`, `Content::ColorEditor` with `is_same`/`clear`, `Request::PickColor` |
| `develop.wgsl` | `edit_colors()` before `mix_colors()`, and an output mode: photo, selection or picked color |
| `gpu.rs` | 30 × 3 `vec4f` more in the uniform buffer; `pick()` |
| `main.rs` | Picker state, clicks in `canvas`, `P` and `Esc` |
| `sidecar.rs` | List `color_edits` |
| `docs/`, `tests.rs` | Help and tests |

- **Data:** nine numbers and two switches per edit. A fixed array of 30 plus a count keeps
  `Values` `Copy`, as with the curves. `Values` grows from about 1.4 to 3.8 KB, which also
  applies to each undo step: harmless.
- **GPU:** the uniform buffer grows from 5.3 to 6.7 KB; 64 KB are allowed by default. Only
  active edits are uploaded and looped over, so an unused tool costs nothing.
- **Picker:** `Renderer::draw` can already render any part of the photo into a small
  texture and read it back, as for the histogram. `pick()` does so with the exact pipeline
  and the new output mode. This gives the shader's own color, without a CPU copy of
  the pipeline that could drift apart.
- **Sidecar:** no new version. Older versions of the app keep the unknown entry, but show
  the photo without it.
- **Wheel image:** drawn once into a texture. Each point needs the sRGB color for its Oklab
  hue and saturation; a table per radius works, as I did for the mockup.

## 5. Steps

1. **Core:** data, shader, sidecar, tests. No interface yet.
2. **Wheel, sliders and list,** with edits added by "+" (the whole wheel).
3. **Picker** and "Show selection".
4. **Fine-tuning** of the defaults on real photos (sky, skin, foliage), and the help.

"Pick a gray area" for the white balance, still marked "Soon", could then reuse the picker.

**Tests:** only the chosen color changes; gray stays; no visible edges along all hues (both
exist for the mixer and can be adapted); a selection survives exposure changes; slices
across 0°; order does not matter; picking returns the known color, also when rotated and
cropped; damaged sidecars; export ignores "Show selection". Also measure the frame time with
30 edits on an integrated GPU, the only performance question left open.

## 6. Decisions for you

1. **Overlaps add up** instead of running one after the other? I recommend adding up.
2. **Keep the color mixer** next to it? I recommend yes.
3. **Smoothness from 0 to 100** like all our sliders, not 1 to 30? I recommend yes.

## Sources

- [Color Editor Advanced](https://support.captureone.com/hc/en-us/articles/39995923218845-Color-Editor-Advanced):
  your link, which I could **not** read (error 403)
- Capture One, only as search excerpts:
  [overview](https://support.captureone.com/hc/en-us/articles/360002601358-The-Color-Editor-overview),
  [all but one color](https://support.captureone.com/hc/en-us/articles/360002602058-Adjusting-all-but-one-color),
  [AppleScript](https://support.captureone.com/hc/en-us/articles/360002681418-Capture-One-Workflow-Automation-with-AppleScript)
- [Image Alchemist](https://imagealchemist.net/capture-one-color-editor/): the most detailed, but for version 10
- [Digital Photography School](https://digital-photography-school.com/a-step-by-step-guide-to-color-grading-in-capture-one-pro/),
  [Giggster](https://giggster.com/guide/retouching/capture-one-color-editor)
- [Oklab](https://bottosson.github.io/posts/oklab/)
