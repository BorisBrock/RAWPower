# Concept: Perspective

> **Status:** steps 1 to 3 are done; the help is in `docs/guide/crop.md`. What turned out
> differently:
>
> - "Auto perspective" only corrects the horizontal direction for walls that were seen a little
>   from the side, up to 18°. Walls along a street just become upright.
> - Without buildings, it levels a long horizon.
> - Tried on 51 photos of a holiday and of everyday life, it changed 15: mostly rooms, facades,
>   signs and fences. One of these corrections, at a pond, was doubtful. In a development
>   build, searching takes about a second.
> - Exported files never have more pixels on the long edge than the photo.
> - Resetting the tool "Crop & straighten" also removes the perspective.

**Verdict: feasible, and a good fit.** Most of the work is in the crop tool, not in the picture
itself: the graphics card needs one more division per pixel.

**My recommendation:** put it into the crop view. Draw two lines along a building and it stands
upright. One button does the same by itself. Use the focal length, so that the building also
keeps its real proportions.

## 1. What is missing

| Part | Today |
|---|---|
| Tool "Perspective" in the tab "Shape" | A placeholder with two sliders that do nothing |
| Help | `crop.md` says that it does not work yet |
| Leveling by a line | Works, but only turns the photo |
| Crop frame | Knows how to stay inside of a *turned* photo, not of a *tilted* one |
| Shader | Gets three corners of the visible part, so it can move, scale and turn, but not tilt |
| Saved edits | Only the crop and its angle |
| Focal length | Read for the lens correction, but not kept |

## 2. What other apps offer

| App | How it is presented | Best idea |
|---|---|---|
| **Lightroom Classic** | "Upright" with Auto, Level, Vertical, Full, and Guided: from two drawn lines on, the photo follows at once. Sliders for vertical, horizontal, rotate, aspect, scale and offset. "Constrain Crop" hides the empty edges | Drawing lines with an immediate result |
| **Capture One** | Guides for vertical, horizontal or both, an Auto button, and sliders including skew and aspect | One slider "Amount" for the whole correction |
| **DxO ViewPoint, PhotoLab** | Force parallel, rectangle, 8 points. ViewPoint also repairs stretched people at the edges of wide-angle photos, and bends single areas | Stretched people |
| **darktable** | Finds lines and shows them in colors; wrong ones can be removed. Uses the focal length. Crops automatically. Its manual finds 80 to 90% more natural than 100% | Showing *which* lines were used, and the real focal length |

**Their weak spots:** many overlapping modes, sliders such as skew that only repair the side
effects of others, and automatic results that cannot be explained or corrected.

*Sources: the manual of darktable 5.8, a review of the new tool in Capture One 15.2, support
pages of DxO, and search summaries of the help of Adobe, which could not be opened directly.
I have not tried the apps for this.*

## 3. The best of all worlds

| Idea | From | Here |
|---|---|---|
| Draw lines, see the result at once | Lightroom | Yes, the main way |
| Automatic | All | Yes, and it leaves its lines behind as normal guides: move or delete a wrong one |
| Amount | Capture One | Yes, 0 to 100% |
| Real focal length | darktable | Yes, without asking the user |
| Never empty edges | Lightroom, darktable | Always. The frame already works like this |
| Stretched people at the edges | DxO | Later, as a step of its own |
| Rectangle, 8 points | DxO, darktable | No: four guides do the same |
| Skew, scale, offset | Lightroom, Capture One | No: the frame and the model below make them unnecessary |
| Bending single areas | DxO | No, that is retouching |

### Turning the camera instead of bending the photo

Falling lines appear because the camera was tilted. So the tool calculates what the camera would
have seen if it had been held straight: three angles, for **straighten**, **vertical** and
**horizontal**. This needs the focal length.

I tried the formulas on 500 random cases, with the camera turned by up to 30°:

- With the right focal length, two upright guides and a level one find all three angles exactly.
  A square becomes a square again.
