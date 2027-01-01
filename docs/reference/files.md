# Files and folders

## Your edits

Raw Power never changes a photo. Edits and ratings are saved in a small file next
to it:

```
DSC00412.ARW
DSC00412.ARW.rawpower.json
```

!!! warning "Keep both files together"

    If you move or copy a photo, take the `.rawpower.json` file with it. If you
    rename the photo, rename this file in the same way. Otherwise, the photo
    appears without edits.

- Include these files in your backup.
- Photos without edits and ratings do not have such a file.
- Other photo editors cannot read them.
- They also contain the masks of [layers](../guide/layers.md). With masks that the app has found,
  a file can have several hundred KB.
- If you have [removed objects](../guide/retouch.md#remove-objects), there is a second file, such as
  `DSC00412.ARW.rawpower.objects.json`, with what replaces them. Keep it with the photo as well.
  Without it, the objects are visible again.
- To remove all edits and the rating of a photo, close the app and delete these files.

??? example "What is inside"

    ```json
    {
      "edits": {
        "contrast": 25.0,
        "exposure": 0.4
      },
      "rating": 4,
      "version": 1
    }
    ```

If an [AI agent](../guide/ai-agents.md) has changed a photo, the file also has an entry `agent`.
It keeps what was there before, so that the agent can take its changes back.

## Variants

Each [variant](../guide/variants.md) has its own file with edits:

```
DSC00412.ARW
DSC00412.ARW.rawpower.json
DSC00412.ARW.variant-1.rawpower.json
```

Without the photo, a variant is not shown. If you rename the photo, rename the files of its variants
in the same way. To remove a variant, delete its file while the app is closed.

## Merged photos

A [merged photo](../guide/merge.md) is a small file with the ending `.rawpower`, such as
`DSC00412-HDR.rawpower`, `DSC00412-Focus.rawpower`, `DSC00412-Stars.rawpower`,
`DSC00412-Panorama.rawpower`, `DSC00412-Empty.rawpower` or `DSC00412-Lights.rawpower`. Keep
it in the same folder as the photos it was made of, and do not rename those. It has its own file with
edits, such as `DSC00412-HDR.rawpower.rawpower.json`.

## Files of the app

=== "Linux"

    | What | Where |
    |---|---|
    | Settings | `~/.config/raw-power/settings.json` |
    | Arrangement of the tools | `~/.config/raw-power/tools.json` |
    | Settings for the export | `~/.config/raw-power/export.json` |
    | Connection to Immich | `~/.config/raw-power/immich.json` |
    | Folder for imports | `~/.config/raw-power/import.json` |
    | Folders of the library, and the archive | `~/.config/raw-power/places.json` |
    | Last folder | `~/.config/raw-power/last-folder.txt` |
    | Tells AI agents that the app is open | `~/.config/raw-power/app.lock` |
    | Networks for noise reduction, masks and removing objects | `~/.local/share/raw-power/models` |
    | Your [LUTs](../guide/effects.md#luts) | `~/.local/share/raw-power/luts` |
    | Thumbnails | `~/.cache/raw-power/thumbnails` |
    | Denoised photos | `~/.cache/raw-power/denoised` |
    | Pixels of merged photos | `~/.cache/raw-power/merged` |
    | Copies of photos from the network | `~/.cache/raw-power/originals` |

=== "Windows"

    | What | Where |
    |---|---|
    | Settings | `%APPDATA%\raw-power\settings.json` |
    | Arrangement of the tools | `%APPDATA%\raw-power\tools.json` |
    | Settings for the export | `%APPDATA%\raw-power\export.json` |
    | Connection to Immich | `%APPDATA%\raw-power\immich.json` |
    | Folder for imports | `%APPDATA%\raw-power\import.json` |
    | Folders of the library, and the archive | `%APPDATA%\raw-power\places.json` |
    | Last folder | `%APPDATA%\raw-power\last-folder.txt` |
    | Tells AI agents that the app is open | `%APPDATA%\raw-power\app.lock` |
    | Networks for noise reduction, masks and removing objects | `%APPDATA%\raw-power\models` |
    | Your [LUTs](../guide/effects.md#luts) | `%APPDATA%\raw-power\luts` |
    | Thumbnails | `%LOCALAPPDATA%\raw-power\thumbnails` |
    | Denoised photos | `%LOCALAPPDATA%\raw-power\denoised` |
    | Pixels of merged photos | `%LOCALAPPDATA%\raw-power\merged` |
    | Copies of photos from the network | `%LOCALAPPDATA%\raw-power\originals` |

=== "macOS"

    | What | Where |
    |---|---|
    | Settings | `~/Library/Application Support/raw-power/settings.json` |
    | Arrangement of the tools | `~/Library/Application Support/raw-power/tools.json` |
    | Settings for the export | `~/Library/Application Support/raw-power/export.json` |
    | Connection to Immich | `~/Library/Application Support/raw-power/immich.json` |
    | Folder for imports | `~/Library/Application Support/raw-power/import.json` |
    | Folders of the library, and the archive | `~/Library/Application Support/raw-power/places.json` |
    | Last folder | `~/Library/Application Support/raw-power/last-folder.txt` |
    | Tells AI agents that the app is open | `~/Library/Application Support/raw-power/app.lock` |
    | Networks for noise reduction, masks and removing objects | `~/Library/Application Support/raw-power/models` |
    | Your [LUTs](../guide/effects.md#luts) | `~/Library/Application Support/raw-power/luts` |
    | Thumbnails | `~/Library/Caches/raw-power/thumbnails` |
    | Denoised photos | `~/Library/Caches/raw-power/denoised` |
    | Pixels of merged photos | `~/Library/Caches/raw-power/merged` |
    | Copies of photos from the network | `~/Library/Caches/raw-power/originals` |

You can delete any of these while the app is closed. It then starts with the
default settings, or makes the files again. The networks have to be downloaded again. The LUTs
have to be imported again.

## Immich

`immich.json` contains the address of your [Immich](../guide/export.md#export-to-immich) server and the
API key in plain text. On Linux and macOS, only your user account can read it. Do not share this file,
and delete the key in Immich if somebody else got it.
