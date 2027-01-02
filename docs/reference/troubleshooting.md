# Troubleshooting

## The app does not start

If Windows shows a warning or blocks the app, follow
[these steps](../start/install.md#windows-warns-about-the-app).

If Windows shows "Raw Power has to close because of an error", update the driver of your graphics
card. If that does not help, please report the message. Press ++ctrl+c++ to copy it.

If the build fails on Linux with a message about OpenSSL, install its
[development files](../start/install.md#1-prepare-your-system).

## Photos are missing

- **The number says "12 of 60":** a filter is active, or some photos are rejected.
  Click the button next to the number and choose "All photos" and "Show rejected".
- **"No photos in this folder":** photos in subfolders are not shown. Open the
  subfolder instead.
- **A JPEG is missing:** if there is a RAW photo with the same name, only that one
  is shown.

## A folder cannot be moved to the archive

"… is a link, which cannot be moved"
:   The folder contains a link to another place. Remove it first.

"There is already a folder with this name"
:   Choose another name. The app never mixes two folders.

"Files have changed in the old folder"
:   All photos are in the new folder. But somebody changed files in the old one meanwhile, so it was not
    removed. Compare both, and delete the old one yourself.

"The rejected photos are still in the old folder"
:   All other photos are in the new folder. Network folders have no trash, so the app did not delete the
    rejected ones. Delete the old folder yourself if you do not need them.

"The copy of … is damaged"
:   The old folder is unchanged. Check the disk or the connection, and try again.

## A network folder does not open

"Could not connect to smb://…"
:   Check that the server is switched on. If it needs a password, open the folder once in your
    file manager, and let it remember the password.

"This is no folder"
:   An address needs the server **and** the name of the share, such as `smb://server/photos`.

## A photo does not open

"This sensor type (such as Fuji X-Trans) is not supported yet."
:   There is no way around this so far.

"There is no colour profile for this camera."
:   The camera is not fully supported.

"This file could not be decoded."
:   The file may be damaged. If other programs can open it, please report it.

## My edits are gone

The file with the edits is probably no longer next to the photo. See
[Files and folders](files.md#your-edits).

"The file with the saved edits is damaged"
:   The photo appears without edits. Restore the `.rawpower.json` file from a backup
    before you edit the photo again. If you go on without it, the damaged file is kept
    with `.damaged` at the end of its name.

"The edits were made with a newer version of Raw Power"
:   Update the app. Until then, it does not overwrite them.

"Could not save the edits"
:   The folder may be read-only, such as a locked memory card, or the disk may be full.
    Copy the photos to your computer first.

## The lens is not corrected

"This lens is not in the lens database"
:   A [newer version of the database](../guide/lens.md#use-newer-data) may include it.
    You can also [correct it yourself](../guide/lens.md#correct-a-lens-yourself).

"This photo does not tell its lens"
:   This is normal for old lenses without electronic contacts. You can
    [correct them yourself](../guide/lens.md#correct-a-lens-yourself).

## Noise reduction does not work

"Only works with RAW photos"
:   JPEGs cannot be denoised.

"Not supported for this camera"
:   The network does not know this type of sensor.

"The download failed"
:   Check your internet connection, and click the button again.

It takes very long
:   If the graphics card cannot be used, the processor does the work. Updating the
    driver of your graphics card may help. The method "Classic" is much faster.

## AI features do not work

"failed to load from"
:   If you moved the app, the library ONNX Runtime is probably missing. Copy it to the folder of the
    app, as described [here](../start/install.md#move-the-app).

## AI features need a newer processor

"AI features need a newer processor, with AVX2"
:   AI noise reduction, automatic masks and object removal use instructions that your processor does
    not have, such as an Intel Core of the third generation or older. Everything else works. To
    remove noise, choose the method "Classic".

## The app does not find a mask

"No subject was found in this photo"
:   Nothing stands out clearly enough. [Select an object](../guide/layers.md#select-an-object)
    or paint the mask.

"No sky was found in this photo"
:   This happens if only small pieces of the sky are visible, such as between leaves. Use a
    [linear gradient](../guide/layers.md#add-a-layer) or paint the mask.

"No object was found at this place"
:   Drag a rectangle around the whole object instead of clicking it.

Only a part of the object is selected
:   Drag a rectangle around it, or click the missing parts as well.

"The download failed"
:   Check your internet connection, and choose the mask again.

"Not available on this computer"
:   These masks need the graphics card for the photo. Update its driver.

## The export does not work

"Download the model for noise reduction first, or choose “Classic”"
:   You have used the method "AI" on this photo, but the network is missing on this
    computer. Open the photo, and click "Download…" or "Classic" in the tab "Detail".

"Could not write the file"
:   The folder may be read-only, or the disk may be full. Choose another folder.

"The file with the saved edits is damaged"
:   See [above](#my-edits-are-gone). Such photos are not exported, as their edits would
    be missing.

"Immich cannot be reached"
:   Check that the server runs, and that its address opens in your browser. Then click "Try
    again".

"There is no Immich at this address"
:   Something else answers there. Copy the address from your browser, without what follows
    the name and the number, such as `/photos`.

"Immich does not accept the API key", or "The API key lacks"
:   Create a new key with all
    [permissions](../guide/export.md#set-it-up), and enter it in the settings.

"The address forwards to another one"
:   Enter the address that your browser shows after opening it. Often, only `https://` is
    missing.

"The file is too large for the server"
:   A proxy in front of Immich limits the size. Raise its limit, or export smaller files.

"It is in the trash of Immich"
:   Exactly this photo was deleted there. Restore it, or empty the trash and export it again.

An app cannot open the file
:   Many apps do not know JPEG XL and AVIF yet. Use JPEG instead.

## The AI agent does not work

First run the command from the [setup](../guide/ai-agents.md#set-it-up) in a terminal. If all is
well, it waits and shows nothing. Press ++ctrl+c++ to end it.

"Name the folder with the photos", or "Could not open the folder"
:   The folder is missing in the setup, or its path is wrong. Write the full path.

"Raw Power is open, and does not notice changes from outside"
:   Close all windows of the app, and tell the agent to try again.

"Left alone, as the user has edited this photo"
:   The agent protects your edits. Tell it if you want them to be replaced.

"Without “denoise_classic”, “denoise” needs a network that the user has to download first"
:   Open a photo in the app, click "Denoise" and then "AI" in the tab "Detail". Or tell the agent to use
    the classic method.

"The graphics card cannot be used"
:   The agent may run where it has no access to your graphics card, such as in a container.

The agent stops waiting
:   Some agents only wait a minute for an answer. Tell it to work with fewer photos at once, or
    raise the limit in its settings.

The agent edits, but describes photos that do not exist
:   Its AI model probably cannot see pictures. Choose another one.

## Keys do nothing

While the cursor is in a text field, such as the search, letters and numbers go
there. Press ++esc++ first. While you crop, press ++enter++ to finish before you
rate photos.

## Report a problem

[Open an issue on GitHub](https://github.com/BorisBrock/RawPower/issues) and
include:

- your system and graphics card
- the model of your camera
- the exact message, or a screenshot
- the version of the app, from the settings under "About"
