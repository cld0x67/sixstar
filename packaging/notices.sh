#!/usr/bin/env bash
# Writes the notice file: every font and crate inside the files for Linux, each with its licence
# text, and where the source of each lies. Fails when one has no licence.
# Usage: notices.sh OUTPUT CARGO_ABOUT COMMIT
#   COMMIT: the full hash of the commit the program is built from
set -euo pipefail # a notice with a part missing must not be released
shopt -s inherit_errexit nullglob

(($# == 3)) || {
    echo "usage: ${0##*/} OUTPUT CARGO_ABOUT COMMIT" >&2
    exit 2
}
output=$(realpath -- "$1")
cargo_about=$(realpath -e -- "$2")
commit=$3
[[ $commit =~ ^[0-9a-f]{40}$ ]] || {
    printf 'notices: %q is not the full hash of a commit\n' "$commit" >&2
    exit 2
}
cd "$(dirname "${BASH_SOURCE[0]}")/.."
desktop_files=(packaging/*.desktop)
app_id=$(basename -- "${desktop_files[0]}" .desktop)
IFS=. read -r _ _ account program <<<"$app_id"

scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT

die() {
    printf 'notices: %s\n' "$1" >&2
    exit 1
}

rule() {
    printf '\n%080d\n\n' 0 | tr 0 -
}

# Every folder under ui/ with a font in it, and the licence beside the font.
fonts() {
    local folder texts font
    find ui -type f \( -iname '*.ttf' -o -iname '*.otf' -o -iname '*.woff*' \) -printf '%h\n' |
        sort -u >"$scratch/fonts"
    [[ -s $scratch/fonts ]] || die "no font found under ui/"
    while IFS= read -r folder; do
        texts=("$folder"/OFL*.txt "$folder"/LICEN[CS]E* "$folder"/COPYING*)
        ((${#texts[@]})) || die "no licence beside the fonts in $folder"
        for font in "$folder"/*.*; do
            case ${font,,} in
                *.ttf | *.otf | *.woff*) printf -- '- %s\n' "${font##*/}" ;;
            esac
        done
        echo
        cat -- "${texts[@]}"
        rule
    done <"$scratch/fonts"
}

# cargo-about fails for a crate without a licence or with one that about.toml does not accept.
crates() {
    local crate version source missing=() foreign=()
    "$cargo_about" generate --locked --fail --output-file "$scratch/crates" packaging/crates.hbs >&2 ||
        die "the crates' licences could not be listed, see above"
    # Cargo's own list of what it compiles in, against the notice. A macro runs in the compiler:
    # neither it nor what stands below it in the tree ends up in the program.
    cargo tree --quiet --locked --edges normal --target x86_64-unknown-linux-gnu --no-dedupe \
        --prefix depth --format ' {p}' >"$scratch/tree"
    # A crate from crates.io stands without its source; any other names it in a fourth field.
    awk 'macro != "" && $1 > macro { next }
         { macro = "" }
         / \(proc-macro\)/ { macro = $1; next }
         $1 > 0 { print $2, $3, (NF > 3 ? "elsewhere" : "crates.io") }' "$scratch/tree" |
        sort -u >"$scratch/linked"
    [[ -s $scratch/linked ]] || die "cargo tree named no crate"
    while read -r crate version source; do
        [[ $source == crates.io ]] || foreign+=("$crate $version")
        grep -qF -- "- $crate ${version#v}, " "$scratch/crates" || missing+=("$crate $version")
    done <"$scratch/linked"
    ((!${#missing[@]})) || die "not in the notice: ${missing[*]}"
    ((!${#foreign[@]})) || die "not from crates.io, so the notice cannot say where its source lies: ${foreign[*]}"
    grep -qE '^- slint [0-9.]+, GPL-3\.0-only$' "$scratch/crates" ||
        die "Slint is not listed under GPL-3.0"
    cat -- "$scratch/crates"
}

{
    cat <<-TEXT
		Sixstar is licensed under GPL-3.0-only: see LICENSE beside this file.
		It is made with Slint (https://slint.dev), used under GPL-3.0-only.

		The program holds the fonts and the crates below. It also holds Rust's standard library,
		whose licences stand in RUST-STANDARD-LIBRARY.html beside this file.

		Where the source of this program lies:
		- Sixstar, at the commit it is built from:
		  https://github.com/$account/$program/tree/$commit
		- each crate below, at the version named: https://crates.io/crates/<name>/<version>

	TEXT
    printf 'FONTS\n\n'
    fonts
    printf 'CRATES\n\n'
    crates
} >"$scratch/notice"
install -Dm644 -- "$scratch/notice" "$output"
