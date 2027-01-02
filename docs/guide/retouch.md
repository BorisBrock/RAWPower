# Remove spots and objects

Removes dust, pimples, scratches, cables and other small things, and also
[whole objects](#remove-objects).

1.  Press ++h++, or click "Retouch" above the photo or in the tab "Detail".
2.  Choose "Healing".
3.  Click a spot, and it is gone.
4.  Press ++enter++ to finish.

The photo itself never changes: every spot can be moved, changed or deleted at any time.
++ctrl+z++ takes back one after the other.

## Choose a tool

The panel has five sections. The open one decides what a click in the photo does.

| Section | Good for |
|---|---|
| **Healing** | Pimples, scratches and nearly everything else that is small. Adapts brightness and color to the surroundings. |
| **Cloning** | Edges and patterns. Copies another place as it is. |
| **[Spot removal](#remove-dust)** | Dust. The app finds it by itself. |
| **[Skin blemishes](#remove-pimples)** | Pimples. The app finds them by itself. |
| **[AI object removal](#remove-objects)** | Whole objects. A neural network invents what is behind them. |

Below them, "Selected spot" or "Removed object" changes only the one you have clicked last.

## Choose the right size

The circle at the pointer should be a bit larger than the spot. Press ++bracket-left++ or
++bracket-right++ to change it, or hold ++shift++ and turn the mouse wheel.
The app remembers the size and the other settings for the next start.

Longer things, such as hairs and scratches, can be painted over. For a straight line, such as
a cable, click one end, and then the other one with ++shift++.

## Remove dust

Dust on the sensor makes small dark spots, mostly in the sky, and in the same place in all
photos.

1.  Choose "Spot removal", and click "Find dust". What was found is removed immediately.
2.  Move "Sensitivity" if there is too much or too little.
3.  Right-click a circle to bring back something that was not dust.

"Show spots", or ++v++, makes even the faintest dust visible. This way, you can also click
what is left.

To clean a whole series, click "Copy dust to other photos…". It checks all photos in the list,
and only removes spots where dust can really be seen. Photos of another size are left out.

## Remove pimples

The app can find pimples and other small, red places in the skin of a face.

1.  Choose "Skin blemishes", and click "Find blemishes".
2.  If there are several people, click a face, or "Everyone". What was found is removed immediately.
3.  Move "Sensitivity" if there is too much or too little.
4.  Click what is left. Right-click a circle to bring something back.

To look for weaker ones, click "Find blemishes" again. For another person, do the same.

- **Moles stay,** as they belong to the person. Click one to remove it as well.
- **Only faces** are searched. Click pimples on the neck or body yourself. The same is true for very
  small faces, and for light spots without any red.
- **Some are left** if there is no even skin close to them to copy from.
- **Redness** in larger areas is no blemish. [Even out the color](color.md#even-out-skin) instead.

For softer skin, use [Skin smoothing](detail.md#smooth-skin) afterwards.

At the first time, the app asks before it downloads 22 MB. These are the networks for
[skin layers](layers.md#the-first-time), and your photos are never uploaded.

## Remove objects

A neural network can remove larger things, together with their shadows, and invent what is
behind them.

<figure class="rp-compare" markdown>
![A beach with a person walking at the water](../images/edit/beach-before.webp){ width="800" height="533" loading="lazy" }
![The same beach without the person](../images/edit/beach-after.webp){ width="800" height="533" loading="lazy" }
<figcaption>Left: original. Right: a rectangle was drawn around the person.</figcaption>
</figure>

1.  Press ++h++, and choose "AI object removal".
2.  Click the object, or drag a rectangle around it. A rectangle works better for large things.
3.  Wait until the object is gone. This takes about 10 to 20 seconds with a graphics card, and much
    longer without one.

If the app does not find the right thing, choose "Paint", and paint over all of it. Also paint over
its shadow if it stays.

| Problem | Do this |
|---|---|
| The result looks wrong | Press ++n++, or click "Try again" |
| Something is left of the object | Choose "Paint", hold ++ctrl++, and paint over the rest |
| There is a small mistake in the new area | Choose "Healing", and click it |
| You want the object back | Choose "AI object removal", and right-click the area |
| It takes too long | Press ++esc++ to stop |

This works well for animals, people and things in front of a blurred or simple background. It often
fails in dense, sharp patterns, such as straw or a field of flowers, and very large areas become a bit
soft. What you see there is invented, so do not use it where a photo has to be a proof.

!!! tip "Many people in front of a building"

    Take several photos of it, and merge them to an [empty scene](merge.md#empty-scene). It shows what is
    really behind them.

### The first time

The app asks before it downloads the networks:

| For | Network | Size | License |
|---|---|---|---|
| Removing | [OSOR-SDXL](https://github.com/Zhouqm-Git/osor) | 2.7 GB | [CreativeML Open RAIL++-M](https://huggingface.co/stabilityai/stable-diffusion-xl-base-1.0/blob/main/LICENSE.md) |
| Finding the object | [SAM 2.1 small](https://huggingface.co/onnx-community/sam2.1-hiera-small-ONNX) | 92 MB | Apache 2.0 |

The first license does not allow some uses, such as misleading or harming others. The second network
is the one for [masks](layers.md#let-the-app-find-the-mask), and only downloaded if it is missing.

!!! info "Your photos stay with you"

    Only the networks are downloaded, from huggingface.co. The work happens on your
    computer, and your photos are never uploaded.

The result is saved [next to the photo](../reference/files.md#your-edits). So the export and other
computers do not need the networks.

## Improve a result

Each healed or cloned spot gets its pixels from another place in the photo. Click a spot to see this place as a
dashed circle.

| Problem | Do this |
|---|---|
| Something wrong was copied | Press ++n++ for another source, or drag the dashed circle |
| The color of an edge nearby leaks in | Use a smaller size, or choose "Clone" for this spot |
| It looks too perfect, such as skin without any freckles | Reduce "Strength" |
| The spot is at the wrong place | Drag it |
| You do not want it any more | Right-click it, or press ++delete++ |

## Good to know

- Spots always belong to the whole photo, whichever [layer](layers.md) is selected.
- [Copying edits](copy-and-undo.md) to another photo leaves them out.
- "Healing" and "Cloning" only copy from nearby. For large things, use "AI object removal".
- Until a photo is completely loaded, you may see its spots for a moment.
