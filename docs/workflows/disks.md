# USB disks and network shares

Your photos do not have to be on this computer. You can open any folder on a USB disk or a NAS, add it to the
[library](library.md), or use it as the [archive](archive.md).

| | This computer | USB disk | Network share |
|---|---|---|---|
| Speed | Fastest | Good with an SSD, slower with a hard disk | Slow at first, then fast through [copies](#the-cloud-on-a-photo) |
| On a trip | Yes | Yes, if you take it along | No |
| Several computers | No | One after the other | At the same time |
| Good for | New photos | Archive for one person | Archive for all computers at home |

## USB disks

1.  Connect the disk.
2.  Open the settings with ++ctrl+comma++, and choose "Folders".
3.  Click "Add folder…" under "Library", or "Choose folder…" under "Archive".

If the disk is not connected, its folder stays in the list and is gray. Connect it again, and open the list
once more.

- **Before you unplug it,** open a folder on another disk, and wait until nothing is being moved or exported.
  Then eject the disk in your system.
- **On Windows,** a disk can get another letter, and the app does not find the folder any more. Give it
  a fixed letter in the Disk Management of Windows.
- **On Linux,** the place depends on the name of the disk. If you have several disks, give each its own name.
- **Memory cards** are for the camera. [Import](../guide/import.md) their photos instead of editing on
  them.

## Network shares

Raw Power opens folders of a NAS or another computer that are shared with SMB, the usual way on Windows.

1.  Open the settings with ++ctrl+comma++, and choose "Folders".
2.  Type the address under "Library" or "Archive":

    === "Linux"

        `smb://server/photos`

    === "Windows"

        `\\server\photos`

    === "macOS"

        Connect the share in the Finder first. Then choose its folder.

3.  Click "Add" or "Use".

An address always has the server **and** the name of the share. Folders inside can follow, such as
`smb://server/photos/archive`. You need the right to write there, as your edits are saved next to the
photos.

!!! note "Shares with a password"

    Open the share once in your file manager, and let it remember the password. Raw Power never asks for it,
    and does not save it.

!!! note "On Linux"

    Addresses with `smb://` need the desktop GNOME, or another one that uses GVfs. Raw Power then connects the
    share by itself. On other desktops, connect it as a normal folder first, for example in `/etc/fstab`,
    and add that one.

### The cloud on a photo

Reading a RAW photo from a network can take many seconds. So when you open a network folder, the app
copies its photos to this computer in the background. It begins with those next to the open one.

A small cloud means that a photo **is not on this computer yet**. You can edit it, but opening it takes a
moment. Once the cloud is gone, it opens as quickly as any other.

- These are only copies to work faster. Your edits are always saved in the network folder.
- They do **not** help without the network. To work on the road,
  [move the folder back](archive.md#move-a-folder-back) before you leave.
- They take up to 20 GB, and the oldest are deleted by themselves. You can
  [delete them](../reference/settings.md#storage) at any time.
- Very large folders are only copied in part, and nothing is copied if your disk is almost full.

!!! tip "Use the address"

    The app only makes copies if you add the share by its address. A share with a drive letter such as `Z:`, or
    from `/etc/fstab`, looks like a normal disk to it, and so do all shares on macOS. This works as well, but opening photos takes longer.

## If it is not there

The list says "not connected" or "not found". Your other folders work as usual. Check the disk or the server,
and open the list again. More help is in
[Troubleshooting](../reference/troubleshooting.md#a-network-folder-does-not-open).
