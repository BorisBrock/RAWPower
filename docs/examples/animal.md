# An animal in the green

The monkey hardly stands out from the bright leaves. Two layers change that.

<figure class="rp-compare" markdown>
![A monkey between bright leaves](../images/edit/monkey-before.webp){ width="800" height="533" loading="lazy" }
![The same monkey, brighter than the calm leaves around it](../images/edit/example-animal.webp){ width="800" height="533" loading="lazy" }
<figcaption>Left: original. Right: after these steps.</figcaption>
</figure>

1.  **Calm down the leaves.** Click "+ Add layer", and choose
    [Surroundings auto-detection](../guide/layers.md#let-the-app-find-the-mask). Wait until everything
    around the monkey is red. Then drag "Exposure" to -0.8, "Temperature" to +10, and "Saturation"
    to -25.
2.  **Emphasize the monkey.** Click "+", and choose "Subject auto-detection". Drag "Exposure" to
    +0.35, "Shadows" to +25, and "Texture" to +35.

<figure class="rp-compare" markdown>
![Everything around the monkey is red](../images/edit/mask-around.webp){ width="800" height="533" loading="lazy" }
![Only the monkey is red](../images/edit/mask-subject.webp){ width="800" height="533" loading="lazy" }
<figcaption>Left: the mask of the first layer. Right: the mask of the second one.</figcaption>
</figure>

The numbers fit this photo. For yours, use them as a starting point.

## Good to know

- This also works for people. For soft skin, use [Skin smoothing](../guide/detail.md#smooth-skin) instead.
- If the mask misses something, correct it [with the brush](../guide/layers.md#paint-a-mask).
- If you can see an edge around the animal, change the surroundings less.
