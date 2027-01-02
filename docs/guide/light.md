# Light

Bright or dark, soft or full of contrast: these tools are in the tab "Light".

- [Auto adjust](#let-the-app-start) finds a starting point.
- [Tone](#tone) has the sliders you need most often.
- [Tone mapping](#tone-mapping) brings a bright sky and a dark ground together.
- [Tone curve](#tone-curve) gives you full control.

Work from top to bottom: first the exposure, then the rest.

## The look of RAW photos { #raw-look }

RAW photos start with a natural look: clear contrast, deep shadows and
[slightly sharpened](detail.md#sharpen) edges. The colors are those of your camera. Almost every RAW
file contains a JPEG made by the camera. The app compares the photo with this JPEG, and matches its
colors. You still edit the full RAW data.

- The contrast is the same for all photos, so those of a series fit together. Only if the camera has
  made its JPEG much brighter, the app does the same.
- The photo can look darker than on the screen of the camera. Cameras often brighten their JPEGs.
- If the camera was set to black and white, the photo keeps its colors. To remove them, use
  [black and white](color.md#black-and-white).

## Let the app start

Click "Auto" above the photo, or press ++a++. A small menu with five styles opens. Point at
one to see it in the photo, and click the one you like best. The app sets the sliders of the
tools "Tone" and "Vibrance & saturation" for you. This is only a starting point: change
whatever you like afterwards.

| Style | Look |
|---|---|
| **Natural** | Balanced, close to the original |
| **Bright** | Light and friendly |
| **Vivid** | Strong colors, deep black |
| **Soft** | Light, with calm colors |
| **Moody** | Dark and dramatic |

With the keyboard, press ++a++, choose with ++arrow-up++ and ++arrow-down++, and press ++enter++.
++esc++ closes the menu, and nothing changes.

<figure class="rp-compare" markdown>
![Dark mountains with mist between the trees](../images/edit/auto-before.webp){ width="800" height="533" loading="lazy" }
![The same mountains, clearly brighter](../images/edit/auto-after.webp){ width="800" height="533" loading="lazy" }
<figcaption>Left: original. Right: after a click on “Auto”.</figcaption>
</figure>

- Each style looks at the photo first, so the sliders are different for every photo. Photos that
  are too dark or too bright are corrected in all styles.
- The styles come from a tiny neural network. It has learned from photos that five experts
  have edited. It is part of the app, and works without the internet.
- It replaces what you have set with these sliders. All others stay as they are, such as
  the white balance, the crop and the layers. ++ctrl+z++ takes it back in one step.
- It only looks at the cropped part of the photo, so crop first if you want to.

!!! note

    The app does not know what is in the photo. A person in front of a bright window can
    stay too dark, for example. Then drag "Shadows" or "Exposure" to the right.

## Tone

You find it in the tab "Light". All sliders range from -100 to 100, except for the
exposure.

### Exposure

Makes everything brighter or darker, by up to 5 stops (EV). One stop is twice or half as much light.

<figure class="rp-compare" markdown>
![A river under dark trees](../images/edit/exposure-before.webp){ width="800" height="533" loading="lazy" }
![The same river, much brighter](../images/edit/exposure-after.webp){ width="800" height="533" loading="lazy" }
<figcaption>Left: original. Right: Exposure +1.</figcaption>
</figure>

### Brightness and contrast

**Brightness** changes the midtones, while black and white stay as they are. **Contrast** makes
bright areas brighter and dark ones darker, or the opposite.

<figure class="rp-compare" markdown>
![Rocks in a hazy, gray sea](../images/edit/contrast-before.webp){ width="800" height="533" loading="lazy" }
![The same rocks, standing out clearly](../images/edit/contrast-after.webp){ width="800" height="533" loading="lazy" }
<figcaption>Left: original. Right: Contrast +60.</figcaption>
</figure>

### Highlights

Changes the bright areas only, such as the sky. Details stay clear, for example in clouds.
When you drag it to the left, texture in white areas becomes visible, and pure white becomes a
very light gray.

<figure class="rp-compare" markdown>
![Palms under bright white clouds](../images/edit/highlights-before.webp){ width="800" height="533" loading="lazy" }
![The same palms, with more structure in the clouds](../images/edit/highlights-after.webp){ width="800" height="533" loading="lazy" }
<figcaption>Left: original. Right: Highlights -100. The clouds get darker, and the palms stay as they are.</figcaption>
</figure>

### Shadows

Changes the dark areas only. When you drag it to the right, they look as if there had been more
light: up to 2 stops, also in the darkest places. If these become too bright or noisy, drag "Blacks"
to the left.

<figure class="rp-compare" markdown>
![A dark beach bar with the bright sea behind it](../images/edit/shadows-before.webp){ width="800" height="533" loading="lazy" }
![The same bar, with a clearly visible roof and chairs](../images/edit/shadows-after.webp){ width="800" height="533" loading="lazy" }
<figcaption>Left: original. Right: Shadows +80. The sea does not get brighter.</figcaption>
</figure>

### Whites and blacks

Change the very ends: the brightest and the darkest areas.

<figure class="rp-compare" markdown>
![A gray mountain in the clouds](../images/edit/whites-blacks-before.webp){ width="800" height="533" loading="lazy" }
![The same mountain, with bright clouds and dark rock](../images/edit/whites-blacks-after.webp){ width="800" height="533" loading="lazy" }
<figcaption>Left: original. Right: Whites +50, Blacks -60.</figcaption>
</figure>

## Tone mapping

Makes very bright and very dark areas visible at the same time. It is meant for
[photos merged from several exposures](merge.md), but works with every photo. You find it in the
tab "Light".

<figure class="rp-compare" markdown>
![Black leaves in front of the sun](../images/edit/tone-mapping-before.webp){ width="800" height="533" loading="lazy" }
![The same leaves in red, and the sun is still bright](../images/edit/tone-mapping-after.webp){ width="800" height="533" loading="lazy" }
<figcaption>Left: original. Right: Tone mapping with a strength of 100.</figcaption>
</figure>

Strength
:   How far bright and dark areas are brought together. The middle tones stay. The contrast of small
    details stays as well, so the photo does not look flat. New HDR photos start with 75.

Details
:   Makes structures clearer or softer. Only works together with "Strength".

A single photo has little hidden light in its bright areas. There, the tool mostly brightens the
shadows.

## Tone curve

Changes any range of tones exactly as you want. You find it in the tab "Light".

![The tool Tone curve](../images/tone-curve.webp){ .rp-shot .rp-side width="310" }

1.  Expand "Tone curve". The graph has the tones of the photo from left (black) to
    right (white), and how bright they become from bottom to top.
2.  Click the graph to add a point, and drag it: up makes these tones brighter, down
    makes them darker. Hold ++shift++ for fine control.
3.  Double-click a point to remove it.

The gray area behind the curve is a histogram. It shows how much of the photo has these tones
before the curve changes them, so it stays in place while you drag. For red, green or blue, it
shows only that color.

The numbers below the graph show the brightness of these tones before and after, from
0 to 100. You can also drag the points at the two ends. Double-clicking one of them
moves it back to its corner.

The dots above the graph choose what the curve is for: all colors together, or only
red, green or blue. The curve for all colors keeps their hue. The others tint the
photo. For blue shadows and yellow highlights,
[color grading](color.md#color-grading) is easier.

<figure class="rp-compare" markdown>
![Palms with deep black shadows](../images/edit/highlights-before.webp){ width="800" height="533" loading="lazy" }
![The same palms, pale like an old print](../images/edit/curve-faded.webp){ width="800" height="533" loading="lazy" }
<figcaption>Left: original. Right: a faded look, with the curve shown here.</figcaption>
</figure>

### Set black and white

The two ends of the curve work like the levels in other apps. Drag the left end to the right, and
all tones before it become black. Drag the right end to the left, and all tones after it
become white. The buttons below the graph do this for you:

Auto levels
:   Moves the ends to where the tones of the photo begin and end. This gives a dull photo its full
    contrast. Ends that you have moved up or down stay at that height.

Pick black, Pick white
:   Click a place in the photo that should be plain black or white. Hold ++shift++ while clicking
    to try several places. ++esc++ stops it.

Points of the curve that are beyond a new end are removed.

The buttons change the curve that is chosen above the graph. For an old scan with a color
cast, choose red, green and blue one after the other, and click "Auto levels" for each.

!!! tip "Three common curves"

    - **More contrast:** pull a point in the dark tones down a bit, and one in the
      bright tones up. The curve looks like an S.
    - **Faded look:** drag the left end up, so that black becomes gray.
    - **Tinted black and white:** turn on [black and white](color.md#black-and-white), and bend
      the curve for red or blue. A quicker way is [color grading](color.md#color-grading).

The curve is applied after all other tools, except for a [LUT](effects.md#luts) and
[grain](effects.md#grain).
