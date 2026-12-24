# shellcheck shell=bash
# Sourced by the build scripts: licence texts that stand beside the notice, for what neither cargo
# nor the notice's own list knows. Uses `die` from the script that sources it.

# Prints the text on this computer for the MinGW-w64 runtime that the compiler links in.
mingw_licence() {
    local runtime prefix text
    runtime=$(x86_64-w64-mingw32-gcc -print-file-name=crt2.o)
    [[ $runtime == /* ]] || die "x86_64-w64-mingw32-gcc comes without the MinGW-w64 runtime"
    runtime=$(cd -P "${runtime%/*}" && pwd)
    prefix=${runtime%/x86_64-w64-mingw32/*}
    # Where Arch and where Debian and Ubuntu put it.
    for text in "$prefix/share/licenses/mingw-w64-crt/COPYING.MinGW-w64-runtime.txt" \
        "$prefix/share/doc/mingw-w64-common/copyright"; do
        if [[ -f $text ]] && grep -q 'mingw-w64 project' "$text"; then
            printf '%s\n' "$text"
            return
        fi
    done
    die "no licence text of the MinGW-w64 runtime under $prefix/share"
}

# Prints the texts for the MinGW-w64 runtime, $1 being what `mingw_licence` printed.
mingw_licences() {
    cat "$1"
    printf '\n%080d\n\nwinpthreads, the threads library of MinGW-w64\n\n' 0 | tr 0 -
    cat packaging/licences/winpthreads.txt
}

# Prints the texts for what zig, unpacked in folder $1, links into a program for Linux.
zig_licences() {
    local text
    for text in "$1/LICENSE" "$1/lib/libunwind/LICENSE.TXT"; do
        [[ -s $text ]] || die "zig comes without $text"
    done
    printf 'compiler_rt, a part of Zig, for the programs that hold it\n\n'
    cat "$1/LICENSE"
    printf '\n%080d\n\nlibunwind, a part of LLVM\n\n' 0 | tr 0 -
    cat "$1/lib/libunwind/LICENSE.TXT"
}

# Copies the licence text beside each font under ui/fonts into folder $1, named so that each one
# says which font it belongs to.
font_licences() {
    local dest=$1 folder base cap text name dest_name found
    [[ -d $dest ]] || die "$dest is not a folder"
    found=0
    for folder in ui/fonts/*/; do
        [[ -d $folder ]] || continue
        found=1
        base=${folder%/}
        base=${base##*/}
        cap=$(printf '%s' "${base:0:1}" | tr '[:lower:]' '[:upper:]')${base:1}
        name=
        for text in "$folder"/OFL*.txt "$folder"/LICEN[CS]E* "$folder"/COPYING*; do
            [[ -f $text ]] || continue
            name=${text##*/}
            case $name in
                OFL*.txt) dest_name=OFL-$cap.txt ;;
                *.*) dest_name=$cap-${name%.*}.${name##*.} ;;
                *) dest_name=$cap-$name.txt ;;
            esac
            cp "$text" "$dest/$dest_name"
        done
        [[ -n $name ]] || die "no licence beside the fonts in $folder"
    done
    ((found)) || die "no fonts under ui/fonts"
}
