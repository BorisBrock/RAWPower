# Crop, straighten and perspective

1.  Press ++r++, or click "Crop" above the photo.
2.  Drag the edges or corners of the frame. Drag inside of it to move it.
3.  Press ++enter++ to finish, or ++esc++ to cancel.

<figure class="rp-compare rp-crop" markdown>
![A monkey, small between many leaves](../images/edit/monkey-before.webp){ width="800" height="533" loading="lazy" }
![The monkey, large and in the middle of a square](../images/edit/crop-after.webp){ width="533" height="533" loading="lazy" }
<figcaption>Left: original. Right: cropped to 1:1.</figcaption>
</figure>

The rest of the photo is not lost. Press ++r++ again at any time to change the
crop, or click "Reset" there to remove it.

The tab "Shape" shows the shape of the photo and its size in pixels, such as
"3:2 · 6000 × 4000 px". If the photo is turned, it also shows the angle.

## Level the horizon

1.  Press ++r++.
2.  Hold ++ctrl++ and drag along the horizon. The edge of a building works as well,
    as upright lines become exactly upright.

The photo turns when you let go. You can also click "Draw a level line" first,
and then drag without ++ctrl++.

For small changes, use the slider "Straighten", or drag outside of the frame.
Photos can be turned by up to 45° in each direction.

## Choose a shape

Click an aspect ratio, and the frame keeps it: 1:1, 5:4, 4:3, 3:2 or 16:9.
"Original" is the shape of the photo, and "Free" allows any.

Raw Power remembers the shape you used last. The next photo without a crop starts with it.
Cancelling does not change it.

Press ++x++ to switch between landscape and portrait.

## Correct leaning buildings

Buildings lean if the camera was pointed upwards or downwards. Raw Power corrects this as if
you had held it straight.

1.  Press ++r++.
2.  Click "Auto perspective", or press ++shift+g++.

<figure class="rp-compare" markdown>
![A temple whose columns lean inwards](../images/edit/perspective-before.webp){ width="800" height="533" loading="lazy" }
![The temple with upright columns](../images/edit/perspective-after.webp){ width="800" height="533" loading="lazy" }
<figcaption>Left: original. Right: after a click on “Auto perspective”. Look at the columns and the pole at the right.</figcaption>
</figure>

It looks for the edges of buildings and shows the lines it has used as guides. If one of them is
wrong, move or delete it. If there are no clear edges, nothing changes.

### Draw the guides yourself

1.  Press ++r++, and then ++g++, or click "Draw guides".
2.  Drag along an edge that is upright in reality, such as the corner of a house. The
    magnifier helps you to hit it.
3.  Do the same with a second one, far away from the first. Now the photo changes.

| Guides | Result |
|---|---|
| Two upright ones | Upright lines become upright |
| Two level ones | Level lines become level |
| Two of a kind, and one of the other | Both |
| One upright and one level | The photo only turns |

You can draw up to eight guides. Drag their ends to change them. Press ++g++ or ++esc++ to go
back to the frame.

### Sliders

Vertical
:   Makes the top or the bottom larger.

Horizontal
:   Makes the right or the left side larger.

Amount
:   How much of both is used. Very tall buildings often look more natural with 80 to 90%.

Aspect
:   Makes everything wider or taller. It only appears if the photo does not tell its focal length,
    as the proportions may be wrong then. With two upright and two level guides, Raw Power
    finds out the focal length by itself.

The frame always stays inside of the photo, so there are no empty corners. To get as much as
possible of the photo, correct the perspective before you change the frame.

To remove only the correction, open the tab "Shape" and reset "Perspective".

## Keys while cropping

| To | Do this |
|---|---|
| Keep the current shape | Hold ++shift++ while dragging the frame |
| Resize from the middle | Hold ++alt++ while dragging the frame |
| Rotate slowly | Hold ++shift++ while dragging outside of the frame |
| Swap landscape and portrait | ++x++ |
| Correct the perspective automatically | ++shift+g++ |
| Draw guides, or stop it | ++g++ |
| Delete a guide | Right-click its end, or ++delete++ for the one changed last |
| Finish | ++enter++, or double-click inside of the frame |
| Cancel | ++esc++ |
