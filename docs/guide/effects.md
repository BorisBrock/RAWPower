# Effects

Effects give a photo its final look. You find all of them in the tab "Effects". They always
change the whole photo, whichever [layer](layers.md) is selected.

## Glow

Lets bright areas shine onto what is around them, like a mist filter on the lens. Each light glows
in its own color.

Drag "Intensity" to the right for more. 20 to 40 is subtle, and more gives a dreamy look.

- It suits lamps at night, neon signs, candles, and the sun behind trees.
- Dark areas far from any light keep their contrast, and even areas such as the sky do not get
  brighter.
- The glow gets brighter together with the photo, so you can still change the exposure afterwards.

For a soft look without shining lights, move [clarity](detail.md#add-clarity) to the left instead.

## Vignette

Drag "Corners" to the left to darken the corners, which draws attention to the middle. To the
right, they become brighter. The effect follows your crop.

Size
:   How far the effect reaches into the photo. To the right, it reaches further.

Softness
:   How gradually it begins. To the left, its edge becomes visible.

"Size" and "Softness" do nothing while "Corners" is 0.

To remove dark corners caused by the lens, use the [lens correction](lens.md) instead.

## LUTs

A LUT gives the photo a look, for example that of a film. It turns each color into another one.
Raw Power comes with some looks, and you can import more.

1.  Point at a name in the list to see its look in the photo.
2.  Click the name to use it, and choose how strong it is with "Strength". Click "None" to
    remove it.

| Look | What it does |
|---|---|
| Soft portrait | Less contrast and slightly paler colors |
| Vivid slide | Strong contrast and colors, for landscapes |
| Warm film | Warm light and slightly faded shadows |
| Cool film | Cool, slightly green shadows |
| Faded print | Pale colors and gray shadows, like an old photo |
| Golden evening | Very warm, like the light before sunset |
| Teal and orange | Blue-green shadows and warm highlights, like many movies |
| Bleached | Hard contrast and little color |
| Soft black and white | Gentle, with a slightly warm tone |
| Dramatic black and white | Hard contrast, with dark skies |

A LUT changes the finished photo, after all other tools except for the grain. Adjust the
exposure and the white balance first.

### Import LUTs

Click "Import LUTs…" and choose one or more files. They appear below the looks of the app. There
are two kinds:

- **`.cube` files,** which most apps use. They have to be 3D LUTs.
- **HaldCLUT pictures,** which are square and end in `.png`.

These free collections have hundreds of film looks, as HaldCLUT pictures:

- [RawTherapee Film Simulation Collection](https://rawpedia.pixls.us/film_simulation/)
- [CLUT presets](https://github.com/NatronGitHub/clut), mostly by Pat David

The app keeps its own copy of each LUT, so you can delete the files that you have imported.

To remove an imported LUT from the list, point at it and click the ✖. This moves it to the
trash. Photos that use it lose its look.

!!! tip "The colors look wrong?"

    Raw Power needs LUTs for normal photos (sRGB, also called Rec. 709). Those for videos often
    expect a flat "log" recording, and make photos too dark and colorful.

If you open the photo on another computer, import the same LUT there. Until then, the photo
appears without it, and cannot be exported. The looks of the app are always there.

## Grain

Makes the photo look like film. Bright and dark areas get less of it than the midtones.

Amount
:   How visible the grain is. Start with about 25.

Coarseness
:   To the right, the grains are larger. To the left, they are finer.

The size of the grains depends on the size of the photo, so prints and small files look alike.
In a small photo, fine grain is hardly visible, like when you look at a print from far away.
Zoom to 100% to judge the grain of a file in full size.

To remove noise from a photo, use the [noise reduction](detail.md) instead.
