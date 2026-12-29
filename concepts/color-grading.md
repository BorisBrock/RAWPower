# Concept: Color grading

> **Implemented.** What differs from this concept: the tool is the last one in the tab, below
> "Black and white", as the look comes after everything else. The tool "Color" is now called
> "Vibrance & saturation". The help is in `docs/guide/color.md`.

| Question | Answer |
|---|---|
| Is it required? | **Not for correcting photos, but for giving them a look.** It is the biggest gap in the tab "Color": all leading apps have such a tool. |
| Does it fit the app? | **Yes.** It works like the other color tools, also in layers. |
| Is it possible? | **Yes, with low risk.** It needs no new textures or passes, and the app already has a color wheel. |

**My recommendation:** build it with *four* wheels: shadows, midtones, highlights and the
whole photo. Each has a slider for lightness. Two more sliders control how the ranges blend.

![Mockup of the tool, and its effect on a drawn scene](color-grading.png)

The panel is a drawing. The scene is also drawn, but its colors are calculated with the
formulas below.

## 1. What the leading tools offer

✔ = found in a source, ? = not found. Details are under [Sources](#sources).

| App | Wheels | Lightness per range | Further controls |
|---|---|---|---|
| Lightroom | ✔ Shadows, midtones, highlights, global | ✔ -100 to 100 | ✔ Blending (default 50), balance |
| Capture One | ✔ The same four; three small ones at once, or a single big one | ✔ Except for the global one | ? |
| DxO PhotoLab 10 | ✔ One wheel with four modes, new since September 2026 | ? | ? |
| darktable | ✔ Offset, shadows, highlights, power | ✔ | ✔ Contrast, vibrance, brilliance, falloff of the ranges and more |
| DaVinci Resolve (video) | ✔ Lift, gamma, gain, offset; a second set with narrower ranges | ✔ | ✔ Bars for red, green and blue |
| RawTherapee | ✔ Several methods, such as a grid for shadows and highlights | ? | ✔ Regions with masks |

What this shows:

- **Your idea is the standard**, and most add a fourth control for the whole photo.
- **Lightness, blending and balance** are the extra sliders that matter. Contrast and
  saturation are part of some video tools, but our app already has them elsewhere.
- **PhotoLab had only shadows and highlights for years.** Users asked for midtones, as skin and
  leaves are mostly there. Two ranges would not be enough.

## 2. Is it required?

What the app can do today:

| Goal | Today | Problem |
|---|---|---|
| Tint the whole photo | White balance | Only two directions, and it is needed to correct the colors |
| Blue shadows, orange highlights | [Tone curves](../docs/guide/light-and-color.md#tone-curve) for red, green and blue | Several curves for one color, and the brightness changes, too |
| Tint a black and white photo | The same curves | The same |
| Change certain colors | Color mixer, color editor | They choose by color, not by brightness, and cannot tint gray |

So similar looks are possible, but only with patience and experience. The concept for
[black and white](black-and-white.md) already planned toning as a separate tool. This would be it.

An argument against it: someone who only wants natural photos will rarely need it. It should
therefore be collapsed at first.

## 3. The proposal

A new tool "Color grading" in the tab "Color", below "Color editor".

- **Four wheels, two per row.** The direction is the hue, the distance from the middle is the
  strength. Drag anywhere on a wheel, hold `Shift` for fine control, and double-click to reset.
  The arrow keys move it in small steps.
- **Lightness** below each wheel, from -100 to 100.
- **Blending:** how softly the ranges merge. **Balance:** to the right, more of the photo counts
  as highlights; to the left, as shadows. Both range from -100 to 100, with 0 as default like
  all our sliders. They do not change the wheel for the whole photo.

**Why two per row?** The panel has room for about 276 points. Three wheels in a row would be
about 86 points wide, so one point of the mouse would change the strength by more than 2. With
two per row, they are about 112 points wide and everything stays visible. The price is height:
about 540 points.

Left out on purpose: numbers to type for hue and strength (they are only shown), presets, and
more sliders as in darktable.

## 4. How it works inside

```wgsl
// Simplified. `t` is the brightness on the screen, from 0 to 1.
let t = pow(tone(color), exp2(-balance));
let shadows = 1.0 - smoothstep(1.0 / 3.0 - soft, 1.0 / 3.0 + soft, t);
let highlights = smoothstep(2.0 / 3.0 - soft, 2.0 / 3.0 + soft, t);
let midtones = 1.0 - shadows - highlights;
// `tint` and `light` are the sums of all wheels, weighted with these.
lab = vec3f(lab.x, lab.yz + 0.1 * lab.x * tint);
color = keep_luminance(from_oklab(lab)) * exp2(0.5 * light);
```

- **The three ranges always add up to 1.** The same setting in all three is exactly the same
  as using the wheel for the whole photo.
- **Tints add a color in Oklab,** which the shader already uses, so hues match the other tools.
  Black stays black. For faded blacks, there is the tone curve.
- **Place:** after vibrance and black and white, before the vignette and the curves. So it can
  also tint black and white photos, and saturation does not weaken it.
- **Layers:** works in each one, for example to warm up only the sky.

### What I checked

I tried the formulas in a small simulation, with the app's default camera curve:

| Check | Result |
|---|---|
| Brightness with full tints in 8 hues | Unchanged before the camera curve; no tones swap their order |
| Color noise in dark areas | About the same with a full tint |
| 200,000 random colors with extreme settings | No invalid values |
| Middle gray (128) with full orange or blue | (162, 120, 83) or (71, 138, 153): clearly visible, but not absurd |
| Lightness of ±1 stop per range | **Too much:** opposite settings make dark tones brighter than lighter ones |
| Lightness of ±0.5 stops | Fine, if "Blending" below 0 does not affect lightness |

The last two rows are why lightness is limited. "Highlights" and "Shadows" in the
tool "Tone" allow more.

**Still open:** where the ranges should begin. Middle gray in the scene (18%) is already at 0.70
on the screen, so it counts as 58% highlights and 42% midtones. That may be too much for skin. It
has to be tuned with real photos, and I have not measured the speed on a graphics card.

## 5. Changes in the code

| File | Change |
|---|---|
| `tools.rs` | 14 new `SETTINGS`: hue, strength and lightness for each wheel, blending, balance. The tool and `Content::Grading` |
| `grading.rs` (new) | The four wheels |
| `color_editor.rs` | Its drawing of the wheel and conversions become shared |
| `develop.wgsl` | `grade()` at the end of `change_colors()` |
| `gpu.rs` | `MAX_SETTINGS` from 56 to 68 |
| `docs/`, `tests.rs` | Help and tests |

- **Memory on the graphics card:** the settings grow from 11.1 to 11.9 KB. The app allows
  itself 16 KB because of OpenGL, so it fits.
- **For free through `SETTINGS`:** saving, undo, copy and paste, layers, reset and "Hide the
  effect". The version of the sidecar files stays the same.
- **Needs care:** a hue without strength does nothing, so it must not mark the tool as edited.
  The hue must not get weaker at the edge of a mask, only the strength. The search has to show
  the whole tool, as for black and white.

**Tests:** gray without tint stays gray; brightness stays the same; tones keep their order; three
equal wheels match the one for the whole photo; it tints black and white photos; a mask limits it;
damaged sidecars.

## 6. Steps

1. **Core:** settings, shader and tests.
2. **Wheels** and the two sliders.
3. **Tuning** of the ranges and strengths on real photos (skin, sky, night), and the help.

A later idea: ready-made looks, such as "Teal and orange", as a row of small buttons.

## 7. Decisions for you

1. **Four wheels instead of three?** I recommend yes. The fourth one replaces the misuse of the
   white balance and is the natural one for black and white.
2. **Two per row instead of three in a row?** I recommend yes, for precision.
3. **Only lightness, blending and balance as sliders?** I recommend yes.

## Sources

- Lightroom: [Adobe's introduction](https://blog.adobe.com/en/publish/2020/10/20/introducing-color-grading)
- Capture One: [Color balance](https://support.captureone.com/hc/en-us/articles/360002594857) (only as
  search excerpts), [blog](https://www.captureone.com/blog/color-grading-made-easy) from 2015
- DxO PhotoLab: [Phototrend](https://phototrend.fr/en/2026/09/dxo-photolab-10/),
  [wishes of users](https://forum.dxo.com/t/dxo-needs-modern-color-grading-wheels-for-shadows-midtones-and-highlights/55161)
- darktable: [color balance rgb](https://docs.darktable.org/usermanual/5.8/en/module-reference/processing-modules/color-balance-rgb/)
  (partly as a summary)
- DaVinci Resolve: [product page](https://www.blackmagicdesign.com/products/davinciresolve/color),
  [Tuts+](https://photography.tutsplus.com/tutorials/primaries-color-wheels-resolve--cms-41775) (only as search excerpts)
- RawTherapee: [Color toning](https://rawpedia.rawtherapee.com/Color_Toning) (only as search excerpts)
- [Oklab](https://bottosson.github.io/posts/oklab/)
