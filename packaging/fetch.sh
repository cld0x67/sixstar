# shellcheck shell=bash
# shellcheck disable=SC2154 # `tools` is set by the script that sources this file
# Sourced by the build scripts: a pinned download and the SHA-256 of a file. Uses `tools`,
# `packaging/downloads.txt` and `die` from the script that sources it.

# Prints the SHA-256 of file $1 as lowercase hex.
hash_file() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum <"$1" | cut -d' ' -f1
    else
        shasum -a 256 <"$1" | cut -d' ' -f1
    fi
}

# Puts the download $1 at $tools/$1. A file from an earlier run counts only with the right hash.
fetch() {
    local hash name url line file got
    line=$(awk -v name="$1" '!/^#/ && $2 == name' packaging/downloads.txt)
    read -r hash name url <<<"$line"
    [[ -n $url ]] || die "packaging/downloads.txt does not name $1"
    file=$tools/$name
    if [[ ! -f $file ]] || [[ $(hash_file "$file") != "$hash" ]]; then
        mkdir -p "${file%/*}"
        curl --proto '=https' --proto-redir '=https' --tlsv1.2 -fsSL --retry 3 -o "$file.part" "$url" ||
            die "cannot download $url"
        got=$(hash_file "$file.part")
        [[ $got == "$hash" ]] ||
            die "$url is not the file that packaging/downloads.txt names: its hash is $got"
        mv -f -- "$file.part" "$file"
    fi
}
