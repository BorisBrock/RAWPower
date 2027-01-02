# Settings

Click the gear next to "Import…", or press ++ctrl+comma++. Changes apply at once.

## General

Theme
:   Dark or light. A neutral gray in both helps you to judge colors.

Accent color
:   Orange, green, blue, purple, pink or gray, for everything that is active.

Start
:   "Open the last folder" shows the folder you used last when the app starts, if it
    still exists. On by default.

## Folders

New photos
:   The folder where [imported photos](../guide/import.md) go. It is always in your
    [list of folders](../guide/folders.md).

Archive
:   The folder where [finished folders](../workflows/archive.md) go,
    and how they are named there. Changing it moves nothing.

Library
:   Folders with photos you already have, to see them in the list of folders, too. They can be on a
    [USB disk or a NAS](../workflows/disks.md). Adding one copies nothing, and removing one deletes nothing.

## Connections

Immich
:   The address and the API key of your own [Immich](https://immich.app) server, to
    [export photos to it](../guide/export.md#export-to-immich). "Test" checks both. The key
    is kept in [its own file](files.md#immich).

## Storage

Raw Power keeps some files so that photos open faster. "Clean" deletes them. Your
photos, edits and ratings are not affected.

| | Largest size | After cleaning |
|---|---|---|
| Thumbnails | 1 GB | Made again when you open a folder |
| Denoised photos | 4 GB | Denoised again when you open them, which takes a while |
| Merged photos | 4 GB | Merged again when you open them, which takes a while |
| Photos from the network | 20 GB | Copied again when you open their folder |

If they grow beyond that, the app removes some of them itself.

## Help

Links to the most important pages of this help. They open in your browser. ++f1++ opens
the help at any time.

## About

Shows the version, and links to the project and to the page for reporting problems.