- With a wrong one, upright guides alone still become exactly upright. Only the proportions
  suffer: by about 3% if the camera was tilted by 15° and the focal length is 40% off.
- With a wrong one *and* both directions, the result is visibly wrong. Then the focal length
  has to come from the guides, which works with two in each direction.

So: use the focal length of the photo. If there is none, get it from four guides, or else assume
28 mm and offer a slider "Aspect".

## 4. The interface

All in the crop view (++r++), as both decide what is left of the photo. "Perspective" in the tab
"Shape" shows the values, and opens the same view.

```
 Perspective
 [ Auto perspective ]  [ Draw guides ]
 Vertical     ────●────   +12.4°
 Horizontal   ──●──────     0.0°
 Amount       ───────●─    100 %
```

- **Draw guides (++g++):** drag along an edge that should be upright or level. Which one it is
  follows from its direction. From the second guide on, the photo changes when the mouse button
  is released. A magnifier shows the end of the line, as precision matters here.
- **One upright and one level guide** cannot fix a perspective, so they only turn the photo.
- **Changing a guide:** drag its ends; right-click or ++delete++ removes it. At most eight.
- **"Auto perspective" (++shift+g++):** if it is not sure, it says so and changes nothing.
- **Sliders** are for fine tuning, and for photos without straight edges.
- **Amount** is 100% at first, as lines that somebody has drawn should become exactly upright. It
  does not weaken the straightening.
- **A grid** appears while a slider or guide is dragged.
- **The frame** stays as large as possible, until the user has changed it.
- Compare, copy and paste treat it like the crop: they leave it alone.

## 5. How it works inside

- **Shader:** the three corners get a third number each, and the shader divides by it. That is
  exact for the whole photo, also for the strips of an export. The photo is still sampled only
  once, together with the lens correction, so nothing gets softer than necessary.
- **`Crop`** gets the two angles, the amount, the focal length and the guides. `to_photo` and
  `to_crop` do the rest: painting, navigator, export, histogram, color picker, masks
  and spots already go through them. Order: straighten, vertical, horizontal, crop.
- **Frame:** "inside of the photo" becomes "all four corners of the frame are inside of a shape
  with four corners". This replaces the formulas for turned photos.
- **Masks and spots** stay where they are in the photo. The brush and the circles of spots need
  the local scale, as it now differs from place to place.
- **Saved** as a new part of the edits. Old files stay valid. The guides are saved in places of
  the photo, so they can be changed later.
- **Auto:** a small copy of the photo with corrected distortion, find straight edges, group them by
  their vanishing point, and drop the outliers. Written in Rust, on a thread of its own, without
  a neural network or a new dependency. It always gives the same result for the same photo.

## 6. Risks

| Risk | Answer |
|---|---|
| Extreme angles enlarge a few pixels enormously | Limit both angles, 45° at first |
| Auto is wrong for stairs, trees or slanted roofs | Show the guides, prefer doing nothing. Test with real photos |
| Uncorrected distortion bends the lines | Guides follow the corrected photo, as everything else |
| The photo was cropped before by another app | The focal length is wrong: the slider "Aspect" helps |

## 7. Steps

1. **Core and sliders:** shader, frame, saving, export, vertical, horizontal and amount. The
   largest step, as it touches crop, masks and spots.
2. **Guides:** drawing, changing, magnifier, focal length from the guides, aspect. After this step,
   it already covers nearly everything people use such a tool for.
3. **Auto:** the only step with an uncertain result, so it comes after the guides, which show and
   repair what it does.
4. **Optional:** stretched people at the edges of wide-angle photos, and the same perspective for a
   whole series.

## 8. Decisions for you

1. Is the crop view the right place, or should it be a tool of its own?
   *I recommend the crop view.*
2. Should Amount start at 100%, or at a more natural 80 to 90%? *I recommend 100%.*
3. Steps 1 and 2 together, then a look at it, then Auto? *I recommend this.*
