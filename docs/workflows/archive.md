# Archive folders, and get them back

The archive is one folder for all finished work. It can be on this computer, a [USB disk or a
NAS](disks.md). New photos stay on your fast disk while you work on them. After that, the app moves them away
for you, and you still find them in the same list. Using it is up to you.

## Set it up

Open the settings with ++ctrl+comma++, choose "Folders", and choose a folder under "Archive". You can also skip
this: the app asks when you move the first folder.

The archive is part of your [library](library.md). The folder for new photos cannot be inside of it.

## Move a folder to the archive

1.  Open the list of folders with ++l++.
2.  Move the pointer to a folder, and click the archive icon at the right.
3.  Check the name, and click "Move".

You can go on working meanwhile, also in this folder. Edits, ratings, exports and all other files in it
move along.

**Rejected photos** do not move along. They go to the trash, with their edits and the JPEG copies of the camera.
To keep them, turn on "Also move rejected photos" before you click "Move". You only see it if there are any.

- A rejected photo still moves along if you keep a [variant](../guide/variants.md) of it, or a
  [merged photo](../guide/merge.md) that needs it.
- Network folders have no trash. If you move a folder from there, its rejected photos stay in the old folder.

!!! note "There is no archive icon?"

    Only folders *inside* of one in your library have it. Folders under "Recent" do not, and neither do those
    you have added yourself. Add the folder that contains them. While one folder is being moved, you cannot
    start with the next one.

## Your photos are safe

1.  All files that move along are copied to the archive, and read again to compare them.
2.  Only when all are the same does the folder appear in the archive.
3.  Only then does the old folder go to the trash. You free the space by emptying the trash.

- **If you close the app too early**, or the NAS disappears, the old folder stays as it is. The app asks later
  whether to continue. It does not copy again what is there already.
- **If you cancel**, the copy is deleted, and the old folder stays.
- **On Linux and macOS**, nothing has to be copied if both folders are on the same disk. It only takes a moment.

Something does not work? See
[Troubleshooting](../reference/troubleshooting.md#a-folder-cannot-be-moved-to-the-archive).

## Names of folders

"Place" tells where a folder goes. For a folder "Coast" from 2026:

| Place | Folder in the archive |
|---|---|
| Name | `Coast` |
| Year - Name | `2026 - Coast` |
| Year / Name | `2026/Coast` |
| Year / Year - Name | `2026/2026 - Coast` |
| Own… | What you write, with `{year}`, `{month}`, `{date}` and `{name}` |

The year is the one of the first photo. If the name starts with a year already, it is not added again.

## Use archived photos

Open them from the list, and edit, rate and export them like all others. You do **not** have to move a
folder back for this. The disk or the NAS only has to be connected.

The archive icon marks the archive in the list. It is also next to archived folders in the search, and next to the
name at the top left if the open folder is archived.

## Move a folder back

Do this if you need a folder without the archive, such as on a trip, or if you want to work on it for longer.

1.  Open the list with ++l++, and find the folder in the archive.
2.  Click the archive icon at the right of it, and then "Move".

It moves to your folder for new photos, with all edits and rejected photos. The files are copied and compared in the same way.
When you are done, move it to the archive again.

!!! warning "The folder is then only on this computer"

    It is no longer in the archive, so your [other computers](computers.md) do not see it either. And
    network folders have no trash: the folder on the NAS is deleted for good, after all files were copied
    and compared.

## Change the archive

You can choose another folder in the settings at any time. The old one stays in your library, and
nothing is moved. To take your photos along, such as from a USB disk to a NAS:

1.  Copy everything in the old archive to the new one, in your file manager.
2.  Choose the new one in the settings.
3.  Look at a few folders. If all is well, remove the old one from the library.

## It is not a backup

A folder in the archive is there only once. If the disk breaks, the photos are gone. Make a copy of the
archive on another disk regularly.
