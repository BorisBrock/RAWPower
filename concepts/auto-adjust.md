# Concept: Auto adjust

> **Step 1 is implemented:** the button "Auto adjust" above the photo, and the key A.
> A possible successor that learns from experts is in [auto-adjust-learned.md](auto-adjust-learned.md).

A button that gives a good starting point: it sets the tone and color sliders and the
vignette, and the user goes on from there.

![Unedited, adjusted automatically, and edited by hand](auto-adjust.jpg)

## 1. How good is it?

### Second version

On 2026-12-30, I tuned it again, on 178 photos of seven occasions with their finished exports,
most of them edited in Capture One. For 143 of them, the settings of Capture One were there as well. The
crop of the export was used, and all pictures came from the shader of the app. *Distance* is the
average difference in lightness plus that in chroma, place by place.

| Photo | Unedited | First version | Second version |
|---|---|---|---|
| As it was taken | 13.4 | 13.4 | **12.8** |
| 1.5 stops too dark | 30.7 | 20.5 | **16.7** |
| 2.5 stops too dark | 43.9 | 22.4 | **17.3** |
| 1.5 stops too bright | 32.9 | 17.2 | **17.1** |

- For photos as they were taken, the first version was **no better than doing nothing**: 72 got closer
  and 65 further away. With the second one, it is 92 and 52.
- The numbers were chosen on these same photos. A similar version, whose numbers except those for
  the exposure were chosen on the other occasions, got 12.9.
- The best slider values for each photo, found by trying, would get about 7 with the sliders of
  the first version, and 6 with the vignette. Contrast, white balance and clarity add hardly anything.
- **The right brightness still cannot be predicted,** not even with the ISO, the
  exposure compensation, the flash and the brightness of the scene. That is most of the distance that is left.
- The smallest average distance comes from flat photos. So the numbers were also chosen to give
  the same black, white and contrast as the exports, on average.

### First version

I compared it with 102 photos that exist both as RAW and as a finished, hand-edited export:
six occasions, edited in RawTherapee and Capture One. *Distance* is the average difference in
lightness and chroma to the hand-edited version, so lower is better. It never gets near 0, as
other apps render photos differently.

| Photo | Unedited | Auto adjust | Closer / further / same |
|---|---|---|---|
| As it was taken | 10.1 | **9.4** | 58 / 16 / 28 |
| 1.5 stops too dark | 23.4 | **13.9** | 98 / 1 / 2 |
| 2.5 stops too dark | 33.0 | **13.9** | 99 / 0 / 2 |
| 1.5 stops too bright | 23.8 | **12.9** | 95 / 5 / 1 |

The wrong exposures were simulated from the same photos, without the night sky. The
numbers come from the code and the shader of the app.

So it **rescues wrong exposures, and improves good photos a little**. For photos as they were
taken, the worst case is 2.7 further away.

**Limits of this test:** one camera and one person's taste. The final rules were chosen while
looking at all of these photos. An earlier version, whose numbers were chosen on some occasions
and tested on the others, got 54 photos closer and 15 further away.

## 2. What I learned

- **How bright a good photo should be cannot be told from its pixels.** The first version
  moved all photos towards the same brightness. That looked good on one holiday, but on all
  photos it was worse than doing nothing: 11.5 instead of 10.7, measured a bit
  differently than above. It brightened rooms that were meant to be dark. No statistic
  I tried predicts what the user wants. Even with the right brightness for each photo, this
  distance only sinks to about 8.
- **Dark photos with something bright in them** are meant to be dark. Underexposed ones have
  nothing bright.
- **Luminance is not enough.** Purple flowers count as nearly black, and were made far too
  bright. The brightest of red, green and blue helps.
- **More color** is the most reliable improvement.
- **White balance** is best left to the camera. Assuming that the average is gray made photos
  much worse, and most hand-edited ones kept the camera's choice in RawTherapee.

## 3. The rules

Lightness is L\* from 0 to 100. The numbers are at the top of `auto.rs`; small changes to them
hardly matter.

| Slider | Rule |
|---|---|
| Exposure | Only if the average is below 44 or above 50: all of the way there, at most 2.5 EV. Less for dark photos with bright lights. Then 2 lighter, as the vignette takes light away, but never so much that the brightest color gets lost |
| Highlights | Down to -50, if the brightest 3% are above 75 |
| Shadows | Up to +20, if the darkest 10% are below 18 |
| Whites, blacks | Up to +50 and -50, 40% of the way to real white, and 30% to real black |
| Vibrance, saturation | +20 and +3, less for colorful photos, and nothing for gray ones |
| Vignette | -15 |
| Brightness, contrast | Reset |

At night, when hardly anything is brighter than 15, nothing is changed.

All other tools stay as they are. It always starts from the same point, so using it twice
changes nothing. Only the cropped part counts.

**Weak spots:** it does not know what is in the photo, such as a person against the light.
Underexposed photos that consist of a single vivid color can become too bright.

## 4. How it works inside

The GPU sends a copy of 64 × 48 pixels in linear light back, like for the color picker. `auto.rs`
then tries slider values on it, with the formulas of the light tools. These exist twice, in
the shader and in Rust; the test `auto_adjust_has_the_formulas_of_the_shader` compares them.

## 5. Ideas for later

1. **Several photos at once,** for example a whole folder before export.
2. **An amount slider,** for those who want more or less of it.
3. **Sharpening and noise reduction** that depend on the ISO.
4. **Faces:** a small neural network could tell whether a person is too dark.
