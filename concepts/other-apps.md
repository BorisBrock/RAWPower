# Concept: Library, albums, moving from other apps, and Immich

> **Background only.** How others work, and what other tools do, with sources from December 2026. What we want
> to build is in [library.md](library.md), which replaces sections 4, 5, 8 and 9 here. Immich is built, see
> [immich.md](immich.md).

| Question | Answer |
|---|---|
| Can we support people with a big collection? | **Yes**, and without a catalog like the one in Lightroom. Our files next to the photos are the better base. |
| Does your workflow change? | **No.** Opening a folder stays the start. The library is empty and out of the way until you add a folder to it. |
| Albums? | **Yes**, but only after a library, as an album over a single folder is hardly more than a filter. |
| Moving from Lightroom? | **Ratings, albums and copies: yes. Edits: only roughly**, and better after version 1.0. |
| Moving from Capture One? | **Sessions open today**, as they are folders. Ratings through XMP. Edits: no. |
| Immich? | **Yes, soon.** Useful for you, too, and independent of the rest. |
| Network shares? | They should mostly work already. A few **weak points** need a fix, see section 6. |

**I recommend this order:** network shares, Immich, folder panel, ratings from XMP, library with
albums, Lightroom catalog. Each step is useful alone, so you can stop after any of them.

## 1. How people work

I found no real survey, only guides and forums. So this shows common ways, not how many use them.

| | Session (you) | One big catalog | Archive on a NAS | Phone and family |
|---|---|---|---|---|
| **Typical for** | Trips, single jobs | Hobby over many years, weddings | Several computers, large collections | Photos should end up on all phones |
| **Photos are in** | One folder per shoot | Folders by year and date | The same, on a share | Immich or a cloud |
| **RAW files after editing** | Deleted or on a HDD | Kept, and edited again years later | Kept | Often kept |
| **Finds photos by** | Folder | Date, stars, keywords, albums | The same | Date, person, album in Immich |
| **Tools** | Capture One sessions, Raw Power | Lightroom, Capture One catalogs, darktable | The same, with a local catalog | Any, plus Immich |
| **Missing in Raw Power** | Hardly anything | Everything above one folder | Safe handling of shares | Upload |

All of them share the middle part: import, choose, edit, export. We have that. What differs is
**what happens before and after**. So we need no second app mode, only more around the same core.

## 2. What catalogs and albums are

- **A catalog** is a database with everything the app knows: where each photo is, its edits, stars
  and keywords. In Lightroom, a photo does not exist until it is imported. The photos themselves
  usually stay in normal folders.
- **A folder** is a real place on the disk. A photo is in exactly one.
- **An album** is a list of photos. Lightroom calls it a "collection". A photo can be in many, and
  takes no extra space. Examples: "Best of 2026", "Calendar", "For grandma".
- **A smart album** is a saved search, such as "4 stars or more, taken with the 35 mm lens". It
  fills itself.

**What is good about catalogs:** all photos in one view, quick search over years, albums, and photos
on disconnected disks stay visible.

**What people complain about:**

- Moving a photo in the file manager breaks its link.
- The database is one big thing that can break. Lightroom refuses to keep it on a network drive, and
  Capture One recommends to keep it on the computer.
- You are locked in: without the app, the edits are gone.

## 3. How the others do it

| | Lightroom Classic | Capture One | darktable | RapidRAW | Raw Power today |
|---|---|---|---|---|---|
| **Truth is in** | Catalog | Catalog, or session folder | Database and XMP files | `.rrdata` file next to each photo | `.rawpower.json` next to each photo |
| **Import needed** | Yes | Only for catalogs | Adding a folder | Adding a folder, nothing is copied | No |
| **All photos in one view** | Yes | Catalogs | Yes | Yes | No |
| **Albums** | Yes, also smart | Yes, also smart | Tags and searches | Yes, also smart | No |
| **Database on a NAS** | Refused | Not recommended | Not checked | Only the photos | There is none |
| **Reads other catalogs** | Not checked | Lightroom, basic edits only | Lightroom XMP | Lightroom, Capture One, darktable, digiKam | No |

**RapidRAW** is closest to us. It started with folders, too, and added a library later. What we can learn:

- **The database is only a fast copy.** All edits, stars and keywords are in the files next to the
  photos. If the database is lost, the app builds it again. This avoids most problems of section 2.
