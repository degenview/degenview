#!/bin/sh
# The user-facing changelog: fragments in changes/ become a release's entry in release-notes.json
# and its section of CHANGELOG.md, and the release page and the app's notes are cut from those two.
# Plain sh, awk and jq, the same on macOS and Linux.
#
#   tools/changelog.sh check                     validate every fragment, change nothing
#   tools/changelog.sh files                     the fragments a release would consume, one per line
#   tools/changelog.sh render <version> <date>   print the CHANGELOG.md section the fragments make
#   tools/changelog.sh entry <version> <date>    print the release-notes.json entry they make
#   tools/changelog.sh insert <version> <date>   write both, newest first
#   tools/changelog.sh notes <tag> [<prev-tag>]  print the release page's notes for the changes after
#                                                <prev-tag> up to and including <tag>
#   tools/changelog.sh asset <tag>               print the notes file a release carries for the app
#
# A fragment is changes/<slug>.json, a list of changes with a kind, a rank and its text in every
# language; changes/README.md says how to write one. release-notes.json holds, newest first, what
# first shipped in each version: {"versions": [{"version", "date", "changes"}]}. The app reads that
# file from the release (model::changelog), and apps up to 0.6.0-rc.41 read the `## <version>` /
# `### New` / `### Fixed` / `### Fixed in release candidates` shape of the release notes, so keep
# both when changing anything here.
set -eu

cd "$(dirname "$0")/.."
# Sorting and character classes must not depend on the caller's locale.
export LC_ALL=C

changelog=CHANGELOG.md
archive=release-notes.json
fragments_dir=changes
locales_dir=assets/locales
repository=${GITHUB_REPOSITORY:-degenview/degenview}

# The longest text of a change, in characters: English is what apps up to 0.6.0-rc.41 show, and they
# cut at 400.
max_english=400
max_translated=800
# GitHub refuses a release body over 125,000 characters. The lists get these shares of it, in
# characters; the rest is the downloads table and what surrounds it.
english_budget=50000
translations_budget=65000
# The largest notes file a release carries, in bytes; older versions are left out beyond it.
asset_budget=1048576

usage() {
    echo "usage: tools/changelog.sh check | files | render <version> <date> | entry <version> <date> | insert <version> <date> | notes <tag> [<prev-tag>] | asset <tag>" >&2
    exit 2
}

command -v jq >/dev/null 2>&1 || {
    echo "error: jq is required (preinstalled on current macOS; otherwise install it)" >&2
    exit 1
}

# The languages a change is written in besides English: one per catalog.
languages() {
    for path in "$locales_dir"/*.po; do
        [ -e "$path" ] || continue
        name=${path##*/}
        printf '%s\n' "${name%.po}"
    done
}

# What a language calls itself, over its block of the release notes.
native_name() {
    case "$1" in
        de) echo "Deutsch" ;;
        es) echo "Español" ;;
        hi) echo "हिन्दी" ;;
        pl) echo "Polski" ;;
        ru) echo "Русский" ;;
        zh) echo "简体中文" ;;
        zh-Hant) echo "繁體中文" ;;
        *) echo "error: tools/changelog.sh has no name for the language '$1'; add it to native_name" >&2; exit 1 ;;
    esac
}

