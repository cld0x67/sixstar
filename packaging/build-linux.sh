#!/usr/bin/env bash
# Builds the files for Linux into target/package/release: an AppImage, an archive with the same
# program, and their SHA-256 sums.
# Needs Rust, a C compiler, binutils, curl, desktop-file-utils, git, tar and xz. Installs nothing.
set -euo pipefail # a step that failed must never end in a release
shopt -s inherit_errexit

readonly target=x86_64-unknown-linux-gnu
readonly glibc=2.31 # of Debian 11 and Ubuntu 20.04

umask 022
export LC_ALL=C
cd "$(dirname "${BASH_SOURCE[0]}")/.."
out=$PWD/target/package
tools=$out/tools
stage=$out/stage
desktop_files=(packaging/*.desktop)
app_id=$(basename -- "${desktop_files[0]}" .desktop)

die() {
    printf 'build-linux: %s\n' "$1" >&2
    exit 1
}

say() {
    printf '==> %s\n' "$1"
}

# Puts the download $1 at $tools/$1. A file from an earlier run counts only with the right hash.
fetch() {
    local hash name url line
    line=$(awk -v name="$1" '!/^#/ && $2 == name' packaging/downloads.txt)
    read -r hash name url <<<"$line"
    [[ -n $url ]] || die "packaging/downloads.txt does not name $1"
    local file=$tools/$name
    if ! sha256sum --check --status <<<"$hash  $file" 2>/dev/null; then
        mkdir -p "${file%/*}"
        curl --proto '=https' --proto-redir '=https' --tlsv1.2 -fsSL --retry 3 -o "$file.part" "$url" ||
            die "cannot download $url"
        sha256sum --check --status <<<"$hash  $file.part" ||
            die "$url is not the file that packaging/downloads.txt names: its hash is $(sha256sum <"$file.part")"
        mv -f -- "$file.part" "$file"
    fi
}

# Unpacks the download $1 into $tools/$2, without the archive's own top folder.
unpack() {
    fetch "$1"
    rm -rf -- "${tools:?}/$2"
    mkdir -p "$tools/$2"
    tar -xf "$tools/$1" -C "$tools/$2" --strip-components=1 --no-same-owner
}

[[ $(uname -sm) == 'Linux x86_64' ]] || die "only a 64-bit x86 Linux can build these files"
for tool in awk cargo cc curl desktop-file-validate git readelf rustc sha256sum tar xz; do
    command -v "$tool" >/dev/null || die "$tool is missing"
done
desktop-file-validate "${desktop_files[0]}" || die "${desktop_files[0]} is not a valid desktop file"

rm -rf -- "${out:?}/release" "${stage:?}"
mkdir -p "$stage/release"

say "tools"
unpack zig.tar.xz zig
unpack cargo-zigbuild.tar.xz cargo-zigbuild
unpack cargo-about.tar.gz cargo-about
fetch mksquashfs
chmod +x "$tools/mksquashfs"
mkdir "$stage/bin"
ln -s -- "$tools/mksquashfs" "$stage/bin/unsquashfs"

say "the program"
# What a developer sets for their own builds must not reach a release.
unset RUSTFLAGS CARGO_BUILD_TARGET "${!CARGO_PROFILE_@}"
export CARGO_TARGET_DIR=$out/cargo
export CARGO_ZIGBUILD_ZIG_PATH=$tools/zig/zig
export CARGO_ZIGBUILD_CACHE_DIR=$out/zig-cache
export ZIG_GLOBAL_CACHE_DIR=$out/zig-cache
# shellcheck source=packaging/private.sh
. packaging/private.sh
private_folders >"$stage/folders"
rust_flags=()
c_flags=()
while IFS=$'\t' read -r folder name; do
    rust_flags+=("--remap-path-prefix=$folder=$name")
    c_flags+=("$(printf %q "-ffile-prefix-map=$folder=$name")")
done <"$stage/folders"
CARGO_ENCODED_RUSTFLAGS=$(IFS=$'\x1f' && printf %s "${rust_flags[*]}")
export CARGO_ENCODED_RUSTFLAGS
export CFLAGS="${c_flags[*]}" CXXFLAGS="${c_flags[*]}" CC_SHELL_ESCAPED_FLAGS=1
"$tools/cargo-zigbuild/cargo-zigbuild" zigbuild --release --locked --bin sixstar --target "$target.$glibc"
program=$CARGO_TARGET_DIR/$target/release/sixstar

readelf --dynamic --wide "$program" >"$stage/dynamic"
linked=$(sed -nE 's/.*\(NEEDED\).*\[(.*)\]$/\1/p' "$stage/dynamic" |
    { grep -vE '^(lib(c|m|dl|rt|pthread)\.so\.[0-9]|ld-linux-x86-64\.so\.2$)' || [[ $? == 1 ]]; })
[[ -z $linked ]] || die "the program cannot start on a system without: ${linked//$'\n'/, }"
readelf --version-info --wide "$program" >"$stage/versions"
newest=$(grep -oE 'GLIBC_[0-9.]+' "$stage/versions" | sort -uV | sed -n '$p')
[[ $(printf '%s\n' "GLIBC_$glibc" "$newest" | sort -V | sed -n '$p') == "GLIBC_$glibc" ]] ||
    die "the program asks for $newest, newer than $glibc"
version=$("$program" --version)
version=${version#sixstar }

say "the notices"
share=$stage/sixstar-$version-x86_64/share
licenses=$share/licenses/sixstar
install -Dm644 LICENSE "$licenses/LICENSE"
std_licenses=$(rustc --print sysroot)/share/doc/rust/COPYRIGHT-library.html
[[ -f $std_licenses ]] || die "this Rust comes without $std_licenses, the licences of its library"
install -Dm644 "$std_licenses" "$licenses/RUST-STANDARD-LIBRARY.html"
packaging/notices.sh "$licenses/THIRD-PARTY-NOTICES.txt" "$tools/cargo-about/cargo-about" "$(git rev-parse HEAD)"

say "the files"
install -Dm755 "$program" "${share%/*}/bin/sixstar"
install -Dm644 "${desktop_files[0]}" "$share/applications/$app_id.desktop"
(cd assets && find icons -type f -exec install -Dm644 {} "$share/{}" \;)
epoch=${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct)}
unset SOURCE_DATE_EPOCH # mksquashfs refuses it beside its own options

name=$(basename -- "${share%/*}")
tar --create --directory "$stage" --sort=name --format=gnu --mtime="@$epoch" \
    --owner=0 --group=0 --numeric-owner "$name" | gzip -n9 >"$stage/release/$name.tar.gz"

# The AppImage is the program itself, marked as an AppImage of type 2 and followed by an image that
# holds the desktop file, the icon and the licences where AppImage tools look for them. Nothing
# mounts or unpacks it: it starts as the program in the archive does, needing no FUSE and no /tmp.
# Copies, not links: a tool that unpacks only the desktop file and the icon finds them either way.
image_root=$stage/image-root
mkdir -p "$image_root/usr"
cp -r "$share" "$image_root/usr/share"
icon=$image_root/usr/share/icons/hicolor/256x256/apps/$app_id.png
[[ -f $icon ]] || die "assets/ has no icon of 256 pixels named $app_id.png"
cp -- "$image_root/usr/share/applications/$app_id.desktop" "$image_root/"
cp -- "$icon" "$image_root/$app_id.png"
cp -- "$icon" "$image_root/.DirIcon"
# gzip, which every reader of these images can unpack.
"$tools/mksquashfs" "$image_root" "$stage/image" -quiet -no-progress -noappend -no-xattrs \
    -all-root -mkfs-time "$epoch" -all-time "$epoch" -comp gzip
# The mark is "AI" and 2 at bytes 8 to 10 of the ELF header, where the ELF format leaves them unused.
program_part=$stage/program-part
cp -- "$program" "$program_part"
[[ $(od -An -vtx1 -j8 -N8 -- "$program_part" | tr -d ' \n') == 0000000000000000 ]] ||
    die "bytes 8 to 15 of the program are not free for the AppImage's mark"
printf 'AI\002' | dd of="$program_part" bs=1 seek=8 conv=notrunc status=none
appimage=$stage/release/$name.AppImage
cat -- "$program_part" "$stage/image" >"$appimage"
chmod 755 "$appimage"
answer=$("$appimage" --version 2>"$stage/log") || die "the AppImage does not start: $(<"$stage/log")"
[[ $answer == "sixstar $version" ]] || die "the AppImage answers '$answer'"

say "the search for this computer's names"
(cd "$stage/release" && PATH=$stage/bin:$PATH ../../../../packaging/check-private.sh ./*)

(cd "$stage/release" && sha256sum -- * >SHA256SUMS)
mv -- "$stage/release" "$out/release"
rm -rf -- "${stage:?}"
say "done"
[[ -z $(git status --porcelain) ]] || echo "built from files that no commit holds" >&2
(cd "$out/release" && cat SHA256SUMS && ls -l)
