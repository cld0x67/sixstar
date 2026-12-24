#!/usr/bin/env bash
# Writes the notice file: every font and crate inside the program for the given targets, each
# with its licence text, and where the source of each lies. Fails when one has no licence.
# Usage: notices.sh OUTPUT CARGO_ABOUT COMMIT [TARGET...]
#   COMMIT: the full hash of the commit the program is built from
#   TARGET: a target triple to list crates for; x86_64-unknown-linux-gnu when none is given
set -euo pipefail # a notice with a part missing must not be released
shopt -s inherit_errexit 2>/dev/null || true # bash 4.4+; macOS bash 3.2 lacks it
shopt -s nullglob

(($# >= 3)) || {
    echo "usage: ${0##*/} OUTPUT CARGO_ABOUT COMMIT [TARGET...]" >&2
    exit 2
}
output=$1
cargo_about=$2
commit=$3
shift 3

die() {
    printf 'notices: %s\n' "$1" >&2
    exit 1
}

[[ $output == /* ]] || output=$PWD/$output
[[ $cargo_about == /* ]] || cargo_about=$PWD/$cargo_about
[[ -x $cargo_about ]] || die "$cargo_about is not a program"
[[ $commit =~ ^[0-9a-f]{40}$ ]] || {
    printf 'notices: %q is not the full hash of a commit\n' "$commit" >&2
    exit 2
}

notice_targets=()
for target in "$@"; do
    [[ $target =~ ^[A-Za-z0-9_.-]+$ ]] || {
        printf 'notices: %q is not a target triple\n' "$target" >&2
        exit 2
    }
    seen=0
    if ((${#notice_targets[@]})); then
        for other in "${notice_targets[@]}"; do
            [[ $other == "$target" ]] && seen=1
        done
    fi
    ((seen)) || notice_targets+=("$target")
done
((${#notice_targets[@]})) || notice_targets=(x86_64-unknown-linux-gnu)

cd "$(dirname "${BASH_SOURCE[0]}")/.."

scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT

rule() {
    printf '\n%080d\n\n' 0 | tr 0 -
}

# Every folder under ui/ with a font in it, and the licence beside the font.
fonts() {
    local folder texts font
    find ui -type f \( -iname '*.ttf' -o -iname '*.otf' -o -iname '*.woff*' \) -print |
        sed 's|/[^/]*$||' | sort -u >"$scratch/fonts"
    [[ -s $scratch/fonts ]] || die "no font found under ui/"
    while IFS= read -r folder; do
        texts=("$folder"/OFL*.txt "$folder"/LICEN[CS]E* "$folder"/COPYING*)
        ((${#texts[@]})) || die "no licence beside the fonts in $folder"
        for font in "$folder"/*.*; do
            case $font in
                *.[tT][tT][fF] | *.[oO][tT][fF] | *.[wW][oO][fF][fF] | *.[wW][oO][fF][fF]2)
                    printf -- '- %s\n' "${font##*/}" ;;
            esac
        done
        echo
        cat "${texts[@]}"
        rule
    done <"$scratch/fonts"
}

# cargo-about fails for a crate without a licence or with one that about.toml does not accept.
crates() {
    local crate version source target
    local missing
    local foreign
    local about_targets
    missing=()
    foreign=()
    about_targets=()
    for target in "${notice_targets[@]}"; do
        about_targets+=(--target "$target")
    done
    "$cargo_about" generate --locked --fail --output-file "$scratch/crates" \
        "${about_targets[@]}" packaging/crates.hbs >&2 ||
        die "the crates' licences could not be listed, see above"
    # Cargo's own list of what it compiles in, against the notice. A macro runs in the compiler:
    # neither it nor what stands below it in the tree ends up in the program. Every target is
    # listed; a crate in two of them counts once.
    : >"$scratch/tree"
    for target in "${notice_targets[@]}"; do
        cargo tree --quiet --locked --edges normal --target "$target" --no-dedupe \
            --prefix depth --format ' {p}' >>"$scratch/tree" ||
            die "cargo tree failed for $target"
    done
    # A crate from crates.io stands without its source; any other names it in a fourth field.
    awk 'FNR == 1 { macro = "" }
         macro != "" && $1 > macro { next }
         { macro = "" }
         / \(proc-macro\)/ { macro = $1; next }
         $1 > 0 { print $2, $3, (NF > 3 ? "elsewhere" : "crates.io") }' "$scratch/tree" |
        sort -u >"$scratch/linked"
    [[ -s $scratch/linked ]] || die "cargo tree named no crate"
    while read -r crate version source; do
        [[ $source == crates.io ]] || foreign+=("$crate $version")
        grep -qF -e "- $crate ${version#v}, " "$scratch/crates" || missing+=("$crate $version")
    done <"$scratch/linked"
    ((!${#missing[@]})) || die "not in the notice: ${missing[*]}"
    ((!${#foreign[@]})) || die "not from crates.io, so the notice cannot say where its source lies: ${foreign[*]}"
    grep -qE '^- slint [0-9.]+, GPL-3\.0-only$' "$scratch/crates" ||
        die "Slint is not listed under GPL-3.0"
    cat "$scratch/crates"
}

{
    cat <<-TEXT
		SixStar is licensed under GPL-3.0-only: see LICENSE beside this file.
		It is made with Slint (https://slint.dev), used under GPL-3.0-only.

		The program holds the fonts and the crates below. It also holds Rust's standard library,
		whose licences stand in RUST-STANDARD-LIBRARY.html beside this file.

		Where the source of this program lies:
		- SixStar, at the commit it is built from:
		  https://github.com/cld0x67/sixstar/tree/$commit
		- each crate below, at the version named: https://crates.io/crates/<name>/<version>

	TEXT
    printf 'FONTS\n\n'
    fonts
    printf 'CRATES\n\n'
    crates
} >"$scratch/notice"
mkdir -p "${output%/*}"
cp "$scratch/notice" "$output"
