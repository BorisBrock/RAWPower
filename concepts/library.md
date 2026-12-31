# Concept: One app for single folders and big collections

> **Steps 1 and 2 are built**, see section 13. The rest is not. The open decisions are in section 14. How other tools work is in
> [other-apps.md](other-apps.md). The pictures are drawings, not the app.

**The idea in one sentence:** there are no two modes. You always look at one *place*, and a place is a folder, an album,
or all photos.

| Your question | Answer |
|---|---|
| New welcome page? | **No.** The start screen gets one more link. Nobody has to choose a workflow. |
| Settings? | **One new group, "Folders"**: new photos, archive, more folders. All optional. |
| Photo panel? | **As today.** The name of the folder becomes a button that opens a list of places. |
| Switching? | **With this one list**, for folders, albums and all photos. Key L. |
| Terms? | **Folder, album, library, archive.** Never "session", and "catalog" only for those of other apps. |
| Several catalogs? | **Several folders in one library.** Each can be viewed alone. See section 2. |
| Lightroom? | **An assistant** takes over folders, stars, rejected photos, albums and virtual copies. No edits. |
| Capture One? | **Open the folder.** Stars come along through XMP files. |
| Network shares? | **Yes**, for the archive and exports. Working directly on them is slow, so we need a cache. See section 9. |
| Folder names? | **One pattern each** for archive and exports, such as year and name. See section 8. |
| Several devices? | **They share the archive, not a catalog.** See section 10. |
| Search? | **One field** for time, lens, stars, names and more. Mood and content as an option. See section 11. |

## 1. Why no modes

Both groups do the same: import, choose, edit, export, put away. Only the end differs:

```
                                     ┌─▶ delete the folder          (you)
 Import ─▶ choose ─▶ edit ─▶ export ─┤
                                     └─▶ archive it, find it later  (collectors, and sometimes you)
```

So the difference is not how people edit, but **how much is in their list of places**. Someone with two folders sees two
entries. Someone with 20 years sees a tree, an archive and albums. It is the same list.

## 2. Words

| Word | Meaning | Where it appears |
|---|---|---|
| **Folder** | A real folder on the disk. What Capture One calls a session is just a folder here | Everywhere |
| **Album** | A list of photos from any folders. A photo can be in several, without using more space | Everywhere |
| **All photos** | Everything in the library | The list of places |
| **Library** | The folders that Raw Power shows in the list | Settings and help, hardly in daily use |
| **Archive** | The folder for finished work, such as on a NAS | Settings, and one menu entry |

**The library fills itself.** It consists of the folder for imports, the archive, and folders you add. So there is no
"Create library", and it is never opened, saved or closed.

**Several catalogs** become several folders at the top level, such as "Pictures" and "Weddings". A click on "Weddings"
shows only those photos, with all folders inside. This covers private and work, or one catalog per year.

It does not cover strict separation, where clients must not see private photos in the list. Real separate libraries
could be added later, but would bring back "Which one am I in?" for everybody.

## 3. The panel

![The panel when closed, and the open list for a small and a big collection](library-panel.jpg)

- **The button with the name** replaces "Open folder…" and the title below. So the panel has one row less than
  today. In a narrow panel, "Import…" still moves to its own row.
- **The list** opens on top of the photos and closes after a choice. It is no permanent second column, as the photo needs
  the space.
- **Empty parts are not shown.** Without albums, there is no heading "Albums".
- **The search field** is ready for typing: L, "thai", Enter. With step 5, it finds photos, too, see section 11.
- **Recent** has the last five folders outside of the library. A right-click offers "Add to library".
- Ctrl+O still opens any folder. It costs one more click with the mouse than today, but folders of the library
  need no dialog any more.
- **Many photos at once:** pull the panel wider, and it gets more columns, as today.

**What a click shows:**

| Click on | Shows |
|---|---|
| A folder | The photos directly in it, as today. If there are only folders in it, it unfolds |
| A top folder, such as "Pictures" | All photos in it and in the folders inside |
| All photos | The same for the whole library |
| An album | Its photos |

The last three are sorted by capture time, and grouped by time and place. Exported photos must not appear
next to their RAW photo. So a JPEG is hidden there if the library has a RAW photo with the same name and capture time.
JPEGs without one, such as from years before you kept RAW files, are shown. Folders that other apps and NAS systems create
for themselves are left out.

## 4. What is different in an album or all photos

As little as possible. Stars, filter, edits, variants, copy and export work the same. The exceptions:

