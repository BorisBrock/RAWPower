# Effects

Effects give a photo its final look. You find all of them in the tab "Effects". They always
change the whole photo, whichever [layer](layers.md) is selected.

- [Vignette](#vignette) darkens the corners.
- [Glow](#glow) lets lamps shine.
- [LUTs](#luts) give the photo a finished look.
- [Grain](#grain) makes it look like film.

## Vignette

Drag "Amount" to the left to darken the corners, which draws attention to the middle. To the
right, they become brighter. The effect follows your crop.

<figure class="rp-compare" markdown>
![A bay with palms](../images/edit/vignette-before.webp){ width="800" height="533" loading="lazy" }
![The same bay with dark corners](../images/edit/vignette-after.webp){ width="800" height="533" loading="lazy" }
<figcaption>Left: original. Right: Amount -60.</figcaption>
</figure>

Size
:   How far the effect reaches into the photo. To the right, it reaches further.

Softness
:   How gradually it begins. To the left, its edge becomes visible.

"Size" and "Softness" do nothing while "Amount" is 0.

To remove dark corners caused by the lens, use the [lens correction](lens.md) instead.

## Glow

Lets bright areas shine onto what is around them, like a mist filter on the lens. Each light glows
in its own color.

<figure class="rp-compare" markdown>
![Wooden huts at a river at night](../images/edit/glow-before.webp){ width="800" height="533" loading="lazy" }
![The same huts, with shining lamps](../images/edit/glow-after.webp){ width="800" height="533" loading="lazy" }
<figcaption>Left: original. Right: Glow with an amount of 70.</figcaption>
</figure>

Expand "Glow", and drag "Amount" to the right for more. 20 to 40 is subtle, and more gives a dreamy look.

- It suits lamps at night, neon signs, candles, and the sun behind trees.
- Dark areas far from any light keep their contrast, and even areas such as the sky do not get
  brighter.
- The glow gets brighter together with the photo, so you can still change the exposure afterwards.

For a soft look without shining lights, move [clarity](detail.md#add-clarity) to the left instead.

## LUTs

A LUT gives the photo a look, for example that of a film. It turns each color into another one.
Raw Power comes with some looks, and you can import more.

1.  Expand "LUT", and point at a name in the list to see its look in the photo.
2.  Click the name to use it, and choose how strong it is with "Amount". Click "None" to
    remove it.

<div class="rp-looks" markdown>

<figure markdown>
![A longtail boat on a lake](../images/edit/look-none.webp){ width="800" height="533" loading="lazy" }
<figcaption><b>None</b> The original</figcaption>
</figure>

<figure markdown>
![A longtail boat on a lake, with the look Soft portrait](../images/edit/look-soft-portrait.webp){ width="560" height="373" loading="lazy" }
<figcaption><b>Soft portrait</b> Less contrast and slightly paler colors</figcaption>
</figure>

<figure markdown>
![A longtail boat on a lake, with the look Vivid slide](../images/edit/look-vivid-slide.webp){ width="560" height="373" loading="lazy" }
<figcaption><b>Vivid slide</b> Strong contrast and colors, for landscapes</figcaption>
</figure>

<figure markdown>
![A longtail boat on a lake, with the look Warm film](../images/edit/look-warm-film.webp){ width="560" height="373" loading="lazy" }
<figcaption><b>Warm film</b> Warm light and slightly faded shadows</figcaption>
</figure>

<figure markdown>
![A longtail boat on a lake, with the look Cool film](../images/edit/look-cool-film.webp){ width="560" height="373" loading="lazy" }
<figcaption><b>Cool film</b> Cool, slightly green shadows</figcaption>
</figure>

<figure markdown>
![A longtail boat on a lake, with the look Faded print](../images/edit/look-faded-print.webp){ width="560" height="373" loading="lazy" }
<figcaption><b>Faded print</b> Pale colors and gray shadows, like an old photo</figcaption>
</figure>

<figure markdown>
![A longtail boat on a lake, with the look Golden evening](../images/edit/look-golden-evening.webp){ width="560" height="373" loading="lazy" }
<figcaption><b>Golden evening</b> Very warm, like the light before sunset</figcaption>
</figure>

<figure markdown>
![A longtail boat on a lake, with the look Teal and orange](../images/edit/look-teal-and-orange.webp){ width="560" height="373" loading="lazy" }
<figcaption><b>Teal and orange</b> Blue-green shadows and warm highlights, like many movies</figcaption>
</figure>

<figure markdown>
![A longtail boat on a lake, with the look Bleached](../images/edit/look-bleached.webp){ width="560" height="373" loading="lazy" }
<figcaption><b>Bleached</b> Hard contrast and little color</figcaption>
</figure>

<figure markdown>
![A longtail boat on a lake, with the look Soft black and white](../images/edit/look-soft-black-and-white.webp){ width="560" height="373" loading="lazy" }
<figcaption><b>Soft black and white</b> Gentle, with a slightly warm tone</figcaption>
</figure>

<figure markdown>
![A longtail boat on a lake, with the look Dramatic black and white](../images/edit/look-dramatic-black-and-white.webp){ width="560" height="373" loading="lazy" }
<figcaption><b>Dramatic black and white</b> Hard contrast, with dark skies</figcaption>
</figure>

</div>

A LUT changes the finished photo, after all other tools except for the grain. Adjust the
exposure and the white balance first.

### Import LUTs

Expand "LUT", click "Import LUTs…" and choose one or more files. They appear below the looks of the app. There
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
Expand "Grain" to see its sliders.

<figure class="rp-compare" markdown>
![A part of a smooth cloud](../images/edit/grain-before.webp){ width="800" height="533" loading="lazy" }
![The same cloud with visible grain](../images/edit/grain-after.webp){ width="800" height="533" loading="lazy" }
<figcaption>A part of a photo. Left: original. Right: Amount 60, Size +30.</figcaption>
</figure>

Amount
:   How visible the grain is. Start with about 25.

Size
:   To the right, the grains are larger. To the left, they are finer.

The size of the grains depends on the size of the photo, so prints and small files look alike.
In a small photo, fine grain is hardly visible, like when you look at a print from far away.
Zoom to 100% to judge the grain of a file in full size.

To remove noise from a photo, use the [noise reduction](detail.md) instead.
