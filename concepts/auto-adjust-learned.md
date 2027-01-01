# Concept: Auto adjust that learned from experts

> **Status:** a prototype with five styles is on the branch `auto-styles`, see
> [section 8](#8-the-prototype-five-styles). Sections 1 to 7 are the analysis from before, with the numbers
> of a pilot on 2027-01-01. The license in [section 6](#6-the-license) is **not decided yet**, so the
> branch must not be released or published. The old rules are described in [auto-adjust.md](auto-adjust.md).

**Verdict:**

- **Yes, worth it.** A tiny network got clearly closer to professional edits than our rules,
  for photos of photographers it had never seen.
- **It can be so small that it is part of the app:** about 3,600 numbers. No download, no
  graphics card, no waiting.
- **"Perfect" for everybody does not exist.** Five experts differ from each other about as much as
  our rules differ from them. Perfect means *your* taste, so Auto should learn it.
- **The license is the main obstacle.** The photos are for research only, see
  [section 6](#6-the-license).

## 1. The data

The [MIT-Adobe FiveK dataset](https://data.csail.mit.edu/graphics/fivek/) has 5,000 RAW photos, each
edited by five experts (A to E) in Lightroom.

| Part | Size | Use |
|---|---|---|
| RAW photos (DNG) | 49 GB, in the archive | Input |
| Lightroom catalog | 1.8 GB, in the archive | All slider values of the experts |
| Finished pictures, 150 pixels wide | about 0.6 GB, separate | **What we train with** |
| Finished pictures, full size | roughly 1 TB, separate | Not needed, and too large |

- **The slider values cannot be copied.** They are for Lightroom of 2010, with sliders such as "Fill
  light" and "Recovery", and another rendering. We need *our* slider values that lead to the
  same picture.
- **The experts hardly cropped, and used no vignette and no clarity.** The data cannot teach those.
- The catalog has no usable values for Lightroom's own Auto, so I could not compare with it.

## 2. The pilot

I used the first 1,182 usable photos of the archive. I rebuilt the light and color tools of our shader
in Python, so that a network can learn *through* them: it sees how the picture changes, not just
whether a slider value is right. Each photo was judged by a network that had not seen any
photo of its group, which mostly means the same photographer.

*Distance* is the average difference in lightness plus that in chroma, place by place. Lower is better.
The photos differ from those in the old concept, so the numbers cannot be compared with it.

| | Distance to the experts |
|---|---|
| Unedited | 16.7 |
| Our rules today | 14.9 |
| **Tiny network, one answer for all experts** | **12.8** |
| Tiny network that knows which expert to imitate | 12.1 |
| One expert compared with another | 14.2 |
| The best slider values for each photo, found by trying (B, C and E) | about 4 |

Compared with our rules, the network is closer for 69% of the photos, and more than 1 further away
for 16%. Bad failures are rarer: the worst 5% of photos start at 19.8 instead of 27.5.

### Wrong exposures

Here, the network also saw simulated wrong exposures while learning.

| Photo | Unedited | Our rules | Network |
|---|---|---|---|
| 2.5 stops too dark | 38.8 | 16.9 | **13.5** |
| 1.5 stops too dark | 26.2 | 16.7 | **13.1** |
| As it was taken | 16.7 | 14.9 | **13.3** |
| 1.5 stops too bright | 33.2 | 16.8 | **14.3** |

Without such examples, it was worse than our rules for the photos that were too dark by 2.5 stops, or
too bright. So they are a must, although they cost 0.5 for normal photos.

### What I learned

- **Our sliders are good enough.** They can get very close to every expert. Only the choice of
  the values is missing.
- **Brightness can partly be predicted after all.** But 6.5 steps of lightness are still wrong on average.
  The experts differ by 7.6 from each other, so much of that is taste.
- **More photos help little:** 13.8 with 94 photos, 13.0 with 236, 12.9 with 472 and 12.8 with 945.
- **White balance hardly matters:** 12.9 without it instead of 12.8. Leave it to the camera.
- **Knowing what is in the photo did not help yet.** With the features of a large image network (DINOv2,
  small), it was 13.1 instead of 12.8. That may change with all photos.
- **A few own photos teach it a new taste.** For an expert it had not seen: 13.2 at first, 12.4 after 20 of
  their photos and 12.1 after 50. Five are too few: 13.5.

### The weak spot

**The network is too careful.** In the pictures, its results look safe, but flatter than those of the
experts. If one expert wants a photo bright and another one dark, the middle has the smallest
distance, and is nobody's favorite. A small distance alone is therefore the wrong goal.

### Limits of the pilot

- The tools were simplified: without the surroundings that highlights and shadows look at, and without
  the match with the JPEG of the camera.
- Our rules were tuned on other photos. The network learned from this kind of photo, which is an advantage.
- The cameras are from 2010 and before. The variants were compared on the same photos, and differences of
  0.2 mean nothing.

## 3. What I propose

**Auto = a tiny network that sets our normal sliders, in the taste of the user.**

1. **Measure:** the 64 × 48 pixels in linear light that Auto already gets from the GPU. From them, 25 numbers:
   how the brightness is spread, and the colors.
2. **Predict:** two layers in plain Rust, without ONNX. The result is exposure, brightness, contrast,
   highlights, shadows, whites, blacks, vibrance and saturation.
3. **Protect:** the rules that proved useful stay as limits. Night stays dark, vivid colors are
   not lost, gray photos get no color.
4. **Adapt:** nine small corrections, one per slider, for the taste of the user.

Everything stays visible and can be changed. Undo, crop and the MCP tool work as before.

### Against flat results

- **Learn one style at a time,** not the average of five.
- **Also judge the whole picture:** black, white, contrast and color must be as strong as in the finished
  photos, on average.
- **Decide by eye.** In a blind test, you see today's Auto and the new one side by side, and choose.

### Your own taste

- The app compares what Auto suggested with what you finally set, and learns from it. Only
  on your computer, and only if you switch it on.
- It starts after about 20 edited photos, and is at full strength after 50.
- Photos with a strong look, such as black and white, do not count.
- The settings have a button to forget it all.

## 4. Steps

| Step | Result | Continue only if |
|---|---|---|
| **1. Measure for real** | A test in the app writes the 64 × 48 pixels of all photos, so that training sees what the app sees | The Python tools match the shader, as the existing test for Auto does |
| **2. Train** | All photos, wrong exposures, one style at a time. A tenth of the photographers is kept aside until the end | At least 1.5 closer than the rules, and not worse for any wrong exposure |
| **3. Your photos** | The 178 photos of the old concept, as a second test | Closer than the rules there as well |
| **4. Blind test** | About 60 pairs, from your photos | You prefer the new one in at least 60% |
| **5. Build it in** | Replaces the rules in `auto.rs`, with tests and help | |
| **6. Learn your taste** | The corrections from section 3 | Closer for your later photos than without |

Steps 1 to 4 change nothing for users. If step 3 or 4 fails, we keep the rules.

## 5. What I would not do

- **A network that changes the pixels itself.** It could get closer, but there would be no sliders to go on from.
- **A large network.** It needs a download, and was not better here. Worth another try only for faces
  against the light, where the tiny one is blind: it does not know *where* something is.
- **White balance, crop, vignette and clarity.** The data does not teach them, or they gain nothing. The
  vignette stays as it is today.

## 6. The license

Both licenses of the dataset allow use "solely for your own research purposes", and nothing directed toward
"commercial advantage". Raw Power is free, but the AGPL lets others use it commercially. Whether that
covers a network *trained* on the photos is legally not settled. I am not a lawyer.

| Way | Risk | Quality |
|---|---|---|
| **A. Design and test with FiveK, train the shipped one on your own photos** | Lowest | Probably good: in the pilot, 94 to 236 photos were nearly enough. But those had five versions each, and yours come from one camera and seven occasions |
| B. Ask Adobe and MIT for permission | None, if they agree | Best |
| C. Ship what was trained on FiveK | Unclear | Best |

**I recommend A, and to ask for B at the same time.** The photos themselves, and
pictures made from them, never belong into this repository.

## 7. Related work

- [Bychkovsky et al., 2011](https://people.csail.mit.edu/vladb/photoadjust/db_imageadjust.pdf): the dataset.
- [Exposure, 2017](https://arxiv.org/pdf/1709.09602): edits with understandable tools, decided on 64 × 64 pixels.
- [Neural Photo-Finishing, 2022](https://light.princeton.edu/publication/neural-photo-finishing/): learning through
  the tools of a RAW editor.
- [PieNet, 2020](https://www.ecva.net/papers/eccv_2020/papers_ECCV/html/7579_ECCV_2020_paper.php) and
  [StarEnhancer, 2021](https://arxiv.org/abs/2107.12898): adapting to the taste of a user.

## 8. The prototype: five styles

The idea: instead of averaging five tastes, show them. "Auto" opens a menu with Natural, Bright, Vivid,
Soft and Moody. Pointing at one shows it in the photo, and a click uses it.

### How good is it?

The app itself developed 585 photos of 24 groups, mostly photographers, that no training had seen. The
old rules ran in Python on the same photos, so the second column has the numbers from Python
for a fair comparison.

| | App | Python |
|---|---|---|
| Unedited | | 17.7 |
| Old rules | | 14.6 |
| Only "Natural", compared with all experts | 12.8 | 13.4 |
| **The best of the five styles** | **8.8** | **9.6** |
| The most similar other expert | 8.8 | |

So **one of the five is usually about as close to what an expert did as the most similar colleague**. This
assumes that the user picks the best one, which is what the preview is for.

On photos 2.5 stops too dark, the best style got 10.2, and the old rules 18.1. Made 1.5 stops too
bright, it was 10.9 and 16.1. An earlier training, with almost the same result for normal photos, was used for these.

### How it works

- **The network** has 43,000 numbers (84 KB) and is part of the app. It sees the 64 × 48 pixels as they
  are on the screen, and returns nine slider values for each style. It is plain Rust in `auto.rs`.
- **Each style learned from one expert,** and also so that the five together cover what the experts did.
  The second part made the best of five better, from 10.1 to 9.2. The styles became more different
  than the experts are: "Bright" was the brightest in 744 of 745 photos.
- **The names** describe what the styles do on average, measured on these photos.
- **Other cameras:** the app copies the curve of the camera's JPEG. So the network practiced with many curves,
  as far as those of the Sony.
- **Less color** is limited to -25. Otherwise, some yellow flowers became pale.

### What is different from the concept

- No corner vignette any more: the experts did not use it.
- The protection of the night from the old rules is gone. Not tested separately.
- A larger network, more training and white balance hardly helped.

### Found on the way

The app ignored the black level of each row in DNG files. Photos of older Canon cameras that Adobe had
converted, 2,685 of the 5,000, looked hazy and much too bright. That is fixed in `raw.rs`. Already edited
photos of this kind will look darker now.

### Still open

1. **The license,** before anything is released.
2. **Your eye:** the numbers compare with five art students from 2011, not with you. On 15 photos of the Sony, I only
   checked that the brightness makes sense.
3. **Learning your taste** from the styles you choose, such as which one comes first.
