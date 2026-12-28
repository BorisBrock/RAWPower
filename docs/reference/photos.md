# Supported photos

## RAW

Raw Power reads the RAW files of many cameras from Sony, Canon, Nikon, Panasonic,
Olympus, Pentax, Leica and others. It uses the library
[rawler](https://github.com/dnglab/dnglab) for this.

| Camera | Status |
|---|---|
| Sony A7 III | Tested |
| Other cameras supported by rawler | Should work, but not tested |
| Fujifilm with an X-Trans sensor | Not supported yet |

If your camera causes problems, please
[report it](https://github.com/BorisBrock/RAWPower/issues).

## JPEG

JPEGs can be edited with the same tools. Without edits, they look as the camera made
them. There are some limits:

- They have less room for strong edits, and overexposed areas cannot be recovered.
- Noise reduction and lens correction are not available.
- The color spaces sRGB, Adobe RGB and Display P3 are supported. Others are shown
  as sRGB.

## RAW and JPEG together

If a RAW photo and a JPEG in the same folder have the same name, only the RAW
photo is shown. This way, cameras that save both do not fill the list with
duplicates.

## Photo information

The tab "Info" shows the camera, lens and exposure, the size of the file, and the
place where the photo was taken. "Copy coordinates" lets you paste the place into a
map. Only what the camera has saved is shown.
