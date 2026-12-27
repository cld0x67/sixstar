#!/usr/bin/env bash
# Fails when a file tells who built it or on which computer: a folder of this computer, its
# user's name or its own, as plain text or as the UTF-16 of Windows programs. Looks into folders,
# .app bundles, zip, tar and gzip archives and AppImages too, and into archives inside them; an
# archive of another kind stops it.
# Usage: check-private.sh PATH...
set -euo pipefail # a search that could not run must not pass as one that found nothing
shopt -s inherit_errexit 2>/dev/null || true # bash 4.4+; macOS bash 3.2 lacks it

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)
# shellcheck source=packaging/private.sh
. "$here/private.sh"

(($#)) || {
    echo "usage: ${0##*/} PATH..." >&2
    exit 2
}

command -v python3 >/dev/null || {
    echo "python3 is missing" >&2
    exit 1
}

scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT

cat >"$scratch/search.py" <<'PY'
import re, sys; path, patterns, account, program = sys.argv[1:5]
a, p = re.escape(account.encode()), re.escape(program.encode())
needles = [x.lower() for x in open(patterns, "rb").read().split(b"\n") if x]; data = open(path, "rb").read()
public = re.compile(rb"io[./_]github[./_]" + a + rb"[./_]" + p + rb"|(?:github(?:usercontent)?\.com|codeberg\.org)/(?:(?:api/v1/)?repos/)?" + a + b"/" + p, re.IGNORECASE)
found = set(); cut = rb"[\x00-\x08\x0a-\x1f\x7f]"
def scan(text):
    lower = text.lower()
    for needle in needles:
        at = 0
        while (at := lower.find(needle, at)) >= 0:
            end = at + len(needle); base = max(0, at - 200); window = lower[base:min(len(lower), end + 200)]
            hit = (b"github" in window or b"codeberg" in window) and any(
                base + x < end and at < base + y for x, y in [m.span() for m in public.finditer(window)])
            if not hit:
                before = re.split(cut, text[max(0, at - 60):at])[-1]; after = re.split(cut, text[end:end + 60])[0]
                shown = before + text[at:end] + after
                found.add(public.sub(b":", shown) if b"github" in shown.lower() else shown)
            at = end
scan(data)
if b"\x00" in data and (wide := [m.group().replace(b"\x00", b"") for m in re.finditer(rb"(?:[\x20-\x7e]\x00){2,}[\x20-\x7e]?", data)]):
    scan(b"\n".join(wide))
sys.stdout.buffer.write(b"".join(line + b"\n" for line in sorted(found)[:10]))
PY

# The folders and names that would tell who built it, one to a line.
{
    private_folders | cut -f1
    private_names
} | sort -u >"$scratch/literals"

# The account that publishes the program is public, and may be the name of the user as well: only
# the application id and the address of the repository may hold it.
desktop_files=("$here"/*.desktop)
desktop=${desktop_files[0]##*/}
app_id=${desktop%.desktop}
IFS=. read -r _ _ account program <<<"$app_id"

status=0

# Searches file $1 and names it as $2.
search() {
    local found
    found=$(python3 -I "$scratch/search.py" "$1" "$scratch/literals" "$account" "$program")
    [[ -n $found ]] || return 0
    printf '%s tells who built it:\n%s\n' "$2" "$found" >&2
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

# Prints how to unpack file $1 named $2: zip, tar, gzip, appimage, unknown for an archive this script
# cannot unpack, or nothing. The first bytes decide, so that an archive under any name is found, and
# the name only where they say nothing, so that a broken archive does not pass as a plain file.
archive_kind() {
    local bytes
    bytes=$(od -An -v -tx1 -N 262 <"$1" | tr -d ' \n')
    case $bytes in
        504b0304* | 504b0506* | 504b0708*) echo zip ;;
        1f8b08*) echo gzip ;;
        7f454c46????????414902*) echo appimage ;;
        # xz, zstd, bzip2, 7z, lz4, rar, a bare squashfs image, lzma, compress, lzip, ar and deb, cab, xar
        fd377a585a00* | 28b52ffd* | 425a683?314159265359* | 377abcaf271c* | 04224d18* | 526172211a07* | 68737173* | \
            5d0000????ffffffffffffffff* | 1f9d* | 4c5a4950* | 213c617263683e0a* | 4d534346* | 78617221*)
            echo unknown
            ;;
        *)
            if [[ ${bytes:514:10} == 7573746172 ]]; then # "ustar" at byte 257
                echo tar
                return
            fi
            case $2 in
                *.[zZ][iI][pP]) echo zip ;;
                *.[tT][aA][rR]) echo tar ;;
                *.[gG][zZ] | *.[tT][gG][zZ]) echo gzip ;;
                *.AppImage) echo appimage ;;
            esac
            ;;
    esac
}

