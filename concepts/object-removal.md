# Concept: Removing objects

> **Status:** implemented in December 2026, see [What was built](#7-what-was-built). It replaces
> what [smart-tools.md](smart-tools.md) says about removing objects, which was dropped then.

**Verdict: good enough for many photos, as an optional download. Not for all of them.**

- **Good** in 5 of 9 tests: animals in front of blurred trees, a meadow, a fence, a wall and fur.
- **Usable** in 1: a stone and its shadow are gone, but the place is too smooth.
- **Bad** in 3: dense, sharp textures (straw, flowers), and a long bar in front of straw.

What changed: **OSOR**, a network from 2026 that needs only one step. It is clearly better than
LaMa, understands what is behind an object, and also removes shadows. The price is a download of
2.7 GB.

![Original, marked, LaMa, OSOR](object-removal.jpg)

## 1. State of the art

| Kind | Examples | For us |
|---|---|---|
| Copying from the photo | PatchMatch | No download, but does not understand objects |
| Small networks | LaMa (208 MB), MI-GAN (30 MB) | Fast. Good for simple backgrounds |
| **Diffusion in one step** | **OSOR**, TurboClear, SERO | The new middle way. OSOR is available as ONNX, 2.7 GB |
| Large diffusion models | FLUX, ObjectClear, OmniPaint | Too large or slow for a laptop, or not for commercial use |
| In the cloud | Adobe Firefly in Lightroom | Needs an account and the internet |

- **RapidRAW has it since 20 December 2026:** OSOR as an optional download, LaMa for small things.
  It runs on the computer itself. Its code is under the AGPL, as ours is since January 2027.
- **BlazeEdit** (Google, 195 million parameters, 0.3 s on a phone) would be ideal, but I found no
  download.

## 2. My test

Photos of 24 MP in full resolution, on the laptop (Radeon 880M). The objects were selected with
SAM 2.1, as in the app, and the masks enlarged. The bar was marked by hand. For straw and flowers,
I pasted a stone into the photo. All judged by eye.

| Photo | LaMa | OSOR |
|---|---|---|
| Two ducks, blurred trees | Good | Good |
| Peacock on a fence | Traces remain | Good, a bit soft |
| Left ear tag | Usable, edge of the ear is lost | Very good |
| Right ear tag | Bad, a piece of the ear is missing | Very good |
| Geese in front of a wall | Good | Good |
| Stone with a shadow | Bad, a black hole | Usable, shadow is gone |
| Bar in front of straw | Bad | Bad, a bar remains |
| Straw | Bad | Bad |
| Flowers | Bad | Bad |

- **OSOR sees what is under the mask.** Without an object there, it just draws the same thing again.
  My first test with straw and flowers looked perfect for that reason, and was worthless.
- **Resolution:** the network works with 768 × 768 pixels, so large areas get soft. Adding
  fine detail from elsewhere in the photo gives matching grain, and helps with wood and fur. My
  simple version sometimes takes the wrong texture, such as fur on the bar.

### Speed

| | Graphics card |
|---|---|
| OSOR: encoder, network, decoder | 1.6 + 2.0 + 4.1 s |
| LaMa | 0.9 s |
| Loading OSOR | 3 to 5 s |

So about 8 s per object, and more for the first one. The texture took 3 to 32 s in my slow Python
version. RapidRAW reports 15 to 18 s for everything, on a similar computer.

### An error on the graphics card, and how to avoid it

ONNX Runtime with WebGPU calculates OSOR **wrongly, without an error message**. This also happens with
the version in our app. The cause is the first convolution: it has 9 input channels, and 9 fails while
8 and 12 work. With three empty channels added, the result is the same as on the processor (correlation
0.9999 or better), also in the version of our app. So we need a changed copy of the small file (1 MB);
the large one stays the same.

## 3. Licenses

- **OSOR for SDXL:** CreativeML Open RAIL++-M. Commercial use is allowed, some uses are not. These
  rules must be passed on to the user. The version for FLUX is non-commercial.
- **LaMa:** Apache 2.0.
- **Patents:** PatchMatch belongs to Adobe (US 8,285,055, filed in 2009). I would use another way
  to add the texture, and check that one before a release. I am not a lawyer.

## 4. How it fits into the app

- **Place:** a third mode "Remove" in "Retouch", next to "Heal" and "Clone". Click an object or drag a
  rectangle, as for masks, or paint over it.
- **First step in the pipeline,** like healing, so all edits still work afterwards. The network needs
  a normal picture, so the area is brightened for it, and converted back.
- **The result must be saved.** Another computer or a new version would otherwise change the photo.
  It is too large for the sidecar, so it needs a file next to it. This is the biggest decision.
- **"Try again"** gives another result, as the network starts with random noise.
- **Download on request,** as for the other networks. It needs about 3 GB of graphics memory.
- **Highlights** above the limit of the picture need care. I have not tested this.

## 5. Steps

| Step | Effort | Risk |
|---|---|---|
| **1. Prototype** in the app's pipeline: one object, real RAW data, saved result | Medium | Medium: highlights, storage |
| **2. The mode "Remove"** with selection, undo, export and help | Medium | Low |
| **3. Texture** in full resolution | Medium | Medium: quality, patents |

## 6. Decisions for you

1. **Is 2.7 GB acceptable** as an optional download? I recommend yes. LaMa alone is not good enough.
2. **Is the license acceptable?** I recommend yes.
3. **A file next to the sidecar** for the filled pixels? I recommend yes.

## 7. What was built

All three questions were answered with yes. The code is in `remover.rs` (the network), `fill.rs` (what
replaces an object), `smart.rs` (selection and download) and `retouch.rs` (the tool).

- **A removed object is a spot** with the method "Remove". So undo, export, agents and the version
  without noise need nothing special.
- **The file next to the sidecar is small,** a few hundred KB for each object. It has the picture from
  the network, and for each block the place where its fine details come from. The pixels are
  calculated from that.
- **The texture** comes from overlapping blocks that look similar nearby, not from PatchMatch.
- **The network file is not replaced.** The app adds the three empty channels itself, in a copy of the
  small file.
- **"Try again"** shows the network the photo without the last result. Otherwise, it would only
  draw that again.
- **Strips keep the windows moving.** A graphics card finishes what it was given first, and the last
  part of the network kept it busy for up to 4 s. So the app also changes the files of the encoder and
  the decoder: long steps are split into strips that wait for each other (`strips.rs`). The result is
  exactly the same. Other work now waits 0.3 s at most, and mostly less than 0.1 s.
- **Memory of the graphics card is freed at once,** and not kept for later. If it runs out, the app
  crashes. The decoder now needs 2.7 GB instead of 4.2 GB. Removing noise is about 15 % slower.

## Sources

- [OSOR](https://github.com/Zhouqm-Git/osor) and its [paper](https://arxiv.org/abs/2606.28094);
  [as ONNX](https://huggingface.co/CyberTimon/RapidRAW-Models/tree/main/osor-sdxl), made by RapidRAW
- [RapidRAW](https://github.com/CyberTimon/RapidRAW), and its
  [speed on a Radeon 890M](https://github.com/CyberTimon/RapidRAW/pull/2610)
- [LaMa](https://huggingface.co/Carve/LaMa-ONNX)
- Only the summaries: [TurboClear](https://arxiv.org/abs/2608.01288),
  [SERO](https://arxiv.org/abs/2610.24173), [BlazeEdit](https://arxiv.org/abs/2605.28067),
  [LaMa with PatchMatch for large photos](https://arxiv.org/abs/2208.03552)
- [Adobe's patent](https://uspto.report/patent/grant/8811749), which names the earlier one
