#!/usr/bin/env bash
# Writes the notice file: every font and crate inside the program for the given targets, each
# with its maker's licence text, and where the source of each lies. Fails when one has none.
# Usage: notices.sh OUTPUT CARGO_ABOUT COMMIT [TARGET...]
#   COMMIT: the full hash of the commit the program is built from
#   TARGET: a target triple to list crates for; x86_64-unknown-linux-gnu when none is given
set -euo pipefail # a notice with a part missing must not be released
shopt -s inherit_errexit 2>/dev/null || true # bash 4.4+; macOS bash 3.2 lacks it
shopt -s nullglob
export LC_ALL=C # one order on every computer, and texts in any encoding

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

# shellcheck source=packaging/fetch.sh
. packaging/fetch.sh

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
    local targets
    missing=()
    foreign=()
    targets=()
    for target in "${notice_targets[@]}"; do
        targets+=(--target "$target")
    done
    "$cargo_about" generate --locked --fail --output-file "$scratch/crates" \
        "${targets[@]}" packaging/crates.hbs >&2 ||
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

    targets=()
    for target in "${notice_targets[@]}"; do
        targets+=(--filter-platform "$target")
    done
    cargo metadata --quiet --locked --format-version 1 "${targets[@]}" >"$scratch/metadata" ||
        die "cargo metadata failed"
    { grep -oE '"manifest_path":"[^"]*"' "$scratch/metadata" || [[ $? == 1 ]]; } |
        cut -d'"' -f4 >"$scratch/manifests"
}

# Prints the folder of crate $1 at version $2.
crate_folder() {
    local manifest
    manifest=$(grep -F "/$1-$2/Cargo.toml" "$scratch/manifests" | sed -n 1p) ||
        die "cargo does not say where $1 $2 lies"
    printf '%s\n' "${manifest%/Cargo.toml}"
}

# Prints the file in packaging/licences that belongs to $1, "-" for a font outside the program, or
# nothing.
kept_text() {
    awk -v wanted="$1" '!/^#/ { for (i = 2; i <= NF; i++) if ($i == wanted) print $1 }' \
        packaging/licences/index.txt
}

# Whether file $1 is a licence whose place for the maker's name nobody filled in. The GPL and the
# Apache licence show such a line as an example.
names_no_maker() {
    sed '/name of author/d' "$1" | grep -iE "$open_line" >"$scratch/open"
}
readonly open_line='<(year|copyright holders?|owner)>|[[](year|fullname)[]]'

# Prints file $1 as one line with single spaces.
one_line() {
    tr -s '[:space:]' ' ' <"$1" | sed 's/^ //; s/ $//'
}

# Puts licence file $2 into the notice under the line $1; equal texts stand once.
add_text() {
    local sum
    one_line "$2" >"$scratch/line"
    sum=$(hash_file "$scratch/line")
    cp "$2" "$scratch/added/$sum.text"
    printf -- '- %s\n' "$1" >>"$scratch/added/$sum.names"
}

# Splits cargo-about's list in two: `named`, and in `unnamed` the crates under a text that names no
# maker. cargo-about takes such a text from its own store when it does not find a crate's.
split_crates() {
    : >"$scratch/unnamed"
    awk -v unnamed="$scratch/unnamed" -v open_line="$open_line" '
        function finish() {
            if (open) printf "%s", names >>unnamed
            else printf "%s", section
            section = names = ""
            open = text = 0
        }
        $0 == "%% end of this licence %%" { finish(); next }
        !text && /^- [^ ]+ [^ ]+, / { names = names $0 "\n" }
        !/^- / && NF { text = 1 }
        !/name of author/ && tolower($0) ~ open_line { open = 1 }
        { section = section $0 "\n" }
        END { finish() }' "$scratch/crates" >"$scratch/named"
    one_line "$scratch/named" >"$scratch/named-line"
}

# Whether the text of file $1 stands in `named`. An empty file has nothing to say.
held() {
    one_line "$1" >"$scratch/line"
    [[ ! -s $scratch/line ]] || grep -qF -f "$scratch/line" "$scratch/named-line"
}

