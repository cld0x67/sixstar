#!/usr/bin/env bash
# Builds the files for Windows into target/package/release: sixstar.exe and one zip holding the
# program and its licence files, with the SHA-256 sums of both. What another build script put
# there from the same commit and a clean tree stays.
# Needs Rust with the x86_64-pc-windows-gnu target, its MinGW-w64 compiler, binutils, icoutils,
# curl, git, python3, unzip and zip. Installs nothing.
set -euo pipefail # a step that failed must never end in a release
shopt -s inherit_errexit

readonly target=x86_64-pc-windows-gnu

umask 022
export LC_ALL=C
cd "$(dirname "${BASH_SOURCE[0]}")/.."
out=$PWD/target/package
tools=$out/tools
stage=$out/stage

die() {
    printf 'build-windows: %s\n' "$1" >&2
    exit 1
}

say() {
    printf '==> %s\n' "$1"
}

# Stops when a cargo config file sets rustflags: cargo joins them with the flags this script gives
# the target, and one like `target-cpu=native` would make the program fail on older processors.
check_rustflags() {
    local dir=$PWD home=${CARGO_HOME:-$HOME/.cargo} file
    local files=("$home/config.toml" "$home/config")
    while :; do
        files+=("$dir/.cargo/config.toml" "$dir/.cargo/config")
        [[ $dir != / ]] || break
        dir=${dir%/*}
        [[ -n $dir ]] || dir=/
    done
    for file in "${files[@]}"; do
        if [[ -f $file ]] &&
            grep -Eq "^[[:space:]]*[^#]*rustflags[\"']?[[:space:]]*=" "$file"; then
            die "$file sets rustflags, which cargo would join with the target's flags: remove that setting before building"
        fi
    done
}

[[ $(uname -sm) == 'Linux x86_64' ]] || die "only a 64-bit x86 Linux can build these files"
for tool in awk cargo curl git rustc sha256sum strings tar unzip wrestool zip \
    x86_64-w64-mingw32-ar x86_64-w64-mingw32-gcc x86_64-w64-mingw32-objdump \
    x86_64-w64-mingw32-windres python3; do
    command -v "$tool" >/dev/null || die "$tool is missing"
done

version=$(awk -F'"' '/^version = "/ { print $2; exit }' Cargo.toml)
[[ -n $version ]] || die "Cargo.toml does not name a package version"
libdir=$(rustc --print target-libdir --target "$target") ||
    die "rustc cannot name the library folder of $target"
if [[ ! -d $libdir ]] || ! ls "$libdir"/libstd-*.rlib >/dev/null 2>&1; then
    die "the $target standard library is missing: install it with 'rustup target add $target'"
fi
[[ -f packaging/sixstar.ico ]] || die "packaging/sixstar.ico is missing"
[[ -f packaging/sixstar.exe.manifest ]] || die "packaging/sixstar.exe.manifest is missing"

# shellcheck source=packaging/fetch.sh
. packaging/fetch.sh
# shellcheck source=packaging/private.sh
. packaging/private.sh
# shellcheck source=packaging/licences.sh
. packaging/licences.sh
# shellcheck source=packaging/release.sh
. packaging/release.sh

check_rustflags
lock_release

mingw_text=$(mingw_licence)

# Unpacks the download $1 into $tools/$2, without the archive's own top folder.
unpack() {
    fetch "$1"
    rm -rf -- "${tools:?}/$2"
    mkdir -p "$tools/$2"
    tar -xzf "$tools/$1" -C "$tools/$2" --strip-components=1 --no-same-owner
}

clear_release sixstar.exe 'sixstar-*-windows-x86_64.zip'
rm -rf -- "${stage:?}"
mkdir -p "$stage/release"

say "tools"
unpack cargo-about.tar.gz cargo-about

say "the program"
# What a developer sets for their own builds must not reach a release.
unset RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CARGO_BUILD_TARGET CARGO_BUILD_RUSTFLAGS CARGO_TARGET_DIR \
    CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS "${!CARGO_PROFILE_@}"
export CARGO_TARGET_DIR=$out/cargo
private_folders >"$stage/folders"
c_flags=()
while IFS=$'\t' read -r folder name; do
    c_flags+=("$(printf %q "-ffile-prefix-map=$folder=$name")")
done <"$stage/folders"
export CFLAGS="${c_flags[*]}" CXXFLAGS="${c_flags[*]}" CC_SHELL_ESCAPED_FLAGS=1
# The target's flags stay off the host build scripts, which `+crt-static` would break. A config
# file carries the remapped paths as strings, so paths with spaces survive.
config=$stage/cargo-config.toml
{
    printf '[target.%s]\nrustflags = [\n' "$target"
    printf '  "-C",\n  "target-feature=+crt-static",\n'
    while IFS=$'\t' read -r folder name; do
        escaped=$(printf '%s' "--remap-path-prefix=$folder=$name" | sed 's/\\/\\\\/g; s/"/\\"/g')
        printf '  "%s",\n' "$escaped"
    done <"$stage/folders"
    printf ']\n'
} >"$config"
cargo build --release --locked --bin sixstar --target "$target" --config "$config"
program=$CARGO_TARGET_DIR/$target/release/sixstar.exe
[[ -f $program ]] || die "cargo did not make $program"

say "the checks"
x86_64-w64-mingw32-objdump -p "$program" >"$stage/pe"
awk '$1 == "Subsystem" && $2 == "00000002" { found = 1 } END { exit !found }' "$stage/pe" ||
    die "$program is not a Windows GUI program"
awk '$1 == "DLL" && $2 == "Name:" { print $3 }' "$stage/pe" |
    tr '[:upper:]' '[:lower:]' | sort -u >"$stage/imports"
[[ -s $stage/imports ]] || die "$program imports no Windows library"
# msvcrt.dll is a part of every Windows; the numbered msvcr*.dll come with Visual C++ alone.
grep -E '^(libgcc_s_.*|libstdc\+\+.*|libwinpthread.*|vcruntime.*|msvcr[0-9].*|msvcp.*|concrt.*|ucrtbase.*|libatomic.*|libgomp.*|libssp.*|libobjc.*|libgfortran.*|libquadmath.*|libgnat.*|std-.*)\.dll$' \
    "$stage/imports" >"$stage/runtime" || {
    rc=$?
    ((rc == 1)) || die "cannot read the imports of $program"
}
if [[ -s $stage/runtime ]]; then
    die "$program needs a runtime DLL that Windows does not carry: $(paste -sd, "$stage/runtime")"
fi

wrestool -l "$program" >"$stage/resources"
for wanted in "3:icon image" "14:icon group" "16:version" "24:application manifest"; do
    type=${wanted%%:*}
    label=${wanted#*:}
    grep -q "^--type=$type " "$stage/resources" || die "$program has no $label resource"
done
icon_count=$(od -An -vtu2 -j4 -N2 packaging/sixstar.ico | tr -d ' ')
icon_found=$(grep -c '^--type=3 ' "$stage/resources" || true)
[[ $icon_found == "$icon_count" ]] ||
    die "$program holds $icon_found icon images instead of the $icon_count of packaging/sixstar.ico"

wrestool -x --raw --type=16 "$program" >"$stage/version"
strings -e l "$stage/version" >"$stage/version-strings"
awk -v want="$version" '
    prev == "FileVersion" && $0 == want { file = 1 }
    prev == "ProductVersion" && $0 == want { product = 1 }
    { prev = $0 }
    END { exit !(file && product) }' "$stage/version-strings" ||
    die "$program does not carry version $version in its version resource"

wrestool -x --raw --type=24 "$program" >"$stage/manifest"
for needed in 'level="asInvoker"' 'true/pm' 'PerMonitorV2' 'longPathAware' \
    '{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}'; do
    grep -qF -- "$needed" "$stage/manifest" || die "$program's manifest lacks $needed"
done

say "the notices and licences"
pkgname=sixstar-$version-windows-x86_64
pkg=$stage/$pkgname
mkdir -p "$pkg"
cp "$program" "$pkg/sixstar.exe"
cp LICENSE "$pkg/LICENSE"
std_licenses=$(rustc --print sysroot)/share/doc/rust/COPYRIGHT-library.html
[[ -f $std_licenses ]] || die "this Rust comes without $std_licenses, the licences of its library"
cp "$std_licenses" "$pkg/RUST-STANDARD-LIBRARY.html"
mingw_licences "$mingw_text" >"$pkg/MINGW-W64-RUNTIME.txt"
packaging/notices.sh "$pkg/THIRD-PARTY-NOTICES.txt" "$tools/cargo-about/cargo-about" \
    "$(git rev-parse HEAD)" "$target"
font_licences "$pkg"

say "the files"
zipname=sixstar-$version-windows-x86_64.zip
# The zip holds the commit's time in UTC: this computer's local time beside the program's own UTC
# header would tell its time zone.
epoch=${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct)} || die "git does not name the commit's time"
find "$pkg" -exec touch -d "@$epoch" {} +
(cd "$stage" && TZ=UTC zip -q -r -X "$stage/release/$zipname" "$pkgname")
cp "$program" "$stage/release/sixstar.exe"

say "the search for this computer's names"
(cd "$stage/release" && ../../../../packaging/check-private.sh ./sixstar.exe "./$zipname")

add_to_release
rm -rf -- "${stage:?}"
say "done"
[[ -z $(git status --porcelain) ]] || echo "built from files that no commit holds" >&2
(cd "$out/release" && cat SHA256SUMS && ls -l)
