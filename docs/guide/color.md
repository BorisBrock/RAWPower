# Color

You find all of them in the tab "Color". They are in the order in which they are most
useful: first correct the colors, then change single ones, and give the photo its look at the
end. Point at the name of a tool to see what it is for.

## Which tool should I use?

| Tool | What it changes | Typical use |
|---|---|---|
| [White balance](#white-balance) | All colors, to correct the light | Skin or snow looks blue |
| [Vibrance & saturation](#vibrance-and-saturation) | How strong all colors are | The photo looks pale |
| [Color mixer](#color-mixer) | One of eight basic colors | A deeper blue for the sky |
| [Color editor](#color-editor) | Exactly the colors you pick | Another color for a jacket |
| [Black & white](#black-and-white) | Removes all colors | Portraits, dramatic skies |
| [Color grading](#color-grading) | Tints dark, medium and bright areas | A warm evening mood, the look of a movie |

You rarely need all of them. For many photos, the first two are enough.

!!! question "Mixer, editor or grading?"

    - The **mixer** and the **editor** choose *by color*: only what is already blue
      changes. The mixer is quicker, the editor more precise.
    - **Color grading** chooses *by brightness*: everything that is dark gets the same tint,
      whatever its color was. It can also tint gray areas.

All of these tools also work in [layers](layers.md), to change only a part of the photo.

## White balance

Corrects the color of the light. Lamps are more yellow and shade is bluer than the
sun, but white things should look white.

**Use it to**

- correct photos that are too yellow (lamps) or too blue (shade, snow)
- remove a green or magenta tinge, for example from neon light
- make sunsets a little warmer

<figure class="rp-compare" markdown>
![A bay in cold, blue light](../images/edit/temperature-cold.webp){ width="800" height="533" loading="lazy" }
![The bay as it was photographed](../images/edit/temperature-before.webp){ width="800" height="533" loading="lazy" }
![The bay in warm, yellow light](../images/edit/temperature-warm.webp){ width="800" height="533" loading="lazy" }
<figcaption>Left: Temperature -45. Middle: original. Right: Temperature +45.</figcaption>
</figure>

The tracks of the sliders show which color each direction adds.

Temperature
:   Makes the photo warmer (right) or colder (left). For RAW photos, you also see the
    temperature of the light in Kelvin (K): about 2,900 K for a light bulb, and 5,500 K for the
    sun. The whole way from the middle to one end is the difference between a light bulb and
    daylight, so small steps are often enough.

Tint
:   Shifts it towards magenta (right) or green (left).

Pick a gray area
:   Sets both sliders for you. Click the button or press ++w++, and then click something in
    the photo that should be gray or white, such as a wall, a shirt or a road.

!!! tip "Which place is best?"

    - Choose something neither very dark nor completely white, as there is no color left there.
    - Hold ++shift++ to try several places in a row, and press ++esc++ when you are done.
    - If a slider jumps to its end, the place probably has a color of its own. Try another one.

Start with this tool, as it changes the colors that all others work with. Look at something
that should be gray or white, such as a wall, a shirt or a cloud.

## Vibrance & saturation { #vibrance-and-saturation }

Makes all colors of the photo stronger or paler.

**Use it to**

- give pale photos more color
- make landscapes and flowers stand out
- get calm, muted colors, by going to the left

<figure class="rp-compare" markdown>
![A forest and its reflection in a lake](../images/edit/vibrance-before.webp){ width="800" height="533" loading="lazy" }
![The same forest in fresher green](../images/edit/vibrance-after.webp){ width="800" height="533" loading="lazy" }
![The same forest in very strong green and yellow](../images/edit/saturation-after.webp){ width="800" height="533" loading="lazy" }
<figcaption>Left: original. Middle: Vibrance +70. Right: Saturation +70, which also makes colors stronger that already were.</figcaption>
</figure>

The tracks go from gray to strong colors.

Vibrance
:   Mostly affects pale colors. Strong ones hardly change, so this is
    the safer choice, also for people. To the right, skin gets only half of the effect.

Saturation
:   Changes all colors equally. At -100, no color is left. For black and white photos,
    the [tool for that](#black-and-white) gives you more control.

## Color mixer

Changes one of eight basic colors and leaves the others alone: red, orange, yellow, green,
aqua, blue, purple or magenta. It is the quick tool, as there is nothing to select first.

**Use it to**

- make a blue sky darker and stronger
- turn bright green grass into a calmer, more yellow green
- make red or orange skin a little paler or brighter
- make autumn leaves glow

<figure class="rp-compare" markdown>
![A rock in the sea under a pale blue sky](../images/edit/mixer-before.webp){ width="800" height="533" loading="lazy" }
![The same rock under a deep blue sky](../images/edit/mixer-after.webp){ width="800" height="533" loading="lazy" }
<figcaption>Left: original. Right: Blue with Saturation +35 and Lightness -50. The clouds and the rock hardly change.</figcaption>
</figure>

1.  Expand "Color mixer" and click a color, such as blue for the sky.
2.  Drag its sliders. Their tracks show what each direction does. If you change the
    hue, the other two show the new color.

A small dot marks the colors you have changed. Neighboring colors blend into each
other, so that there are no visible edges.

Hue
:   Shifts the color towards its neighbors, for example green towards yellow or
    aqua.

Saturation
:   Makes the color stronger or paler. At -100, it turns gray.

Lightness
:   Makes the color brighter or darker. Gray areas stay as they are.

!!! tip "Which color is it?"

    Skin is mostly orange, and grass is often between yellow and green. If a slider
    does too little, try the color next to it.

## Color editor

Changes exactly the colors you choose, up to 30 different ones per photo. For a quick change
of a whole color, the [color mixer](#color-mixer) is enough.

**Use it to**

- give a shirt, a car or a wall another color
- reduce red spots in a face without changing the lips
- [even out skin](#even-out-skin), or a sky or wall with uneven colors
- change only one of two similar colors, such as the sea but not the sky
- make everything paler *except* one color, with "Invert"

<figure class="rp-compare" markdown>
![An old pink car](../images/edit/car-orig.webp){ width="800" height="533" loading="lazy" }
![The same car in turquoise](../images/edit/car-teal.webp){ width="800" height="533" loading="lazy" }
<figcaption>Left: the car is pink in real life. Right: pink picked, Hue -165, Saturation +40, Lightness -8.</figcaption>
</figure>

1.  Set the white balance first, as it changes all colors.
2.  Click "Pick color" or press ++p++, and click a color in the photo. Hold ++shift++ to
    pick several ones.
3.  Drag the sliders for hue, saturation and lightness. If you change the hue, the tracks of
    the other two show the new color.
4.  If too much or too little changes, adjust the range on the wheel.

### Choose the range

The direction on the wheel is the hue. Colors are pale in the middle and strong at the
edge. Everything inside of the solid line changes completely. Up to the dashed line, the
effect fades out.

| To change | Do this |
|---|---|
| The hues | Drag the borders at the sides |
| The saturation | Drag the inner or outer border |
| The color, together with its range | Drag the bigger dot, or the area around it |
| Back to the usual range | Double-click the range |

Smoothness
:   How softly the range fades out. More avoids visible edges, less is more precise.

All saturations
:   Includes everything from gray to the strongest colors.

Invert
:   Changes all colors *except* those in the range, for example all but skin.

Show selection
:   Shows all other colors in gray, to check the range. This is never exported.

"Add all colors" starts with a range that contains everything, without picking.

### Make colors more even

These sliders make all colors of the range more like the one you have picked. At 0, they do nothing.

Even hue
:   For red or yellow spots.

Even saturation
:   For spots that are too strong or too pale.

Even lightness
:   For dark and bright spots. Use only a little, as it also makes shapes flat. If you change the exposure
    later, pick the color again.

### Even out skin

1.  Add a layer with [Skin auto-detection](layers.md#select-skin).
2.  In the color editor, click "Pick skin". The app takes the typical color of the skin in this layer. Or
    click "Pick color", and then a place in the photo that looks right.
3.  Drag "Even hue" and "Even saturation" to the right. Start with 50.
4.  To change the color of all the skin, use the sliders for hue, saturation and lightness above.

### The list

Each edit is in the list below the sliders, with its color before and after. Click one to
change it, use its checkbox to turn it off for a moment, or remove it with the cross.

If ranges overlap, their changes add up. The order does not matter.

!!! tip "Uneven or noisy colors"

    A strong change of the hue with little smoothness can look uneven. Increase the
    smoothness, or use a smaller change.

!!! note

    The tool only knows colors, not things: a blue car changes together with the blue
    sky behind it. In a layer with a [color range](layers.md#select-a-color), you can correct
    that with a brush.

!!! example "Turn a blue jacket red"

    Pick the blue of the jacket and drag the hue to about +125. With "Show selection",
    make the range wide enough for all of the jacket, also its folds. Reduce the
    smoothness if other colors change, too.

## Black & white { #black-and-white }

Turns the photo into a black and white one. You decide how bright each color becomes.

**Use it to**

- show shapes, light and faces without distracting colors
- get a dramatic, dark sky with bright clouds
- make skin look smoother, with the orange or red filter
- save a photo whose colors cannot be corrected, for example from a concert

<figure class="rp-compare" markdown>
![A temple guardian with red sleeves in front of a golden wall](../images/edit/bw-color.webp){ width="800" height="533" loading="lazy" }
![In black and white, with bright sleeves](../images/edit/bw-red.webp){ width="800" height="533" loading="lazy" }
![In black and white, with nearly black sleeves](../images/edit/bw-blue.webp){ width="800" height="533" loading="lazy" }
<figcaption>Left: original. Middle: red filter. Right: blue filter.</figcaption>
</figure>

1.  Expand "Black & white" and check "Convert to black and white".
2.  Choose a filter. It works like colored glass in front of black and white film: its
    own color becomes brighter, and the opposite ones become darker.
3.  Drag the sliders to make single colors brighter or darker.

| Filter | Good for |
|---|---|
| None | Colors as bright as they look |
| Yellow | A slightly darker sky, still natural |
| Orange | Clear clouds and smooth skin |
| Red | A dramatic, dark sky and very bright skin |
| Green | Brighter leaves, darker skin and lips |
| Blue | A pale sky and more haze, as in very old photos |

Gray and white areas stay as they are, whatever you choose. Pale colors change less than
strong ones.

Without the check mark, the photo is in color again, but the filter and the sliders are
kept for later. Vibrance and saturation have no effect in black and white. All other
tools still work.

!!! example "Sepia, like an old photo"

    Turn on black and white. Then expand [color grading](#color-grading), and drag the wheel
    "Whole photo" a little towards orange, to a hue of about 65° and a strength of 30.

!!! tip "Dark sky without noise"

    Start with the orange or red filter. Then make blue a bit darker, only if it is not
    enough. Strong changes with the sliders can make noise visible.

## Color grading

Gives the photo a mood, by tinting its dark, medium and bright areas in different colors.
Movies get their typical look this way. It is not meant for correcting colors: finish that with
the other tools first.

**Use it to**

- get the look of a movie, with blue-green shadows and orange highlights
- make the light of an evening more golden, while the shadows stay cool
- give all photos of a series the same mood, by
  [copying the edits](copy-and-undo.md)
- tint black and white photos

![The tool Color grading with its four wheels](../images/color-grading.png){ .rp-shot .rp-side width="328" }

1.  Expand "Color grading". There is a wheel each for the shadows, the midtones, the
    highlights and the whole photo.
2.  Drag on a wheel. The direction chooses the color, and the distance from the middle how
    strong the tint is. The numbers above the wheel show both.
3.  Drag the slider below the wheel to make these areas darker or brighter.
4.  Click the eye next to the name of the tool to compare with and without it.

Double-click a wheel to reset it. Hold ++shift++ for fine control, or click the wheel and
use the arrow keys.

| Wheel | Changes |
|---|---|
| Shadows | Dark areas, such as dark clothes, trees and the night |
| Midtones | Everything in between |
| Highlights | Bright areas, such as the sky, clouds and lamps |
| Whole photo | Everything equally |

Skin is often between midtones and highlights, depending on how bright it is.

Blending
:   How softly the three areas merge. More is smoother, less keeps their colors apart.

Balance
:   Where the areas are divided. To the right, more of the photo counts as highlights; to
    the left, more counts as shadows.

Both do nothing until you have changed one of the first three wheels.

Black always stays black. If it should look faded, lift the left end of the
[tone curve](light.md#tone-curve). For big changes of the brightness, use "Highlights"
and "Shadows" in the tool [Tone](light.md#tone).

### Three looks to start with

The numbers are hue and strength.

| Look | Shadows | Midtones | Highlights |
|---|---|---|---|
| Movie | 215° 55 | 60° 10 | 65° 55 |
| Golden evening | 300° 35 | 50° 35 | 80° 80 |
| Cold morning | 250° 40 | – | 220° 25 |

<figure class="rp-compare rp-four" markdown>
![Green islands in a turquoise sea](../images/edit/grade-before.webp){ width="800" height="533" loading="lazy" }
![The islands with blue-green shadows and an orange sky](../images/edit/grade-movie.webp){ width="800" height="533" loading="lazy" }
![The islands in golden light](../images/edit/grade-evening.webp){ width="800" height="533" loading="lazy" }
![The islands in cold, blue light](../images/edit/grade-morning.webp){ width="800" height="533" loading="lazy" }
<figcaption>Top: original, Movie. Bottom: Golden evening, Cold morning.</figcaption>
</figure>

!!! tip "Less is more"

    Choose the color with a strong tint, as it is easier to see. Then go back towards the
    middle, until you only just notice it.
