# Concept: Black and white

> **Step 1 is implemented:** checkbox, filters and sliders. Dragging in the photo and
> toning are not.

**Verdict: feasible, and a small change.** It is a per-pixel operation in the existing
shader pass. The color mixer already has the hard part, the smooth blending between
eight colors. New are the filters, a switch and a panel.

![Mockup of the tool, and its effect on a drawn scene](black-and-white.png)

The mockup is a drawing, but the gray tones are calculated with the formulas below.

## 1. What the app can do today

There is no black and white tool, only a workaround that the help describes: saturation
at -100, then "Lightness" in the color mixer. It has three problems:

- It is hard to find, and spread over two tools.
- Only one color is visible at a time, among sliders for hue and saturation.
- In my simulation, strong changes make pale skies noisy (see [Noise](#noise)).

Photos edited this way keep their look; nothing about these sliders changes.

## 2. How others do it

Adobe's and Capture One's own help pages block automated access, so those rows come from
tutorials and search excerpts (see [Sources](#sources)).

| App | Turned on by | Control over the colors | Extras |
|---|---|---|---|
| Lightroom Classic | Black and white mode or profile | Brightness per color, in a panel that only appears in black and white | Automatic mix, B&W profiles |
| Capture One | Checkbox in the tool | 6 sliders: red, yellow, green, cyan, blue, magenta | Split tones: hue and saturation for highlights and shadows |
| Silver Efex | Separate app | Color filters with adjustable strength, film types with a sensitivity per color | Grain, curves |
| RawTherapee | Tool with 3 methods | Channel mixer, curve by hue, or plain desaturation | Color filters, presets, automatic mix |
| darktable | Two modules | Mix of red, green and blue; or a movable color filter | Keeps the brightness constant if wanted |

They share two ideas:

1. **Filter:** one mix of red, green and blue for the whole photo, like colored glass in
   front of black and white film. Quick, natural and smooth.
2. **Brightness per color:** precise and easy to understand, but strong values can cause
   noise and edges.

Mixing raw red, green and blue values by hand is the least intuitive variant. I would
leave it out: filters cover its common uses.

## 3. The proposal

A new tool "Black and white" in the tab "Color", below "Color", collapsed at first:

- **Checkbox "Black and white".** Off by default. Everything below appears once it is on.
- **Filter:** None, Yellow, Orange, Red, Green, Blue. One click for a look.
- **Brightness of each color:** eight sliders from -100 to 100, for the same colors as in
  the mixer. All are visible at once, as they are only useful in comparison.

The sliders work *on top of* the filter, and choosing another filter keeps them. Turning
the checkbox off keeps all values, so switching back and forth loses nothing.

| Filter | Red, green, blue | Typical use |
|---|---|---|
| None | 0.21, 0.72, 0.07 | As bright as in color |
| Yellow | 0.35, 0.65, 0 | Slightly darker sky, natural |
| Orange | 0.60, 0.40, 0 | Clear clouds, smoother skin |
| Red | 0.90, 0.10, 0 | Dramatic sky, very bright skin |
| Green | 0, 0.95, 0.05 | Brighter leaves, darker skin and lips |
| Blue | 0, 0.25, 0.75 | Old film look, pale sky, more haze |

Each row adds up to 1, so **gray and white areas keep their brightness** with every
filter. The numbers are my starting points, to be tuned on real photos.

Calculated screen brightness of typical colors, from 0 to 255:

| | None | Yellow | Orange | Red | Green | Blue |
|---|---|---|---|---|---|---|
| Deep blue sky | 119 | 106 | 94 | 77 | 125 | 176 |
| Pale sky | 192 | 187 | 181 | 173 | 197 | 218 |
| Light skin | 183 | 192 | 205 | 220 | 171 | 152 |
| Dark skin | 89 | 95 | 103 | 112 | 81 | 72 |
| Foliage | 102 | 101 | 96 | 89 | 106 | 80 |
| Gray | 120 | 120 | 120 | 120 | 120 | 120 |

A red filter together with blue at -100 brings the deep sky down to 38, almost black.

## 4. How it works inside

```wgsl
// Simplified. `amount` is blended from the two closest sliders, from -1 to 1.
let grey = max(dot(color, FILTERS[filter]), 0.0);
let colorfulness = smoothstep(0.0, 0.2, chroma / lightness);
color = vec3f(grey * exp2(2.0 * amount * colorfulness));
```

### Place in the pipeline

After the color editor and the color mixer, **instead of** vibrance and saturation, and
before the vignette and the tone curve. This means:

- Light, white balance, color editor and mixer keep working. The color editor
  even allows precise changes, such as only one shade of blue.
- Vibrance and saturation have no effect. Their sliders are disabled, with a note why.
- The curves for red, green and blue can still tint the photo, for example in sepia.

### Noise

Pale colors have an unreliable hue, so strong sliders turn color noise into bright and
dark spots. I simulated a pale sky with noise of 5% per channel. The result is the
variation of the gray tones, in stops, with the ±2 stops from above (the mixer has ±1.5):

| Pale sky | Noise |
|---|---|
| Any filter | 0.05 to 0.07 |
| All sliders at -100, with the mixer's current limit for pale colors | 0.28 |
| The same, with the softer limit from above | 0.15 |

The worst case, only blue at -100 with the current limit, reached 0.40. So the **filters
are the safe way to get a dark sky**, and the sliders need the softer limit. The price is
that they change pale colors less: in this test, the pale sky goes from 192 to 166
instead of 112. The deep one still reaches the full effect.

### Special cases

- **"Show selection"** of the color editor shows other colors in gray, so black and white
  has to be skipped while it is on.
- **Picking a color** reads it earlier in the pipeline and keeps working.
- **Photos from black and white cameras** have no colors. The tool does no harm, but also
  nothing useful.
- **Export** needs no change; the files stay RGB, which also allows tints.

## 5. Changes in the code

| File | Change |
|---|---|
| `tools.rs` | 10 new `SETTINGS` (switch, filter, 8 sliders), the tool, `Content::BlackWhite`, disabled vibrance and saturation |
| `develop.wgsl` | `black_and_white()`. The search for the two closest colors moves out of `mix_colors()`, to be shared |
| `sidecar.rs` | Only rounding of the filter's number; the rest works through `SETTINGS` |
| `docs/`, `tests.rs` | Help and tests; the old tip about saturation is replaced |

- `values` in the shader grows from 11 to 14 `vec4f`.
- `Setting::switch` means "on at 0". This one has to be *off* at 0, so it needs a second
  kind of switch.
- Undo, copy and paste, reset, "Hide the effect" and saving work through `SETTINGS`.
- The search shows single sliders of a tool. For this one it should always show the whole
  tool, as a slider without its checkbox would do nothing.
- Older versions of the app keep the entries, but show the photo in color.

**Tests:** the result is gray; gray areas stay the same with every filter; red darkens
blue and brightens red; a slider changes only its color; no visible edges along all hues;
noise in a pale sky stays limited; off changes nothing, whatever the sliders say; "Show
selection" still works; sidecars with a damaged filter number.

## 6. Steps

1. **The tool as described:** checkbox, filters, sliders, tests and help.
2. **Drag in the photo:** press on the sky and drag down to darken its color. The color
   picker already has most of what this needs.
3. **Toning:** hue and strength for shadows and highlights, like the split tones in
   Capture One. Better as its own tool, as it is also useful for color photos.

Not planned: an automatic mix (hard to do well, and the filters are a good start), film
presets, and grain, which was removed from the app recently.

## 7. Decisions for you

1. **Filters and sliders together?** I recommend yes. With only one of them, filters are
   the safer choice, sliders the more familiar one.
2. **All eight sliders visible,** instead of one color at a time as in the mixer? I
   recommend yes, although the tool becomes tall.
3. **Start with step 1 only?** I recommend yes, and decide about the others after using it.

## Sources

- Lightroom Classic: [help](https://helpx.adobe.com/au/lightroom-classic/desktop/process-and-develop-photos/image-tone-color.html)
  (only as search excerpts), [tutorial](https://www.adobe.com/learn/lightroom-classic/web/convert-photo-black-white)
  (only as search excerpts),
  [automatic mix](https://helpx.adobe.com/fi/lightroom-classic/desktop/kb/apply-auto-tone-mix-converting-black-white-preferences-removed.html)
  (only as search excerpts)
- Capture One: [Image Alchemist](https://imagealchemist.net/capture-one-black-white/), from 2017
- Silver Efex, only as search excerpts:
  [color filter](https://lifeafterphotoshop.com/how-the-nik-silver-efex-8-colour-filter-works-with-free-cheat-sheet/),
  [sensitivity](https://www.lifeafterphotoshop.com/silver-efex-pro-sensitivity)
- [RawTherapee](https://rawpedia.pixls.us/black-and-white/)
- darktable: [color calibration](https://docs.darktable.org/usermanual/stable/en/module-reference/processing-modules/color-calibration/),
  [monochrome](https://docs.darktable.org/usermanual/stable/en/module-reference/processing-modules/monochrome/)
- [DxO PhotoLab](https://lifeafterphotoshop.com/the-new-dxo-photolab-channel-mixer-for-black-and-white/):
  a review that also describes noise from strong mixes
- [Oklab](https://bottosson.github.io/posts/oklab/)
