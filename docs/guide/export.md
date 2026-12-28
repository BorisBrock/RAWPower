# Export

Exporting saves a photo with all its edits as a new file, for example to share or
print it. The original stays as it is.

1.  Click "Export…" above the photo, or press ++ctrl+e++.
2.  Choose "This photo", or all photos in the list. To export only the best ones,
    [filter](rate.md#filter) the list by stars first.
3.  Check the settings, and click "Export" or press ++enter++.

You can go on editing in the meantime. The progress is shown below the list of
photos. If you start another export, it waits until the first one is finished.

The app remembers all settings. For the next photo, ++ctrl+e++ and ++enter++ are
enough.

## Which format?

| Format | Good for |
|---|---|
| JPEG | Everything: sharing, websites, photo labs |
| JPEG XL | Best quality for its size, if your apps can open it |
| AVIF | Small files for websites. Exporting takes longer |
| TIFF | Editing in other apps and printing, without any loss |
| PNG | The same, if an app cannot open TIFF |

TIFF and PNG can have 16 bits, which leaves more room for further edits. All files
use the color space sRGB.

A **quality** of 90 looks like the original. Lower it for smaller files. The numbers
mean something else for each format, so the app remembers one for each.

## Size and sharpening

"Full size" keeps all pixels. "Long edge" limits the longer side of the photo:

| Long edge | Good for |
|---|---|
| 2048 px | Social media and messages |
| 3840 px | Filling a 4K screen |

Smaller photos are never enlarged.

**Sharpening** is applied last, for the size of the new file, and in addition to
the [sharpening of the photo](detail.md#sharpen). "Low" makes up for
what is lost when a photo is made smaller. Use "Standard" or "High" for prints.

## Where the files go

"Next to the photos" puts them into a subfolder. Clear its name to put them right next
to the photos. "Other folder" always uses the same folder.

If there is already a file with the same name:

- **Add a number** keeps both: `DSC00412.jpg` and `DSC00412-2.jpg`.
- **Overwrite** replaces the old file. Files right next to the photos are never
  replaced, as they could be originals from your camera. They get a number.
- **Skip** exports only what is missing.

## Camera data

The new file contains what the camera has saved, such as the lens, the exposure and
the date. "Without location" leaves out where the photo was taken, which is a good
idea for photos you publish. "None" leaves out everything.
