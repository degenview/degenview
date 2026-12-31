# Bundled fonts

Five fonts (six files) are compiled into DegenView (`include_bytes!` in `src/ui/theme/`), all under the
**SIL Open Font License 1.1** and none with a Reserved Font Name. The licence texts are
`OFL-JetBrainsMono.txt`, `OFL-NotoSansSymbols2.txt`, `OFL-Inter.txt`, `OFL-NotoSansSC.txt` and `OFL-NotoSansDevanagari.txt`. They are copied into the macOS app
(`Contents/Resources/Licenses/`), the Flatpak (`/app/share/licenses/es.nico.degenview/`) and the Linux
and Windows downloads, because the licence requires its text and the copyright notice to accompany
every copy of the font, a program that embeds it included. DegenView itself is GPL-3.0-only; the fonts keep
their own licence.

| File | Font | Used for | Licence file |
| --- | --- | --- | --- |
| `JetBrainsMonoNL-Regular.ttf` | JetBrains Mono NL Regular 2.304 | the Pine editor's code (the default font), and the first stop of the code families | `OFL-JetBrainsMono.txt` |
| `Inter-Regular.ttf` | Inter 4.1 Regular (static) | the text of the whole app, first in the proportional family on every platform | `OFL-Inter.txt` |
| `Inter-SemiBold.ttf` | Inter 4.1 SemiBold (static) | the bold labels of the chart axes, with the proportional family as its fallback | `OFL-Inter.txt` |
| `NotoSansSymbols2-subset.ttf` | Noto Sans Symbols 2 2.008, subset | the last glyph fallback of every font family | `OFL-NotoSansSymbols2.txt` |
| `NotoSansSC-language-names.otf` | Noto Sans SC Regular 2.004, subset | the Han characters of the languages' own names in the language picker | `OFL-NotoSansSC.txt` |
| `NotoSansDevanagari-Regular.ttf` | Noto Sans Devanagari 2.007 Regular (unhinted) | Devanagari text (the Hindi interface, and names typed in it), a fallback of every family | `OFL-NotoSansDevanagari.txt` |

## JetBrains Mono

