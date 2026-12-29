# Concept: Groups in the list of photos

> **Prototype.** All five ways to group are built, for review. The help is in
> `docs/guide/rate.md`.

| Question | Answer |
|---|---|
| Does it help? | **Yes.** In the largest test folder, 198 photos become 43 groups and 32 single photos. |
| Is it possible? | **Yes**, without a neural network, a download or an extra cache. |
| Is it good enough? | **For similar photos, yes:** about 98% of the joined neighbours belong together, and 92% of those that belong together are found. |

**Decided after the first review:** "Similar photos", "Time", "Location" and "Lens", and "Smart", which
combines them. More space between the groups, and an arrow on the buttons that open a menu.

## 1. What makes sense

Checked with 266 RAW photos in six folders.

| Idea | Result in the test photos | Recommendation |
|---|---|---|
| **Similar photos** (content and time) | Finds series of the same scene. Folders that were sorted out already get hardly any boxes, which is right. | **Yes**, for culling |
| **Time** (breaks of 30 minutes) | 8 groups in the holiday folder, one for each outing | **Yes**, for editing in the same light |
| Time only, for similar photos | A limit of 5 seconds finds only 59% of the pairs. With 60 seconds, a quarter of the joins are wrong. | No, content is needed |
| **Lens** | 7 groups in the holiday folder. A change often means a new intention, such as close-ups of animals | **Yes** |
| **Location** | None of the test photos has GPS data, but those of phones and some cameras do. Only tested with invented data | **Yes** |
| Subject ("all sheep", "all photos of one person") | Needs a neural network and a download, and would have to change the order | Later, if at all; not tested |

**Smart:** simply starting a new group whenever anything changes would look just like "Similar photos",
as that is by far the finest. So there are two levels instead: a title wherever the time, location or
lens changes, and boxes for similar photos below it.

## 2. How it looks

- **Similar photos:** a box around each group of two or more, without a name. Single photos stay
  outside and share rows. Giving each of them its own row would need 121 rows instead of 110
  for the holiday folder. Without groups, it is 99.
- **Time, location and lens:** a title and the number of photos. Here, a name is easy to find. For
  locations, it is the coordinates: names would need a service on the internet or a large database.
- **Extra space** between all groups. The boxes stay, as single photos next to each other would
  otherwise look like a group.
- **The order never changes.** Only neighbours in the list are joined. So the arrow keys, "Next
  photo after rating" and the filter work as before.
- Hidden photos do not count. Once all but one of a group are rejected, its box disappears.
- The button "Group" in the header opens the choice, and shows the progress. "Smart" is the
  default, and the choice is remembered.

The header is now a box of its own, with the name of the folder and "Showing 42 of 100". A funnel
and the accent color stand out while photos are hidden.

## 3. How it works inside

The threads for the thumbnails do the work, after the visible photos. For each photo, they read the
time and reduce the thumbnail to a few hundred numbers:

| Part | Weight | Tells |
|---|---|---|
| Colors, in 6 × 8 × 8 levels | 0.5 | The same surroundings, also when people move |
| Edges, in 4 × 4 areas and 8 directions | 1 | The same shapes |
| A copy of 8 × 8 pixels, moved by up to one | 1 | The same composition, also with a hand-held camera |

Two neighbours are similar if the sum of the differences is below 0.2, or 0.26 within 5 seconds.
More than 10 minutes apart, they never are.

**Location** counts from the first photo of a group, so a long walk is divided, too. The limit is 500
meters. In "Smart", photos without a location or lens stay in the group, as phones can lose their signal.

**How it was tested:** I marked by eye where a new scene starts, and left out unclear cases. This
gave 234 pairs of neighbours. The app joins two of them wrongly, and misses ten, mostly the night
sky at different exposures. When the limit is chosen with one half of the photos, the other half
gives about the same result. But the method itself was developed with these photos.

So it was then tried, unchanged, with 99 photos of another folder, mostly indoors in the evening. By
eye, 72 pairs were clear. The app found all 36 that belong together, and joined one wrongly. All
photos are from one camera, though, and other kinds, such as sports or studio, are not tested.

**Speed:** 198 RAW photos take about 2 to 4 seconds the first time, including their thumbnails, in a
build for development. The list can be used meanwhile.

**Limits:**

- Very different exposures of one scene are split. These need different edits anyway.
- Two views of a similar place, such as a forest, can be joined.
- With two cameras in one folder, the order by name keeps their photos apart.
- The groups appear once all photos are read, and not one by one, so that the list does not jump
  all the time.

## 4. Possible next steps

Not built yet. In the order I would do them:

1. **"Paste edits to group"** in the menu of a photo. This is the largest gain for editing.
2. **"Keep only this one"**: rejects the others in the box, as one step to undo.
3. **Collapse groups** to one photo with a number.

## 5. Decisions for you

1. **On or off at first?** Decided: "Smart" is the default.
2. **Is it too strict or too loose?** One number, `MAX_DIFFERENCE` in `groups.rs`. I prefer it
   strict: a wrong join is worse than a missing one when culling.
3. **Which of the next steps?** I recommend the first two.
