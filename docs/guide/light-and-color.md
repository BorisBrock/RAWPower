# Light and color

RAW photos start with a natural look, similar to the JPEGs of a camera. From
there, work from top to bottom: first the exposure, then the rest.

## Let the app start

Click "Auto" above the photo, or press ++a++. The app looks at the photo and sets
the sliders of the tools "Tone" and
"Vibrance & saturation" for you, and darkens the corners a little with the
[vignette](effects.md#vignette). This is only a starting point: change
whatever you like afterwards.

- It corrects the brightness only if the photo is clearly too dark or too bright.
- It brings back details in very bright and very dark areas, makes black and white more
  distinct, and pale colors a bit stronger.
- It replaces what you have set with these sliders. All others stay as they are, such as
  the white balance, the crop and the layers. ++ctrl+z++ takes it back in one step.
- It only looks at the cropped part of the photo, so crop first if you want to.

!!! note

    The app does not know what is in the photo. A person in front of a bright window can
    stay too dark, for example. Then drag "Shadows" or "Exposure" to the right.

## Which slider should I use?

| Problem | Try this |
|---|---|
| You do not know where to start | [Auto adjust](#let-the-app-start) |
| The whole photo is too dark or too bright | Exposure |
| The sky is too bright | Highlights to the left |
| The sky is too bright, and the ground too dark | [Tone mapping](#tone-mapping) |
| Faces are in the shade | Shadows to the right |
| The photo looks flat | Contrast to the right |
| The contrast needs finer control, or the photo should look faded | [Tone curve](#tone-curve) |
| Stone or clouds lack structure | [Clarity](detail.md#add-clarity) to the right |
| Skin looks rough | [Texture](detail.md#bring-out-or-smooth-texture) to the left, in a layer |
| Fog or haze hides the distance | [Remove haze](detail.md#remove-haze) to the right |
| Lamps at night should shine | [Glow](effects.md#glow) to the right |
| The eye should go to the middle | [Vignette](effects.md#vignette) to the left |
| Black looks gray | Blacks to the left |
| Skin or snow looks blue | Temperature to the right |
| Everything looks yellow | Temperature to the left |
| There is a green tinge | Tint to the right |
| White or gray things have a color | [Pick a gray area](color.md#white-balance) |
| Colors look pale | Vibrance to the right |
| Only one color is wrong, such as the sky or the grass | [Color mixer](color.md#color-mixer) |
| Only a very specific color is wrong, such as a shirt or red skin | [Color editor](color.md#color-editor) |
| Everything is correct, but the photo has no mood | [Color grading](color.md#color-grading) |
| The photo should look like film | [LUT](effects.md#luts) and [Grain](effects.md#grain) |
| The photo should be black and white | [Black and white](color.md#black-and-white) |

You can also type the problem into the search above the tools.

## Tone

You find it in the tab "Light". All sliders range from -100 to 100, except for the
exposure.

Exposure
:   Makes everything brighter or darker, by up to 5 stops (EV). One stop is twice
    or half as much light.

Brightness
:   Changes the midtones, while black and white stay as they are.

Contrast
:   Makes bright areas brighter and dark ones darker, or the opposite.

Highlights
:   Changes the bright areas only, such as the sky. Details stay clear, for example in clouds.
    White stays white when you drag it to the left.

Shadows
:   Changes the dark areas only. Their details become clearer when you drag it to the right,
    while black stays black. To make black brighter as well, use "Blacks".

Whites and Blacks
:   Change the very ends: the brightest and the darkest areas.

### Photos from earlier versions { #earlier-versions }

Some tools have been improved: white balance, vibrance, and highlights and shadows, the last two
even twice. Photos that you have edited with them before keep their look. For these photos, the tools say "Works as in
earlier versions".

Click "Update" next to it to use the improved tools for the photo and all of its layers. The
photo will look different, so you may have to adjust the sliders again. ++ctrl+z++ takes it back.

## Tone mapping

Makes very bright and very dark areas visible at the same time. It is meant for
[photos merged from several exposures](merge.md), but works with every photo. You find it in the
tab "Light".

Strength
:   How far bright and dark areas are brought together. The middle tones stay. The contrast of small
    details stays as well, so the photo does not look flat. New HDR photos start with 75.

Details
:   Makes structures clearer or softer. Only works together with "Strength".

A single photo has little hidden light in its bright areas. There, the tool mostly brightens the
shadows.

## Tone curve

Changes any range of tones exactly as you want. You find it in the tab "Light".

1.  Expand "Tone curve". The graph has the tones of the photo from left (black) to
    right (white), and how bright they become from bottom to top.
2.  Click the graph to add a point, and drag it: up makes these tones brighter, down
    makes them darker. Hold ++shift++ for fine control.
3.  Double-click a point to remove it.

The numbers below the graph show the brightness of these tones before and after, from
0 to 100. You can also drag the points at the two ends. Double-clicking one of them
moves it back to its corner.

The dots above the graph choose what the curve is for: all colors together, or only
red, green or blue. The curve for all colors keeps their hue. The others tint the
photo. For blue shadows and yellow highlights,
[color grading](color.md#color-grading) is easier.

!!! tip "Three common curves"

    - **More contrast:** pull a point in the dark tones down a bit, and one in the
      bright tones up. The curve looks like an S.
    - **Faded look:** drag the left end up, so that black becomes gray.
    - **Tinted black and white:** turn on [black and white](color.md#black-and-white), and bend
      the curve for red or blue. A quicker way is [color grading](color.md#color-grading).

The curve is applied after all other tools, except for a [LUT](effects.md#luts) and
[grain](effects.md#grain).

## Colors

White balance, saturation and all other tools for colors are on the page
[Color tools](color.md).
