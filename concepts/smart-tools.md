# Concept: Smart masks and removing objects

> **Status:** the masks "Subject", "Surroundings" and "Object" are implemented, see
> [What was built](#7-what-was-built), and later also ["Sky"](#8-sky). The other sections are the analysis from before.
>
> **Decided:** only masks. Removing objects is dropped for now: LaMa is large, and not reliable
> enough. What this document says about it is kept as a record. Newer research is in
> [object-removal.md](object-removal.md).

**Verdict:**

- **Automatic masks: yes, clearly worth it.** The results are good enough for real work, the
  networks are small, and they run on an integrated GPU.
- **Removing objects: worth it, with limits.** Good in front of calm or blurred backgrounds, fences
  and grass. Visibly wrong on dense, sharp textures.
- **Generative AI, as in Photoshop: not now.** The models need 5 to 25 GB, and the best ones do
  not allow commercial use.

**My recommendation was** masks first, then "Remove" with LaMa as a third mode of "Retouch".

## 1. What I tried

I ran the candidates on previews (1616 × 1080) of our own photos, on the laptop (Radeon 880M,
integrated), with ONNX Runtime and WebGPU. The app uses the same technology for noise
reduction, but another version of it, so this still has to be repeated in the app.

### Masks

![Original, BiRefNet-V2 lite and SAM 2.1 small](smart-masks.jpg)

*For each photo: original, BiRefNet-V2 lite, SAM 2.1 small with **one click**. Red is not
selected.*

| Network | What it does | Download | GPU | Processor |
|---|---|---|---|---|
| **BiRefNet-V2 lite** | Finds the foreground without a click | 72 MB | 1.9 s | 6.3 s |
| **SAM 2.1 small** | Selects what is clicked | 90 MB | 0.45 s per photo, then 0.04 s per click (on the processor) | not measured |
| BiRefNet lite (the first version) | As above | 115 MB | **fails** | 8 s |

The first photo after the start takes longer: 4.4 s and 0.9 s.

- **BiRefNet has very good edges,** down to single feathers of the peacock. But it decides itself
  what the foreground is. With the cow behind bars, it also takes the bars.
- **SAM selects exactly one thing,** such as one of two ducks. One click is often not enough: of
  the peacock, it only took the back. More clicks and a rectangle are meant for that; I only
  tested one click. Its mask is coarser (256 × 256), so the edges need refinement.

They complement each other: one for "Subject" and "Background", one for "Click an object".

### Removing objects

![Original, marked, PatchMatch, MI-GAN, LaMa](smart-remove.jpg)

*From the left: original, marked area, PatchMatch (no AI), MI-GAN, LaMa.*

| Method | Download | Time | Result |
|---|---|---|---|
| **PatchMatch** (classic "content-aware fill") | none | 2 to 11 s, one core, not optimized | Best for flowers. Does not understand objects: gray discs in the ears, a gap in the fence |
| **MI-GAN** (used by the Krita plugin) | 30 MB | 0.2 s | Continues the fence, but often invents artifacts |
| **LaMa** | 208 MB | 1.4 s | Best for the ducks and the peacock. Straw and flowers become a flat pattern |

- **The ducks and the peacock are gone with LaMa,** and I would accept both results. No method was
  good for the straw, and none removed the bar cleanly.
- **The mask matters a lot.** In the left ear, the mark missed a bit of the yellow tag, and the
  networks spread that color. A smart mask, slightly enlarged, avoids this. So masks come first.
- **Resolution is the main risk.** LaMa works with 512 × 512 pixels. In a photo of 24 MP, a large
  object is several times that, so the filling gets too soft. With a third of the resolution, my
  results were clearly worse. Adding detail with PatchMatch afterwards did **not** help in my
  simple version.
- **Not removed: shadows and reflections,** unless they are marked too.

This is a small test: seven photos for masks, six areas to fill, judged by eye.

## 2. The Krita plugin

[krita-vision-tools](https://github.com/Acly/krita-vision-tools) has exactly these three functions:
MobileSAM for clicks, BiRefNet for the background and MI-GAN for small areas.

- **It confirms the approach:** small, local, specialized networks instead of generative AI.
- **We did not copy its code.** It is under the GPL 3.0, and ours was under MIT. Since January 2027, ours
  is under the AGPL 3.0, which would allow it. Its library
  [vision.cpp](https://github.com/Acly/vision.cpp) is under MIT.
- **We do not need vision.cpp.** It would be a second engine next to ONNX Runtime, in C++ and with
  Vulkan. It is an alternative if WebGPU causes trouble.
- **Newer networks are available** for two of the three jobs: SAM 2.1 and BiRefNet-V2.

darktable is even closer to us. Since 5.6, it has object masks with SAM 2.1 through ONNX
Runtime. Two of its lessons:

- It first turned masks into outlines. Since 5.8, it **stores them as pixels**.
- It keeps the clicks as well, so that a mask can be refined later.

I found no removal of objects in darktable.

## 3. State of the art

| Job | Best today | Why (not) |
|---|---|---|
| Click an object | SAM 3 / 3.1 | Also understands words such as "sky". 3.4 GB, own license with conditions, download only after approval. **SAM 2.1 is the better fit:** Apache 2.0, small |
| Foreground | BiRefNet-V2 | **Fits**; see the license below. RMBG 2.0 is not for commercial use. BEN2 (MIT, 219 MB) is an alternative I have not tested |
| Depth, for "everything far away" | Depth Anything 3 | The small version is under Apache 2.0, 137 MB. Interesting for haze and gradients, later |
| Remove, fast | LaMa | From 2021, but still common for this size. **Fits** |
| Remove, with shadows | ObjectClear, OSOR, TurboClear | Clearly better in their papers, and OSOR and TurboClear need only one step. But all build on SDXL or FLUX: at least 5 GB, made for large NVIDIA cards |
| Edit freely with words | FLUX.2 klein 4B | Apache 2.0, but about 16 GB |

The heavy ones could later run **outside** the app, such as in a ComfyUI that the user has
installed. That keeps the app small.

### Licenses

| Network | License | For us |
|---|---|---|
| SAM 2.1 | Apache 2.0 | No problem |
| LaMa | Apache 2.0 | No problem; the terms of its training photos are unclear, as noted in `retouch.md` |
| MI-GAN | MIT | No problem |
| BiRefNet-V2 | MIT, **plus Meta's DINOv3 license** | Commercial use is allowed, but some uses are not, such as military ones. Not open source in the strict sense |
| ObjectClear | S-Lab | Non-commercial only |
| OSOR | FLUX: non-commercial; SDXL: OpenRAIL | Only the SDXL version is an option |

As with noise reduction, the app would not contain the networks, but download them when asked. I am
not a lawyer.

## 4. How it fits into the app

### Masks: the interface

Everything stays in the section "Layers". There is no new tool or tab.

**Adding.** The three buttons "+ Linear", "+ Radial" and "+ Brush" already fill the row. One button
"+ Add layer" with a menu replaces them:

| Entry | Mask |
|---|---|
| **Subject** | What is in the foreground, found automatically |
| **Surroundings** | The same mask, inverted |
| **Object** | What you click in the photo |
| *(line)* | |
| Linear, Radial, Brush | As today |

This costs one more click for the old ones. "Surroundings" and not "Background", as that is
already the name of the lowest layer.

**Afterwards,** a smart mask is a painted mask that does not start empty. So the brush, the eraser,
"Clear mask", "Invert mask" and "Show mask" work as today, and correcting needs nothing new. While
the network works, the layer is already in the list, with a progress row as for noise reduction.

**"Object"** adds "Click" next to "Paint" and "Erase". Clicking adds a thing, and `Ctrl` + click takes
one away, as `Ctrl` already erases with the brush. Each click is one undo step. The mask is red until a
tool is used, as for a new brush layer.

### Masks: inside

- **`Shape::Brush` gets an optional picture** below its strokes. `Raster` starts with it instead of
  with zeros. The shader stays as it is.
- **Saved in the sidecar.** A mask with 2048 pixels takes 25 to 81 KB as PNG, and a third more as
  text. It must be saved, not calculated again: another graphics card or a new network would
  otherwise change the photo. Exports and other computers then do not need the network.
- **The input** is the photo with lens correction, before the crop, as masks are relative to that.
  It uses standard brightness, so that edits do not change the result.
- **Better edges:** a guided filter adapts the mask to the photo in full resolution. This matters
  most for SAM, and I have not tested it.

### Remove (dropped)

- **Interface:** a third mode in "Retouch", next to "Heal" and "Clone". Paint roughly over the
  object, or click it, once masks exist.
- **Place:** before everything else, like healing. The network expects a normal picture, so the
  area is brightened and converted for it, and the result is converted back. Bright skies above the
  limit of the picture need care.
- **Must be stored,** for the same reason as masks. The filled pixels are too large for the text
  of the sidecar, so they need a file of their own next to it. This is the biggest open decision.

### Downloading the networks

The same way as for noise reduction: ask first, download from Hugging Face with a check of the file,
show the progress, allow cancelling. That code moves from `denoise.rs` to a module `network.rs`.
What is different:

- **Two networks,** each asked for when it is first needed: 72 MB for "Subject" and "Surroundings",
  90 MB for "Object". The dialog needs the name, size and license of each.
- **SAM 2.1 consists of four files,** so a download must be able to have several.
- **It continues by itself** after the download, and creates the mask that was asked for.
- **Only one network runs at a time,** to save memory. A mask should not wait for a photo that is
  being denoised, but come between two of its tiles.

## 5. Steps

| Step | Effort | Risk |
|---|---|---|
| **1. "Subject" and "Surroundings"** with BiRefNet-V2, `network.rs`, masks with a picture, the menu | Medium | Low |
| **2. "Object"** with SAM 2.1, clicks, refined edges | Medium | Low |

Step 1 starts with a check whether the network runs in the version of ONNX Runtime that the app uses.

## 6. Decisions for you

1. **One button "+ Add layer" with a menu?** I recommend yes.
2. **Is the DINOv3 license acceptable** for a network that is downloaded on request? I recommend yes.
   Otherwise I would test BEN2, which is under MIT.
3. **Start with step 1?** I recommend yes.

## 7. What was built

The proposal in section 4, with these differences:

- **"Select" instead of "Click",** as one can also **drag a rectangle** around an object. With large
  objects, a click often only gets a part: of the peacock, a single feather. In a test with six
  photos, the network was much surer with rectangles.
- **Longer names in the menu,** as "Subject" and "Object" did not tell who does the work: "Subject
  auto-detection", "Surroundings auto-detection", "Assisted object selection", "Linear gradient",
  "Radial gradient" and "Custom brush". The layers keep the short names.
- **The layer of a subject appears when the mask is found,** not before. Until then, there is a row
  with the progress. For objects, there is a spinner at the place that was clicked.
- **A found mask is a stroke** of the brush, not a picture below the strokes. So undo, erasing and the
  order just work.
- **The guided filter works well** on a picture with 2048 pixels, not the full resolution.
- **The networks run in the app's ONNX Runtime,** on the graphics card. On the laptop, a subject took 5 to
  6 s and an object 2 to 3 s, with a debug build, including loading the network.
- **The sidecar** had 118 to 478 KB with three such layers, more than estimated.

The code is in `smart.rs` (networks and masks), `network.rs` (download and running, shared with noise
reduction) and `brush.rs` (`Found`).

## 8. Sky

Added in January 2027. BiRefNet only knows a foreground, so it cannot find the sky.

- **EfficientSAM3,** a small version of SAM 3 that understands words. It was made from SAM 3, so Meta's SAM
  License probably applies besides its own Apache 2.0. RapidRAW uses it too, and we load its ONNX files:
  215 MB. The word "sky" comes as a file with numbers, so the network for text is not needed.
- **Test with 15 photos with sky and 5 without:** it found the sky in 13. It missed a pergola and a
  canopy of leaves, where only small pieces are visible. In a dark room, it took the ceiling for the sky.
- **Edges by color.** Its masks have 288 × 288 pixels, and the guided filter left a visible gap along
  walls. So near the edges, each pixel is compared with the average colors of the sky and of the
  other things nearby. Where these are too similar, the guided filter is still used.
- **Gaps in trees.** The network sees no sky at all inside trees, not even if it gets enlarged parts
  of the photo. But it can also be asked for "trees". There, and in the narrow rim up to the sky,
  each pixel is sky if it is about as bright as the sky nearby and has its color. Google does
  something similar in [Sky Optimization](https://arxiv.org/abs/2006.10172). Without knowing where
  the trees are, pale walls and streets became sky too. So did hats and poles with the word
  "vegetation", as it includes hedges and grass.
- **Thin things.** Around spires and masts, the network is unsure, which looked like a halo. There,
  the same comparison of colors decides.
- **The word "trees"** is a file of 16 KB in `assets`, made once with the
  [text encoder](https://huggingface.co/CyberTimon/RapidRAW-Models) of EfficientSAM3: the
  tokens 49406, 4682, 49407, and zeros up to 16 of them.
- **Known limits:** blossoms and forests that the network does not call trees keep their gaps. Pale
  trunks, and a bit of a grey building in front of a grey sky, may be included.

## Sources

- [krita-vision-tools](https://github.com/Acly/krita-vision-tools),
  [vision.cpp](https://github.com/Acly/vision.cpp)
- darktable: [release 5.8](https://www.darktable.org/2026/12/darktable-5.8.0-released/),
  [how its AI masks work](https://github.com/darktable-org/darktable/blob/master/dev-doc/AI_Tasks.md),
  [its networks](https://github.com/darktable-org/darktable-ai)
- Masks: [SAM 2.1](https://huggingface.co/onnx-community/sam2.1-hiera-small-ONNX),
  [SAM 3](https://github.com/facebookresearch/sam3),
  [BiRefNet-V2 lite](https://huggingface.co/ZhengPeng7/BiRefNet-V2_lite-DIS5K) and its
  [notes on commercial use](https://github.com/ZhengPeng7/BiRefNet-V2#commercial-use-of-the-released-weights),
  [BEN2](https://huggingface.co/onnx-community/BEN2-ONNX),
  [RMBG 2.0](https://huggingface.co/briaai/RMBG-2.0),
  [Depth Anything 3](https://huggingface.co/depth-anything/DA3-SMALL)
- Sky: [EfficientSAM3](https://github.com/SimonZeng7108/efficientsam3),
  [the files for ONNX](https://huggingface.co/CyberTimon/RapidRAW-Models)
- Removing: [LaMa](https://huggingface.co/Carve/LaMa-ONNX),
  [MI-GAN](https://github.com/Picsart-AI-Research/MI-GAN),
  [ObjectClear](https://github.com/zjx0101/ObjectClear),
  [OSOR](https://github.com/Zhouqm-Git/osor),
  [TurboClear](https://huggingface.co/JGuo666/TurboClear),
  [FLUX.2 klein](https://huggingface.co/black-forest-labs/FLUX.2-klein-4B)