# A release notes heading as the language's catalog has it, or the English word.
heading_in() {
    translated=$(awk -v want="msgid \"$2\"" '
        { sub(/\r$/, "") }
        $0 == "msgctxt \"release notes heading\"" { context = 1; id = ""; next }
        context && /^msgid / { id = $0; next }
        context && /^msgstr / {
            if (id == want) {
                sub(/^msgstr "/, "")
                sub(/"$/, "")
                print
                exit
            }
            context = 0
        }
    ' "$locales_dir/$1.po")
    printf '%s\n' "${translated:-$2}"
}

# Sets `files` to the fragments, in name order. A name outside lowercase slug form is refused, so
# the list can be passed to jq and git unquoted.
files=""
collect_fragments() {
    files=""
    for path in "$fragments_dir"/*.json "$fragments_dir"/*.md; do
        [ -e "$path" ] || continue
        name=${path#"$fragments_dir"/}
        [ "$name" != README.md ] || continue
        case "$name" in
            *.md) echo "error: $path: a fragment is a .json file now; see $fragments_dir/README.md" >&2; exit 1 ;;
        esac
        case "${name%.json}" in
            "" | -* | *[!a-z0-9-]*)
                echo "error: $path: a fragment is named like its slug, lowercase letters, digits and hyphens" >&2
                exit 1 ;;
        esac
        files="$files $path"
    done
}

# Fails, naming the file and entry of everything wrong, unless every fragment is well formed and no
# change is written twice.
check_fragments() {
    collect_fragments
    [ -n "$files" ] || return 0
    langs=$(languages | jq -R . | jq -s -c '["en"] + .')
    failed=0
    for path in $files; do
        if ! problems=$(jq -r -s --arg file "$path" --argjson langs "$langs" \
            --argjson max_english "$max_english" --argjson max_translated "$max_translated" '
            def text_problems($lang; $text):
                if ($text | type) != "string" then "`text.\($lang)` must be a string"
                elif $text == "" then "`text.\($lang)` is empty"
                elif ($text | test("^\\s|\\s$")) then "`text.\($lang)` starts or ends with a space"
                elif ($text | test("[\\x00-\\x1f]")) then "`text.\($lang)` must be one line without control characters"
                # They would open or close the comment and the folded blocks of the release notes.
                elif ($text | test("<!--|-->|</?details"; "i")) then
                    "`text.\($lang)` cannot contain `<!--`, `-->` or a `details` tag"
                elif ($text | length) > (if $lang == "en" then $max_english else $max_translated end) then
                    "`text.\($lang)` is longer than \(if $lang == "en" then $max_english else $max_translated end) characters"
                else empty end;
            def entry_problems:
                if type != "object" then "must be an object"
                else
                    (keys_unsorted - ["kind", "rank", "text"] | .[] | "unknown key `\(.)`"),
                    (if (.kind | IN("new", "fixed", "fixed-rc")) then empty
                     else "`kind` must be `new`, `fixed` or `fixed-rc`" end),
                    (if (.rank | type) == "number" and .rank == (.rank | floor) and .rank >= 0 and .rank <= 10 then empty
                     else "`rank` must be a whole number from 0 to 10" end),
                    (if (.text | type) != "object" then "`text` must be an object"
                     else .text as $text
                        | ($langs - ($text | keys_unsorted) | .[] | "`text.\(.)` is missing"),
                          (($text | keys_unsorted) - $langs | .[] | "`text.\(.)` is not a language of the app"),
                          ($langs[] | select(in($text)) | text_problems(.; $text[.]))
                     end)
                end;
            if length != 1 or (.[0] | type) != "array" or (.[0] | length) == 0 then
                "error: \($file): a fragment is a list of one or more changes"
            else
                .[0] | to_entries[] | .key as $at | .value | entry_problems
                | "error: \($file): change \($at + 1): \(.)"
            end
        ' "$path" 2>&1); then
            echo "error: $path: not valid JSON: $problems" >&2
            failed=1
        elif [ -n "$problems" ]; then
            printf '%s\n' "$problems" >&2
            failed=1
        fi
    done
    [ "$failed" = 0 ] || exit 1
    # shellcheck disable=SC2086 # `files` holds checked slug names, no spaces.
    duplicates=$(jq -r -n '
        [inputs | input_filename as $file | to_entries[]
            | {file: $file, at: (.key + 1), text: .value.text.en}]
        | to_entries
        | group_by(.value.text)
        | map(sort_by(.key) | select(length > 1) | .[0].value as $first | .[1:][]
            | {order: .key, line: "error: \(.value.file): change \(.value.at): the same change as \($first.file): change \($first.at)"})
        | sort_by(.order) | .[].line
    ' $files)
    if [ -n "$duplicates" ]; then
        printf '%s\n' "$duplicates" >&2
        exit 1
    fi
}

check_archive() {
    [ -f "$archive" ] || return 0
    jq -e '(.versions | type) == "array" and all(.versions[];
        (.version | type) == "string" and (.date | type) == "string" and (.changes | type) == "array")' \
        "$archive" >/dev/null 2>&1 || {
        echo "error: $archive is not a release notes archive" >&2
        exit 1
    }
}

# The release-notes.json entry for `version` dated `date`: the fragments' changes, most important
# first, those of one rank in the order of the fragments.
entry() {
    check_fragments
    if [ -z "$files" ]; then
        jq -n --arg version "$1" --arg date "$2" '{version: $version, date: $date, changes: []}'
        return
    fi
    # shellcheck disable=SC2086
    jq -s --arg version "$1" --arg date "$2" '
        {version: $version, date: $date, changes: (add | sort_by(-.rank))}
    ' $files
}

# The CHANGELOG.md section of the entry on stdin.
section_of_entry() {
    jq -r '
        def block($title; $kind):
            [.changes[] | select(.kind == $kind) | .text.en]
            | if length == 0 then empty else "", "### \($title)", "", (.[] | "- \(.)") end;
        "## \(.version) (\(.date))",
        block("New"; "new"),
        block("Fixed"; "fixed"),
        block("Fixed in release candidates"; "fixed-rc")
    '
}

# `version` without a leading `v`, refusing anything that is not a plain version.
bare_version() {
    version=${1#v}
    case "$version" in
        [0-9]*.[0-9]*.[0-9]* ) ;;
        *) echo "error: '$1' is not a version" >&2; exit 1 ;;
    esac
    case "$version" in
        *[!0-9A-Za-z.+-]*) echo "error: '$1' is not a version" >&2; exit 1 ;;
    esac
}

# The sections of CHANGELOG.md from `tag`'s heading down to, not including, `previous`'s (or the end
# when that release has none); nothing when the tag has no section.
changelog_range() {
    awk -v tag="$1" -v previous="$2" '
        { sub(/\r$/, "") }
        /^## / {
            token = $2
            sub(/^v/, "", token)
            if (token == tag) active = 1
            else if (active && previous != "" && token == previous) active = 0
        }
        !active { next }
        $0 == "" { blanks++; next }
        { while (blanks > 0) { print ""; blanks-- } print }
    ' "$changelog"
}

# The same range of release-notes.json, as a list of versions, newest first.
archive_range() {
    if [ ! -f "$archive" ]; then
        echo '[]'
        return
    fi
    jq -c --arg tag "$1" --arg previous "$2" '
        .versions as $all
        | ([$all | to_entries[] | select(.value.version == $tag) | .key] | first) as $from
        | if $from == null then []
          else reduce $all[$from:][] as $one ({list: [], done: false};
              if .done or $one.version == $previous then .done = true
              else .list += [$one] end) | .list
          end
    ' "$archive"
}

# The changes of CHANGELOG.md sections on stdin whose versions release-notes.json does not hold (the
# releases made before it, 0.6.0-rc.41 and earlier), as changes ranked below every ranked one.
# Candidate-only fixes are left out: only a stable release's notes read this.
unranked_changes() {
    awk '
        /^## / { version = $2; sub(/^v/, "", version); kind = ""; next }
        /^### / {
            kind = ($0 == "### New") ? "new" : ($0 == "### Fixed") ? "fixed" : ""
            next
        }
        kind != "" && /^- / { printf "%s\t%s\t%s\n", version, kind, substr($0, 3) }
    ' | jq -R -s -c --argjson known "$1" '
        [split("\n")[] | select(. != "") | split("\t")
            | select(.[0] as $version | $known | index($version) | not)
            | {kind: .[1], rank: -1, text: {en: (.[2:] | join("\t"))}}]
    '
}

# The lists of the changes (a JSON list on stdin) in one language: New, then Fixed, candidate-only
# fixes under Fixed. The least important changes are left out beyond `budget` characters, and the
# last line then says where the rest are.
lists() {
    jq -r --arg lang "$1" --arg new "$2" --arg fixed "$3" --argjson budget "$4" \
        --arg more "$5" '
        [.[] | select(.text[$lang] != null)]
        | sort_by(-.rank)
        | (reduce .[] as $change ({kept: [], used: 0, left: 0};
            ($change.text[$lang] | length + 3) as $size
            | if .left == 0 and .used + $size <= $budget
              then .kept += [$change] | .used += $size
              else .left += 1 end)) as $fit
        | def block($title; $kinds):
              [$fit.kept[] | select(.kind | IN($kinds[])) | .text[$lang]]
              | if length == 0 then empty else "", "### \($title)", "", (.[] | "- \(.)") end;
          block($new; ["new"]),
          block($fixed; ["fixed", "fixed-rc"]),
          (if $fit.left > 0 then "", ($more | gsub("\\{count\\}"; "\($fit.left)")) else empty end)
    '
}

# One folded block per language with the changes (a JSON list) that are written in it.
translations() {
    count=$(languages | wc -l | tr -d ' ')
    [ "$count" -gt 0 ] || return 0
    share=$((translations_budget / count))
    for lang in $(languages); do
        name=$(native_name "$lang")
        body=$(printf '%s' "$1" | lists "$lang" "$(heading_in "$lang" New)" \
            "$(heading_in "$lang" Fixed)" "$share" \
            "… [release-notes]($2) (+{count})")
        [ -n "$body" ] || continue
        printf '\n<details>\n<summary>%s</summary>\n%s\n\n</details>\n' "$name" "$body"
    done
}

# The release page's notes. A candidate's are its CHANGELOG.md sections. A stable release's are
# everything since the previous stable one, by rank, without the fixes only candidates had; apps up
# to 0.6.0-rc.41 read each release's own section and would list the whole twice, so what they see is
# only the release's own section, in an HTML comment GitHub does not draw, and the level-one heading
# after it ends that section for them.
notes() {
    tag=$1
    previous=$2
    [ -f "$changelog" ] || return 0
    sections=$(changelog_range "$tag" "$previous")
    [ -n "$sections" ] || return 0
    versions=$(archive_range "$tag" "$previous")
    notes_asset="https://github.com/$repository/releases/download/v$tag/DegenView-v$tag-notes.json"

    case "${tag%%+*}" in
        *-*)
            printf '%s\n' "$sections"
            translations "$(printf '%s' "$versions" | jq -c '[.[].changes[]]')" "$notes_asset"
            return ;;
    esac

    printf '<!-- for apps that read the notes from this page\n'
    printf '%s\n' "$sections" | awk 'NR > 1 && /^## / { exit } { print }' |
        awk '$0 == "" { blanks++; next } { while (blanks > 0) { print ""; blanks-- } print }'
    printf -- '-->\n'

    ranked=$(printf '%s' "$versions" | jq -c '[.[].changes[] | select(.kind != "fixed-rc")]')
    known=$(printf '%s' "$versions" | jq -c '[.[].version]')
    older=$(printf '%s\n' "$sections" | unranked_changes "$known")
    all=$(printf '%s\n%s\n' "$ranked" "$older" | jq -s -c 'add')
    english=$(printf '%s' "$all" | lists en New Fixed "$english_budget" \
        "And {count} more changes in [CHANGELOG.md](https://github.com/$repository/blob/v$tag/CHANGELOG.md).")
    [ -n "$english" ] || return 0
    printf '\n# Changes%s\n%s\n' "${previous:+ since $previous}" "$english"
    translations "$ranked" "$notes_asset"
}

# release-notes.json from `tag` down, on one line, older versions left out beyond the size limit.
asset() {
    [ -f "$archive" ] || { echo "error: $archive is missing" >&2; exit 1; }
    jq -c -e --arg tag "$1" --argjson budget "$asset_budget" '
        .versions as $all
        | ([$all | to_entries[] | select(.value.version == $tag) | .key] | first) as $from
        | if $from == null then error("no entry for \($tag)") else . end
        | (reduce $all[$from:][] as $one ({list: [], used: 64, full: false};
              ($one | tojson | utf8bytelength + 1) as $size
              | if (.full | not) and (.list == [] or .used + $size <= $budget)
                then .list += [$one] | .used += $size
                else .full = true end)) as $kept
        | {versions: $kept.list} + (if $kept.full then {older_omitted: true} else {} end)
    ' "$archive"
}

insert() {
    [ -f "$changelog" ] || { echo "error: $changelog is missing" >&2; exit 1; }
    [ -f "$archive" ] || { echo "error: $archive is missing" >&2; exit 1; }
    check_archive
    if awk -v version="$1" '
        /^## / { token = $2; sub(/^v/, "", token); if (token == version) found = 1 }
        END { exit !found }
    ' "$changelog"; then
        echo "error: $changelog already has a section for $1" >&2
        exit 1
    fi
    if jq -e --arg version "$1" 'any(.versions[]; .version == $version)' "$archive" >/dev/null; then
        echo "error: $archive already has an entry for $1" >&2
        exit 1
    fi
    new_entry=$(entry "$1" "$2")
    section=$(printf '%s' "$new_entry" | section_of_entry)
    # Both are written aside before either is replaced, so a failure leaves both as they were.
    printf '%s' "$new_entry" | jq -s '{versions: ([.[0]] + .[1].versions)}' - "$archive" \
        > "$archive.tmp"
    # The intro stays on top; the new section goes above the newest one, one blank line apart.
    printf '%s\n' "$section" | awk -v changelog="$changelog" '
        { section[++lines] = $0 }
        END {
            while ((getline line < changelog) > 0) {
                if (!started && line ~ /^## /) started = 1
                if (started) rest[++rests] = line; else head[++heads] = line
            }
            while (heads > 0 && head[heads] == "") heads--
            for (i = 1; i <= heads; i++) print head[i]
            if (heads > 0) print ""
            for (i = 1; i <= lines; i++) print section[i]
            if (rests > 0) print ""
            for (i = 1; i <= rests; i++) print rest[i]
        }
    ' > "$changelog.tmp"
    mv "$archive.tmp" "$archive"
    mv "$changelog.tmp" "$changelog"
}

[ $# -ge 1 ] || usage
command=$1
shift
case "$command" in
    check)
        [ $# -eq 0 ] || usage
        check_fragments
        check_archive
        for lang in $(languages); do
            native_name "$lang" >/dev/null
        done
        ;;
    files)
        [ $# -eq 0 ] || usage
        collect_fragments
        for path in $files; do
            printf '%s\n' "$path"
        done
        ;;
    render)
        [ $# -eq 2 ] || usage
        bare_version "$1"
        rendered=$(entry "$version" "$2")
        printf '%s' "$rendered" | section_of_entry
        ;;
    entry)
        [ $# -eq 2 ] || usage
        bare_version "$1"
        entry "$version" "$2"
        ;;
    insert)
        [ $# -eq 2 ] || usage
        bare_version "$1"
        insert "$version" "$2"
        ;;
    notes)
        [ $# -ge 1 ] && [ $# -le 2 ] || usage
        bare_version "$1"
        tag_version=$version
        previous_version=""
        if [ -n "${2:-}" ]; then
            bare_version "$2"
            previous_version=$version
        fi
        notes "$tag_version" "$previous_version"
        ;;
    asset)
        [ $# -eq 1 ] || usage
        bare_version "$1"
        asset "$version"
        ;;
    *) usage ;;
esac
