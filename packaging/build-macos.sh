#!/usr/bin/env bash
# Builds the files for macOS into target/package/release: one zip holding SixStar.app for both
# processors, with its SHA-256 sum. What another build script put there from the same commit and a
# clean tree stays.
# Needs a Mac with an Apple processor and its command line tools (clang, codesign, ditto, iconutil,
# lipo, plutil), Rust with both apple-darwin targets, curl, git, python3 and unzip. Installs nothing.
set -euo pipefail # a step that failed must never end in a release
shopt -s inherit_errexit 2>/dev/null || true # bash 4.4+; macOS bash 3.2 lacks it
shopt -s nullglob

targets=(aarch64-apple-darwin x86_64-apple-darwin)

umask 022
export LC_ALL=C
cd "$(dirname "${BASH_SOURCE[0]}")/.."
out=$PWD/target/package
tools=$out/tools
stage=$out/stage

die() {
    printf 'build-macos: %s\n' "$1" >&2
    exit 1
}

say() {
    printf '==> %s\n' "$1"
}

[[ $(uname -sm) == 'Darwin arm64' ]] || die "only a Mac with an Apple processor can build these files"
for tool in awk cargo cc codesign curl ditto git iconutil lipo plutil python3 rustc sed tar unzip; do
    command -v "$tool" >/dev/null || die "$tool is missing"
done
command -v sha256sum >/dev/null || command -v shasum >/dev/null ||
    die "sha256sum or shasum is missing"

version=$(awk -F'"' '/^version = "/ { print $2; exit }' Cargo.toml)
[[ -n $version ]] || die "Cargo.toml does not name a package version"
for target in "${targets[@]}"; do
    libdir=$(rustc --print target-libdir --target "$target") ||
        die "rustc cannot name the library folder of $target"
    if [[ ! -d $libdir ]] || ! ls "$libdir"/libstd-*.rlib >/dev/null 2>&1; then
        die "the $target standard library is missing: install it with 'rustup target add $target'"
    fi
done
std_licenses=$(rustc --print sysroot)/share/doc/rust/COPYRIGHT-library.html
if [[ ! -f $std_licenses ]]; then
    die "this Rust comes without $std_licenses, the licences of its library"
fi
[[ -f packaging/Info.plist ]] || die "packaging/Info.plist is missing"
iconset_files=(icon_16x16.png icon_16x16@2x.png icon_32x32.png icon_32x32@2x.png
    icon_128x128.png icon_128x128@2x.png icon_256x256.png icon_256x256@2x.png
    icon_512x512.png icon_512x512@2x.png)
for file in "${iconset_files[@]}"; do
    [[ -f packaging/sixstar.iconset/$file ]] || die "packaging/sixstar.iconset/$file is missing"
done

plist=packaging/Info.plist
plutil -lint "$plist" >/dev/null || die "$plist is not a valid property list"
check_plist() {
    local key=$1 want=$2 got
    got=$(plutil -extract "$key" raw "$plist") || die "$plist has no $key"
    [[ $got == "$want" ]] || die "$plist names $key as '$got', not '$want'"
}
check_plist CFBundleName SixStar
check_plist CFBundleDisplayName SixStar
check_plist CFBundleIdentifier io.github.uwuclxdy.sixstar
check_plist CFBundleExecutable sixstar
check_plist CFBundleShortVersionString "$version"
check_plist CFBundleVersion "$version"
check_plist CFBundlePackageType APPL
check_plist CFBundleIconFile icon.icns
check_plist CFBundleInfoDictionaryVersion 6.0
check_plist LSMinimumSystemVersion 11.0
check_plist LSApplicationCategoryType public.app-category.games
check_plist NSHighResolutionCapable true

# shellcheck source=packaging/fetch.sh
. packaging/fetch.sh
# shellcheck source=packaging/private.sh
. packaging/private.sh
# shellcheck source=packaging/licences.sh
. packaging/licences.sh
# shellcheck source=packaging/release.sh
. packaging/release.sh

