# Concept: Export to Immich

> **Built.** All recommendations in section 6 were accepted. The help is in `docs/guide/export.md`.

This goes deeper into the Immich part of section 7 in [other-apps.md](other-apps.md).

| Question | Answer |
|---|---|
| Is it possible? | **Yes.** Immich has an open, documented way to upload photos and create albums. |
| Do all export settings stay? | **Yes.** Only the last step changes: the finished file is sent instead of saved. |
| Album or none, with a name? | **Yes.** One switch and one text field. |
| Setup in the settings, with a link? | **Yes.** Until it is set up, the export dialog shows a button that leads there. |
| Is it much work? | **Medium.** Uploading is the small part. The setup, clear errors and tests are the bigger one. |

## 1. The export dialog

The cards "Photos" and picture (format, quality, size, sharpening) stay as they are. Only the last card changes:

```
 Export to    [ Folder ] [•Immich ]

 Album        [ None ] [•Album ]   [ Thailand 2026        ]
              Will be created

 Camera data  [•All ] [ Without location ] [ None ]
```

Not set up yet:

```
 Export to    [ Folder ] [•Immich ]
              Immich is not connected yet.   [ Set up… ]
```

- **One field for new and existing albums.** If you already have an album with this name, the photos are added to it.
  Otherwise it is created. The line below says which of both: "Will be created" or "Adds to your album
  with 34 photos". This way, exporting twice does not make two albums called "Thailand 2026".
- **The first name** is the one of the folder with the photos. It stays as you change it until you open another
  folder.
- **"Existing files" is hidden**, as Immich has no file names that could collide.
- **The dialog remembers** the target like all other settings, so Ctrl+E and Enter stay enough.
- **All five formats work.** Browsers cannot show JPEG XL and TIFF themselves, so Immich makes a preview. JPEG
  is the best choice here, and the default already.

**Afterwards**, the card below the list says "12 photos exported", with "Open Immich" instead of "Show folder".
It opens the album, if there is one.

## 2. The settings

A new group "Connections" with one entry:

```
 Immich
 Address   [ https://photos.example.org      ]
 API key   [ ••••••••••••••••••••            ]   [ Create a key… ]
           [ Test ]   ✓ Connected, Immich 4.0.1
```

- **"Create a key…"** opens the right page of your Immich in the browser. The text next to it lists the
  rights to choose.
- **The key needs only four rights:** `asset.upload`, `album.read`, `album.create`, `albumAsset.create`. So nobody can
  view, download or delete photos with it.
- **"Test"** reads the version and the rights of the key, and names what is missing: "The key lacks the
  right album.create". Both requests need no further right.
- **The address** may be typed without `https://` or with `/api` at the end.

## 3. What can go wrong

| Case | What happens |
|---|---|
| Server is off, or the key is wrong | Noticed **before** the first photo is developed, not after 100 of them. Message with "Try again" |
| The connection breaks in between | A few attempts, then the export stops. "Try again" sends only the photos that are missing |
| Exactly this file is in Immich already | Immich notices it. It counts as "already in Immich", and is still added to the album |
| The same, but it is in the **trash** of Immich | Immich only says "duplicate", and the photo would stay invisible. We ask before the upload, and say so |
| No space left for this user, or the file is too large for a proxy in between | The message of the server is shown in simple words |
| **Exported again after a change** | A **second photo** next to the old one. Immich 3 removed replacing. See section 5 |
| The upload works, but the album fails | The photo counts as failed, with the reason. Trying again finds the duplicate and only adds it to the album |
| `http://` without encryption | Works, as it is common at home. The settings show a short note |
| The address forwards to another one, such as from `http` to `https` | The upload would break in a confusing way. We do not follow, but show the right address |
| You cancel or close the app | The current upload stops at once |

**The date:** Immich sorts by the date in the file. With "Camera data: None" there is none, so the photo appears at
the time of the export. Sending the real date separately would undo what you have chosen.

## 4. How to build it

| Part | Change |
|---|---|
| New `immich.rs` | Address, key, test, list of albums, upload. No user interface |
| `export.rs` | The target in `Options`. After `encode`, the bytes are written **or** sent. They are in memory already, so no temporary file is needed |
| `export_dialog.rs` | The new rows, "Set up…", the texts of the card |
| `settings.rs` | The group "Connections". It can be opened directly at one group |
| `network.rs` | Its settings for encrypted connections are shared |
| Help, readme | See below |

- **Only one tiny new library**, `sha1`. Immich knows its files by this hash, and only with it can we see that a photo is
  in the trash there. `ureq` already downloads the neural networks.
- **Nothing waits in the window.** The test and the list of albums run on their own thread, the upload on the one of
  the export.
- **One after the other:** develop, send, next photo. Sending while the next one is developed would be faster on a
  slow connection. It can follow if that turns out to matter.
- **An album is created with the first photo that arrives**, so that a failed export leaves no empty one.
- **Two dialogs at once** are new here: the settings open above the export. Enter must not start the export below.
- **Tests** use a small fake server, as those for downloads already do. At the end, I would test once with a real
  Immich 3 and 4 in Docker.

**Where the key is kept:** in its own file `immich.json`, on Linux readable only by you. The keychain of the system
would be safer, and [other-apps.md](other-apps.md) prefers it. But it needs a new library, is missing on some Linux desktops,
and may ask for a password. As the key can only add photos, I find the file good enough.

**Versions:** I compared the descriptions of 2.7.5, 3.0.0 and 4.0.1. Everything we need is the same in 3 and 4. Version 2
needs two more fields for the upload, and has to be tested as well.

**A promise changes:** the readme says "Raw Power never uploads your photos". It has to become "only if you export to your
own Immich". The notes about neural networks in the help stay true.

## 5. Not at first

- **Replacing the old version** after a change. It is possible: upload, copy albums and favorite to the new one, move the
  old one to the trash. But we would have to remember the photo in Immich for each of ours, and the key could then delete.
  This is the most useful next step.
- **Stars, several servers, sharing links, uploading RAW files, browsing Immich.**

## 6. Decisions for you

1. **One field for the album**, which uses an existing one with the same name? I recommend yes.
2. **Only Immich 3 and newer?** I recommend yes, unless your own server is older.
3. **The key in its own file** instead of the keychain? I recommend yes.
4. **A second photo after exporting again**, at first? I recommend yes, and to add replacing later.

## Sources

- Immich: [API of 4.0.1](https://github.com/immich-app/immich/blob/v4.0.1/open-api/immich-openapi-specs.json),
  [of 3.0.0](https://github.com/immich-app/immich/blob/v3.0.0/open-api/immich-openapi-specs.json),
  [of 2.7.5](https://github.com/immich-app/immich/blob/v2.7.5/open-api/immich-openapi-specs.json),
  [changes in version 3](https://immich.app/blog/v3-migration)