# Unpacks archive $1 of the kind $2 to $3: a file for gzip, a folder for the others.
unpack() {
    local offset
    case $2 in
        zip) mkdir -- "$3" && unzip -qq -o "$1" -d "$3" ;;
        tar) mkdir -- "$3" && tar -xf "$1" -C "$3" ;;
        gzip) gzip -dc <"$1" >"$3" ;;
        appimage)
            offset=$(image_start "$1") &&
                unsquashfs -quiet -no-progress -no-xattrs -offset "$offset" -dest "$3" "$1"
            ;;
        *) echo "no program here unpacks this kind of archive" >&2 && return 1 ;;
    esac
}

# Searches $1, named as $2, and all that lies in it. It calls itself for what it finds, so every
# call keeps its lists and what it unpacks in a folder of its own. A folder given as $3 is one
# of the paths given, which must hold something to search.
check() {
    local path=$1 name=$2 given=${3:-} own entry kind
    own=$(mktemp -d "$scratch/check.XXXXXX")
    if [[ -d $path ]]; then
        find "$path" -mindepth 1 -print0 >"$own/entries"
        if [[ -n $given && ! -s $own/entries ]]; then
            echo "$name is empty" >&2
            exit 1
        fi
        : >"$own/names"
        while IFS= read -r -d '' entry; do
            printf '%s\n' "${entry#"$path"/}" >>"$own/names"
            [[ ! -L $entry ]] || readlink "$entry" >>"$own/names"
        done <"$own/entries"
        search "$own/names" "a name in $name"
        while IFS= read -r -d '' entry <&3; do
            if [[ -L $entry || -d $entry ]]; then
                continue
            elif [[ -f $entry ]]; then
                check "$entry" "$name/${entry#"$path"/}"
            else
                echo "$name/${entry#"$path"/} is not a file that can be searched" >&2
                exit 1
            fi
        done 3<"$own/entries"
    else
        search "$path" "$name"
        kind=$(archive_kind "$path" "$name")
        if [[ -n $kind ]]; then
            if ! unpack "$path" "$kind" "$own/unpacked" >"$own/log" 2>&1 </dev/null; then
                echo "cannot unpack $name:" >&2
                cat "$own/log" >&2
                exit 1
            fi
            # An archive can hold a folder that nobody may read.
            chmod -R u+rwX "$own/unpacked"
            check "$own/unpacked" "$name, unpacked"
        fi
    fi
    rm -rf "$own"
}

# Makes $1 absolute, resolving a folder on the way but not a symlink at the end; fails when a
# folder it lies in is missing.
absolute() {
    local dir base
    if [[ -d $1 ]]; then
        (CDPATH='' cd -P "$1" && pwd -P)
        return
    fi
    dir=${1%/*}
    base=${1##*/}
    [[ $dir != "$1" ]] || dir=.
    (CDPATH='' cd -P "$dir" && printf '%s/%s\n' "$(pwd -P)" "$base")
}

for path in "$@"; do
    real=$(absolute "$path") || exit 1
    path=${path%/}
    printf '%s\n' "${path##*/}" >"$scratch/name"
    search "$scratch/name" "the name of $path"
    check "$real" "$path" given
done
exit "$status"
