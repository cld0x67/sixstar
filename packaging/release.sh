# shellcheck shell=bash
# shellcheck disable=SC2154 # `out` and `stage` are set by the script that sources this file
# Sourced by the build scripts, after fetch.sh: they all put their files into $out/release, one
# after the other and in any order. The folder holds files of one commit alone, with one SHA256SUMS
# over all of them.

# Empties the release folder for a new build: of the files that match a pattern given, which are
# this system's, or of everything when it was built from another commit.
clear_release() {
    local commit pattern file
    commit=$(git rev-parse HEAD) || die "git does not name the commit"
    if [[ ! -f $out/release-commit ]] || [[ $(<"$out/release-commit") != "$commit" ]]; then
        rm -rf "${out:?}/release"
        mkdir -p "$out"
        printf '%s\n' "$commit" >"$out/release-commit"
    fi
    [[ -d $out/release ]] || return 0
    rm -f "$out/release/SHA256SUMS"
    for pattern in "$@"; do
        for file in "$out/release/"$pattern; do
            [[ ! -e $file ]] || rm -f "$file"
        done
    done
    # An empty folder goes too: a build that fails then leaves no release.
    rmdir "$out/release" 2>/dev/null || sum_release
}

# Moves the files in $stage/release to the others.
add_to_release() {
    mkdir -p "$out/release"
    rm -f "$out/release/SHA256SUMS"
    mv -f "$stage/release/"* "$out/release/"
    sum_release
}

# Writes SHA256SUMS, whole or not at all.
sum_release() {
    local file sum
    for file in "$out/release/"*; do
        sum=$(hash_file "$file") || die "cannot read $file"
        printf '%s  %s\n' "$sum" "${file##*/}"
    done >"$out/SHA256SUMS"
    mv "$out/SHA256SUMS" "$out/release/SHA256SUMS"
}
