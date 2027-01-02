#!/usr/bin/env bash
# Draws the images of the installer from the app icon. Run it again if the icon changes.
# Needs ImageMagick 7. The sizes are those that WiX expects.
set -euo pipefail
cd "$(dirname "$0")"
icon=../../assets/icon-512.png
bmp=(-alpha off -strip -type TrueColor -define bmp:format=bmp3)

# First and last page: a dark panel with the logo. The texts are black, on the white part.
magick -size 493x312 xc:white \
    \( -size 164x312 gradient:'#3a3835-#171615' \
        \( -size 260x260 radial-gradient:'#ff9a3c4d-#ff9a3c00' \) -geometry -48+20 -composite \
        \( "$icon" -trim +repage -filter Lanczos -resize 136x \) -geometry +14+95 -composite \) \
    -geometry +0+0 -composite \
    -fill '#f08a30' -draw 'rectangle 164,0 166,311' \
    "${bmp[@]}" dialog.bmp

# Top of the other pages: the logo on the right, next to the title.
magick -size 493x58 xc:white \
    \( "$icon" -trim +repage -filter Lanczos -resize x44 \) -gravity east -geometry +14+0 -composite \
    "${bmp[@]}" banner.bmp
