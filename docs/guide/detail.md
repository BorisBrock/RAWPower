# Detail

Fine structures, haze, sharpness and noise: these tools are in the tab "Detail".

- [Texture](#bring-out-or-smooth-texture) changes the finest details, such as hair or pores.
- [Smooth skin](#smooth-skin) evens out blotches and softens wrinkles, but keeps the pores.
- [Clarity](#add-clarity) gives larger structures more contrast, such as clouds or stone.
- [Remove haze](#remove-haze) clears the distance.
- [Sharpening](#sharpen) makes edges crisp.
- [Purple fringes](#remove-purple-fringes) removes purple seams along bright edges.
- [Noise reduction](#remove-noise) cleans up photos taken in dim light.

"Retouch" is there as well, and has its own page: [Remove spots and objects](retouch.md).

Remove noise first, as the other tools make it more visible.

## Bring out or smooth texture

"Texture" changes only fine details, such as pores, hair, fabric or bark. Larger shapes
stay as they are. You find it in the tool "Clarity & haze".

- **To the right:** fine details stand out more. Often, 20 to 50 is enough.
- **To the left:** they become smoother, for example fabric. For skin, use [Smooth skin](#smooth-skin).

<figure class="rp-compare" markdown>
![A lizard with smooth skin](../images/edit/texture-less.webp){ width="800" height="533" loading="lazy" }
![The lizard as it was photographed](../images/edit/texture-before.webp){ width="800" height="533" loading="lazy" }
![The lizard with clearly visible scales](../images/edit/texture-more.webp){ width="800" height="533" loading="lazy" }
<figcaption>A part of a photo. Left: Texture -100. Middle: original. Right: Texture +80.</figcaption>
</figure>

Zoom to 100% to judge it, as fine details are hardly visible when the whole photo is shown.

## Smooth skin

"Smooth skin" makes blotches, small shadows and redness weaker. Pores and the shape of the
face stay, so it still looks like skin. Wrinkles have [their own slider](#soften-wrinkles).

1.  Add a layer with [Skin auto-detection](layers.md#select-skin). The eyes, the mouth and the hair
    stay as they are.
2.  Open "Smooth skin" in the tab "Detail", and drag "Smoothness" to the right. Start with 50.

- **"Face size"** is set by the app. Change it only if you have painted the mask yourself, or if large
  blotches stay: drag it to the right for a larger face.
- **Single pimples** become weaker, but do not disappear. [Remove them](retouch.md#remove-pimples) first.
- **A red nose or cheeks:** [even out the color](color.md#even-out-skin) as well.
- **A beard** counts as skin. Erase it with the brush.

### Soften wrinkles

"Soften wrinkles" makes lines and folds in a face less deep. They never disappear completely, and the
pores stay, so the person still looks like themselves.

1.  Add a layer with [Skin auto-detection](layers.md#select-skin), and choose one person.
2.  Open "Smooth skin" in the tab "Detail", and drag "Soften wrinkles" to the right. Start with 50.

- **Only the face** changes. To soften lines on the neck or hands, turn off "Face" in the settings of the
  layer.
- **With "Everyone",** the area between the faces may change, too. Use one layer per person instead.
- **Hair in the face** may get a little brighter. Erase it with the brush if you can see it.
- **Dark circles** need [Brighten eyes](layers.md#brighten-eyes).

## Add clarity

"Clarity" makes textures such as stone, bark or clouds stand out, without making
the whole photo darker or brighter. It also changes larger shapes than "Texture".

<figure class="rp-compare" markdown>
![A soft cloud above mountains](../images/edit/clarity-before.webp){ width="800" height="533" loading="lazy" }
![The same cloud with much more structure](../images/edit/clarity-after.webp){ width="800" height="533" loading="lazy" }
<figcaption>Left: original. Right: Clarity +70.</figcaption>
</figure>

- **To the right:** more contrast between neighboring areas, up to the size of a leaf
  or a brick. Often, 20 to 40 is enough.
- **To the left:** a soft, dreamy look.

Clarity and texture leave weak noise alone, such as in a clear sky. Remove strong noise first, or
they make it more visible.

## Remove haze

"Remove haze" brings back contrast and colors in photos with fog, mist or hazy
mountains. Drag it to the right until the distance looks clear. To the left, it
adds haze.

<figure class="rp-compare rp-tall" markdown>
![A mountain behind pale mist](../images/edit/haze-before.webp){ width="800" height="1200" loading="lazy" }
![The mountain with clear edges and deeper colors](../images/edit/haze-after.webp){ width="800" height="1200" loading="lazy" }
<figcaption>Left: original. Right: Remove haze +70.</figcaption>
</figure>

**Good to know**

- The app finds out where there is haze, and changes clear areas less.
- The photo can become darker. Then raise the exposure or the shadows.
- High values can make a blue sky look unnatural, or uneven next to trees.
- Dust on the sensor becomes more visible in the sky.
- It always considers the whole photo, so cropping does not change the effect.
## Sharpen

RAW photos are a little soft, as the camera does not sharpen them like its JPEGs. So they start with
a sharpening of 50. JPEGs start with 0.

<figure class="rp-compare" markdown>
![The eye of a lizard, a little soft](../images/edit/sharpening-before.webp){ width="800" height="533" loading="lazy" }
![The same eye with crisp scales](../images/edit/sharpening-after.webp){ width="800" height="533" loading="lazy" }
<figcaption>A part of a photo, enlarged. Left: original. Right: Sharpening 70.</figcaption>
</figure>

1.  Zoom to 100% to judge the finest details.
2.  Drag "Amount" in the tool "Sharpening", until fine details such as
    hair or leaves are clear.
3.  Go back a little if edges get bright seams, or smooth areas look grainy.

**Good to know**

- It cannot rescue photos that are out of focus or shaken.
- Remove strong noise first, as it would be sharpened, too.
- The further you zoom out, the less of it you see, like in a small exported photo.
- When you make a photo smaller, the
  [sharpening of the export](export.md#size-and-sharpening) is added to this one.

## Remove purple fringes

Many lenses leave a purple or blue seam where something dark is in front of something very bright,
such as branches against the sky. It is strongest with a wide open aperture, such as f/1.4.

1.  Zoom to 100% and look at such an edge.
2.  Drag "Remove purple" in the tool "Purple fringes" to the right, until the seam is gone.

**Good to know**

- It also works with JPEGs.
- Only the color changes. The edge stays as bright and sharp as before.
- Things that are purple themselves mostly keep their color. If one gets paler next to something
  bright, use a [layer](layers.md) and paint only over the fringes.
- Very wide fringes only get weaker.
- Green edges stay. Those near the corners are often corrected by the [lens correction](lens.md).

## Remove noise

Photos taken in dim light often look grainy. A neural network removes this noise
and keeps the details.

<figure class="rp-compare" markdown>
![The head of an egret, full of colored noise](../images/edit/egret-before.webp){ width="800" height="534" loading="lazy" }
![The same egret, clean and with fine feathers](../images/edit/egret-after.webp){ width="800" height="534" loading="lazy" }
<figcaption>A part of a photo at ISO 8000. Left: original. Right: with noise reduction.</figcaption>
</figure>

1.  Open a RAW photo and click "Denoise".
2.  The first time, the app asks before it downloads the network (117 MB). Click
    "Download".
3.  Go on editing while it works. A 24-megapixel photo takes about 15 seconds on
    a Radeon 880M, a graphics card for laptops.
4.  Zoom to 100%, and lower "Strength" if the photo looks too smooth.

The slider reacts at once, as the photo is only denoised once. The result is kept
on your disk, so the photo also opens quickly next time.

!!! info "Your photos stay with you"

    Only the network is downloaded, from huggingface.co. The work happens on your
    computer, and your photos are never uploaded.

**Good to know**

- It only works with RAW photos, not with JPEGs.
- If the app says "Takes longer, as the graphics card does not support it", the
  processor does the work. This takes a few times longer.
- Denoised photos use up to 4 GB of disk space. You can delete them in the
  [settings](../reference/settings.md#storage).
- The network is [Okeinla 1.0](https://github.com/AyedaOk/okeinla), which has its
  own license, the GPL 3.0.
