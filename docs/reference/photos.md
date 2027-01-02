# Supported photos

## RAW

Raw Power reads the RAW files of many cameras from Sony, Canon, Nikon, Panasonic,
Olympus, Pentax, Leica and others. It uses the library
[rawler](https://github.com/dnglab/dnglab) for this.

| Camera | Status |
|---|---|
| Sony A7 III | Tested |
| Fujifilm with an X-Trans sensor | Works, but without noise reduction |
| Other cameras supported by rawler | Should work, but not tested |

If your camera causes problems, please
[report it](https://github.com/BorisBrock/RawPower/issues).

### Colors

RAW files contain a small JPEG made by the camera. Raw Power compares the photo with it, and
starts with nearly the same colors. This way, picture styles of the camera also have an effect.
The contrast is that of the app, see [the look of RAW photos](../guide/light.md#raw-look). There are some exceptions:

- If the JPEG is black and white, the photo starts in color, as the RAW data has all colors.
- If the camera has brightened only parts of the JPEG, those can look darker.
- Without a useful JPEG, or if an Adobe app has written the file, the photo starts with
  standard colors. DNG files can also say how bright they should be, which is respected.

### Very bright areas

In bright skies and lights, the sensor often loses one or two of the three colors. Raw Power
rebuilds them from the others and from the surroundings. Lower "Highlights" or "Exposure" to
see them. Where all three are lost, the photo is white.

## JPEG

JPEGs can be edited with the same tools. Without edits, they look as the camera made
them. There are some limits:

- They have less room for strong edits, and overexposed areas cannot be recovered.
- Noise reduction is not available, and the lens is only corrected
  [by hand](../guide/lens.md#correct-a-lens-yourself).
- The color spaces sRGB, Adobe RGB and Display P3 are supported. Others are shown
  as sRGB.

## Merged photos

Several photos can be [merged](../guide/merge.md) to an HDR photo, a focus stack, a photo of the stars,
a panorama, an empty scene or light trails. It works like a RAW photo, but without noise reduction, and panoramas have no automatic lens correction
to change. All of its photos must have the same size, and
be either RAW photos or JPEGs. For HDR, they must also tell their exposure, as photos from cameras do.

## RAW and JPEG together

If a RAW photo and a JPEG in the same folder have the same name, only the RAW
photo is shown. This way, cameras that save both do not fill the list with
duplicates.

## Photo information

The tab "Info" shows the camera, lens and exposure, the size of the file, and the
place where the photo was taken. "Copy coordinates" lets you paste the place into a
map. Only what the camera has saved is shown.