lock_release
clear_release 'sixstar-*-macos-universal.zip'
rm -rf "${stage:?}"
mkdir -p "$stage/release"

say "tools"
fetch cargo-about-macos.tar.gz
rm -rf "${tools:?}/cargo-about"
mkdir -p "$tools/cargo-about"
tar -xzf "$tools/cargo-about-macos.tar.gz" -C "$tools/cargo-about" --strip-components=1

say "the program"
# What a developer sets for their own builds must not reach a release.
unset RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CARGO_BUILD_TARGET CARGO_BUILD_RUSTFLAGS CARGO_TARGET_DIR
profiles=$(env | sed -n 's/^\(CARGO_PROFILE_[A-Za-z0-9_]*\)=.*/\1/p')
while IFS= read -r name; do
    [[ -n $name ]] || continue
    unset "$name"
done <<<"$profiles"
export CARGO_TARGET_DIR=$out/cargo
private_folders >"$stage/folders"
rust_flags=()
c_flags=()
while IFS=$'\t' read -r folder name; do
    rust_flags+=("--remap-path-prefix=$folder=$name")
    c_flags+=("$(printf %q "-ffile-prefix-map=$folder=$name")")
done <"$stage/folders"
if ((${#rust_flags[@]})); then
    CARGO_ENCODED_RUSTFLAGS=$(IFS=$'\x1f' && printf %s "${rust_flags[*]}")
    export CARGO_ENCODED_RUSTFLAGS
fi
export CFLAGS="${c_flags[*]}" CXXFLAGS="${c_flags[*]}" CC_SHELL_ESCAPED_FLAGS=1
export MACOSX_DEPLOYMENT_TARGET=11.0
for target in "${targets[@]}"; do
    cargo build --release --locked --bin sixstar --target "$target"
done

say "the app"
app=$stage/SixStar.app
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
binary=$app/Contents/MacOS/sixstar
lipo -create -output "$binary" \
    "$CARGO_TARGET_DIR/aarch64-apple-darwin/release/sixstar" \
    "$CARGO_TARGET_DIR/x86_64-apple-darwin/release/sixstar"
chmod 755 "$binary"
archs=$(lipo -archs "$binary")
sorted=$(printf '%s\n' "$archs" | tr ' ' '\n' | sort | tr '\n' ' ')
[[ $sorted == "arm64 x86_64 " ]] ||
    die "$binary has the processors '$archs', not x86_64 arm64"
cp packaging/Info.plist "$app/Contents/Info.plist"
iconutil -c icns packaging/sixstar.iconset -o "$app/Contents/Resources/icon.icns"
[[ -f $app/Contents/Resources/icon.icns ]] || die "iconutil made no icon.icns"
cp LICENSE "$app/Contents/Resources/LICENSE"
cp "$std_licenses" "$app/Contents/Resources/RUST-STANDARD-LIBRARY.html"
packaging/notices.sh "$app/Contents/Resources/THIRD-PARTY-NOTICES.txt" \
    "$tools/cargo-about/cargo-about" "$(git rev-parse HEAD)" "${targets[@]}"
font_licences "$app/Contents/Resources"

say "the signature"
codesign --force --deep --sign - "$app"
codesign --verify --strict --verbose=2 "$app"
answer=$("$binary" --version 2>"$stage/log") || die "the program does not start: $(<"$stage/log")"
[[ $answer == "sixstar $version" ]] || die "the program answers '$answer'"

say "the files"
zipname=sixstar-$version-macos-universal.zip
(cd "$stage" && ditto -c -k --keepParent SixStar.app "$stage/release/$zipname")

say "the search for this computer's names"
(cd "$stage/release" && ../../../../packaging/check-private.sh "./$zipname")

add_to_release
rm -rf "${stage:?}"
say "done"
[[ -z $(git status --porcelain) ]] || echo "built from files that no commit holds" >&2
(cd "$out/release" && cat SHA256SUMS && ls -l)