| Action | Folder | Album | Top folder, all photos |
|---|---|---|---|
| Reject (X) | Yes | Yes, it is about the photo, not the album | Yes |
| Remove from album | – | In the menu of the photo | – |
| Move rejected to trash | Yes | **No** | **No** |
| Merge | Yes | Only photos from the same folder | Only photos from the same folder |
| Export "next to the photos" | Yes | Next to each photo | Next to each photo |

Moving to the trash stays with single folders, where you can see what you delete.

**Making an album:** select photos, right-click, "Add to album", and choose one or type a new name. An album is renamed or
deleted by a right-click in the list. Deleting it never deletes photos.

**Disconnected disks:** folders are gray with "not connected". Their photos stay visible in albums and all photos, with a
small badge. They cannot be edited or rated until the disk is back. A photo that was really deleted disappears from its
albums; the app can tell the difference, as the top folder is there.

## 5. The archive

The box next to a folder in the list, then **"Move to archive…"**:

```
 Move "Thailand" to the archive

 212 photos, 9.8 GB       /home/me/Pictures/Thailand
 To                       /mnt/nas/Photos/2026 - Thailand   [Change…]

 [ ] Leave out 31 rejected photos

                                    [Cancel]  [Move]
```

- Everything is **copied, compared, and only then** moved to the trash here. If anything fails, all stays as it is.
- **All files** go along, also edits, exports and videos, so that nothing is lost unnoticed.
- Albums still work, as the app knows the new place.
- The first time, it asks for the archive and remembers it.
- **To edit it again**, open it in the archive. "Move back to this computer…" is the exact reverse.

- **It runs in the background**, with progress below the list, as the export does. Over a slow network, 10 GB can take more than an
  hour. If the connection breaks or the app is closed, it continues later with what is missing.

You can go on deleting your folders instead. Nothing asks you to archive.

### Where the archive can be

Any folder works. Only a few things differ:

| | Folder on this computer | USB disk | Network share |
|---|---|---|---|
| **Choose it by** | Folder dialog | Folder dialog | Folder dialog, or an address such as `smb://server/photos` |
| **Not there** | Hardly ever | Often, it is in a drawer | If the NAS is off, or on the road |
| **Found again** | By its path | **By its identifier**, as the drive letter or name can change | By its address |
| **Several devices** | No | One after the other | At the same time |
| **Copies of opened RAW files** (section 9) | Not needed | Not needed | Yes |

The **identifier** is in the small folder `.raw-power` in the archive. An archive that is not there is shown as "not connected", and
never as empty or deleted. "Move to archive…" then says what is missing, instead of making a new folder in the wrong place.

### Moving the archive

You can change it at any time, for example from a USB disk to a NAS. "Change…" in the settings asks for the new place, and then only
what the app cannot see for itself:

```
 Change the archive

 From   USB disk "Photos"     /run/media/me/Photos/RAW
 To     NAS                   smb://server/photos/RAW

 (•) Copy everything there       1,240 GB, 2,100 GB free
 ( ) The photos are already there
 ( ) Start a new archive there   The old one stays in the list as a normal folder

                                              [Cancel]  [Continue]
```

- **Copy everything there:** copies and compares in the background, and can be interrupted. The old archive stays in use until all is
  done. Files that were changed meanwhile are copied again at the end. **The old one is never deleted**; that is up to you.
- **The photos are already there:** for those who copied them in a file manager, which is often faster for a whole disk. The app compares names and
  sizes, and lists what is missing before it changes over.
- **Only the path is new**, such as another drive letter: the app sees the same identifier and just goes on, without this question.
- **Albums, stars and edits stay complete**, as edits are next to the photos, and albums only know the path inside of the archive.
- **The old disk cannot be mixed up with the new archive.** The new one gets its own identifier and remembers the old one. If you
  connect the old disk later, it is not used by mistake.
- **Other devices** need the new place once, too. They recognize it as the successor, so there is nothing to copy.

The same "Change…" works for the folder for new photos and for each top folder. For exports, you simply choose another folder: old
exports stay where they are.

## 6. The start screen

![The start screen with two buttons and a new link](library-start.png)

It already asks the right question: "Where are your photos?". Only the link "Coming from Lightroom or Capture One?" is
new. It disappears once a folder has been opened, and stays in the settings.

**Why no assistant with questions:** new users cannot know yet whether they want a "catalog". Every question before the
first photo is a hurdle, and all of them have a good default.

