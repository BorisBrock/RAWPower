# Concept: Noise reduction without AI

> **Implemented** in January 2027. What differs from this concept: a stronger threshold for colors
> was tried, but made them worse at every strength of the noise, so blotches in dark areas stay a
> weakness. AI agents use the best available method, unless they choose one. The help is in
> `docs/guide/detail.md`. The rest is the analysis from before.

| Question | Answer |
|---|---|
| Is it possible? | **Yes.** A classic algorithm gets most of the noise out, in about 3 seconds with 4 threads. |
| Is it a good idea? | **Yes.** It closes the gap that the README admits: "Without AI, there is no noise reduction yet". |
| Is it as good as the network? | **No.** Strong noise costs fine details, and dark areas keep some color blotches. |
| Is it much work? | **Medium.** The algorithm is small. Most of the work is choosing the method, in the app and in the saved edits. |

**My recommendation:** add it as a second method, "Classic", next to "AI". Use a *sliding DCT* on the
sensor data. It needs no download, no graphics card and no AVX2.

![Original, wavelets, sliding DCT, network](denoise-classic.jpg)

*ISO 8000, at 100%, brightened, and not with the colors of the app. From left to right: original,
wavelets, sliding DCT (proposal), the network of today. Photo by Spiff, CC BY-SA 4.0.*

## 1. Who needs it

- **Old processors:** without AVX2, the network does not run at all.
- **No suitable graphics card:** the processor does the work. On this fast laptop, it needs 1.3
  seconds per tile, so about 45 seconds for 24 megapixels, and keeps all cores busy. I expect several
  minutes on an old one with 4 cores.
- **People who do not want AI,** or no download of 117 MB.

## 2. What I tried

All methods share the same preparation, which matters as much as the method:

1. **Measure the noise** in the photo itself, for dark and bright areas. This takes 0.05 seconds, and
   needs no list of cameras. With artificial noise, the strength was right within 4 to 24%.
2. **Make it equally strong everywhere,** with a square root (Anscombe).
3. **Split each group of 2 × 2 sensor pixels** into brightness, two colors and the difference of the
   greens. Color noise can then be removed without touching the brightness.
4. Remove the noise, also in smaller copies of the photo, for coarse blotches.
5. Go back, and use our own interpolation as usual.

**Quality,** with artificial noise on a sharp photo taken at ISO 100. Higher is better, and 1 dB is a visible
step. Each number is brightness / color:

| Method | Like ISO 8000 | A quarter of that noise |
|---|---|---|
| Nothing | 29.2 / 22.9 dB | 36.0 / 29.9 dB |
| Wavelets | 35.9 / 33.7 dB | 38.6 / 35.9 dB |
| BM3D, simplified | 36.6 / 33.9 dB | 39.7 / 36.8 dB |
| **Sliding DCT, every 2nd position** | **36.8 / 34.4 dB** | **39.9 / 37.0 dB** |
| The network | 38.1 / 36.9 dB | 41.1 / 37.7 dB |

**Time** for 21 megapixels, without reading and developing the file:

| Method | 1 thread | 2 threads | 4 threads | 20 threads |
|---|---|---|---|---|
| Wavelets | | | 0.7 s | 0.5 s |
| Sliding DCT, every 3rd position | 5.3 s | 2.8 s | 1.6 s | 0.7 s |
| **Sliding DCT, every 2nd position** | 11.4 s | 6.0 s | 3.3 s | 1.3 s |
| BM3D, simplified | | | 9.0 s | 3.6 s |
| The network, graphics card | | | | about 13 s |
| The network, processor | | | | about 45 s |

The prototype only uses instructions that every 64-bit processor has. It needed about 400 MB of memory.

**What these numbers do not say:**

- I had no old computer. The 4 threads ran on a Ryzen AI 9 365. My guess for an old laptop is two to
  four times as long, so 7 to 15 seconds.
- The times of the network are calculated from single tiles.
- The quality comes from one photo with artificial noise, and I looked at one real one, at ISO 8000.
- My BM3D is simple. A careful one may be somewhat better, but stays much slower.

## 3. Which algorithm

**Sliding DCT.** It looks at small squares of 8 × 8 values, and describes each as a sum of waves. Weak
waves are noise and are removed. Every pixel is part of many squares, and their average hides the
seams. A second pass uses the first result to decide more carefully.

- **Wavelets** are faster, but softer, and left dark specks in the shadows.
- **BM3D** is the famous classic. It was not better here, and three times slower.
- **Every 4th position** is faster still, but leaves a faint grid. Every 2nd one does not visibly.

**Weaknesses to work on:** blotches of color and small blocks in dark, rough areas. A stronger threshold for colors
should help, at the cost of weak colors.

**On the graphics card?** Not needed. The processor is fast enough, and it works everywhere.

## 4. In the app

In the tool "Noise reduction", below the slider "Amount":

> Method: **Classic** | AI

- **"Denoise" works at once.** If the network has been downloaded, it starts with "AI", otherwise with
  "Classic". Only choosing "AI" asks for the download. So nobody has to deal with AI.
- **Saved with the photo,** or an export on another computer would look different. Edits from before
  mean "AI".
- **The slider stays as it is:** it mixes the result with the original, also in layers.
- If the network runs on the processor, the hint "Takes longer…" can suggest "Classic".

## 5. In the code

The structure fits, as `raw::denoised` already gets a function from the sensor data to clean colors.

| File | Change |
|---|---|
| New crate `denoise/`, like `demosaic/` | The algorithm. As a crate of its own, it is fast in debug builds, too |
| `denoise.rs` | Choose the method. "Classic" must not wait for the network. Names in the cache include the method |
| `raw.rs` | Give the white balance to the function, for our interpolation |
| `tools.rs`, `main.rs` | The choice, and no dialog for "Classic" |
| `sidecar.rs`, copy and paste, variants | Save the method |
| `export.rs`, `agent.rs` | Use the method of the photo. The error about the missing network is only for "AI" |
| Help and README | The method, and that noise reduction works without AI |

It already runs on a thread of its own, so the app never waits. It shares the cores with other
work, though.

**X-Trans sensors** have another pattern, so they are still left out. Both methods cannot do
them for now. JPEGs neither, as their noise is no longer that of a sensor.

## 6. Steps

1. The crate with tests, and the app uses it if there is no network
2. The choice, saved with the photo, also for copying, exports and agents
3. Compare more real photos, such as skin, night and ISO 1600 to 25600, and adjust the strength for colors
4. Help, README and a new picture

## 7. Questions

1. **Names:** "Classic" and "AI"? I would take these, as they are honest and short.
2. **The default if the network is there:** "AI", as it is better? I would say yes.
