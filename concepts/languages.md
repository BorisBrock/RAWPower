# Concept: The app in more languages

> **Status:** a proposal. Nothing is built yet. The open questions are in [section 7](#7-to-decide).

| Question | Answer |
|---|---|
| Is it possible? | **Yes.** The font of the app already has all letters for the five languages, including Polish. |
| How much is it? | About 600 texts, or 2,300 words, per language. They are in the code of about 40 files. |
| Does it change saved edits? | **No.** Files keep the English names, so they work in every language. |
| What is the main risk? | Long words in narrow places, and terms that sound wrong to a native speaker. |

## 1. What the user sees

**Settings > General > Language**, as the first entry:

```
Language
[ System (Deutsch)                 ▾ ]
  System (Deutsch)
  Deutsch
  English
  Español
  Français
  Italiano
  Polski
```

- **System** is the default. If the system uses a language we do not have, the app is in English.
- **Each language has its own name**, so that you find yours even if the app is in a wrong one.
- **It changes at once**, without a restart. A message that is already shown may stay as it is.
- The search in the settings also finds the entry by "Language", in every language.

On Linux, the language of the *texts* counts, not that of the dates and numbers. With English texts and
German dates, the app starts in English.

## 2. What is translated

| Part | Translated? |
|---|---|
| Tools, buttons, hints, dialogs, settings, error messages | Yes |
| Names of months | Yes |
| The search for tools and settings | Yes. English words still work too, as many know them from tutorials |
| Name of a new layer, such as "Sky" | Yes, when it is made. After that it is saved like a name you typed |
| Folders and names of files, such as `-variant-1` | No, so that computers with different languages can share a folder |
| Raw Power for AI agents (`--mcp`) | No. Agents know English best, and their instructions are in it |
| Details from the system or a server inside of an error | No, we only get them as they are |
| Dialogs to choose a folder | They come from the system, and follow its language |
| The help | Not now. It is much longer than the app, and changes often |

## 3. How it works

**The English text stays in the code, and is the key for the others:**

```rust
ui.button(tr("Cancel"));
fill(tr("Could not read the file: {error}"), &[("error", &error)]);
count("Export 1 photo", "Export {count} photos", photos);
```

- **One file per language**, such as `src/languages/de.json`. It is part of the app, so nothing is downloaded.
- **Missing texts appear in English.** So a new feature never breaks a language.
- **Names in lists** such as `SETTINGS` and `TOOLS` stay English. They are also used in saved files, as
  identifiers and for agents. They are only translated where they are drawn.
- **Same word, other meaning:** "Light" is a tab, a theme and a tool. Such texts get a note in the key, such as
  `Light|theme`, which is never shown.
- **Plurals:** Polish has three forms: 1 zdjęcie, 2 zdjęcia, 5 zdjęć. `count` picks the right one.
- **Whole sentences only.** Sentences made from pieces, such as "Without {} tools", are rewritten, as the order
  of words differs.

It is one small module, `language.rs`. The only new dependency is `sys-locale`, which asks Linux, Windows
and macOS for the language. A framework such as Fluent can do more, but needs invented names
for all texts, which makes the code harder to read.

## 4. Technical terms

The terms follow what photographers know from other editors. One word is always translated in the same way.
This list is the start, and will be extended to all tools before the rest is translated:

| English | German | French | Spanish | Polish | Italian |
|---|---|---|---|---|---|
| Exposure | Belichtung | Exposition | Exposición | Ekspozycja | Esposizione |
| Highlights | Lichter | Hautes lumières | Iluminaciones | Światła | Luci |
| Shadows | Tiefen | Ombres | Sombras | Cienie | Ombre |
| Whites | Weiß | Blancs | Blancos | Biele | Bianchi |
| Blacks | Schwarz | Noirs | Negros | Czernie | Neri |
| White balance | Weißabgleich | Balance des blancs | Balance de blancos | Balans bieli | Bilanciamento del bianco |
| Vibrance | Dynamik | Vibrance | Intensidad | Jaskrawość | Vividezza |
| Clarity | Klarheit | Clarté | Claridad | Przejrzystość | Chiarezza |
| Noise reduction | Rauschreduzierung | Réduction du bruit | Reducción de ruido | Redukcja szumów | Riduzione del rumore |
| Tone curve | Gradationskurve | Courbe des tonalités | Curva de tonos | Krzywa tonalna | Curva tonale |
| Layer | Ebene | Calque | Capa | Warstwa | Livello |
| Mask | Maske | Masque | Máscara | Maska | Maschera |

**Style:** short, and without addressing the user where possible: "Ordner wählen", not "Wählen Sie einen Ordner".
Terms such as RAW, HDR and LUT stay as they are.

**Quality:** I write the translations, and nobody else has checked them yet. A native speaker should read each
language once. As the files are simple, others can also correct them on GitHub.

## 5. Keeping it simple and tidy

Translations are often longer than English, and the tabs at the side are narrow.

- **Check by eye:** the existing screenshot test runs once per language, for the main window, the settings and
  the larger dialogs.
- **Choose a shorter term first**, and change the layout only if there is none.

## 6. Tests

These need no GPU and are quick:

- Every text in the code is in each of the five files, and no file has texts that are not used any more.
- Placeholders such as `{count}` are the same in all languages.
- Saved settings and edits are identical in every language.

The existing tests stay in English. The first one also reminds us to translate the texts of new features.

## 7. To decide

| Question | I recommend |
|---|---|
| All five at once, or one first? | **All five.** The work in the code is the same, and the layout is only adjusted once |
| "Du" or "Sie", where it cannot be avoided? | **"Du"**, and the same in the other languages, as the English texts are informal too |
| Decimal numbers | **Keep the point** (0.5) for now, as in the fields you type in |
| Translate the help, too? | **Later**, if at all |

## 8. Steps

1. `language.rs`, the setting, and the use of it in all files. The app looks as before.
2. The complete list of terms, then the five files.
3. Screenshots in all languages, and fixes for what does not fit.
4. The help: the setting in `docs/reference/settings.md`, and how to correct a translation in `CONTRIBUTING.md`.
