# Concept: Retouching skin

> **Status:** all four steps were implemented in January 2027, see [What was built](#7-what-was-built).
> For step 3, see [Natural smoothness](#8-natural-smoothness), for step 4, [Find blemishes](#9-find-blemishes),
> and then [Eyes and dark circles](#10-eyes-and-dark-circles)
> and [Wrinkles](#11-wrinkles) as well. [Improvements](#12-improvements) replaces parts of 8 and 11.

**Verdict: yes, most of it, and with small networks.** Finding faces and skin takes about 22 MB of
downloads and well under a second. Much of the rest exists already: layers, "Texture", the color
editor and healing.

**My recommendation:** start with a mask "Skin" and sliders for even color. That covers what you
described, smoothing and tone, with the least new code. Then even out blotches, then find blemishes.
Leave out stray hairs.

## 1. What Capture One does

| Tool | Since | What it does |
|---|---|---|
| **Skin tone** in the color editor | about version 9 | Pick a skin color. Three sliders "Uniformity" pull hue, saturation and lightness of similar colors towards it |
| **Masks for people** | 16.5 | One click selects a person, or only face skin, body skin, hair, lips, brows or eyes. Clothes since 16.7 |
| **Retouch Faces** | 16.6, May 2025 | Finds faces by itself, and has sliders for each, see below |
| **Skin Tone Retouching** | 16.9, October 2026 | Chooses a target color itself and evens out red noses or hands. For all skin, the face or the body, with temperature, tint, saturation and lightness |
| **Body Skin Retouching** | 16.9 | "Even Skin" also for the body |
| **Stray hairs** | 16.9 | Removes loose hairs, with a brush to protect some |

**The sliders of Retouch Faces:**

- **Impact:** the strength of everything
- **Blemishes:** low values only remove large spots, high ones also small ones
- **Even Skin:** evens out small differences in brightness, not in color. "Texture" sets how much of the pores stays
- **Dark Circles:** brightens the area below the eyes
- **Contouring:** makes the shadows that shape a face stronger

**Its limits:**

- Faces need at least 200 pixels, and there can be up to 32 in a photo
- Body skin needs a visible face
- Copied edits follow the order of the faces, not the person, so they can end up on the wrong one
- A reviewer found that "Blemishes" above 40 to 50 also touches moles

## 2. What Raw Power has

| Needed for | We have | Missing |
|---|---|---|
| Finding skin | Networks, downloads and masks (`smart.rs`, `network.rs`) | Networks for faces and skin |
| Changing only skin | Layers, with a brush to correct the mask | Nothing |
| Smooth skin | "Texture" to the left | Evening out blotches without losing pores |
| Even color | Color editor, per layer | Pulling colors together. It only shifts them |
| Blemishes | Healing, with "Strength" per spot | Finding them. "Find dust" ignores colored spots on purpose |
| Dark circles, contours | Brightness in layers | Masks for these places |

## 3. What I tried

![Original, first mask, improved mask](skin-retouch.jpg)

*Red is face, blue is body. Top: original, network alone, and without eyes, brows and lips. Bottom:
original, network on the whole photo, and on a part around each face.*

| Network | Task | Size | License |
|---|---|---|---|
| **YuNet** | Finds faces | 0.2 MB | MIT |
| **MediaPipe multiclass** | Face skin, body skin, hair, clothes | 16.5 MB | Apache 2.0 |
| **MediaPipe face landmarks** | Places of eyes, brows, lips and more | 4.9 MB | Apache 2.0 |

I ran them on six free photos from Wikimedia Commons, one of them a painting, and judged by eye:

- **Faces:** found in all five pictures that show one, and 12 in the group. YuNet misses very large
  faces at full size, so it has to look at smaller copies too.
- **Group:** on the whole photo, several faces were missed or only half found. With a part of the photo
  around each face, nearly all were good.
- **Close-ups:** if the face fills the photo, the mask gets holes. An empty border around the photo helped
  a lot, but small gaps remained.
- **Eyes, brows and lips** count as skin for the network. The landmarks cut them out well. Tilted heads
  must be turned upright first.
- **Body skin is the weak point.** In an old black and white photo, parts of the arms and legs were missing.
- **Time:** about 0.1 s to find the faces, and 0.2 s per face for the masks, on the *processor*.

**Dark skin:** Google's own numbers are lower for the darkest skin: 68% overlap with the true mask,
compared with 77% on average. This needs its own tests, and the brush to correct masks matters.

**Not an option:**

- **EfficientSAM3,** which we use for the sky. Asked for "skin", it selected whole people with hair and
  clothes, and nobody in the group.
- **BiSeNet and similar networks for faces.** They have finer parts, but were trained with CelebAMask-HQ,
  which does not allow commercial use.

**Not tested:** separating people who touch, the edges after our guided filter, the networks in the app, and all effects in section 4.

## 4. Proposal

### Step 1: The mask "Skin"

- **"Skin auto-detection"** in the menu of "+ Add layer", next to "Subject" and "Sky".
- It makes normal layers with skin, without eyes, brows and lips. "Texture", color and light then work on
  skin at once.
- **In the layer:** check marks for "Face" and "Body".

**Each person gets a layer of their own,** and so their own settings:

- **One person in the photo:** the layer appears at once, without a question.
- **Several people:** the found faces get a frame. Click one, or **drag a rectangle** around a face or a
  whole person. This adds the layer "Skin 1", the next one "Skin 2", and so on. Layers can be renamed.
- **"Everyone"** makes one layer for all, for groups where all need the same.
- **The rectangle decides what counts:** around a face, only the face; around a person, also arms and legs.
  It also works if no face was found, for example for hands or someone seen from behind.
- **The rectangle alone is not enough** if people touch or overlap, as it then contains skin of both. Skin
  next to another found face belongs to that face. For bodies, SAM 2.1 can find the person in the rectangle,
  and only the skin inside that counts. We already use it for "Object", but it is another 92 MB, so only if
  it is needed.
- **Limit:** a photo can have 15 layers. For larger groups, use "Everyone" and single layers for a few.

Dragging a rectangle works as with "Object" today, so there is little new to learn.

### Step 2: Even color

- **"Even out"** in the color editor: three sliders for hue, saturation and lightness, which pull the chosen
  colors towards the picked one. Also useful for skies, walls and grass.
- A layer for skin starts with its typical color already picked, so that one slider is enough.
- It is a small change in the shader. Each color edit needs four more numbers.
- **Lightness stays at 0 by default,** as it flattens the shape of a face.

### Step 3: Even skin

A slider **"Even out"** next to "Texture". It reduces shapes between pores and the form of the
face, such as blotches and small shadows. Pores stay, and "Texture" controls them.

The app already measures both sizes, for texture and for clarity. But these depend on the photo and not
on the face. A close-up needs larger ones than a full body, so this step needs a prototype first.

### Step 4: Blemishes

- **"Find blemishes"** in "Retouch", only on the skin of faces. It looks for small spots that are redder or
  darker.
- It searches all faces, or only those in a rectangle, so one person can be left out.
- It makes **normal spots,** like "Find dust". Each can be deleted or weakened, which is better than one
  slider that also takes away moles.
- Dark, sharp spots are probably moles. They are left alone, unless the user wants them.

### Later, or not at all

| | Recommendation |
|---|---|
| **Dark circles** | Later. The landmarks show the place, so it can be a layer that is a bit brighter |
| **Contouring** | Later, if wanted. It changes how a person looks, and is easy to overdo |
| **Hair, lips, eyes as masks** | Later. Mostly free, as the networks find them anyway |
| **Stray hairs** | No. It needs a network of its own, and I know of none that fits |
| **Copying to other photos** | Later. Layers are not copied today, and the skin has to be found again in each photo |

## 5. Effort and risk

| Step | Effort | Risk |
|---|---|---|
| 1. Mask "Skin", per person | Medium | Low for faces, medium for bodies and for people who touch |
| 2. Even color | Small | Low |
| 3. Even skin | Medium | Medium: can look like plastic |
| 4. Blemishes | Medium | Medium: moles and freckles |

Steps 2 and 3 change `develop.wgsl`, so all GPU tests have to run once at the end of each.

## 6. Decisions for you

1. **Start with steps 1 and 2?** I recommend yes. They are useful alone, and the others build on them.
2. **Normal layers instead of a separate tool with hidden masks,** as in Capture One? I recommend layers:
   the mask can be seen and corrected, and nothing new has to be learned.
3. **One layer per person,** chosen with a click or a rectangle? This was your idea, and I recommend it. Nothing
   is linked to the order of the faces, which is a weakness of Capture One.
4. **Can you give me some portraits for tests?** Best are RAW photos with different skin tones, a
   close-up, a full body, and a group where people touch. None of our sample photos shows a person. They stay on this computer.

## 7. What was built

The proposal for steps 1 and 2, with these differences:

- **People are separated without SAM 2.1.** Skin belongs to the closest face, where the distance below a
  face counts less. In a test with people who hug or overlap, SAM was cleaner for those who stand free, but
  lost whole legs or included the jacket of the other person. A rectangle limits what belongs to somebody.
- **Three views per person:** head, upper body and whole body. With only the first two, arms and legs were
  missing. Now body skin is no longer the weak point.
- **Face and body are two strokes** of the brush, which can be hidden. So "Face" and "Body" can be turned on
  and off later, without the network.
- **"Pick skin"** is a button, instead of a color edit in each new layer. It takes the median of the skin. The
  color of a single place was wrong when it was a red cheek.
- **The layers** are called "Skin", "Skin 2" and so on.
- **Time:** about 7 s for a RAW photo with 24 MP, and 2 to 5 s more in a group, with a debug build.

**Tested** with three RAW portraits, a group of 12, and sport. **Known limits:** a beard counts as skin, and
thin parts of other people inside the rectangle are included. Not tested enough: very dark skin.

The code is in `people.rs` (faces and skin), `smart.rs` (masks) and `color_editor.rs`.

## 8. Natural smoothness

**Verdict: it works, and looks natural.** It started as a script outside the app, tried in January 2027
with two close-ups of adults with dark skin, and was then built as the tool "Smooth skin".

**How it works:** it splits the skin into sizes, measured by the size of the *face*. Shapes between pores and
the form of the face become weaker, but only if they are weak already. Strong ones are wrinkles and folds,
and stay. Blotches of color are evened out in the same way. Only skin is averaged, so hair and eyes
leave no seams.

What is left, in the two photos:

| | Pores | Blotches | Folds |
|---|---|---|---|
| **Smoothness 60** | 88%, 87% | 65%, 79% | 102%, 99% |
| **Smoothness 100** | 68%, 66% | 41%, 66% | 103%, 99% |
| "Texture" at -100, as it is today | 58%, 45% | 99%, 99% | 99%, 99% |
| Simple blur | 20%, 20% | 74%, 82% | 90%, 83% |

So "Texture" is no replacement: it removes pores, and leaves the blotches.

**In the app:** the tool "Smooth skin" in the tab "Detail". It is simpler than planned:

- **The shader does it alone.** It takes the averages from the smaller copies of the photo, at 12 places
  for each of 4 sizes, and only counts what the mask covers. So it needs no more memory, nothing is computed
  in the background, and it follows the brush at once.
- **"Face size"** is a slider, which the app sets when it makes the layer. It can be corrected, and also works
  for masks that were painted.
- **Layers that overlap** share the effect, so that nothing is smoothed twice.

**Tested in the app** with two RAW portraits of an adult with light skin, pimples and redness. At 60, the skin
is clearly calmer, and at 100, most redness is gone. Large pimples become weaker, but stay: that is step 4.

**Not tested enough:** beards, and small faces in groups.

## 9. Find blemishes

**Verdict: it finds the clear ones, and leaves moles alone.** It is a section of its own in "Retouch".

**How it finds them:** blood absorbs green light, but hardly any red light. So a pimple has less green than
the skin around it, and a mole has less of both. The app compares each place with its surroundings,
in 5 sizes measured by the face. What counts as strong depends on the usual structure of this skin.
Eyes, brows, lips and nostrils are left out, as are lines and bright places. No new network is needed.

**How it removes them:** with normal healing spots. Skin is only copied from skin that is even, so no
fold, shine or other pimple is copied. If there is no such place nearby, the blemish stays. An
early version without this rule copied a fold next to the nose.

**Tested:**

- **Two RAW portraits** of an adult with light skin and many pimples: 13 and 15 spots at normal sensitivity. Most of the clear
  pimples are gone, and the skin still looks natural.
- **Two portraits of adults with dark skin,** only with the script before it: nothing was found where nothing was.
- **Time:** about 3.5 s per search, with a debug build.

**Known limits:** only faces of at least 160 pixels, no body skin, and no light bumps. Pimples in very red
skin may stay. **Not tested enough:** pimples in dark skin, freckles, and beards.

## 10. Eyes and dark circles

**Verdict: it works for faces that look roughly towards the camera.** "Eyes auto-detection" makes up to
three normal layers, with values that are already set. "Opacity" is the strength, and starts at 50, so it goes
both ways. There is no new tool, no new network, and the shader is the same as before.

| Layer | Where | What |
|---|---|---|
| **Irises** | The circle from the landmarks, inside the open eye | Exposure, saturation, clarity |
| **Eye whites** | The rest of the open eye, if it is not as red as skin | Exposure, less saturation |
| **Dark circles** | Between the lower lid and the cheek, where it is darker than the cheek | Exposure, as much as is missing, and a bit of color |

**Good to know:**

- **The dark circles are measured.** The mask is strongest where the skin is darkest. So it gets even, and
  not just brighter.
- **Glasses** are left out by their color, as they are not as red as skin. Red or brown frames may fail.
- **Heads that are turned far** are refused, as the landmarks were wrong in a test. A second look with a
  better view did not help.

**Tested** with two RAW portraits of one adult with glasses, of which one was refused, and two JPEG portraits of
adults with dark skin. Each took 5 to 7 s with a debug build, most of it for finding faces. **Not tested
enough:** groups, makeup, and very light eyes.

**Not planned:** making people look really older or younger. This needs a generative network.

## 11. Wrinkles

**Verdict: gentle, and it looks natural.** "Soften wrinkles" is a slider in "Smooth skin", at work only in the
shader.

**How it works:** a wrinkle is a dark line. Across it, both sides are brighter, but along it, nothing
changes. The shader looks for this in 6 directions and 3 sizes, measured by the face, and brightens the line
by a part of its depth. So some things do not change:

- **Moles and pores,** which are dark in all directions
- **Edges and shine,** which are not darker than both sides
- **Hair, nostrils and glasses,** which are much darker than skin or have another color

**Only the face:** the layer knows which part of its mask is the face, and the shader gets an ellipse around it.
Painted masks have no such part, so there it works everywhere.

**Tested:** in an artificial photo, 63% of a wrinkle is left at 50, and 27% at 100. In a RAW portrait with light
skin, the lines beside the mouth, below the eyes and on the forehead get softer. In a JPEG portrait with dark
skin, the effect is weaker, but without flaws.

**Known limits:** single strands of hair get a little brighter. Very deep folds change less.

## 12. Improvements

After a test with nine RAW portraits, these parts were changed:

- **A layer for skin is needed.** Without one, the tool has no sliders, but buttons to find skin or to select
  the layer. In other layers, it has both, as masks can also be painted.
- **"Face size" is no slider anymore.** It is still measured when the layer is made. As a slider, nobody could
  know the right value. "Reset" also deleted it, and copied edits took it to other photos.
- **Wrinkles** hardly changed before, as only the dark middle of a line got brighter. But a wrinkle is a dark
  line *between two bright ones*. Now both are evened out, in 4 sizes and 8 directions, with their color. Deep
  shapes of the larger sizes stay, as without this rule the nose became flat.
- **"Reduce redness"** is new. Blood absorbs green and some blue light, but hardly any red. So each pixel gets
  more green, until there is as much as in the skin around it. That is measured at 32 places, up to
  most of a face away. Those that are less red count more, as a whole chin or cheek can be red. Gray and dark
  places count less, or a beard would make the skin green.
- **Smoothness is gentler.** At 100, 90% of the pores stay instead of about 70%, and some of each blotch. In an
  artificial photo, 69% of the blotches are left at 100.

**Known limits:** a beard still gets a bit softer. Painted masks have no face size, so a quarter of the long edge
is used. **Not tested enough:** redness in dark skin, and in groups with very different skin.

## 13. Dark circles as skin

The layer for dark circles was hard to use: its strength was hidden in "Opacity", and the tools for skin had
hardly any effect in it. This replaces parts of 10:

- **"Brighten dark circles"** is a slider in "Skin smoothing", only for this layer. At 100, the skin gets as bright
  as the cheek, by up to 0.8 stops. The opacity of the layer is now 100, as 50 also halved all other tools.
- **The mask has two parts in one:** up to 50% is how much skin it covers, and the rest is how dark that is. So
  the tools for skin work everywhere below the eyes.
- **Finer wrinkles** are softened there, in two more sizes. Elsewhere, these would be pores.

**Tested** with one RAW portrait. With "Soften wrinkles" at 100, about a third of the structure below an eye is gone.
**Known limits:** right at the inner corner of the eye, where the mask ends, about half of the darkness is left.
Layers made before this change stay as they were.

## Sources

The help of Capture One blocks automated access. Those facts come from search excerpts and press articles.

- Capture One: [16.9](https://support.captureone.com/hc/en-us/articles/39723944605725-Capture-One-16-9-release-notes),
  [16.6](https://support.captureone.com/hc/en-us/articles/26809869126557-Capture-One-16-6-0-Open-Beta-Release-Notes),
  [masks](https://support.captureone.com/hc/en-us/articles/14055231933853-AI-Masking),
  [skin tones](https://support.captureone.com/hc/en-us/articles/360002596077-Adjusting-skin-tones) and
  [Retouch Faces](https://support.captureone.com/hc/en-us/articles/30277789058461-Retouch-Faces-in-Capture-One-mobile)
  (excerpts)
- Press: [Camera Times](https://cameratimes.org/capture-one-16-9-portrait-retouching-color-tools-mobile-4-2/),
  [DPReview](https://www.dpreview.com/news/capture-one-adds-stray-hair-removal-and-more-precise-color-editing/),
  [Alex on RAW](https://alexonraw.com/capture-one-ai-retouching-all-what-you-need-to-know/)
- Even color: [notes from redlamp](https://github.com/pdcgomes/redlamp/blob/main/docs/research/notes/TON-29-colour-uniformity.md)
- Networks: [YuNet](https://huggingface.co/opencv/face_detection_yunet),
  [MediaPipe multiclass](https://storage.googleapis.com/mediapipe-assets/Model%20Card%20Multiclass%20Segmentation.pdf),
  [the files for ONNX](https://huggingface.co/CyberTimon/RapidRAW-Models),
  [CelebAMask-HQ](https://github.com/switchablenorms/CelebAMask-HQ). [The landmarks](https://storage.googleapis.com/mediapipe-assets/Model%20Card%20MediaPipe%20Face%20Mesh%20V2.pdf)
- Photos: [portrait](https://commons.wikimedia.org/wiki/File:Smiling_Woman_(Imagicity_852).jpg) by Graham Crumb,
  [CC BY-SA 3.0](https://creativecommons.org/licenses/by-sa/3.0/), with masks added, so the picture above
  has the same license; [group](https://commons.wikimedia.org/wiki/File:Day_3-_Group_Photo_(36743455735).jpg)
  by BLM Alaska, public domain
