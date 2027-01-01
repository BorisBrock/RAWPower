# Concept: A slider for texture

> **Implemented.** What differs from this concept: clarity now also ignores weak noise, without
> keeping the old look, as the app is not at version 1.0 yet. Noise is found by comparing each
> pixel with a smoother copy of the photo, so soft shapes such as clouds are not mistaken for it.
> Texture and clarity to the left together never turn details into their opposite. Skin was
> checked on one portrait: at -60 it becomes smooth, and the mouth and the jaw keep their shape.
> The help is in `docs/guide/detail.md`. The rest is the analysis from before.

| Question | Answer |
|---|---|
| Is it required? | **In part.** "Clarity" exists already. What is missing is a slider for *only* the fine details. |
| Does it fit the app? | **Yes:** one more slider in the tool "Clarity & haze", which also works in layers. |
| Is it possible? | **Yes, and it is small.** The way clarity works can be used again, with a finer measurement. |

**My recommendation:** add one slider, "Texture". Do not copy "Structure" from RapidRAW.

![Original, clarity and texture, on a stag and on grass](texture.jpg)

*Parts of a photo at 100%, from a prototype in Python. The colors are not those of the app.*

## 1. What RapidRAW does

It splits the brightness into two bands, and both sliders use both of them:

| Slider | Fine band | Broad band |
|---|---|---|
| Clarity | 2.3 | 1.5 |
| Structure | 2.0 | 5.0 |

These are the factors in its shader, for positive values. Structure is therefore mostly clarity
with more of the large shapes, such as hills and clouds.

**The names are confusing.** In Lightroom, "Texture" is the slider for finer details, and
"Clarity" the one for larger ones. RapidRAW's "Structure" is for *larger* shapes than its
"Clarity". Still, its import of presets turns Lightroom's "Texture" into "Structure".

**Its code was not used.** It is under the AGPL 3.0, and Raw Power was under the MIT license until
January 2027. This concept only builds on code that the app already has.

## 2. What Raw Power has

| Tool | Changes details up to about | To the left |
|---|---|---|
| Sharpening | 1 to 2 pixels | not possible |
| **missing** | **0.2% of the long edge (12 pixels of 6000)** | **smooth skin, with its shape kept** |
| Clarity | 1.2% of the long edge (72 pixels of 6000) | soft, but everything becomes flat |

Clarity changes everything below its size, including the finest details. So texture does not show
*more* detail than clarity. It leaves the larger shapes alone.

## 3. What I measured

The prototype uses the formulas of the app on four of our sample photos. This is how much contrast
changes at 60, in the part of each photo with the most texture:

| Photo | Size of the details | Clarity +60 | Texture +60 | Clarity −60 | Texture −60 |
|---|---|---|---|---|---|
| Merinos | about 4 pixels | +40% | +25% | −40% | −29% |
| | about 60 pixels | +38% | **+5%** | −38% | **−6%** |
| Stag | about 4 pixels | +28% | +17% | −28% | −19% |
| | about 60 pixels | +25% | **+4%** | −25% | **−5%** |

- **Bright seams:** next to an edge of four stops, clarity at 100 changes up to 0.48 stops, and
  texture 0.18. The visible seam is 34 instead of 358 pixels wide.
- **Noise:** in the clear sky of the merinos, clarity +60 makes noise 50% stronger. Texture only
  makes it 6% stronger, as it ignores tiny differences. At ISO 8000 (egret), this does not help
  enough: +34%. Strong noise still has to be removed first.
- **Time:** the finer measurement takes 57 ms on *one* core, and that of clarity 13 ms. The app
  uses all cores and does this once per photo, not for each move of a slider.

**Not tested:** skin, as none of the four photos has a face, and the effect in the app itself.

## 4. How it works

1. `local.rs` measures the brightness on a copy with 1024 instead of 512 pixels, with the same
   guided filter: reach 0.002, edges 0.2. The other measurements stay as they are.
2. The shader compares each pixel with that, like for clarity. To the right, differences below
   about 0.07 stops count less, as they are mostly noise. To the left, all of them count.
3. The result is added to that of clarity (`clearer`). Highlights and shadows then already
   know about it, and layers work without extra code.

| File | Change |
|---|---|
| `local.rs` | The second measurement, in `Surroundings` |
| `gpu.rs` | One more small texture (two values per pixel, about 3 MB) and its binding |
| `develop.wgsl` | `TEXTURE = 72`, a sum for all layers, and a function next to `clarity` |
| `tools.rs` | The setting at the end of `SETTINGS`, the slider between clarity and haze, a note for AI agents |
| `docs/guide/detail.md` | A section "Bring out or smooth texture" |
| `tests.rs` | See below |

Places 72 to 74 of the settings are free, so the layout for the shader stays. Edits are saved by
name, and 0 changes nothing, so **existing photos keep their look**.

**Tests:** fine spots change and large ones hardly do; flat areas and strong edges stay; it looks
the same at all sizes; it works in a layer; the existing test with a real photo also writes texture.
As this changes the shader, all GPU tests have to run once at the end.

## 5. What I would leave out

- **A slider for large shapes,** like RapidRAW's "Structure". Contrast, clarity and the removal of
  haze cover much of that, and four similar sliders are hard to tell apart. It could be added
  later in the same way.
- **The name "Structure".** Other apps use it for different things. "Texture" says what it does.

## 6. Decisions for you

1. **Add "Texture" as described?** I recommend it. The strongest reason is smoothing skin with a
   layer, so I would tune it on a portrait first.
2. **Should clarity also ignore noise?** It would help skies, but change the look of photos that
   are already edited, so it needs a new version of the tool (`IMPROVED`). I recommend doing this
   separately.

## Sources

- RapidRAW: [help](https://www.getrapidraw.com/docs/adjustments/detail), and its code: `shader.wgsl`,
  `guided.wgsl`, `processor.rs`, `preset_converter.rs`
- Lightroom's sliders: from memory, not looked up
