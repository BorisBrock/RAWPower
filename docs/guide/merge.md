# Merge photos to HDR

Sometimes the sky is far brighter than the ground, and no single exposure shows both. Take
several photos with different exposures, and merge them. The new photo has all of the light.

## Take the photos

- Use the exposure bracketing of your camera, such as three photos with two stops between them.
- Change only the shutter speed. A different aperture would change what is sharp.
- A tripod is best, but not needed. The app aligns photos that were taken by hand.
- RAW photos give the best result. JPEGs work as well.

## Merge them

1.  Click the first photo in the list. Hold ++shift++ and click the last one. To add or remove
    a single photo, hold ++ctrl++ and click it.
2.  Press ++ctrl+m++, or right-click one of them and choose "Merge photos…".
3.  Check the exposures, choose how to [remove ghosts](#ghosts), and click "Create HDR photo".

You can go on working in the meantime. The list shows the progress, and the new photo appears
next to the others. It has a small symbol with "HDR" in its corner.

!!! tip "Similar photos"

    If the photos have a [box](rate.md#group-photos) around them, right-click one of them and
    choose "Select similar photos".

If a photo does not fit, it is left out, and the app tells you which one. This happens if it shows
something else, or if nearly all of it is white or black.

## Edit the result

You can edit the new photo with the same tools as a RAW photo: rate it, crop it, use layers, and
export it. Only noise reduction is not available. Merging has reduced the noise already.

It starts with [tone mapping](light-and-color.md#tone-mapping), which makes the bright and the
dark areas visible at the same time. Change its strength as you like.

## Ghosts

Things that move between the photos, such as people, cars or leaves, could be visible several
times. "Remove ghosts" takes them from only one of the photos.

| Choice | When |
|---|---|
| Off | Nothing has moved. This has the least noise |
| Low | For most photos |
| High | If you still see ghosts. There can be more noise in these places |

To change it later, select the merged photo, and press ++ctrl+m++ again. Your edits stay.

## Keep the original photos

The new photo is only a small file, such as `DSC00412-HDR.rawpower`. It remembers which photos it was
made of, and how they fit together. The pixels are in a cache, and are made again if they are
missing.

!!! warning "Do not delete the photos it was made of"

    Keep them in the same folder, with the same names. Otherwise, the merged photo may not
    open any more. The app warns you if you move such photos to the trash.

Other apps cannot open this file. [Export](export.md) the photo to share it.
