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
    bright, anywhere in the photo, use [Purple fringes](detail.md#remove-purple-fringes).

## Where the data comes from

The text next to each correction tells you its source:

| Text | Meaning |
|---|---|
| from the camera | The photo itself contains the data |
| from the lens database | The data comes from [lensfun](https://lensfun.github.io) |
| already done by the camera | Nothing left to do |
| no data | This cannot be corrected for this photo |

The data from the camera is used for the distortion of photos from the Sony A7 III
and A7R IVA. For everything else, you need the lens database.

If "Shading Comp." was on in a Sony camera, it has already corrected the dark corners
in the RAW photo.

## Install the lens database

It is not part of Raw Power.

=== "Debian and Ubuntu"

    ```sh
    sudo apt install liblensfun-data-v1
    ```

=== "Fedora"

    ```sh
    sudo dnf install lensfun
    ```

=== "Other systems"

    Copy the XML files from
    [`data/db`](https://github.com/lensfun/lensfun/tree/master/data/db) of lensfun
    to this folder:

    - Linux: `~/.config/raw-power/lensfun`
    - Windows: `%APPDATA%\raw-power\lensfun`
    - macOS: `~/Library/Application Support/raw-power/lensfun`

Restart Raw Power afterwards.

JPEGs are not corrected, as cameras have usually done that already.
