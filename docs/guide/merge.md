# Merge photos

Some scenes do not fit into one photo. Take several, and merge them:

| Merge to | Your photos | The new photo |
|---|---|---|
| **HDR** | Have different exposures | Shows the bright sky and the dark ground |
| **Focus stack** | Have a different focus | Is sharp from front to back |
| **Stars** | Show the same night sky, one after the other | Has much less noise, and sharp stars |
| **Panorama** | Are side by side, and overlap | Shows a wide view |

## Merge them

1.  Click the first photo in the list. Hold ++shift++ and click the last one. To add or remove
    a single photo, hold ++ctrl++ and click it.
2.  Press ++ctrl+m++, or right-click one of them and choose "Merge photos…".
3.  Choose "HDR", "Focus stack", "Stars" or "Panorama". The app suggests one: a panorama if the
    photos show different parts of a scene, HDR if the exposures differ, and stars if they are as
    long as at night.
4.  Click the button "Create…".

You can go on working in the meantime. The list shows the progress, and the new photo appears
next to the others. It has a small symbol with "HDR", "Focus", "Stars" or "Panorama" in its corner.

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

## Stars

Photos of the night sky have much noise, and with a long exposure, the stars become lines. Take many
short exposures instead. The app moves them so that the stars meet, and takes the average. With 10
photos, there is about a third of the noise, and faint stars become visible.

- Use a tripod, and do not touch the camera between the photos.
- Use the same exposure for all photos. Common are 5 to 20 seconds with a wide lens, an open aperture
  and a high ISO.
- Take at least 5 photos, better 10 to 30, without long breaks.
- Do not rename single photos. The app expects them in the order of their names.
- Choose RAW. The dark parts of JPEGs have lost too much.

The new photo shows the view of the photo in the middle of the series. Close to the edges, fewer photos
overlap, so there is a bit more noise. 10 photos with 24 megapixels took about half a minute on a
laptop.

| Option | What it does |
|---|---|
| **Sharp ground** | The ground stays where it is while the stars are moved. The app finds the ground by itself. Turn it off if there is only sky, or if your camera followed the stars |
| **Remove satellites and planes** | Leaves out what is bright in only one photo. This needs at least four photos |

To change them later, select the merged photo, and press ++ctrl+m++ again. Your edits stay.

Bright pixels of the sensor are removed as well, if there are at least five photos. You do not need dark
frames, and the app cannot use them.

!!! tip "Edit the new photo"

    It looks as dark as a single one. Raise "Exposure" and "Contrast" to bring out the Milky Way.

## Panorama

Some views are too wide for one photo. Turn the camera a bit after each photo, and merge them. The
app finds out how the camera was turned, makes the horizon level, and hides the seams.

- Let the photos overlap by about a third. Several rows work as well.
- Turn the camera, but do not walk. Otherwise, near things do not fit.
- Do not zoom. Holding the camera upright gives a higher picture.
- Use the same exposure and focus for all photos. Small differences in brightness are balanced.
- People or cars may move, but best not where the photos overlap.

| Option | What it does |
|---|---|
| **Shape: Automatic** | Chooses one of the next three, depending on how wide the view is |
| **Shape: Flat** | All straight lines stay straight. Only for views that are not wide |
| **Shape: Cylinder** | Upright lines stay straight, and others bend. For wide views, up to a full circle |
| **Shape: Sphere** | For views that are both wide and high |
| **Crop the borders** | Leaves out the uneven edges. Otherwise, they are black where no photo is |

To change them later, select the panorama, and press ++ctrl+m++ again. Your edits stay, but the crop
and masks may need to be moved, as the picture has another shape.

The [lens correction](lens.md) is part of the panorama, so you cannot change it afterwards. A panorama
has at most 16,000 pixels per side and 100 megapixels. Larger ones are made smaller. 6 photos with 24
megapixels took less than half a minute on a laptop.

## Keep the original photos

The new photo is only a small file, such as `DSC00412-HDR.rawpower`. It remembers which photos it was
made of, and how they fit together. The pixels are in a cache, and are made again if they are
missing.

!!! warning "Do not delete the photos it was made of"

    Keep them in the same folder, with the same names. Otherwise, the merged photo may not
    open any more. The app warns you if you move such photos to the trash.

Other apps cannot open this file. [Export](export.md) the photo to share it.