- **Shares** work like local folders, but are only checked about once a minute. Moving to the trash
  mostly fails there, so it asks before deleting for good.
- **Disconnected disks:** photos stay visible with a small badge, but cannot be opened.
- **Its weak point:** albums are in one file with full paths. Photos moved in a file manager drop
  out of their albums, and so do all of them on another computer. We can do better.
- **It has grown big:** two-way sync with Lightroom with a plugin, a keyword tree, a search language,
  video, an Immich browser. I would not follow. Much of it needs care forever.

## 4. The idea: a library made of folders

> The files next to the photos stay the only truth. The library just remembers which folders
> belong to it, and keeps a fast copy for searching.

```
┌ Library ─────────────┐┌ 1,204 photos ─────────────────┐
│ ▸ All photos         ││ ★★★+ · 2026 · Sony A7 III   ✕ │
│                      ││ ┌──────┐ ┌──────┐ ┌──────┐    │
│ FOLDERS            + ││ │      │ │      │ │      │    │
│ ▾ Pictures           ││ └──────┘ └──────┘ └──────┘    │
│     2025             ││ ┌──────┐ ┌──────┐ ┌──────┐    │
│   ▾ 2026             ││ │      │ │      │ │      │    │
│       2026-12-29     ││ └──────┘ └──────┘ └──────┘    │
│ ▸ NAS     (offline)  ││                               │
│                      ││                               │
│ ALBUMS             + ││                               │
│   Best of 2026       ││                               │
│   Calendar           ││                               │
│                      ││                               │
│ RECENT               ││                               │
│   Thailand           ││                               │
└──────────────────────┘└───────────────────────────────┘
```

- **The panel can be closed**, and is closed at first. "Open folder…" and "Import…" stay as they are.
- **Adding a folder** changes, moves and copies nothing. Removing it deletes nothing.
- **Your workflow** gets "Recent" for free, and nothing else.

### What is saved where

| What | Where | If it is lost |
|---|---|---|
| Edits, stars, rejected, later keywords | Next to the photo, as today | Really lost, so it stays with the photo |
| Search data: date, camera, lens, stars | A database on this computer, never on a share | Is built again |
| Folders of the library | Settings | Added again with a few clicks |
| Albums | One small file for each album | Really lost. So: readable, easy to back up |

**Albums that survive moving:** an album saves the folder of the library and the path **inside** it,
such as "Pictures" and `2026/Thailand/DSC00412.ARW`, plus the size and the capture time. If the library
moves to another disk or computer, you only point "Pictures" to the new place. If a single photo was
moved, the app looks for the same name, size and time.

### What has to change

- **The list knows only one folder.** `scan` reads it in one go, without the folders inside, and
  sorts by name. "All photos" needs folders inside, sorting by capture time, and
  up to 100,000 entries. This is the largest part.
- **Actions on "the folder"** need a new look. "Move rejected to trash…" moves **all** rejected photos
  of the folder. In an album or "All photos", this could be thousands. It must only mean what is
  shown, and say from how many folders.
- **Grouping** compares neighbours of a whole folder. In "All photos", only time and location make sense.
- **Changes from outside** are not noticed today. The library needs a check when it is opened, and "Read again".
- **HEIF and videos** are not shown. People with one big collection often have both from their phone.
  The library should say how many files it leaves out, as the import does.

## 5. Moving from other apps

### What comes along

| | Lightroom, through XMP | Lightroom, from the catalog | Capture One, through XMP |
|---|---|---|---|
| Photos and folders | Yes, they stay where they are | Yes | Yes |
| Stars | Yes | Yes | Yes |
| Rejected | No, not in XMP | Yes | No such flag |
| Keywords, color labels | Once we have them | Once we have them | Once we have them |
| Albums | No | Yes | No |
| Virtual copies | No | Yes, as [variants](variants.md) | No |
| Edits | Roughly | Roughly | No |

- **XMP** is a small text file next to the photo, which many apps read. In Lightroom, it is off
  by default. You select all photos and save the metadata to files once. Capture One has "Sync Metadata".
- **The Lightroom catalog** is an SQLite database. Its structure is not documented, but well known. We
  would only read a copy of it, and never write to it.
- **Capture One's files** are not documented either, and few people would gain from it. I would not
  start with them.

### Edits: be honest

Every app calculates differently. "Highlights −40" in Lightroom looks different from −40 here.

