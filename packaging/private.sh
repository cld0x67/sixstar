# shellcheck shell=bash
# Sourced by the script that keeps this computer out of a build and by the one that checks that.

# Prints each folder a compiler can write into a program, a tab, and the neutral name to put in
# its place. rustc takes the last line that matches, so the narrower folders come last.
private_folders() {
    local root metadata sysroot commit folder name passwd_home
    root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P) || return
    metadata=$(cargo metadata --no-deps --format-version 1 --manifest-path "$root/Cargo.toml") || return
    sysroot=$(rustc --print sysroot) || return
    commit=$(rustc -vV | sed -n 's/^commit-hash: //p') || return
    # The home in the user database, which may differ from $HOME; some systems have neither
    # `getent` nor `dscl`.
    if command -v getent >/dev/null 2>&1; then
        passwd_home=$(getent passwd "$(id -u)" | cut -d: -f6) || passwd_home=
    elif command -v dscl >/dev/null 2>&1; then
        passwd_home=$(dscl . -read "/Users/$(id -un)" NFSHomeDirectory 2>/dev/null |
            sed -n 's/^NFSHomeDirectory: //p') || passwd_home=
    else
        passwd_home=
    fi

    while IFS=$'\t' read -r folder name; do
        # `/tmp`, `/root` and the like tell nothing and stand in every other program.
        [[ $folder == /*/* && $folder != /var/tmp ]] || continue
        printf '%s\t%s\n' "$folder" "$name"
        # A home behind a link has two names.
        [[ ! -d $folder ]] || printf '%s\t%s\n' "$(cd -P "$folder" && pwd)" "$name"
    done <<-FOLDERS
		$passwd_home	/home
		$HOME	/home
		${TMPDIR:-/tmp}	/tmp
		$root	/sixstar
		$(sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p' <<<"$metadata")	/target
		$(sed -n 's/.*"build_directory":"\([^"]*\)".*/\1/p' <<<"$metadata")	/target
		${CARGO_HOME:-$HOME/.cargo}	/cargo
		$sysroot	/rust
		$sysroot/lib/rustlib/src/rust	/rustc/$commit
		FOLDERS
}

# Prints the names that would point at this computer or its user.
private_names() {
    local host user
    user=$(id -un) || return
    # `root` and the account of every GitHub machine tell nothing, and `runner.rs` is a file of a
    # crate; the folder /home/runner is still one of `private_folders`.
    [[ $(id -u) == 0 || ${GITHUB_ACTIONS:-}/$user == true/runner ]] || printf '%s\n' "$user"
    host=$(uname -n) || return
    [[ $host == localhost* ]] || printf '%s\n' "${host%%.*}"
}
