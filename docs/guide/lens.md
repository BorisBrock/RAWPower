# Lens correction

Most lenses bend straight lines a little, darken the corners and leave colored
edges. Raw Power corrects this automatically in RAW photos if it knows the lens.

To see what was corrected, open the tab "Shape" and look at "Lens correction".
Each correction can be turned off:

Distortion
:   Straight lines that look bent.

Dark corners
:   Corners that are darker than the middle.

Color fringes
:   Purple or green edges, mostly near the corners. For purple seams next to something very
    bright, anywhere in the photo, use [Defringe](detail.md#remove-purple-fringes).

## Where the data comes from

The text next to each correction tells you its source:

| Text | Meaning |
|---|---|
| from the camera | The photo itself contains the data |
| from the lens database | The data comes from [lensfun](https://lensfun.github.io) |
| already done by the camera | Nothing left to do |
| no data | This cannot be corrected for this photo |

The data from the camera is used for the distortion of photos from the Sony A7 III
and A7R IVA. Everything else comes from the lens database. It is part of Raw Power, so
you do not need to install anything.

If "Shading Comp." was on in a Sony camera, it has already corrected the dark corners
in the RAW photo.

JPEGs are not corrected automatically, as cameras have usually done that already.

## Correct a lens yourself

Click "Manual" below the corrections if Raw Power does not know your lens, or if the result does not
fit. This also works with JPEGs.

| Slider | What it does |
|---|---|
| Distortion | To the right if straight lines bend outwards, like a barrel. To the left if they bend inwards |
| Corner brightness | To the right for brighter corners, to the left for darker ones |
| Corner size | How far the change of the corners reaches to the middle |
| Red / cyan fringes | Moves red until red and cyan edges near the corners are gone |
| Blue / yellow fringes | The same for blue and yellow edges |

The sliders are added to the automatic correction. If that does not fit at all, turn it off first.

- For the distortion, use a photo with a straight line close to an edge, such as a wall or the horizon.
- For the fringes, zoom in on a corner with dark branches or edges in front of a bright sky.
- Correct the distortion before you draw masks or crop. Both stay where they are in the
  frame when the photo below them moves.
- To use the same values for other photos with this lens, [copy the edits](copy-and-undo.md).

Wavy lines, which bend outwards in the middle and inwards at the ends, cannot be fully corrected this way.

## Use newer data

Each release of Raw Power can only know the lenses that were in the database at that time. If
yours is missing, newer data may include it:

1.  Download the XML files from
    [`data/db`](https://github.com/lensfun/lensfun/tree/master/data/db) of lensfun.
2.  Copy them to this folder:

    - Linux: `~/.config/raw-power/lensfun`
    - Windows: `%APPDATA%\raw-power\lensfun`
    - macOS: `~/Library/Application Support/raw-power/lensfun`

3.  Restart Raw Power.

If lensfun is installed on your computer, Raw Power finds its data too. Installed data is used first.
For lenses that it does not know, Raw Power uses its own.

The database is made by the [lensfun](https://lensfun.github.io) project, under the license
[CC BY-SA 3.0](https://creativecommons.org/licenses/by-sa/3.0/).
