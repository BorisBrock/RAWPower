# Concept: Variants of a photo

> **Built.** All recommendations in section 6 were accepted. The help is in `docs/guide/variants.md`.

| Question | Answer |
|---|---|
| Does it make sense? | **Yes.** Today, a photo can only have one set of edits. |
| Is it useful enough? | **Yes.** Other editors have it too: "virtual copies" in Lightroom, "variants" in Capture One, "duplicates" in darktable. |
| Is it possible? | **Yes.** Each photo has its own small file with edits. A variant is one more such file. |
| Does it need much space? | **No.** The photo itself is never copied. |

## 1. What makes sense

**What you can do today:** edit, look, undo, and edit again. Only one version is left at the end, and
you never see two next to each other. Copying the photo in a file manager works, but takes the
space of a whole RAW file.

**What variants are good for:**

- Different styles, such as color and black and white
- Different crops, such as one for print and one for the phone
- Trying something without risk for a version you like

**An alternative** are named versions inside of one photo ("snapshots"). The list stays shorter, but
you cannot see them side by side, rate them, or export several at once. Your idea is better
for finding out what fits best.

**Comparing already works:** the variants are next to each other in the list. The arrow keys switch
between them, and the zoom and position stay. As neighbours are loaded in advance, this
should be quick. A view with two photos side by side would be a separate feature.

## 2. How it looks

```
┌──────────┐ ┌──────────┐ ┌──────────┐ ┌──────────┐
│          │ │ Variant 1│ │ Variant 2│ │          │
│  photo   │ │  photo   │ │  photo   │ │  photo   │
│ ★★★      │ │ ★★★      │ │ ★★★★     │ │          │
└──────────┘ └──────────┘ └──────────┘ └──────────┘
 DSC00412     DSC00412     DSC00412     DSC00413
```

- **Create variant** in the menu of a photo. The new one has the same edits, appears after the
  photo and its other variants, and is opened.
- **The badge** has a number, as there can be several: "Variant 1", "Variant 2".
- **A variant of a variant** copies the edits of that variant. After that, all are equal: there is no
  tree, and no variant depends on another one. They only need the photo.
- **Rating, rejecting, copying edits, undo and export** work as for any photo.
- **Export** writes `DSC00412.jpg` and `DSC00412-variant-1.jpg`.
- **Groups:** variants have the same time and content, so "Similar photos" should put them into
  one box without extra work.

## 3. How to save them

| | A: Only a file with edits | B: A small file that points to the photo, like merged photos | C: All in the file of the photo |
|---|---|---|---|
| Files for each variant | 1 | 2 | 0 |
| Rating, saving, damaged files | Work as they are | Work as they are | Must be changed |
| Older versions of the app | Do not see the variant | Show an error for it | Do not see it |
| Agents and the app change different variants | Separate files | Separate files | The same file |
| Main work | Code that opens the photo has to find the original | The same | Everything needs a photo **and** a number |

**I recommend A:**

```
DSC00412.ARW
DSC00412.ARW.rawpower.json              the photo
DSC00412.ARW.variant-1.rawpower.json    variant 1
DSC00412.ARW.variant-2.rawpower.json    variant 2
```

Inside the app, variant 1 is the path `DSC00412.ARW.variant-1`. There is no file with that name. But
the list, the edits, undo and the saver only use the path as a name, so they need few changes.
`sidecar()` already makes the right file name from it. If objects were removed, the second file
`….rawpower.objects.json` works in the same way.

## 4. What has to change

A new module `variants.rs` has two main functions: `original(path)` gives the real file, and
`number(path)` the number for the badge.

| Part | Change |
|---|---|
| `raw.rs`, `preview.rs`, `info.rs` | Open `original(path)` |
| `is_raw`, `is_jpeg`, `is_merged` | Look at the original, too |
| `thumbnails.rs` | `cache_name` uses the original. So variants share the plain thumbnail and the result of the noise reduction, which is slow to make |
| `library.rs` | `scan` finds the variants, but only if their photo is there. Order, menu and badge |
| `sidecar.rs` | The file of a variant always has an entry `"variant": true`. Otherwise, "Reset all" would delete the file, and the variant with it |
| `main.rs` | Creates the variant from the current edits. The existing `Saver` writes it in the background |
| `export.rs` | File names |
| `import.rs` | Takes the variants along. It only looks for the known names now, and would lose them without a message |
| `agent.rs` | Finds photos whose path is not a file |

### Where it can go wrong

1. **Trash.** The most important one. Rejecting a variant must only remove its edits, never the photo.
   And if the photo is rejected but a variant is not, the photo has to stay, as the variant needs it.
2. **Paste to more photos.** "Similar photos" would include the variants, and overwrite the
   very styles you want to compare. Variants of the source should be left out.
3. **Merging.** A photo and its variant are the same picture. Merging must use each file only once.
   "Change merged photo" would change all variants of it, so only the original offers it.
4. **Renaming** a photo in a file manager means renaming the files of its variants, too. This is
   already so for the edits, but there are more files now. The help has to say it.

**Speed and memory:** at first, each variant is loaded like a separate photo. At most three are
fully loaded at a time, as today, so it needs no more memory. Variants could share the pixels
later, but removed spots are painted into them, so this is not simple.

## 5. Steps

1. **Variants as described**, with tests, above all for the trash, and the help. This is a medium
   change: many files, but only a few lines in most of them. It should not be split, as without the
   trash and the import, it could lose work.
2. **Later, if you miss it:**
    - Name a variant, such as "Black and white"
    - Compare two photos side by side
    - Let AI agents create variants: "Show me three styles for this photo". This fits very well.

## 6. Decisions for you

1. **Is saving them as in A fine?** I recommend it.
2. **Should a variant get the rating, too?** I recommend yes for the stars. Otherwise, a filter such as
   "3 stars and more" hides it at once. A rejection is not copied.
3. **What if the photo is rejected, but a variant is not?** I recommend that the photo stays, and the
   dialog says why. The alternative is to move both to the trash, which can lose work.
4. **A key for it?** I recommend to start with only the menu.
