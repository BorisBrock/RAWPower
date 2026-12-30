# Concept: Retouch

> **Status:** steps 1 and 2 are done; the help is in `docs/guide/retouch.md`. What turned out
> differently:
>
> - The pixels are read back from the graphics card while a photo is retouched, so memory is only
>   needed then. A thread of its own (`retoucher.rs`) does all the work.
> - Finding dust now works in two scales, and ignores places whose *color* differs from the
>   surroundings, as dust only takes away light. In the photo of the sky, it finds the real dust
>   and nothing in the clouds.
> - "Auto adjust" in the toolbar is now called "Auto", to make room for the new button.

**Verdict: feasible, and a good fit.** Corrections are calculated once and written into
the photo on the graphics card, so they cost nothing per frame afterwards, however many there
are. I tried the core in a throwaway prototype: the parts of a typical click add up to about 7 ms
on a 24 MP photo.

**My recommendation:** one tool, "Retouch". Click a spot and it is gone. A button finds the dust
by itself. Everything else is optional.

![Mockup of the panel, and real results of the prototype](retouch.jpg)

The panel is a drawing. The photos are real results of the prototype; the dust and the stain
were added artificially.

## 1. What other apps offer

There are five different jobs, and each app has some of them:

| Job | How it works | Good for |
|---|---|---|
| **Clone** | Copies pixels from another place, with a soft edge | Edges, patterns, full control |
| **Heal** | Copies the texture, but adapts color and brightness to the surroundings | Dust, pimples, scratches: most cases |
| **Fill from surroundings** | Puts the area together from many small pieces of the photo | Larger objects |
| **Generative AI** | A neural network invents the content | People, large objects |
| **Find automatically** | Looks for typical spots, then heals them | Sensor dust, blemishes on faces |

| App | How it is presented |
|---|---|
| **Lightroom Classic** | One panel "Remove" with three modes: Remove, Heal, Clone. A click makes a circle, dragging a stroke, and the source is found automatically. `/` picks another one, `Ctrl` + drag chooses it by hand, and `Alt` + click deletes a spot. "Visualize Spots" shows a high-contrast picture. Newer versions also find dust, people and reflections. Generative AI needs the internet. |
| **Capture One** | Separate tools for Heal, Clone and dust removal. Heal and Clone work on layers. "Remove Dust" is one big button that finds spots within seconds and shows them as circles. "Retouch Faces" has one slider per problem, such as blemishes or dark circles, and finds the faces itself. |
| **DxO PhotoLab** | One tool "ReTouch" with Repair and Clone; size, feather and opacity. The source can be scaled and mirrored. |
| **darktable** | Heal, clone, blur and fill with a color, also separately for fine and coarse details. Powerful, but by far the hardest to understand. |

### What I take from this

- **Clicking is enough.** Nobody wants to choose a source for each speck of dust. All of these
  apps let you correct it, but Lightroom hardly ever makes you.
- **Results must be visible.** Circles all over the photo hide what you want to judge.
- **Dust is its own job.** It is in the same place in all photos of a day, so finding it and
  copying it to other photos saves the most time.
- **Too many modes confuse.** Capture One spreads this over several tools, and people have to
  know the difference between "dust", "spot", "heal" and "clone".

## 2. What LightCraft does

It has Remove, Heal, Clone and Content-Aware (fill), "Visualize Spots", and it finds
dust, blemishes on faces and scratches on film. The code is under the MIT license, which we
already use for clarity and haze.

| Part | Use it? |
|---|---|
| **Heal** (`spots/pinned.rs`) | The idea, but with another formula, see section 3. |
| **Search for the source** (`spots.rs`) | Yes. 48 places nearby are enough, as my test shows. |
| **Find dust** (`dust.rs`) | As a starting point. It needs one more rule, see section 3. |
| **Fill** (`inpaint`) | Later. The code itself is in a separate library of the same project. |
| **Find blemishes** (`blemish.rs`) | Later. It needs a second neural network to find faces. |
| **Its place in the pipeline** | No. With its newest method, the GPU has to send the photo back to the processor when rendering. Ours stays on the graphics card. |
| **The interface** | Partly. "Remove" and "Heal" do nearly the same there, which is confusing. |