| Can be converted well | Only roughly | Not at all |
|---|---|---|
| Crop, straighten | Exposure, white balance, contrast, highlights, shadows, curves, color mixer, vignette | AI masks, removed spots, camera profiles, presets of others |

Others have the same limits: Capture One takes over only crop, white balance, exposure, contrast and
saturation from Lightroom. RapidRAW calls its result "a close starting point", and has it off by default.

**My advice in the help would be:** export the finished photos from Lightroom once as JPEG or TIFF.
Those keep their look forever. Take the RAW files with stars and albums to Raw Power, and edit anew only
what you need again.

**Why later:** our tools may still change their look before 1.0. Converted edits would then change,
too, for thousands of photos at once.

### The way back

People only move if they can leave again. So Raw Power should be able to **write** stars to XMP,
as a setting that is off by default. Existing XMP files contain the edits of other apps. We must change
only our own entries and keep everything else, which needs careful tests.

Two traps: Lightroom names the file `DSC00412.xmp`, darktable `DSC00412.ARW.xmp`. We should read both. And some
apps store "rejected" as −1 stars. Which ones must be tried with real files.

## 6. Network shares

A connected share looks like a folder, so opening, editing and exporting should work today. **I have
not tried it.** The code shows these weak points:

| Problem | Where | Fix |
|---|---|---|
| If the NAS is off, **the window can freeze**, even at the start, as the last folder is checked on the thread of the interface | `start_folder` and `open` in `main.rs` | Check on another thread. **Small** |
| Some NAS cannot confirm that a file is written. **Saving edits then fails** | `write` in `sidecar.rs`, `sync_all` | Go on if the system says "not supported". **Small** |
| **No trash** on shares in Windows. Rejected photos stay, with an error for each | `trash` in `sidecar.rs` | Offer once to delete them for good, with a clear question. **Small** |
| Without the NAS, there are **no thumbnails**, though they are cached here. Their name needs the size and time of the photo | `cache_name` in `thumbnails.rs` | Take both from the database. **Comes with the library** |
| Two computers edit the same photo: **the last one wins** without a message | `sidecar.rs` | Notice that the file has changed, and ask. **Medium** |

Good already: thumbnails are cached on the computer, and saving does not block the window.
RAW files of 50 MB take a moment to open over Wi-Fi. The better way is to edit locally and archive later, which
is what you do.

**Connecting to a share ourselves** (address, user, password) is not worth it. Windows, GNOME and KDE do it well.

## 7. Export: more than a file

| Target | Worth it? | Why |
|---|---|---|
| **Presets**, such as "Web", "Print", "Immich" | **Yes, first** | Useful for all, and needed as soon as there are several targets |
| **Immich** | **Yes** | Open, documented, no company in between. Fits people who like this app |
| **NAS, Nextcloud, Dropbox, Syncthing** | **Works today** | They are folders. Only the help needs a page |
| **Run a command after the export** | **Later** | Covers everything else for people who can write a script |
| **Google Photos, Flickr, Instagram** | **No** | Each needs a registered app and care forever, and the rules change often |
| **Archive a shoot** | **Good idea for you**, see below | |

### Immich

```
 Export to   ( Folder )  (•) Immich
 Album       [ Thailand 2026            ⏷ ]   or a new one
 Format      [ JPEG ⏷ ]   Quality [ 90 ]
```

- **Setup:** the address and an API key in the settings, and a "Test" button.
- **The key gets few rights:** `asset.upload`, `album.read`, `album.create`, `albumAsset.create`. So Raw Power
  could not delete or even download anything.
- **How it works:** the export writes to a temporary file, as today, then sends it and adds it to the album.
  Everything runs on the thread that exports already. Immich recognizes a file it already has.
- **Exporting again after a change:** Immich cannot replace a photo any more. At first, there would be a second
  one next to the old one, and the dialog must say so. Later: upload, copy albums and favorites to the new one,
  then delete the old one. That needs the right to delete.
- **Versions:** the upload has changed. Version 2 requires `deviceAssetId` and `deviceId`, version 3 and the
  current version 4 no longer know them. We have to choose what we support, and test with a real server.
- **The key is a secret.** The keychain of the system is best. Otherwise, a file that only you can read, and never the
  normal settings.
- **If the server is away:** the photos stay in the queue, and a message offers "Try again".
- **Only the finished photo** is uploaded, not the RAW file. Browsing Immich and editing from there would be a
  much bigger feature, which I would leave out.

