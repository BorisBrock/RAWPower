# Concept: Empty scenes and light trails

> **Status:** built, see `merge/src/scene.rs`, `src/merge_preview.rs` and the
> [help](../docs/guide/merge.md). Two new ways to merge photos, next to those in
> [stacking.md](stacking.md). "Reduce smoke" was left out, as it takes too much light from the trails.
> Light trails were tested with real fireworks, but empty scenes only with invented pictures. New since
> the concept: the limits follow the noise, areas nearby help to decide, and a camera that stood still is
> recognized even in a crowd.

| Question | Answer |
|---|---|
| Does it fit the app? | **Yes.** Both are new choices in "Merge photos…". The recipe file, cache, progress and alignment are there already. |
| Is the median right for moving people? | **Nearly.** The same idea, but decided for small areas instead of single pixels, leaves far fewer traces and less noise. |
| How are fireworks merged? | A clean background from all photos, and **on top the lights of each photo**. |
| Is AI needed? | **No.** |
| What is the hardest part? | Not the math, but **choosing the right photos**. Ten fireworks on top of each other can be too many. So the window needs a preview. |

**My recommendation:** "Empty scene" first, as it is the base for the other one. Then the preview
together with "Light trails".

## 1. How it could look

![The window with both new choices](merge-moving.png)

*Drawn, not built. The orange marks are placed by hand.*

1. **Select the photos** and press Ctrl+M, as today.
2. **Six tiles** replace the row of four radio buttons, which has no room for more. Each has a symbol, and
   one sentence below says what it is for.
3. **A preview** shows the result at once, before anything is created.
4. **Click a photo** in the strip to leave it out. The preview follows. Point at it to see it alone.
5. **"Create…"** works in the background, as today.

To change it later, press Ctrl+M on the new photo. Photos that were left out are still in the strip, so
they can come back. Edits stay.

### Names

| Name | Says what you get | Others I considered |
|---|---|---|
| **Empty scene** | A place without people and cars | "Median" says nothing to most people. "Remove people" is clear, but too narrow |
| **Light trails** | Fireworks, lightning, cars at night, light painting | "Fireworks" is easier to find, but too narrow. "Blend" could be anything |

The sentence below the tile starts with "Fireworks", and the symbol is one.

### Options

| Kind | Option | Default |
|---|---|---|
| **Empty scene** | None. It shows where something may still be visible | – |
| **Light trails** | Where lights overlap: **Keep the brightest**, or **Add up** | Keep the brightest |
| | **Reduce smoke** | Off |

### What the app suggests

Today, a series with the same exposure is suggested as "Focus stack", or as "Stars" if the exposure is
long enough. Both would often be wrong here. The thumbnails can tell more:

| The photos | Suggestion |
|---|---|
| Mostly dark, with bright things in other places each time, 1 second or longer | Light trails |
| The same, except for a few areas that differ from photo to photo | Empty scene |
| Differ a little everywhere | Focus stack, as today |

This needs real photos to find the limits. A wrong suggestion costs one click.

## 2. What I tried

There are no suitable series in the test photos. So I made up two scenes, for which the right result is
known, and compared the methods with a short script. **This proves the idea, not the quality with real
photos:** nothing moved in the background, the camera stood still, and the light never changed.

![Comparison of the methods](merge-moving.jpg)

**Empty scene:** how much of the lower part, where the people are, is visibly wrong.

| Photos | People in each | Average | Median | Proposal |
|---|---|---|---|---|
| 3 | 8 | 34% | 6.4% | 6.7% |
| 5 | 8 | 32% | 2.0% | **1.3%** |
| 10 | 8 | 25% | 1.9% | **0.0%** |
| 10 | 25 | 60% | 23% | **2.7%** |
| 10 | 60 | 76% | 56% | 33% |

- The **median** needs a free view in more than half of the photos. The proposal only needs more photos
  that agree with each other than that agree on something else.
- With 10 photos, the noise is 3.2 times lower than in one photo. With the median, it is 2.7 times.
- With only 3 photos, both are about the same. A dense crowd is too much for both.

**Light trails,** from 10 photos:

| Method | Lights | Dark sky |
|---|---|---|
| Average | Only 11% as bright | Clean |
| Maximum ("Lighten" in other apps) | Full | **1.8 times too bright**, as the noise always wins |
| **Keep the brightest** (proposal) | Full | 1.3 times, mostly from real smoke |
| **Add up** (proposal) | Full, more where they overlap | Right on average, but 2.7 times the noise of one photo, and nearly three times the smoke |

