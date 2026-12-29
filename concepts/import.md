# Concept: Import photos from a card or camera

> **Step 1 is built.** All recommendations in section 6 were accepted. Not tried with a real card
> or camera yet. The help is in `docs/guide/import.md`.

| Question | Answer |
|---|---|
| Does it make sense? | **Yes.** Today, you need a file manager before you can start. |
| Is it possible? | **Yes** for memory cards, USB sticks and cameras in the USB mode "Mass Storage". Most parts exist already. |
| And other cameras and phones? | **Possible, but much harder.** Better as a second step, see section 3. |
| Previews and deselecting? | **Yes, from the start.** For cards, it is cheap, as the list of photos already does the same. |

## 1. How it looks

```
┌ Import ──────────────────────────────────────────────────┐
│ From  [ SD card "Untitled" ⏷ ]                           │
│                                                          │
│ 212 photos · 180 new            [Select all] [None]      │
│ ┌──────┐ ┌──────┐ ┌──────┐ ┌──────┐ ┌──────┐             │
│ │ ☑    │ │ ☑    │ │ ☐    │ │ ☑    │ │ ☑    │             │
│ └──────┘ └──────┘ └──────┘ └──────┘ └──────┘             │
│                                                          │
│ To    ~/Pictures                             [Change…]   │
│ New folder  [ 2026-12-29            ]                    │
│                                                          │
│ 180 photos, 8.9 GB · 312 GB free    [Cancel] [Import]    │
└──────────────────────────────────────────────────────────┘
```

- **From:** all connected cards and sticks, and "Other folder…" for everything that is not found.
  If there is only one, it is chosen already. The list updates when you insert a card.
- **Photos:** all are selected at first, except those that are already in the target folder, or in
  one directly inside. Otherwise, a folder for each import would hide what was imported before.
- **To:** the folder is remembered. The name of the new folder can be left empty.
- **While copying:** the same dialog shows a progress bar with the photo, the amount and the time
  left. "Cancel" keeps the photos that are complete.
- **Afterwards:** the dialog closes and the folder opens. If a photo could not be copied, the dialog
  stays open and says which one and why.

**The button:** the panel can be as narrow as 170 points. "Open folder…", "Import…" and the gear do
not fit next to each other there, so "Import…" then moves to a second row.

## 2. What matters for safety

These are often the only copies, so this is more important than speed.

- **The card is only read.** Import never deletes or changes anything on it.
- **No half files:** each photo gets a temporary name until it is complete and its size is right.
- **Nothing is replaced.** A photo counts as already imported if the name, the size and the first
  128 KB are the same. Name and size are not enough, as RAW files of one camera can have the same
  size. Other photos with the same name get a number, as in the export.
- **Enough space** is checked before the start.
- **Finished means written:** the data is flushed to the disk before the app says that it is done.
- **The card is pulled out:** the import stops with a message. What is complete stays, and a second
  import continues with the rest.

Details that are easy to miss:

- Cameras spread photos over several folders, such as `DCIM/100MSDCF` and `101MSDCF`. Raw Power
  shows only one folder without those inside. So all photos go into **one** folder.
- A RAW photo and its JPEG are one picture in the dialog, and are copied together. They also get
  the same number, if one is needed.
- A `.rawpower.json` file next to a photo is copied, too, or its edits would be lost.
- Videos and HEIF photos are not copied, as the app cannot show them. The dialog says how many there are, so that
  nobody formats the card and loses them.

## 3. Which devices

| Device | How the computer sees it | Effort |
|---|---|---|
| SD card, USB stick, external disk | A normal folder | **Small** |
| Camera in the mode "Mass Storage" | A normal folder | **Small** |
| Camera in the mode "PTP" or "MTP" | Not a disk. GNOME offers a folder for it | **Large** |
| Phone with Android | Like a camera with "MTP" | **Large** |

The Sony A7 III should have "Mass Storage" in its menu for the USB connection. Please check this
with your camera, as it decides whether you need the second step at all.

Why "PTP" and "MTP" are harder on Linux, from the source code of GVfs, the part of GNOME that
provides these folders:

- With "PTP", opening a file first fetches **all of it**. Our trick of reading only the small preview
  inside a RAW file does not work. For 200 photos of 49 MB, the previews alone would transfer about
  10 GB. There is a separate request for previews, but it needs its own code.
- With "MTP", some devices do not allow normal reading at all, only copying whole files.
- Windows and macOS have no such folders. Each needs its own solution.

"Other folder…" may already work for some of these devices, but with slow previews.

## 4. How it works inside

| Part | Exists already | New |
|---|---|---|
| Finding devices | | A small part, probably with the library `sysinfo`. It knows disks on all three systems and their free space. |
| Finding photos | The search of a folder in `library.rs` | Also look inside folders |
| Previews | `Thumbnails` reads only the preview in a RAW file, and only for photos on screen | A second one for the dialog, which stops when copying starts |
| Grid with check marks | The cells in `library.rs` as a model | **The largest part** |
| Copying | The thread, progress and "Cancel" of `export.rs` as a model | Copying in blocks, for a smooth progress bar |
| Choosing the target, opening it | `open_dialog` and `open` in `main.rs` | Hardly anything |

- Everything that touches the card happens on other threads, as a broken card can block for
  seconds.
- One file is copied at a time. Several at once are usually not faster with a card.
- The flag "removable" of `sysinfo` only covers USB on Linux. So everything in `/run/media` and
  `/media` counts, too, where desktops show cards in a built-in reader.
- The tests can use normal folders in place of a card. Finding devices, and pulling out a card,
  must be tried by hand.

## 5. Steps

1. **Cards, sticks and "Mass Storage"**, with previews, deselecting and all of section 2.
2. **"Eject" when done**, and opening the dialog when a card is inserted, if wanted.
3. **"PTP" and "MTP"**, only if there is a need. This gets its own concept.

Not planned: renaming photos, sorting into folders by date, a second copy as a backup, and deleting
from the card.

## 6. Decisions for you

1. **Is it enough to start without "PTP" and "MTP"?** I recommend yes. A card reader is usually
   faster anyway.
2. **A new folder for each import?** I recommend yes, with today's date as a suggestion that you can
   change or empty.
3. **Wait in the dialog while copying?** I recommend yes, as you described. It is simpler, and there
   is little to do before the photos are there. Copying in the background could follow later.
4. **Leave out videos?** I recommend yes, with the note in the dialog.
