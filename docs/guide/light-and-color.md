# Light and color

RAW photos start with a natural look, similar to the JPEGs of a camera. From
there, work from top to bottom: first the exposure, then the rest.

## Let the app start

Click "Auto adjust" above the photo, or press ++a++. The app looks at the photo and sets
the sliders of the tools "Tone" and "Color" for you. This is only a starting point: change
whatever you like afterwards.

- It corrects the brightness only if the photo is clearly too dark or too bright.
- It brings back details in very bright and very dark areas, makes black and white more
  distinct, and pale colors a bit stronger.
- It replaces what you have set with these two tools. All others stay as they are, such as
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
| Faces are in the shade | Shadows to the right |
| The photo looks flat | Contrast to the right |
| The contrast needs finer control, or the photo should look faded | [Tone curve](#tone-curve) |
| Stone or clouds lack structure | [Clarity](detail.md#add-clarity) to the right |
| Fog or haze hides the distance | [Remove haze](detail.md#remove-haze) to the right |
| Black looks gray | Blacks to the left |
| Skin or snow looks blue | Temperature to the right |
| Everything looks yellow | Temperature to the left |
| There is a green tinge | Tint to the right |
| Colors look pale | Vibrance to the right |
| Only one color is wrong, such as the sky or the grass | [Color mixer](#color-mixer) |
| Only a very specific color is wrong, such as a shirt or red skin | [Color editor](#color-editor) |
| The photo should be black and white | [Black and white](#black-and-white) |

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
:   Changes the bright areas only, such as the sky.

Shadows
:   Changes the dark areas only.

Whites and Blacks
:   Change the very ends: the brightest and the darkest areas.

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
photo, for example with blue shadows and yellow highlights.

!!! tip "Three common curves"

    - **More contrast:** pull a point in the dark tones down a bit, and one in the
      bright tones up. The curve looks like an S.
    - **Faded look:** drag the left end up, so that black becomes gray.
    - **Tinted black and white:** turn on [black and white](#black-and-white), and bend
      the curve for red or blue.

The curve is applied after all other tools.

## White balance

You find it in the tab "Color".

Temperature
:   Makes the photo warmer (right) or colder (left).

Tint
:   Shifts it towards magenta (right) or green (left).

## Color

Vibrance
:   Mostly affects pale colors. Strong ones hardly change, so this is
    the safer choice.

Saturation
:   Changes all colors equally. At -100, no color is left. For black and white photos,
    the [tool for that](#black-and-white) gives you more control.

## Black and white

Turns the photo into a black and white one. You decide how bright each color becomes.
You find it in the tab "Color".

1.  Expand "Black and white" and check "Convert to black and white".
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
tools still work: the [tone curve](#tone-curve) for red or blue can tint the photo.

!!! tip "Dark sky without noise"

    Start with the orange or red filter. Then make blue a bit darker, only if it is not
    enough. Strong changes with the sliders can make noise visible.

## Color mixer

Changes one color and leaves the others alone. You find it in the tab "Color".

1.  Expand "Color mixer" and click a color, such as blue for the sky.
2.  Drag its sliders. Their tracks show what each direction does.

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

Changes exactly the colors you choose, up to 30 different ones per photo. You find it
in the tab "Color". For a quick change of a whole color, the
[color mixer](#color-mixer) is enough.

1.  Set the white balance first, as it changes all colors.
2.  Click "Pick color" or press ++p++, and click a color in the photo. Hold ++shift++ to
    pick several ones.
3.  Drag the sliders for hue, saturation and lightness.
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

### The list

Each edit is in the list below the sliders, with its color before and after. Click one to
change it, use its checkbox to turn it off for a moment, or remove it with the cross.

If ranges overlap, their changes add up. The order does not matter.

!!! tip "Uneven or noisy colors"

    A strong change of the hue with little smoothness can look uneven. Increase the
    smoothness, or use a smaller change.

!!! note

    The tool only knows colors, not things: a blue car changes together with the blue
    sky behind it.

!!! example "Turn a blue jacket red"

    Pick the blue of the jacket and drag the hue to about +125. With "Show selection",
    make the range wide enough for all of the jacket, also its folds. Reduce the
    smoothness if other colors change, too.

## Not working yet

Picking a gray area for the white balance is marked with "Soon".