## 7. Settings

![The new group in the settings, and the assistant for Lightroom](library-dialogs.png)

| Setting | Default | If not set |
|---|---|---|
| **New photos** | "Pictures" of the system. It is the folder that the import dialog remembers already | – |
| **Archive**: folder, USB disk or share, with a pattern for names | None | "Move to archive…" asks once |
| **More folders in the library** | None | – |
| **Save stars for other apps, too (XMP)** | Off | – |

**Not a setting:** where the search data is, how often folders are checked. The app decides that. The folder for exports and
its pattern stay in the export dialog, which remembers them as today.

## 8. Names of folders

Each photo folder has a **name**, such as "Thailand". Patterns turn it into a place. There are two: one for the archive, one
for exports to a fixed folder.

```
 Archive    [ /nas/photos/RAW     ]   [ Year - Name        ⏷ ]    RAW/2026 - Thailand
 Export to  [ /nas/photos/Albums  ]   [ Year / Year - Name ⏷ ]    Albums/2026/2026 - Thailand
```

- **The list offers** "Name", "Year - Name", "Year / Name", "Year / Year - Name" and "Own…". The last one is a text field
  with `{year}`, `{month}`, `{date}` and `{name}`. The line next to it always shows a real example.
- **The name** is the one of the opened folder or album. The dialogs show it, and you can change it there.
- **The year** is the one of the first photo, not of today. If the name starts with the year already, it is not added again.
- **Both use the same name**, so RAW files and exports are easy to match, also in a file manager.
- **Exporting an album** uses the name of the album.
- **Import** keeps its field "New folder" with today's date. The best moment for a good name is there or when archiving.
- **Files keep their names.** The name of a RAW file connects it with its edits, variants and exports. Renaming at import could
  follow later, renaming in the library should not.

## 9. Network shares

**Windows** opens `\\server\photos` like any folder. **On Linux**, `smb://server/photos` is an address, not a folder, and no
normal program can open it directly. GNOME and KDE make a folder of it, which the app can use.

What the app adds:

- **You may type or paste `smb://…`** as the archive or export folder. The app asks the desktop to connect it, and the
  desktop asks for the password and keeps it. Raw Power never sees it.
- **It remembers the address**, not only the folder. After a restart, GNOME connects a share only when somebody opens it. The app
  then does that by itself.
- **If the NAS is off**, the list says "not connected". An export stops before the first photo, with "Try again", as for Immich.

**Measured** on a real NAS, over Wi-Fi with a good signal and the folder of GNOME (only a few files):

| What | Time | Means |
|---|---|---|
| Listing files | About 500 per second | Fine |
| The first MB of a RAW file, enough for most previews | 0.8 s | 1,000 new thumbnails take about 13 minutes, once |
| A whole RAW file | Below 3 MB per second | A file of 50 MB takes **about 17 seconds** |
| Saving edits: write, confirm, replace | 0.05 s | **Works, and not noticeable** |
| Writing 20 MB | 5 MB per second | Archiving 10 GB takes about 35 minutes, and comparing it almost an hour |

The Wi-Fi itself could do much more, so the NAS or GNOME's folder is the slow part. A cable or a share connected by the system
may be faster. That is not measured.

**Everything that saving edits needs works there:** replacing a file in one step, confirming that it is written, setting its time, and locks
on one device. Other NAS systems may differ, so the app still has to cope if confirming is not supported.

**So: edit locally, archive later.** For photos already in the archive, the app keeps **copies of opened RAW files** on this computer,
up to a size limit like the other caches. When you open a folder of the archive, it fetches the rest in the background. This is
safe, as RAW files never change. Edits go directly to the archive, so there is no second version of them.

### Folders you already have

Existing folders become part of the library as they are: "Add folder…", or their address. Nothing is moved, renamed or
copied. For example, `smb://server/photos/RAW` can become the archive, and `smb://server/photos/Albums` a normal top folder with the
finished pictures. RAW photos can be edited at once, and JPEGs, too. With step 5, a finished picture is hidden in "All photos" if its RAW
photo is there, so nothing appears twice.

## 10. Several devices

**The question "One catalog or two?" goes away.** Everything that matters is next to the photos. Whoever sees the photos sees the
stars, edits and variants, too. Lightroom users have to carry a catalog on a disk between computers, as it cannot be on a NAS.

```
 Notebook                          NAS                             PC
 Pictures (new photos) ──archive──▶ Archive: RAW + edits ◀──archive── Pictures
 own search data                    albums                          own search data
```