"Add up" is what one very long exposure would have recorded. Three quarters of the places with
overlapping lights get brighter than white. The app keeps such values, so "Highlights" and
tone mapping can bring them back. Still, "Keep the brightest" is the better default.

**"Reduce smoke"** removed about two thirds of the haze, but also a quarter of the light of the trails. So it
has to become better, or stay out.

## 3. How it works inside

Both use the same two steps, and each photo is in the memory alone, as with HDR.

**Step 1: what is the background?** `Summary` in `merge/src/hdr.rs` already holds the average colors of
areas of 8 × 8 pixels for each photo. For each area:

- Count for each photo how many others look the same, within 0.2 stops.
- The largest group is the background. For light trails, it is the darkest group of at least two, as
  lights only ever add to it.

This is close to what `ghosts` does for HDR. There, the main photo decides what is right. Here, it is the
majority. The result has the same form: how much each photo counts in each area.

**Step 2: add up the photos.**

| Kind | Sum |
|---|---|
| **Empty scene** | The average of all photos that show the background. `Merger` can do this already, with soft borders |
| **Light trails** | The same, plus what the other areas have more than the background: the brightest photo, or all of them |

Outside of the lights, the sky is an average, so it has little noise. For light trails, a second
buffer is needed: about 770 MB for 24 megapixels, plus the photo that is being read.

**Alignment**

- **Empty scene:** as for HDR, so photos taken by hand should work if the background is not too close.
  Small changes of the light are balanced.
- **Light trails:** a tripod is needed. Fireworks would mislead the alignment, and the rest is too dark. The
  brightness comes from the camera's settings and is not measured, as for stars.

**The preview** uses the JPEGs inside the RAW files, about 800 pixels wide. They are read once, in the
background. Then the same code runs on the small copies, never on the thread of the user interface. It is
only similar to the result, as these JPEGs have less range.

**The recipe** gets two new kinds, and `"used": false` for photos that were left out. Older versions of the
app then say that they need a newer one, which they already do for unknown kinds.

## 4. What can go wrong

| Problem | Answer |
|---|---|
| Somebody sits still in all photos | Cannot be known. "Remove objects" works on the new photo |
| A place is never free | The preview marks it. In the trial, marking areas where at most two photos agree found 85 to 100% of the errors, but at best half of the marks were right when there were 25 people, and few with 8. **The rule has to get better** |
| Leaves, water, flags, clouds | No photo agrees with another. Then the average of all may look best. To test |
| Shadows that move with the sun | Take the photos within a few minutes. Goes into the help |
| Thin sparks and faint stars | They disappear in the average of 64 pixels. `Summary` also has to keep the brightest pixel of each area |
| Smoke | Leave out the worst photos in the strip. "Reduce smoke" if it gets good enough |
| Too many fireworks | Leave some out. This is why the strip is there |

**Left out at first:** choosing by hand which photo is used in a place, moving single fireworks, gaps in star
trails, and merging fireworks that were taken without a tripod.

## 5. Steps

Sizes are rough guesses, for code without tests.

| Step | Contents | Lines | Risk |
|---|---|---|---|
| **1. Empty scene** | Background by majority, tiles in the window, recipe, label, help | 400 | Low |
| **2. Preview and light trails** | Preview, strip with photos to leave out, marks, lights on top | 800 | Medium: speed of the preview |
| **3. Finer points** | Better suggestions, "Reduce smoke", star trails | 300 | Medium: needs many real photos |

The preview is only for the two new kinds. HDR, focus, stars and panoramas would need more work, as they depend
on alignment or fine details. They keep the window as it is, with the new tiles.

## 6. Decisions for you

1. **Names:** "Empty scene" and "Light trails"? I recommend them.
2. **Preview in step 2, or not at all?** I recommend it. Without it, you would create fireworks again and again
   until the choice of photos is right.
3. **Both ways for overlapping lights, or only "Keep the brightest"?** I recommend both, as it is little extra work.
4. **Test photos:** can you put your 10 photos of the fireworks into `~/Downloads/TESTPHOTOS/stacking`, and
   a series with people in front of a building? 5 to 10 photos from a tripod would be ideal, and a second
   series taken by hand. **Without real photos, I would not call either of them finished.**
