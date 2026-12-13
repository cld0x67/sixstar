#!/bin/sh
# Starts the released program on this system and says what the system lacks for its window.
# Usage: try-here.sh FOLDER   (a release, with its archive unpacked beside it)
set -u # no -e: every check runs and reports

folder=${1:?usage: try-here.sh FOLDER}
failed=0

fail() {
    echo "  FAILED: $1"
    failed=1
}

# The loader itself says whether it finds a library.
has_library() {
    case $(LD_PRELOAD=$1 /bin/true 2>&1) in
        *"$1"*) return 1 ;;
    esac
}

missing() {
    for library; do
        has_library "$library" || printf ' %s' "$library"
    done
}

# shellcheck source=/dev/null
(. /etc/os-release && echo "${PRETTY_NAME:-unknown system}")
for archive in "$folder"/sixstar-*.tar.gz; do
    name=${archive##*/}
    name=${name%.tar.gz}
done
version=${name#sixstar-}
version=${version%-*}
program=$folder/$name/bin/sixstar
image=$folder/$name.AppImage

answer=$("$program" --version 2>&1)
[ "$answer" = "sixstar $version" ] || fail "the program answers: $answer"

absent=
[ -e /dev/fuse ] || absent=' /dev/fuse,'
command -v fusermount3 >/dev/null || command -v fusermount >/dev/null || absent="$absent fusermount,"
[ -w /tmp ] || absent="$absent a writable /tmp,"
answer=$("$image" --version 2>&1)
if [ "$answer" = "sixstar $version" ]; then
    echo "  the AppImage starts${absent:+ without${absent%,}}"
else
    fail "the AppImage answers: $answer"
fi

# No desktop here: the program must start its window and say so, not die on the way.
answer=$(env -u WAYLAND_DISPLAY -u WAYLAND_SOCKET -u DISPLAY "$program" 2>&1)
case $answer in
    'error: no desktop session found'*) ;;
    *) fail "without a desktop the program says: $answer" ;;
esac

# Each of these was hidden from the program in turn, and the window stayed away.
wayland='libwayland-client.so.0 libwayland-egl.so.1 libxkbcommon.so.0 libEGL.so.1'
x11='libX11.so.6 libX11-xcb.so.1 libXcursor.so.1 libXi.so.6 libXrender.so.1 libxkbcommon.so.0
    libxkbcommon-x11.so.0'

# shellcheck disable=SC2086  # a list of names without blanks
lacks=$(missing $wayland)
echo "  for its window on Wayland it lacks${lacks:-" nothing"}"
# shellcheck disable=SC2086  # as above
lacks=$(missing $x11)
has_library libEGL.so.1 || has_library libGL.so.1 || lacks="$lacks libEGL.so.1"
echo "  for its window on X11 it lacks${lacks:-" nothing"}"

# shellcheck disable=SC2046,SC2086  # as above
lacks=$(missing $(LC_ALL=C grep -aoE 'lib[A-Za-z0-9_-]+\.so(\.[0-9]+)+' "$program" |
    sort -u | grep -vxF -e "$(printf '%s\n' $wayland $x11)"))
echo "  of what else the program looks for it lacks${lacks:-" nothing"}"

exit "$failed"