| Situation | What you do |
|---|---|
| **On vacation** | Import and edit on the notebook. No network needed |
| **Back home** | "Move to archive…" on the notebook. The PC shows the folder in its archive, with all edits |
| **Going on at the PC** | Open it in the archive and edit. The notebook sees the changes |
| **Unfinished folder** | The same. "Archive" only means "where all devices can see it", not "done" |

**What each device has for itself:** settings, caches, search data, and folders that are not archived yet.

**What they share:** all in the archive, and the **albums**. For this, albums are saved in a small folder `.raw-power` in the archive.
Each device keeps a copy, so that they also work on the road, and compares both when the NAS is there. If both have added photos,
the album gets all of them. Photos that are still on the other device are counted: "12 photos are on another device".
The folder also has an identifier, so that each device recognizes the archive, even if its path is different there.

**When both change the same photo:** today, the last one to save would win without a message, as the app keeps the edits in memory. So:

1. When you return to the window, the app reads edits again that were changed elsewhere.
2. Before saving, it checks whether the file has changed since it was read. If so, **your version becomes a
   [variant](variants.md)**, and a message says so. Nothing is lost, and there is no difficult question. For stars, the newest wins.

A gap of a moment remains if both save at the very same time. File locks would close it, but are unreliable on shares.

**What must be the same on both:**

- **LUTs:** edits only contain their name. They have to be on both devices. The app should put used ones into `.raw-power`, too.
- **The version of the app:** older ones may not open edits of newer ones. They say so and change nothing.

**Without a NAS**, a tool such as Syncthing can keep "Pictures" the same on both devices. As edits are normal files, this works.
Use only one device at a time then, as the tool does not know about variants.

**Not possible at first:** editing archived photos on the road. The way around it is to archive after the trip. If it is missed, "Take along"
could follow as its own concept.

## 11. Search

**One field for everything**, the one in the list of places. You write what you know, in any order:

```
 [ 2025 50mm ★4 mosel                        ]
   Photos    214 found                      ↵
   Folders   2025 - Trip to the Mosel
   Albums    Mosel, best
```

Enter shows the photos like any other place. Above them are the parts the app has understood, `2025 ✕` `50 mm ✕` `★4+ ✕` `mosel ✕`, and
each can be removed. "Filter" has the same as buttons, for those who do not want to type. "Save as album" keeps what was found.

| Search for | Examples | Possible? |
|---|---|---|
| **Time** | `2025`, `may 2025`, `2025-05-12` | **Yes** |
| **Lens, camera** | `50mm`, `sony`, `sigma` | **Yes** |
| **Settings** | `iso>3200`, `f<2` | **Yes** |
| **Stars, edited, kind** | `★4`, `edited`, `raw`, `panorama` | **Yes** |
| **Folder, album, file** | `mosel`, `DSC00412` | **Yes.** With good folder names, this alone finds most |
| **Place** | `Stuttgart`, `Thailand` | **Only with GPS data.** Phones save it, most cameras do not. Names come from a list of cities on this computer, so nothing is sent |
| **Content and mood** | `sunset at the beach`, `foggy forest`, `snow` | **Yes, with a neural network**, see below |
| **People** | `Anna` | **No.** Immich does this well, and it needs much care |

**Content and mood** are the most powerful part. A network turns each photo and your words into numbers that can be compared.

- **SigLIP 2** fits: free license (Apache 2.0), several languages, and Immich offers it, too. It needs about 0.7 GB, and is
  downloaded only when you turn it on, like our other networks. All stays on this computer.
- **It works from thumbnails**, once per photo, in the background. Others measured about 0.1 s each, so 20,000 photos take roughly
  half an hour, plus reading them once.
- **Things and scenes** work well with such networks. **Moods** such as "gloomy" or "cheerful" are less certain. This needs a test with your
  photos before we promise it.
- **It never says "nothing found"**, only "most similar first". So results are sorted, and shown as "Similar to: foggy forest".

**Similar photos** come for free with it: right-click, "Find similar" in the whole library.

## 12. Switching from other apps

### Lightroom

The assistant (picture above, right) has three steps: choose the catalog, check the summary, done.

1. **Choose the catalog** (`.lrcat`). For several catalogs, repeat it. All end up in the one library.
2. **Where are your photos now?** The catalog has old paths such as `D:\Photos`. On another computer, and always on
   Linux, they are somewhere else. So this question is the heart of the assistant.