# The texts of the makers for the crates in `unnamed`: the crate's own files, else the one in
# packaging/licences.
makers() {
    local crate version licence folder file text found missing
    missing=()
    while read -r _ crate version licence; do
        version=${version%,}
        folder=$(crate_folder "$crate" "$version")
        find "$folder" -maxdepth 1 -type f \( -iname 'licen[cs]e*' -o -iname 'copying*' \) \
            ! -iname '*apache*' -print | sort >"$scratch/files"
        found=0
        while IFS= read -r file; do
            ! names_no_maker "$file" || continue
            found=1
            ! held "$file" || ! grep -qF -e "- $crate $version, " "$scratch/named" || continue
            add_text "$crate $version, ${file##*/}" "$file"
        done <"$scratch/files"
        ((!found)) || continue
        text=$(kept_text "$crate")
        if [[ -n $text ]]; then
            add_text "$crate $version, $licence" "packaging/licences/$text"
        else
            missing+=("$crate $version")
        fi
    done < <(sort -u "$scratch/unnamed")
    ((!${#missing[@]})) || die "no text names the maker of: ${missing[*]}"
}

# What else lies in a linked crate: code of others with a licence of its own, and fonts. Tests,
# examples and benchmarks are not compiled in, and LICENSES/ holds the texts to choose from.
carried() {
    local crate version folder file path text lgpl_files
    local missing
    missing=()
    local outside
    outside=(! -path '*/tests/*' ! -path '*/test/*' ! -path '*/examples/*' ! -path '*/benches/*')
    : >"$scratch/fonts-of-crates"
    : >"$scratch/lgpl"
    while read -r crate version _; do
        version=${version#v}
        folder=$(crate_folder "$crate" "$version")
        find "$folder" -mindepth 2 -type f \( -iname 'licen[cs]e*' -o -iname 'copying*' -o -iname 'notice*' \) \
            ! -name '*.rs' ! -path '*/LICENSES/*' "${outside[@]}" -print | sort >"$scratch/files"
        while IFS= read -r file; do
            ! held "$file" || continue
            add_text "$crate $version, ${file#"$folder"/}" "$file"
        done <"$scratch/files"

        find "$folder" -type f \( -iname '*.ttf' -o -iname '*.otf' -o -iname '*.ttc' -o -iname '*.woff*' \) \
            "${outside[@]}" -print | sort >"$scratch/files"
        while IFS= read -r file; do
            path=$crate-$version/${file#"$folder"/}
            text=$(kept_text "$path")
            case $text in
                '') missing+=("$path") ;;
                -) ;;
                *)
                    printf -- '- %s, inside the crate %s %s\n\n' "${file##*/}" "$crate" "$version"
                    cat "packaging/licences/$text"
                    rule
                    ;;
            esac
        done <"$scratch/files" >>"$scratch/fonts-of-crates"

        lgpl_files=$({ grep -rIE 'SPDX-License-Identifier: *LGPL' "$folder" || [[ $? == 1 ]]; } |
            { grep -v ' OR ' || [[ $? == 1 ]]; } | cut -d: -f1 | sort -u)
        [[ -n $lgpl_files ]] || continue
        while IFS= read -r file; do
            grep -q 'SPDX-License-Identifier: *LGPL-2\.1' "$file" ||
                die "the notice holds no text for the licence of $crate-$version/${file#"$folder"/}"
            printf -- '- %s %s, %s\n' "$crate" "$version" "${file#"$folder"/}"
            sed -n 's/.*SPDX-FileCopyrightText: */    /p' "$file"
        done <<<"$lgpl_files" >>"$scratch/lgpl"
    done <"$scratch/linked"
    ((!${#missing[@]})) ||
        die "packaging/licences/index.txt does not name the font: ${missing[*]}"
}

# The notice on the crates.
print_crates() {
    local names
    cat "$scratch/named"
    for names in "$scratch"/added/*.names; do
        sort -u "$names"
        echo
        cat "${names%.names}.text"
        rule
    done
    [[ -s $scratch/lgpl ]] || return 0
    printf 'FILES UNDER LGPL-2.1-OR-LATER\n\nThe text of that licence stands above, under CRATES.\n\n'
    cat "$scratch/lgpl"
    rule
}

# What the linker adds to the program for each target. The build scripts put the texts there.
runtimes() {
    local target
    for target in "${notice_targets[@]}"; do
        case $target in
            *-linux-gnu)
                echo "It also holds what the Zig toolchain links in: LLVM's libunwind and, where the program"
                echo "needs it, Zig's compiler_rt, whose licences stand in ZIG-RUNTIME.txt beside this file,"
                echo "and start-up code of the GNU C library, whose licence, LGPL-2.1-or-later, lets it be"
                echo "part of any program."
                ;;
            *-windows-gnu)
                echo "It also holds the runtime of MinGW-w64, whose licences stand in"
                echo "MINGW-W64-RUNTIME.txt beside this file."
                ;;
        esac
    done
}

fonts >"$scratch/own-fonts"
crates
mkdir "$scratch/added"
split_crates
makers
carried
print_crates >"$scratch/of-crates"
if [[ -s $scratch/lgpl ]]; then
    one_line "$scratch/of-crates" >"$scratch/line"
    grep -q 'GNU LESSER GENERAL PUBLIC LICENSE Version 2\.1' "$scratch/line" ||
        die "the text of LGPL-2.1 is in no crate"
fi

{
    cat <<-TEXT
		SixStar is licensed under GPL-3.0-only: see LICENSE beside this file.
		It is made with Slint (https://slint.dev), used under GPL-3.0-only.
		Its console save import carries over the save header checks, the checksum and the
		container-folder hash from Save Garage, used under GPL-3.0-only.
		Based on Save Garage by NotHGM (https://github.com/NotHGM/save-garage)

		The program holds the fonts and the crates below. It also holds Rust's standard library,
		whose licences stand in RUST-STANDARD-LIBRARY.html beside this file.
	TEXT
    runtimes
    cat <<-TEXT

		Where the source of this program lies:
		- SixStar, at the commit it is built from:
		  https://github.com/cld0x67/sixstar/tree/$commit
		- each crate below, at the version named: https://crates.io/crates/<name>/<version>

	TEXT
    printf 'FONTS\n\n'
    cat "$scratch/own-fonts" "$scratch/fonts-of-crates"
    printf 'CRATES\n\n'
    cat "$scratch/of-crates"
} >"$scratch/notice"
mkdir -p "${output%/*}"
cp "$scratch/notice" "$output"