It also has a very good [paper about healing](https://github.com/storytold/lightcraft)
(`docs/heal-pinned.md`), which explains why its first method left visible discs and smudges.

## 3. How it works inside

### Healing

1. Take the difference between the photo and the source, **only along the edge** of the spot.
2. Continue it smoothly into the inside, like a stretched skin.
3. Add it to the source.

The result meets its surroundings exactly at the edge, and keeps the texture of the source. This
is the published method behind Photoshop's Healing Brush. The simpler alternative, an average of
the difference, is what leaves the dark smudge in the third small picture above.

I healed 150 random, undamaged places in each of six photos, and compared the results with the
original (radius 40 pixels, error in stops, median):

| Photo | Average | Ratio (LightCraft today) | **Proposed** |
|---|---|---|---|
| Sky | 0.007 | 0.007 | **0.007** |
| Stones | 0.207 | 0.139 | **0.135** |
| Blossoms | 0.271 | 0.162 | **0.161** |
| Leaves | 0.451 | 0.355 | **0.345** |
| Forest | 0.476 | 0.389 | **0.408** |
| Flowers | 0.684 | 0.601 | **0.598** |

*Proposed* works with square roots of the light. Noise is then about equally strong in dark and
bright areas, so the grain fits without an extra step. It is as good as the ratio and twice as
fast.

> **Patents.** Adobe's US patent [7,605,821](https://patents.google.com/patent/US7605821B1/en)
> covers healing with the *ratio* of photo and source. Google Patents lists it as active until
> March 2028. The older one, [6,587,592](https://patents.google.com/patent/US6587592B2/en),
> has expired. That is a second reason for the difference instead of the ratio. For
> the same reason, I would not use "convolution pyramids" as a shortcut (US 9,361,663, until 2032). I am
> not a lawyer, and this is not a legal check.

### Finding the source

48 places nearby are compared with the surroundings of the spot, on a small copy of the photo.
**I expected a more thorough search to be better, and it was not:** thousands of places further
away were slower and gave worse results, and a dense search nearby was no clear gain. Close and
equally bright is what counts.

The chosen source is saved with the spot, so a photo never looks different after an update.

### Finding dust

A spot counts as dust if it is small, round, darker than its surroundings, and **on smooth
ground**. LightCraft compares it only with the texture nearby. In my rebuild, that marked 143
places in the photo of the blossoms. With the additional limit:

- 18 of the 19 added spots on smooth ground were found. 21 more were in or near clouds, where
  they are hardly visible; none of those were found.
- At medium sensitivity, there were 4 other marks in the sky, and none in the other five photos.

This is one sky with artificial dust. It needs more tests with real dust.

### Speed

Measured on this computer (Radeon 880M, integrated), with 24 MP:

| Step | Time |
|---|---|
| Find the source | 0.2 ms |
| Heal, radius 15 / 40 pixels | 0.8 / 3.2 ms |
| Heal, radius 120 / 300 pixels | 23 / 142 ms |
| Send to the GPU, and update all smaller copies | 3.3 ms |
| Find dust in the whole photo | 0.5 to 1 s |
| Heal 22 found spots | 76 ms |

Healing used only one processor core. A typical click is therefore done in less than one frame (16.7 ms). Large
spots are first shown in a coarser version while they are dragged. Searching for dust runs in the
background.

### Place in the pipeline

**First of all, before everything else:** the pixels of the photo are replaced before
lens correction, noise reduction from the slider, layers and colors. This has big advantages:

- Edits can change at any time without calculating the spots again.
- The shader stays as it is. Histogram, navigator, color picker and export just work.
- Positions are those **on the sensor**. Dust therefore fits other photos exactly, even if they
  are cropped, rotated or taken with another lens.

The version without noise gets the same corrections, with the same sources.

The price is memory: the original pixels of the current photo have to be kept, to undo
corrections. That is about 144 MB for 24 MP. Only the current photo needs them.

## 4. The interface

**Start:** "Retouch" next to "Crop" in the toolbar, or `H`. The panel at the right shows the
tool, as with cropping. `Enter`, `Esc` or `H` ends it; everything is kept, and `Ctrl+Z` takes back
one spot at a time.

| To | Do this |
|---|---|
| Remove a spot | Click it |
| Remove a hair, scratch or cable | Paint over it, or click one end and `Shift` + click the other |
| Change the size | `[` and `]`, or `Shift` + mouse wheel, as with the mask brush |
| Improve a result | Click the circle, then drag it or its source; or press `N` for another source |
| Take one back | `Delete`, or right-click it |
| Move the photo | `Space` + drag, as with the mask brush |
| See dust better | `V`, or "Show spots" |

**Details that make the difference:**

- **Circles are only visible while the pointer is on the photo,** and not while you paint. The
  source is only shown for the selected spot.
- **While you drag a source,** the result is updated live.
- **Only two modes:** "Heal" is the default. "Clone" is for edges and patterns, where the color must not
  be adapted.
- **"Strength" for a selected spot.** Freckles or wrinkles often look more natural at 50 than
  removed completely.
- **"Find dust"** makes normal spots. Wrong ones can be deleted like all others. "Sensitivity"
  appears afterwards and changes the result live, but never touches spots you made yourself.
- **"Copy dust to other photos"** checks each photo first, and only corrects places where a spot is
  really visible. Dust disappears with a wide aperture, and details must not be damaged.
- **The search finds it** with "dust", "pimple", "freckle", "scratch", "remove", "stamp".

It always works on the whole photo, like crop, whichever layer is selected. Normal copying
of edits leaves the spots out, also like crop.

### Limits, which the help should mention

- Healing next to a strong edge can pull in its color. A smaller spot or "Clone" helps.
- It does not continue lines behind a large object. That is what step 4 is for.
- Until the RAW photo is loaded, the preview of the camera still shows the spots.

## 5. Changes in the code

| File | Change |
|---|---|
| `retouch.rs` (new) | List of spots, tool, panel, circles in the photo |
| `heal.rs` (new) | Source, healing, finding dust; no interface, easy to test |
| `gpu.rs` | Replace a part of the photo and update its smaller copies |
| `loader.rs`, `raw.rs` | Keep the original pixels of the current photo |
| `lens.rs` | From a place on the screen to one on the sensor, and back |
| `main.rs` | Button, shortcuts, undo |
| `sidecar.rs` | List `retouch`; a compact text for each stroke, as for the brush |
| `export.rs` | Apply the spots after loading |
| `denoise.rs` | Apply them to the photo without noise; its files on disk stay valid |
| `docs/`, `tests.rs` | Help and tests |

`brush.rs` already has strokes, their size and how they are saved.

### What makes it difficult

1. **Order.** A spot can use pixels that another one has corrected. If one is changed, all
   later ones that touch the same area have to be calculated again.
2. **Lens correction.** The way from the sensor to the screen is a table, and the way back
   has to be found step by step. Red and blue are also shifted slightly; this should be
   invisible for nearby sources, but needs a test.
3. **Clarity and haze** use a small measured copy of the photo. After retouching, it has to be
   measured again (35 ms, in the background), or a faint shadow of large spots could remain.

## 6. Steps

Each step leaves a usable app:

1. **Heal and copy:** click, paint, source, undo, saving, export, help. Already most of the
   benefit.
2. **Dust:** "Show spots", "Find dust", copy to other photos.
3. **Faces, if wanted:** find blemishes. Needs a network for faces, and care: birthmarks
   and freckles belong to a person and must never be removed without asking.
4. **Remove objects, if wanted:** a third mode for people, cables and signs. We already run a
   neural network for noise reduction, with a download on request, so the same way is open here:
   offline, without an account. Candidates are LaMa (Apache 2.0, about 208 MB, or 37 to 93 MB in
   smaller versions) and MI-GAN (smaller, listed as MIT). Both work with small pictures
   of 512 pixels, so large areas can become blurry. I have tested neither. The license of
   the training data of LaMa also needs a closer look.

**Tests:** healing on a gradient leaves no edge; grain stays equal; without spots, nothing
changes; screen and export match; spots stay in place when cropped, rotated and with lens
correction on or off; undo restores the original exactly; damaged sidecars; spots at the
border of the photo.

## 7. Decisions for you

1. **One tool with two modes,** "Heal" and "Clone"? I recommend yes.
2. **Name "Retouch" and key `H`?** I recommend yes. "Remove dust" would be too narrow.
3. **"Find dust" corrects immediately,** instead of only marking spots? I recommend yes: you see
   the result at once, and `Ctrl+Z` takes everything back.
4. **Difference instead of ratio,** because of the patent? I recommend yes; it costs no quality.
5. **Start with steps 1 and 2,** and decide about 3 and 4 afterwards? I recommend yes.

## Sources

The help pages of Adobe and Capture One block automated access, so those facts come from search
excerpts and tutorials.

- Lightroom: [Healing tool](https://helpx.adobe.com/lightroom-classic/help/healing-tool.html),
  [Generative Remove](https://helpx.adobe.com/lightroom-classic/desktop/process-and-develop-photos/remove-tool.html),
  [People](https://helpx.adobe.com/lightroom-classic/desktop/process-and-develop-photos/distraction-removal-people.html)
  and [Distraction Removal](https://www.digitalcameraworld.com/uk/photography/photo-editing/cheat-sheet-lightroom-classics-distraction-removal-tools-at-a-glance)
  (excerpts); [shortcuts](https://jkost.com/blog/?p=21093) (from 2022)
- Capture One: [Remove Dust](https://www.lifeafterphotoshop.com/the-new-capture-one-ai-remove-dust-tool-in-action);
  [heal and clone layers](https://petapixel.com/2021/11/13/how-to-reveal-and-remove-dust-spots-in-capture-one-pro/)
  and [Retouch Faces](https://www.captureone.com/blog/how-to-use-retouch-faces-portrait-retouching) (excerpts)
- DxO: [comparison with Adobe](https://chriswright.photography/dxo-vs-adobe-repair-and-clone-tools/) (from 2024)
- darktable: [retouch](https://docs.darktable.org/usermanual/development/en/module-reference/processing-modules/retouch/)
- Healing: [Georgiev 2004](https://ftp.fau.de/gimp/references/Photoshop_Healing_Brush_a_Tool_for_Seamless_Clonin.pdf),
  [Pérez et al. 2003](https://www.cs.princeton.edu/courses/archive/fall14/cos526/papers/perez03.pdf),
  both as summarized in LightCraft's paper
- Object removal: [LaMa](https://huggingface.co/Carve/LaMa-ONNX),
  [smaller LaMa](https://huggingface.co/othytenk/lama-int4-int8),
  [MI-GAN](https://github.com/Picsart-AI-Research/MI-GAN) (excerpts)
