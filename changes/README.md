# Changelog fragments

A pull request with a change a person using DegenView would notice and care about adds one file
here, `changes/<short-slug>.json`. `tools/release.sh` collects the fragments into
`release-notes.json` and `CHANGELOG.md` and deletes them when it cuts a release, so two pull
requests never edit the same lines. The app shows these notes before it updates, in its own
language, and the release page carries them in every language.

A fragment is a list of changes, and nothing else:

```json
[
  {
    "kind": "new",
    "rank": 7,
    "text": {
      "en": "Charts can be compared against another market.",
      "de": "Charts lassen sich mit einem anderen Markt vergleichen.",
      "es": "Los gráficos se pueden comparar con otro mercado.",
      "ru": "Графики можно сравнивать с другим рынком.",
      "zh": "图表可以与另一个市场进行比较。"
    }
  }
]
```

| Field | Value |
| --- | --- |
| `kind` | `new`, `fixed` or `fixed-rc` |
| `rank` | A whole number from 0 to 10: how important the change is. See [Ranking](#ranking). |
| `text` | `en` and every language with a catalog in `assets/locales/`, all required |

## What gets an entry

The list is what a trader would tell a friend about the update, so it is short.

- A capability that was not there before: `new`.
  - "Charts can be compared against another market."
- A bug a person could have hit in a release: `fixed`.
  - "Pine scripts with loops now show the right values when a loop runs a different number of times
    from bar to bar."
- A bug that only ever existed in release candidates, never in a stable release: `fixed-rc`. These
  are listed for people running a candidate and left out for everyone coming from a stable version,
  who never had the bug.

No entry for:

- Polish: spacing, colours, icons, a button that moved or was renamed, copy tweaks.
  - "The Watchlist button now sits at the right end of the toolbar."
- Refactors, performance work with no visible effect, tests, CI, docs, tooling.

## Ranking

The most important change is listed first, in the app and on the release page. The number itself is
never shown. Rank by what it means for the person updating, not by how much work it was.

| Rank | The change |
| --- | --- |
| 9–10 | Stops data loss or a security problem, or is a major new capability |
| 6–8 | A headline feature, or a bug many people hit |
| 3–5 | Useful: a smaller feature, a bug in a particular market, tool or setup |
| 0–2 | Minor: rarely met, or barely noticed |

## One change, one entry

- Before adding a fragment, look in `changes/` for one about the same change. If there is one, edit
  its entry (sharpen the wording, in every language) instead of adding another.
- A feature built over a stack of pull requests gets its entry from the pull request that makes it
  usable, not one per pull request.
- A follow-up that finishes or fixes something not yet released adds nothing; at most it edits that
  change's entry. Nobody saw the broken state.
- After a release, a fix is its own entry: `fixed` when the bug reached a stable release,
  `fixed-rc` when it only reached release candidates.
- `tools/changelog.sh check` refuses the same English text twice, in one file or two.

## Writing the text

- Write for a trader, not a developer: what they see or can now do, in plain words. No function,
  module or crate names, no issue numbers.
- One line, starting with a capital and ending with a period. English is at most 400 characters,
  a translation 800.
- Translate with the words the app itself uses ([Translation](../docs/agent-guides/translation.md)):
  the name of a button or page is the one in that language's catalog.
- No `<!--`, `-->` or `<details>`: the release page is built with them.
- Several changes in one pull request are several entries, in one file or more.

## Before a release

`tools/release.sh <version> --dry-run` prints the section and the notes entry the fragments make.
Read them as the person updating would: merge or reword entries that describe one change, drop the
ones that are not worth a line, and check the order. Do that in a normal pull request before cutting
the release.

`tools/changelog.sh check` is the only validator of the fragments; CI's lint job and `cargo test`
both run it. It needs `jq` (preinstalled on current macOS and on GitHub's runners).
