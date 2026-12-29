# Layers

Layers change only a part of the photo: make the sky darker, or a face brighter,
and leave the rest as it is.

## Add a layer

1.  In the section "Layers" at the right, click "+ Linear", "+ Radial" or
    "+ Brush".
2.  Drag the points in the photo, until the layer covers the right part. With the brush,
    [paint over it](#paint-a-mask).
3.  Use the tools as usual. They now change **only this layer**.

| Mask | Good for | Covers |
|---|---|---|
| Linear | Sky, foreground | Everything on one side, and fades out between the two outer lines |
| Radial | Faces, single objects | The inside of an oval, and fades out towards its edge |
| Brush | Everything with another shape | What you paint |

A new layer changes nothing until you use a tool. "Show mask", or ++m++, paints
the part it covers in red. For a new brush layer, it is red until you use a tool.

## Choose what you edit

Click a layer in the list to edit it, or "Background" to edit the whole photo again.
The highlighted one is the one that the tools change.

Every layer builds on what is below it: if you make the background brighter, the
part with the layer gets brighter as well.

Some tools always work on the whole photo, whichever layer is selected: crop, retouch, lens
correction and vignette.

## Change the mask

The settings of the selected layer are below the list.

| To | Do this |
|---|---|
| Change its kind | Click "Linear", "Radial" or "Brush" at the top of the settings. Your edits stay. A brush starts with an empty mask, and switching away from it removes what you painted |
| Move it | Drag the point in the middle |
| Change where a linear mask starts or ends, or turn it | Drag one of the outer points |
| Change the size of a radial mask | Drag a point on its edge, with ++shift++ to keep its shape |
| Turn a radial mask | Drag the point outside of it |
| Make the edge softer or harder | Use the slider "Feather" |
| Cover everything else instead | Turn on "Invert mask" |
| Make the whole layer weaker | Use the slider "Opacity" |

The points are visible while the pointer is on the photo.

## Paint a mask

While a layer with a brush is selected, dragging in the photo paints. The outer circle
shows the size of the brush. Inside of the inner one, it has its full strength.

| To | Do this |
|---|---|
| Paint | Drag in the photo, or click for a single spot |
| Erase | Click "Erase" or press ++e++. Or hold ++ctrl++ while you paint |
| Change the size | Use the slider "Size", ++bracket-left++ and ++bracket-right++, or ++shift++ and the mouse wheel |
| Make the edge of the brush softer or harder | Use the slider "Softness" |
| Paint only a bit | Lower "Strength". Each stroke over the same place then adds more |
| Move the photo | Hold ++space++ and drag, or drag with the middle mouse button |
| Take back a stroke | ++ctrl+z++ |
| Start again | Click "Clear mask" |

The mouse wheel still zooms. Size, softness and strength are for the next stroke, and
do not change what is already painted.

## Arrange the layers

- **Hide a layer** with the eye next to its name. Hidden layers are not exported.
- **Rename** it with a double-click.
- **Change the order** with the two arrows next to the kind of mask. The topmost layer is applied last.
- **Remove** it with the ✕. ++ctrl+z++ brings it back.

A photo can have up to 15 layers and the background. Copying edits to another photo
only copies those of the background, as masks rarely fit another photo.
