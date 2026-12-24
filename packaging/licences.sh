# shellcheck shell=bash
# Sourced by the Windows and macOS build scripts: copies the licence text beside each font under
# ui/fonts into folder $1, named so that each one says which font it belongs to. Uses `die` from
# the script that sources it.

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
