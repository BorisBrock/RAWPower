# Noise, sharpness and vignette

You find all of them in the tab "Detail".

## Remove noise

Photos taken in dim light often look grainy. A neural network removes this noise
and keeps the details.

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

## Sharpen

RAW photos are a little soft, as the camera does not sharpen them like its JPEGs.

1.  Zoom to 100%, as sharpening is hardly visible when the whole photo is shown.
2.  Drag "Amount" in the tool "Sharpening" to the right, until fine details such as
    hair or leaves are clear.
3.  Go back a little if edges get bright seams, or smooth areas look grainy.

**Good to know**

- It cannot rescue photos that are out of focus or shaken.
- Remove strong noise first, as it would be sharpened, too.
- When you make a photo smaller, the
  [sharpening of the export](export.md#size-and-sharpening) is added to this one.

## Add a vignette

Expand "Vignette" and drag "Corners" to the left to darken the corners, which
draws attention to the middle. To the right, they become brighter. The effect
follows your crop.

To remove dark corners caused by the lens, use the
[lens correction](lens.md) instead.

## Not working yet

Clarity, haze removal and grain are marked with "Soon".
