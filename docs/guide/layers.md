# Layers

Layers change only a part of the photo: make the sky darker, or a face brighter,
and leave the rest as it is.

<figure class="rp-compare" markdown>
![A beach under bright clouds](../images/edit/gradient-before.webp){ width="800" height="533" loading="lazy" }
![The sky is marked in red](../images/edit/mask-linear.webp){ width="800" height="533" loading="lazy" }
![The same beach under a darker, bluer sky](../images/edit/gradient-after.webp){ width="800" height="533" loading="lazy" }
<figcaption>Left: original. Middle: a linear gradient covers the sky, shown in red. Right: Exposure -1, Contrast +25 and Saturation +30 for this layer.</figcaption>
</figure>

## Add a layer

1.  Below the histogram, click "+ Add layer" and choose a mask. If the photo already has layers,
    the button is only a "+".
2.  Make the layer cover the right part:
    - "Subject auto-detection", "Surroundings auto-detection" and "Sky auto-detection"
      [find it on their own](#let-the-app-find-the-mask).
    - "Skin auto-detection" finds [the skin of a person](#select-skin).
    - "Eyes auto-detection" finds [the eyes, and dark circles below them](#brighten-eyes).
    - With "Assisted object selection", [click it](#select-an-object).
    - With "Linear gradient" and "Radial gradient", drag the points in the photo.
    - With "Custom brush", [paint over it](#paint-a-mask).
    - With "Color range", [click a color](#select-a-color).
3.  Use the tools as usual. They now change **only this layer**.

| Mask | Good for | Covers |
|---|---|---|
| Subject auto-detection | People, animals, things in front | What is in the foreground |
| Surroundings auto-detection | A darker or calmer background | Everything but the subject |
| Sky auto-detection | A darker or bluer sky | The sky, but not what stands in front of it |
| Skin auto-detection | Portraits, each person on their own | Face and body, without eyes, brows and lips |
| Eyes auto-detection | Portraits with tired or dull eyes | Irises, eye whites and dark circles, as a layer each |
| Assisted object selection | One of several things | What you click |
| Linear gradient | Sky, foreground | Everything on one side, and fades out between the two outer lines |
| Radial gradient | Faces, single objects | The inside of an oval, and fades out towards its edge |
| Custom brush | Everything with another shape | What you paint |
| Color range | A red balloon, a blue sky behind leaves | Everything with the colors you click |

<div class="rp-looks rp-masks" markdown>

<figure markdown>
![A monkey, marked in red](../images/edit/mask-subject.webp){ width="800" height="533" loading="lazy" }
<figcaption><b>Subject auto-detection</b></figcaption>
</figure>

<figure markdown>
![Everything around the monkey, marked in red](../images/edit/mask-around.webp){ width="800" height="533" loading="lazy" }
<figcaption><b>Surroundings auto-detection</b></figcaption>
</figure>

<figure markdown>
![A boat, marked in red](../images/edit/mask-object.webp){ width="800" height="533" loading="lazy" }
<figcaption><b>Assisted object selection</b> of the boat</figcaption>
</figure>

<figure markdown>
![An oval around a statue, marked in red](../images/edit/mask-radial.webp){ width="800" height="533" loading="lazy" }
<figcaption><b>Radial gradient</b></figcaption>
</figure>

</div>

A new layer changes nothing until you use a tool. "Show mask", or ++m++, paints
the part it covers in red. For a mask of colors, everything else is dark and gray instead.
With a brush, a color range or a mask that the app has found, you see this until you use a tool
or turn off "Show mask".

## Let the app find the mask

The auto-detection finds what is in the foreground, even fur and feathers, or the sky. This
takes a few seconds, and you can go on editing.

The app decides itself what the subject is. If it is wrong, correct the mask
[with the brush](#paint-a-mask), or select an object instead.

The sky ends exactly at roofs and leaves, and is also found between the branches of trees. In
front of very similar things, such as a pale trunk or a grey wall, it may be wrong. Correct the
mask with the brush if you can see a difference.

### Select skin

Choose "Skin auto-detection". With one person in the photo, the layer appears by itself.

If there are several people, the app shows a frame around each face:

| To select | Do this |
|---|---|
| One person | Click the face |
| Only a face | Drag a rectangle around the face |
| A whole person | Drag a rectangle around the person |
| All people in one layer | Click "Everyone" |
| Skin without a visible face, such as a hand | Drag a rectangle around it |
| Nobody | Press ++esc++ or click "Cancel" |

To treat people differently, repeat this for each of them: everyone gets a layer with own settings.

Turn "Face" and "Body" on or off in the settings of the layer.

**Then, for example:**

- [Even out the color of the skin](color.md#even-out-skin), such as a red nose
- [Smooth the skin](detail.md#smooth-skin) without losing the pores
- Make a face brighter with "Exposure"

If people touch, some skin may belong to the wrong person. A rectangle around the whole person helps.
A beard counts as skin. Correct both [with the brush](#paint-a-mask).

### Brighten eyes

Choose "Eyes auto-detection". If there are several people, choose one as for [skin](#select-skin).
The app adds up to three layers, and already sets what they do:

| Layer | What it does |
|---|---|
| **Irises** | Makes them brighter, more colorful and clearer |
| **Eye whites** | Makes them brighter, and removes redness |
| **Dark circles** | Makes the skin below the eyes as bright as the cheek |

For irises and eye whites, drag "Opacity" to make the effect weaker or stronger. It starts at 50, which
looks natural in most photos. Delete the layers you do not need.

**For dark circles,** select their layer and open "Skin smoothing" in the tab "Detail":

- **"Brighten dark circles"** starts at 50. At 100, the skin becomes about as bright as the cheek.
- **"Soften wrinkles"** also finds the very fine lines below the eyes.
- **"Temperature" and "Tint"** in the tab "Color" change what is left of a blue or purple color.


- **Glasses** are left out. What is behind them is found.
- **Closed eyes** only get the layer for dark circles.
- **If no eyes are found,** the face is smaller than about 160 pixels, or turned far to the side.
- **If the mask is not exact,** correct it [with the brush](#paint-a-mask).

### Select an object

1.  Add a layer and choose "Assisted object selection".
2.  Click the object in the photo. If it is large or has many parts, drag a rectangle
    around it instead. This is more reliable.
3.  Click more objects to add them. Hold ++ctrl++ to take one away.

The first click in a photo takes a little longer than the next ones.

To add or remove an object in any other mask with a brush, click "Select" below the sliders.
"Paint" and "Erase" bring the brush back.

### The first time

These masks need neural networks. The app asks before it downloads them:

| For | Network | Size | License |
|---|---|---|---|
| Subject and surroundings | [BiRefNet-V2 lite](https://huggingface.co/ZhengPeng7/BiRefNet-V2_lite-DIS5K) | 72 MB | MIT and DINOv3 License |
| Sky | [EfficientSAM3](https://huggingface.co/Simon7108528/EfficientSAM3) | 215 MB | Apache 2.0 and [SAM License](https://github.com/facebookresearch/sam3/blob/main/LICENSE) |
| Skin, eyes and [pimples](retouch.md#remove-pimples) | [MediaPipe](https://github.com/google-ai-edge/mediapipe) and [YuNet](https://huggingface.co/opencv/face_detection_yunet) | 22 MB | Apache 2.0 and MIT |
| Assisted object selection | [SAM 2.1 small](https://huggingface.co/onnx-community/sam2.1-hiera-small-ONNX) | 92 MB | Apache 2.0 |

The DINOv3 License and the SAM License do not allow some uses, such as military ones.

!!! info "Your photos stay with you"

    Only the networks are downloaded, from huggingface.co. The work happens on your
    computer, and your photos are never uploaded.

The masks are saved with your edits. So the export and other computers do not need the
networks.

## Select a color

"Color range" finds everything with a certain color, wherever it is in the photo.

1.  Add a layer and choose "Color range".
2.  Click the color in the photo. Everything else becomes dark and gray, until you use a tool.
3.  If too much or too little is covered, change the range on the wheel. It works like in the
    [color editor](color.md#choose-the-range).
4.  Correct the rest with "Paint" and "Erase".

| To | Do this |
|---|---|
| Add another color | Click "Pick mask color" and then the photo, with ++shift++ to pick several ones. A mask can have up to 8 |
| Change the range of a color | Click its small square, then use the wheel |
| Remove a color | Click its small square, then "Remove color" |
| Add or remove parts | Click "Paint" or "Erase", and [paint in the photo](#paint-a-mask) |
| Add or remove a whole object | Click "Select", then [click the object](#select-an-object) |
| Move the photo again | Click the active button once more |
| Remove only what you have painted | Click "Clear strokes" |

What you have painted stays when you change the colors. The mask always looks at the colors of
the photo *before* your edits. So it does not move if you change the white balance or the exposure.

!!! example "Keep only a red balloon in color"

    1.  Add a layer with "Color range", and click the balloon.
    2.  Click "Paint" for parts that are missing, such as bright reflections. Click "Erase" for
        other red things.
    3.  Turn on "Invert mask". The layer now covers everything but the balloon.
    4.  In the tab "Color", turn on [Convert to black and white](color.md#black-and-white).

## Choose what you edit

![The list of layers with the settings of the mask](../images/layers.webp){ .rp-shot .rp-side width="308" }

The line below the histogram always shows what the tools change: "Editing Whole photo", or the
name of a layer. For a layer, it has a colored frame.

Click this line to see the list of layers and the settings of the mask. Click a layer in the
list to edit it, or "Background" to edit the whole photo again. Click the line again to hide
the list, which leaves more space for the tools.

Every layer builds on what is below it: if you make the background brighter, the
part with the layer gets brighter as well.

Some tools always work on the whole photo, whichever layer is selected: crop, retouch, lens
correction and all [effects](effects.md).

## Change the mask

The settings of the selected layer are below the list.

| To | Do this |
|---|---|
| Change its kind | Click "Linear", "Radial", "Brush" or "Color" at the top of the settings. Your edits stay. What you painted only stays between "Brush" and "Color" |
| Move it | Drag the point in the middle |
| Change where a linear mask starts or ends, or turn it | Drag one of the outer points |
| Change the size of a radial mask | Drag a point on its edge, with ++shift++ to keep its shape |
| Turn a radial mask | Drag the point outside of it |
| Make the edge softer or harder | Use the slider "Feather" |
| Cover everything else instead | Turn on "Invert mask" |
| Make the whole layer weaker | Use the slider "Opacity" |

The points are visible while the pointer is on the photo.

## Paint a mask

While a layer with a brush is selected, dragging in the photo paints. In a mask of colors, click
"Paint" or "Erase" first. The outer circle
shows the size of the brush. Inside of the inner one, it has its full strength.

| To | Do this |
|---|---|
| Paint | Drag in the photo, or click for a single spot |
| Erase | Click "Erase" or press ++e++. Or hold ++ctrl++ while you paint |
| Change the size | Use the slider "Size", ++bracket-left++ and ++bracket-right++, or ++shift++ and the mouse wheel |
| Make the edge of the brush softer or harder | Use the slider "Softness" |
| Paint only a bit | Lower "Strength". Each stroke over the same place then adds more |
| Move the photo | Hold ++space++ and drag, or drag with the middle mouse button |
| Select an object | Click "Select", then [click the object](#select-an-object) |
| Take back a stroke or an object | ++ctrl+z++ |
| Start again | Click "Clear mask" |

The mouse wheel still zooms. Size, softness and strength are for the next stroke, and
do not change what is already painted. The app remembers them for the next start.

## Arrange the layers

- **Hide a layer** with the eye next to its name. Hidden layers are not exported.
- **Rename** it with a double-click.
- **Change the order** with the two arrows next to the kind of mask. The topmost layer is applied last.
- **Remove** it with the ✕. ++ctrl+z++ brings it back.

A photo can have up to 15 layers and the background. Copying edits to another photo
only copies those of the background, as masks rarely fit another photo.