**Important:** the readme promises that "Raw Power never uploads your photos". This has to become "only if you
set up Immich". The help and the website may need the same change.

### Archive a shoot

Your last step happens outside of the app today. "Archive folder…" could copy a folder with all edits to
a HDD or NAS, compare each file, and only then offer to move the local one to the trash. Most of it exists in
`import.rs`, which already copies safely. If the archive is part of the library, **the shoot stays findable and
can be edited again**. This connects your workflow with that of the collectors.

## 8. Steps

| # | Step | Effort | Who gains |
|---|---|---|---|
| 1 | **Make shares safe:** the first three rows of section 6 | Small | Everyone with a NAS |
| 2 | **Export presets and Immich** | Medium | You, families |
| 3 | **Folder panel:** recent folders, pinned folders and those inside | Medium | Everyone |
| 4 | **Read stars from XMP**, then write them as an option | Small, then medium | People who switch, or use two apps |
| 5 | **Archive a shoot** | Medium | You |
| 6 | **Library:** all photos, search, database | **Large** | Collectors |
| 7 | **Albums**, then smart albums | Medium | Collectors |
| 8 | **Lightroom catalog:** stars, rejected, albums, virtual copies | Medium | People who switch |
| 9 | **Lightroom edits**, roughly | Medium | The same, after 1.0 |

- Steps 1 to 5 need no database. After them, we can see whether people ask for the rest.
- Step 6 is the big decision. It gets its own concept, with a test of 100,000 photos first.
- Steps 6 and 8 both need SQLite, so it is only one new library.
- **Keywords and color labels** are not planned here. If people who switch miss them, they fit after step 7.

**Not planned:** a catalog as the only truth, two-way sync with Lightroom, videos, several users at once, faces and
maps. Immich already does the last two well.

**Will everyone be happy?** No. Who needs print modules, tethering or a team catalog stays with the
others. But the first three workflows of section 1 would work from start to end, and the fourth up to Immich.

## 9. Decisions for you

1. **A library of folders instead of a catalog?** I recommend yes. It keeps what makes the app simple.
2. **Start with steps 1 and 2?** I recommend yes. They are useful for you, and need no decision about the rest.
3. **Immich: only version 3 and newer?** I recommend it, as it saves code for old servers. But if your own server
   is older, we should support that.
4. **Lightroom edits only after 1.0?** I recommend yes.
5. **Write XMP by default?** I recommend no, as it puts a second file next to each photo and could surprise people.
6. **Do you want "Archive a shoot"?** You know best whether you would use it.

## Sources

- RapidRAW: [library](https://www.getrapidraw.com/docs/interface/library-view),
  [albums](https://www.getrapidraw.com/docs/library/albums),
  [other apps](https://www.getrapidraw.com/docs/library/other-apps),
  [Immich](https://www.getrapidraw.com/docs/workflows/immich),
  [shares](https://www.getrapidraw.com/docs/troubleshooting/file-issues),
  [why it has a library](https://www.getrapidraw.com/blog/photo-library)
- Lightroom: [catalog on a NAS](https://community.adobe.com/t5/lightroom-classic-discussions/problem-with-using-lr-catalogue-via-nas-server/td-p/11567714),
  [what is not in XMP](https://asktimgrey.com/2024/05/10/preventing-the-loss-of-collections/),
  [structure of the catalog](https://www.seachess.net/notes/dive-into-lightroom-catalogues/),
  [one catalog or several](https://www.lightroomqueen.com/one-or-multiple-catalogs/)
- Capture One: [sessions and catalogs](https://support.captureone.com/hc/en-us/articles/30041173920029-Sessions-vs-Catalogs-in-Capture-One-how-they-work-and-where-to-store-them),
  [what it takes from Lightroom](https://support.captureone.com/hc/en-us/articles/360006595157-How-to-Import-a-Lightroom-Catalog-into-Capture-One),
  [XMP](https://support.captureone.com/hc/en-us/articles/360002544898-Metadata-in-XMP-sidecar-files)
- darktable: [reading XMP of other apps](https://darktable-org.github.io/dtdocs/en/overview/sidecar-files/sidecar-import/)
- Immich: [API description](https://github.com/immich-app/immich/blob/main/open-api/immich-openapi-specs.json),
  [changes in version 3](https://immich.app/blog/v3-migration)