**JetBrains Mono** 2.304 (2023-01-14), © 2020 The JetBrains Mono Project Authors
(<https://github.com/JetBrains/JetBrainsMono>), licensed under the SIL Open Font License 1.1
(`OFL-JetBrainsMono.txt`, byte for byte the upstream `OFL.txt` of that release). It has no Reserved Font Name.
Typeface by JetBrains; <https://www.jetbrains.com/lp/mono/>.

It is the default font of the Pine editor (Settings ▸ Pine Studio ▸ Typography). Only the **NL**
(no ligatures) **Regular** build is bundled, and the file is **unmodified**: the same bytes as the
release's `fonts/ttf/JetBrainsMonoNL-Regular.ttf` (208,576 bytes). NL has the same glyphs and metrics as the
regular build, minus the code ligatures: DegenView draws each syntax colour as its own run of text and cannot
switch ligatures on or off, so ligatures would form in some runs and not in others. The editor draws one
style, so Bold and Italic are not bundled.

```
sha256  fb3b2575d7b0657359707993288f12a7360344d39387bb26050e276d61f6bd2a  JetBrainsMonoNL-Regular.ttf
```

A test (`bundled_fonts_tests`) checks that hash and that both licence texts and both READMEs are in place. To
fetch it again, or to check it:

```sh
curl -fsSLO https://github.com/JetBrains/JetBrainsMono/releases/download/v2.304/JetBrainsMono-2.304.zip
unzip -j JetBrainsMono-2.304.zip fonts/ttf/JetBrainsMonoNL-Regular.ttf OFL.txt
shasum -a 256 JetBrainsMonoNL-Regular.ttf        # the hash above
cmp OFL.txt OFL-JetBrainsMono.txt                 # no output: the same text
```

A font installed on the computer that is also called "JetBrains Mono" is not used instead: the built-in one
is, so the editor looks the same on every machine.

## Inter

**Inter** 4.1 (2024-11-15), © 2016 The Inter Project Authors (<https://github.com/rsms/inter>), licensed under
the SIL Open Font License 1.1 (`OFL-Inter.txt`, byte for byte the release's `LICENSE.txt`). It has no Reserved
Font Name.

It is the first font of egui's proportional family (`ui::theme::base_fonts`), so buttons, menus, labels and
tables look the same on macOS, Linux and Windows; before, macOS read SF Pro from the system and the others got
egui's Ubuntu-Light. The file is the **static** Regular from the release's `extras/ttf/`, **unmodified**
(411,640 bytes): egui draws a variable font at its default instance only. The **static** SemiBold beside it is from the same folder of the same release, **unmodified**
(419,744 bytes), and draws the bold labels of the chart axes (`ui::theme::semibold`). Bold and Italic are not
bundled, and the rest of the app has one weight (`RichText::strong` only changes the colour). egui cannot turn on OpenType features, so Inter's tabular
digits (`tnum`) are not available.

```
sha256  40d692fce188e4471e2b3cba937be967878f631ad3ebbbdcd587687c7ebe0c82  Inter-Regular.ttf
sha256  78a843fade9d4612a5567302fb595b56976eb5fcebf4fea5a5912d638bafcde3  Inter-SemiBold.ttf
```

```sh
curl -fsSLO https://github.com/rsms/inter/releases/download/v4.1/Inter-4.1.zip
unzip -j Inter-4.1.zip extras/ttf/Inter-Regular.ttf extras/ttf/Inter-SemiBold.ttf LICENSE.txt
shasum -a 256 Inter-Regular.ttf Inter-SemiBold.ttf   # the hashes above
cmp LICENSE.txt OFL-Inter.txt          # no output: the same text
```

## Noto Sans Symbols 2

`NotoSansSymbols2-subset.ttf` is **Noto Sans Symbols 2** (version 2.008, © 2022 The Noto Project Authors,
<https://github.com/notofonts/symbols>), licensed under the SIL Open Font License 1.1
(`OFL-NotoSansSymbols2.txt`). It has no Reserved Font Name.

It is the last glyph fallback in both font families (`ui::theme::install_fonts`), so symbols that
neither egui's bundled fonts nor the macOS system fonts have (▲ ▼ ● ■ ◆ ★ ✔ ✖ ⚠ …, as in a Pine
`plotchar`, a label or a text drawing) draw instead of showing tofu squares, on every platform.

It is a subset of the original, kept to the blocks scripts use: Arrows, Miscellaneous Technical,
Geometric Shapes, Miscellaneous Symbols, Dingbats and Miscellaneous Symbols and Arrows (93 KB of the
original's 1.2 MB). The OFL allows a modified version when it carries no Reserved Font Name, as here. To
regenerate it:

```sh
curl -fsSLO https://raw.githubusercontent.com/google/fonts/main/ofl/notosanssymbols2/NotoSansSymbols2-Regular.ttf
pyftsubset NotoSansSymbols2-Regular.ttf \
  --unicodes="U+2190-21FF,U+2300-23FF,U+25A0-25FF,U+2600-26FF,U+2700-27BF,U+2B00-2BFF" \
  --layout-features='' --no-hinting --output-file=NotoSansSymbols2-subset.ttf
```

(`pyftsubset` is from `pip install fonttools`.) Not covered: the flags ⚐ ⚑, which are in Noto Sans
Symbols, not Symbols 2.

## Noto Sans SC

`NotoSansSC-language-names.otf` is **Noto Sans SC** Regular (version 2.004, © 2014-2021 Adobe,
<https://github.com/notofonts/noto-cjk>), licensed under the SIL Open Font License 1.1
(`OFL-NotoSansSC.txt`: the copyright notice of the font's name table, then the repository's `LICENSE`). It
declares no Reserved Font Name.

The language picker lists every language by its own name in every interface language, and no other
bundled font has a Han character, so this holds exactly the six of `简体中文` and `繁體中文` (4,752 bytes of the
original's 8,331,336). A Chinese interface is drawn with the system's font instead (`ui::theme::cjk`).
A new language whose own name needs characters no font has fails
`every_language_s_own_name_draws_whatever_the_interface_language`: add its code points below, or its
script's font beside this one.

```
sha256  ff27cd08f4d4aaceb51ee8c44f0ece6d4972673ccdbc64edebe0426fa2f2db84  NotoSansSC-language-names.otf
```

To regenerate it (`hb-subset` is HarfBuzz's, here 15.2.0; another version may write other bytes):

```sh
curl -fsSLO https://raw.githubusercontent.com/notofonts/noto-cjk/Sans2.004/Sans/SubsetOTF/SC/NotoSansSC-Regular.otf
shasum -a 256 NotoSansSC-Regular.otf   # faa6c9df652116dde789d351359f3d7e5d2285a2b2a1f04a2d7244df706d5ea9
hb-subset NotoSansSC-Regular.otf --unicodes=U+7B80,U+4F53,U+4E2D,U+6587,U+7E41,U+9AD4 \
  --layout-features= --no-hinting '--name-IDs=*' --output-file=NotoSansSC-language-names.otf
```

## Noto Sans Devanagari

**Noto Sans Devanagari** 2.007, © 2022 The Noto Project Authors
(<https://github.com/notofonts/devanagari>), licensed under the SIL Open Font License 1.1
(`OFL-NotoSansDevanagari.txt`, byte for byte the release's `OFL.txt`). It has no Reserved Font Name.

It draws Hindi: neither Inter nor egui's fonts have a Devanagari character. The whole **unhinted**
Regular is bundled, **unmodified** (184,228 bytes), on every platform and in every interface language.
It is not subset: Devanagari needs its substitution and positioning tables to form conjuncts and place
vowel signs. `ui::theme` moves it onto Inter's baseline.

```
sha256  9c7d935139ea6a1e6ad9dbac4f6d27ece1e04bca8123c8888d00a0f9df4724cd  NotoSansDevanagari-Regular.ttf
```

```sh
curl -fsSLO https://github.com/notofonts/devanagari/releases/download/NotoSansDevanagari-v2.007/NotoSansDevanagari-v2.007.zip
unzip -p NotoSansDevanagari-v2.007.zip NotoSansDevanagari/unhinted/ttf/NotoSansDevanagari-Regular.ttf > NotoSansDevanagari-Regular.ttf
shasum -a 256 NotoSansDevanagari-Regular.ttf   # the hash above
unzip -p NotoSansDevanagari-v2.007.zip OFL.txt | cmp - OFL-NotoSansDevanagari.txt   # no output
```