3. **The summary** says honestly what stays behind.

- Photos stay where they are, and the catalog is only read, from a copy.
- Stars and edits you already made in Raw Power are never replaced. So you can repeat it, for example with a disk
  that was missing.
- The disks must be connected and writable, as stars are saved next to the photos.
- Smart collections are left out at first, as we have none.

**Edits do not come along.** Every app calculates differently, and our tools may still change before 1.0. The link explains
what to do: export the finished photos from Lightroom once, and edit only those anew that you need again. A rough takeover
of crop, exposure and white balance could follow after 1.0.

### Capture One

| You have | What to do |
|---|---|
| **A session** | Open its folder. Done |
| **A catalog with photos in normal folders** | Add the folders to the library |
| **A catalog that contains the photos** | Export the originals from Capture One first |

For the stars, use "Sync Metadata" in Capture One first. It writes XMP files, and Raw Power **reads stars from them by
itself** if a photo has none of its own. This also works for darktable, digiKam and Lightroom without a catalog. The link
on the start screen shows exactly this text. Albums of Capture One stay behind, as its files are not documented.

## 13. What has to be built

| # | Step | Effort | What you get |
|---|---|---|---|
| 1 | **Shares:** connect `smb://`, no frozen window if the NAS is off, notice edits from another device | Medium | Safe work with NAS and two devices |
| 2 | **The list of places:** button, folders, recent, search by name, the group "Folders" in the settings | Medium | Quick switching |
| 3 | **Archive** in a folder, on a USB disk or a share, with **patterns for names**, also for exports | Medium | Your last step inside of the app |
| 3b | **Moving the archive** | Small to medium | From a USB disk to a NAS, without losing anything |
| 4 | **Copies of RAW files** from the archive | Medium | Editing in the archive without waiting |
| 5 | **Top folders, all photos and search**, with search data and disconnected disks | **Large** | Big collections, finding things |
| 6 | **Albums**, shared through the archive | Medium | The same |
| 7 | **Search by content**, and names of places | Medium | "sunset at the beach" |
| 8 | **Read stars from XMP**, the new link with the help for switching | Small | Capture One, darktable |
| 9 | **Lightroom assistant** | Medium | People who switch |
| 10 | **Write stars to XMP** | Medium | The way back |

**Steps 1 to 4 are built, without 3b, and except for:**

- Rejected photos always go along to the archive, so that nothing is lost by accident.
- Exports to a fixed folder have no pattern for names yet.
- The archive has no identifier yet. A disk that is not connected is noticed, but not one that was mixed up.
- Only photos in the network are copied to this computer (step 4), not those on USB disks.
- New photos and ratings from another device only appear when the folder is opened again. Edits appear at once.
- Edits of a photo that was not shown before are still read by the thread of the window. If the NAS disappears just then, it can wait.
- `smb://` needs GNOME, or another desktop with GVfs. A share of KDE has no lasting path.

- **Each step works alone.** Until step 5, a top folder only unfolds, and "All photos" is not in the list.
- **After step 4, your own workflow is complete**, on both devices. Steps 8 to 10 can move forward if people ask for them.
- **You pay nothing for step 5.** The search data is only collected when somebody first opens a top folder or all
  photos, or searches for photos. Folders do not need it.
- **What is saved where:** edits and stars stay next to the photos. Albums are in the archive, with a copy on each device; without an
  archive, only on the device. They remember the top folder and the path inside it. Search data is on each device, never on the NAS, and can
  be made again.
- **The largest risk** is step 5: today, the list reads one folder at once. It needs a test with 100,000 photos before we
  decide on the details.

**Left out on purpose:** smart albums, keywords, color labels, faces, several libraries, a permanent tree at the side, changing
Lightroom catalogs. Keywords and labels are what people from Lightroom will probably miss first.

## 14. Decisions for you

The basics are agreed: no modes, one list, one library with top folders, and an archive that moves. New ones:

1. **Edit locally, and archive to share with the other device?** I recommend yes. Working only on the NAS stays possible, but slower.
2. **A variant if both devices changed a photo?** I recommend yes. A question would be hard to answer without seeing both.
3. **Albums in a hidden folder in the archive?** I recommend yes. Otherwise, each device has its own albums.
4. **Search by content as an option with a download of 0.7 GB?** I recommend yes, after a test with your photos.
5. **Never delete the old archive** after moving it? I recommend yes. It is a free backup until you are sure.
6. **Start with steps 1 to 3?** I recommend yes.
