# Use several computers

Edits and ratings are saved [next to the photos](../reference/files.md#your-edits). So every computer that
opens the same folder sees the same edits. There is no catalog to carry along, and no account.

## With a NAS

This is the most comfortable way. Each computer keeps its new photos, and all share one archive.

```
 Laptop                         NAS                          PC
 New photos  ── archive ──▶  Photos + edits  ◀── archive ──  New photos
```

**Set it up:** choose the same [network folder](disks.md#network-shares) as the archive on each computer. Also
choose the same "Place", so that all folders are named in the same way.

| When | What you do |
|---|---|
| On a trip | Import and edit on the laptop. You need no network |
| Back home | [Move the folder to the archive](archive.md#move-a-folder-to-the-archive) on the laptop |
| At the PC | Open it from the archive, and go on. All edits and ratings are there |
| Before the next trip | [Move the folder back](archive.md#move-a-folder-back) to the laptop if you need it |

A folder does not have to be finished for this. The archive is simply the place that all computers can see.

## With a USB disk

Put the archive on the disk, and choose it as the archive on each computer. Only the computer with the disk
sees the photos. [Eject it](disks.md#usb-disks) before you unplug it.

You can also carry a single folder: copy it to the disk, and open it there on the other computer. Then there are
two copies, and edits in one do not appear in the other. Decide which one you go on with.

## With a tool that syncs folders

Tools such as Syncthing can keep a folder the same on two computers. This works, as edits are normal files. But
use only one computer at a time, and let the tool finish before you switch. Otherwise, it may keep only the
edits of one of them.

## Two computers at the same time

This works in a network folder:

- **Edits** of the other computer appear when you return to the window.
- **New photos and ratings** appear when you open the folder again.
- **Did both change the same photo?** Then your edits become a [variant](../guide/variants.md), and the photo
  has those of the other computer. A message tells you. Nothing is lost.

Before you move a folder to or from the archive, open another one on the other computers.

## What each computer has for itself

- **The library, the archive and all settings.** Set them up on each one.
- **Your [LUTs](../guide/effects.md#luts).** Import the same ones everywhere. Otherwise, photos that use them look
  different.
- **The networks** for AI noise reduction, masks and removing objects. Each computer downloads them once.
- **Folders that are not in the archive.** The others cannot see them.

Use the same version of Raw Power everywhere. An older one may
[not open the edits](../reference/troubleshooting.md#my-edits-are-gone) of a newer one. It does not
overwrite them.
