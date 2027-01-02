# Export

Exporting saves a photo with all its edits as a new file, for example to share or
print it. The original stays as it is. Instead of saving a file, you can also send the
photo to your own [Immich](#export-to-immich) server.

1.  Click "Export…" above the photo, or press ++ctrl+e++.
2.  Choose which photos to export:
    - "This photo" is the one you see.
    - "All selected photos" are those you have selected in the list. To select several, hold
      ++ctrl++ and click each of them, before you open the dialog.
    - The last choice is all photos in the list. To export only the best ones,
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
the [sharpening of the photo](detail.md#sharpen). "Standard" makes up for
what is lost when a photo is made smaller. Use "High" for prints, and "Low" for a softer look.

## Where the files go

"Next to the photos" puts them into a subfolder. Clear its name to put them right next
to the photos. "Other folder" always uses the same folder.

If there is already a file with the same name:

- **Add a number** keeps both: `DSC00412.jpg` and `DSC00412-2.jpg`.
- **Overwrite** replaces the old file. Files right next to the photos are never
  replaced, as they could be originals from your camera. They get a number.
- **Skip** exports only what is missing.

## Export to Immich

[Immich](https://immich.app) is a server for photos that you run yourself. Raw Power can
send the finished photos there. You need Immich 3 or newer.

### Set it up

You only do this once. It needs the address of your server and an **API key**, which is like a
password for a single app.

1.  In the export dialog, choose "Immich" next to "Export to", and click "Set up…". It is
    also in the [settings](../reference/settings.md#connections).
2.  Enter the address of your server, as in your browser.
3.  Click "Create a key…". Your Immich opens in the browser, with the API keys in the
    settings of your account. If not, click your picture at the top right there, then "Account
    Settings" and "API Keys".
4.  Create a new API key. Give it a name such as "Raw Power", and select only these four
    permissions:

    | Permission | What it is for |
    |---|---|
    | `asset.upload` | Sending photos |
    | `album.read` | Finding your album by its name |
    | `album.create` | Creating a new album |
    | `albumAsset.create` | Adding photos to an album |

5.  Immich shows the key only once. Copy it into the field "API key" in Raw Power.
6.  Click "Test". It says "Connected to Immich", or what is wrong.

!!! tip "Do not select all permissions"

    With only these four, the key cannot be used to view, download or delete your photos,
    even if somebody else gets it. You can delete the key in Immich at any time.

If you never use albums, `asset.upload` is enough. "Test" then still names the other three.

### Send photos

Choose "Immich" next to "Export to", and export as usual. Format, size, sharpening and camera data work as for files. JPEG
is the best choice, as every browser can show it.

**Album:** choose "None", or enter a name. If you already have an album with this name,
the photos are added to it. Otherwise, it is created. The dialog tells you which. It
suggests the name of the folder with your photos. Albums that others share with you
are not used.

Good to know:

- If exactly the same photo is in Immich already, it is not sent again, but still added to
  the album.
- If you edit a photo and export it again, Immich gets a **second photo**. Delete the old
  one there if you do not need it.
- If the server cannot be reached, nothing is lost. Click "Try again" below the list of
  photos, before you close the app.
- Only the finished photo is sent, never the original.

## Camera data

The new file contains what the camera has saved, such as the lens, the exposure and
the date. "Without location" leaves out where the photo was taken, which is a good
idea for photos you publish. "None" leaves out everything. Immich then sorts the photo by
the time of the export.
