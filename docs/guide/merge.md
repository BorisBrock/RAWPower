# Merge photos

Some scenes do not fit into one photo. Take several, and merge them:

| Merge to | Your photos | The new photo |
|---|---|---|
| **HDR** | Have different exposures | Shows the bright sky and the dark ground |
| **Focus stack** | Have a different focus | Is sharp from front to back |

## Merge them

1.  Click the first photo in the list. Hold ++shift++ and click the last one. To add or remove
    a single photo, hold ++ctrl++ and click it.
2.  Press ++ctrl+m++, or right-click one of them and choose "Merge photos…".
3.  Choose "HDR" or "Focus stack". The app suggests one: HDR if the exposures differ.
4.  Click "Create HDR photo" or "Create focus stack".

You can go on working in the meantime. The list shows the progress, and the new photo appears
next to the others. It has a small symbol with "HDR" or "Focus" in its corner.

!!! tip "Similar photos"

    If the photos have a [box](rate.md#group-photos) around them, right-click one of them and
    choose "Select similar photos".

If a photo does not fit, it is left out, and the app tells you which one. This happens if it shows
something else, or if nearly all of it is white, black or blurred.

You can edit the new photo with the same tools as a RAW photo: rate it, crop it, use layers, and
export it. Only noise reduction is not available.

## HDR

Sometimes the sky is far brighter than the ground, and no single exposure shows both.

- Use the exposure bracketing of your camera, such as three photos with two stops between them.
- Change only the shutter speed. A different aperture would change what is sharp.
- A tripod is best, but not needed. The app aligns photos that were taken by hand.
- RAW photos give the best result. JPEGs work as well.

The new photo starts with [tone mapping](light-and-color.md#tone-mapping), which makes the bright
and the dark areas visible at the same time. Change its strength as you like. It also has less noise
than a single photo.

### Ghosts

Things that move between the photos, such as people, cars or leaves, could be visible several
times. "Remove ghosts" takes them from only one of the photos.

| Choice | When |
|---|---|
| Off | Nothing has moved. This has the least noise |
| Low | For most photos |
| High | If you still see ghosts. There can be more noise in these places |

To change it later, select the merged photo, and press ++ctrl+m++ again. Your edits stay.

## Focus stack

Close to a subject, such as an insect or a flower, only a thin part of it is sharp. Take many photos,
and move the focus a little each time. The app takes each part from the photo in which it is the
sharpest.

- Use the focus bracketing of your camera if it has it. Otherwise, turn the focus ring a bit after each
  photo, always in the same direction.
- Make small steps. The sharp parts of neighboring photos have to overlap.
- Use a tripod, and the same exposure for all photos.
- The subject must not move. Wind is a problem outdoors.
- Do not rename single photos. The app expects them in the order of their names.

The view gets a bit wider or narrower with the focus. The new photo shows the narrowest one. More
photos take longer: 31 photos with 17 megapixels took about half a minute on a laptop.

## Keep the original photos

The new photo is only a small file, such as `DSC00412-HDR.rawpower`. It remembers which photos it was
made of, and how they fit together. The pixels are in a cache, and are made again if they are
missing.

!!! warning "Do not delete the photos it was made of"

    Keep them in the same folder, with the same names. Otherwise, the merged photo may not
    open any more. The app warns you if you move such photos to the trash.

Other apps cannot open this file. [Export](export.md) the photo to share it.
