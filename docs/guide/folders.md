# Switch between folders

The button at the top left shows the name of the open folder. Click it, or press ++l++, to
see all your folders.

- **Click a folder** to open it. If there are only other folders in it, it unfolds.
- **Click the small arrow** to look inside without opening a folder.
- **Type a part of the name** to find a folder, no matter how deep it is. ++enter++ opens the
  first one.
- **"Recent"** has the last folders you opened from elsewhere. The plus adds one to your
  library.
- **"Open other folder…"** or ++ctrl+o++ opens any folder.

Folders that start with a year or a date are at the top, the latest first.

## Your library

The library is simply the list of folders that you see there. The folder for
[imported photos](import.md) is always part of it. Do you already have folders with photos? Add
them, too:

1.  Open the settings with ++ctrl+comma++, and choose "Folders".
2.  Click "Add folder…" and choose the one that contains all the others.

Nothing is copied or moved, and removing a folder from the library deletes nothing. You can have
as many as you like, such as one for RAW photos and one for finished pictures.

## USB disks and network folders

Folders of the library can also be on a USB disk or a NAS. If it is not there, the list says
"not connected".

For a network folder, you can type its address in the settings, such as `smb://server/photos`. On
Windows, it is `\\server\photos`.

!!! note "On Linux"

    Addresses with `smb://` need the desktop GNOME, or another one that uses GVfs. If the folder
    needs a password, open it once in your file manager and let it remember the password. Raw
    Power then connects it by itself. On other desktops, connect the share as a normal folder first,
    for example in `/etc/fstab`, and add that one.

Opening RAW photos over a network can take much longer than from a local disk.

## Use two computers

Edits and ratings are saved [next to the photos](../reference/files.md#your-edits). So two computers
that open the same network folder see the same edits. The library itself is separate on each one.

- When you return to the window, the app shows edits that were made on the other computer.
- **Did both change the same photo?** Then your edits become a [variant](variants.md), and the photo
  has those of the other computer. A message tells you. Nothing is lost.
- New photos and ratings of the other computer appear when you open the folder again.
