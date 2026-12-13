#!/usr/bin/env bash
# Fails when a file tells who built it or on which computer: a folder of this computer, its
# user's name or its own. Looks into folders, .tar.gz archives and AppImages too.
# Usage: check-private.sh PATH...
set -euo pipefail # a search that could not run must not pass as one that found nothing
shopt -s inherit_errexit

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)
# shellcheck source=packaging/private.sh
. "$here/private.sh"

(($#)) || {
    echo "usage: ${0##*/} PATH..." >&2
    exit 2
}

scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT

# As patterns that also print what stands around a find.
{
    private_folders | cut -f1
    private_names
} | sort -u | sed -E 's/[][\.*^$+?(){}|]/\\&/g; s/.*/.{0,60}&.{0,60}/' >"$scratch/wanted"

# The account that publishes the program is public, and may be the name of the user as well: only
# the application id and the address of the repository may hold it.
desktop_files=("$here"/*.desktop)
app_id=$(basename -- "${desktop_files[0]}" .desktop)
IFS=. read -r _ _ account program <<<"$app_id"
public="s#io[./_]github[./_]${account}[./_]$program#:#gI
s#(github(usercontent)?\.com|codeberg\.org)/((api/v1/)?repos/)?$account/$program#:#gI"

status=0

# Searches what it reads and names it as $1.
search() {
    local found
    found=$(
        LC_ALL=C tr '\000-\010\013-\037\177' '\n' |
            LC_ALL=C sed -E "$public" |
            { LC_ALL=C grep -aoiE -f "$scratch/wanted" || [[ $? == 1 ]]; } |
            sort -u | sed -n '1,10p'
    )
    [[ -n $found ]] || return 0
    printf '%s tells who built it:\n%s\n' "$1" "$found" >&2
    status=1
}

# Prints where the image inside the AppImage $1 starts: right after the section headers of its ELF
# part, where AppImage tools look. libappimage takes the end of the last section instead when that
# lies further, so the two must agree.
image_start() {
    local header start size count end offset length
    header=$(LC_ALL=C readelf --file-header --wide -- "$1") || return
    start=$(sed -n 's/^ *Start of section headers: *\([0-9]*\) (bytes into file)$/\1/p' <<<"$header")
    size=$(sed -n 's/^ *Size of section headers: *\([0-9]*\) (bytes)$/\1/p' <<<"$header")
    count=$(sed -n 's/^ *Number of section headers: *\([0-9]*\)$/\1/p' <<<"$header")
    if ! { [[ $start =~ ^[0123456789]{1,18}$ && $size =~ ^[0123456789]{1,4}$ &&
        $count =~ ^[0123456789]{1,5}$ ]] && ((10#$count > 0)); }; then
        echo "$1 has no section headers that say where its image starts" >&2
        return 1
    fi
    end=$((10#$start + 10#$size * 10#$count))
    # The offset and the size of the last section, at bytes 24 to 39 of its header.
    read -r offset length < <(od -An -vtu8 -j "$((end - 10#$size + 24))" -N16 -- "$1")
    if ! { [[ $offset =~ ^[0123456789]{1,18}$ && $length =~ ^[0123456789]{1,18}$ ]] &&
        ((10#$offset + 10#$length <= end)); }; then
        echo "AppImage tools would look for the image of $1 in two places" >&2
        return 1
    fi
    echo "$end"
}

check() {
    local path=$1 name=$2 files file offset
    if [[ -d $path ]]; then
        find "$path" -mindepth 1 -printf '%P\n%l\n' >"$scratch/names"
        search "a name in $name" <"$scratch/names"
        find "$path" -type f -print0 >"$scratch/files"
        mapfile -d '' files <"$scratch/files"
        for file in "${files[@]}"; do
            check "$file" "$name/${file#"$path"/}"
        done
        return
    fi
    search "$name" <"$path"
    case $name in
        *.tar.gz)
            gzip -dc -- "$path" >"$scratch/archive"
            # The archive's own lists name the user and the group of each file.
            search "$name, unpacked" <"$scratch/archive"
            ;;
        *.AppImage)
            if ! offset=$(image_start "$path") ||
                ! unsquashfs -quiet -no-progress -no-xattrs -offset "$offset" \
                    -dest "$scratch/image" "$path" >"$scratch/log" 2>&1; then
                echo "cannot unpack $name:" >&2
                cat -- "$scratch/log" >&2
                exit 1
            fi
            check "$scratch/image" "$name, unpacked"
            rm -r -- "$scratch/image"
            ;;
    esac
}

for path in "$@"; do
    check "$(realpath -e -- "$path")" "$path"
done
exit "$status"
