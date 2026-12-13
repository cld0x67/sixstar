# shellcheck shell=sh
# Runs inside the sandbox, as `sh -c`: starts a sound system of its own, then the command in "$@" once
# a sound would be heard. Standard output and error belong to that command.
#
# $1 is `out` when the sound leaves through descriptor 8, and `silent` when it goes nowhere.
# Descriptor 9 gets one word, `ready` or the name of the program that failed.

sound=$1
shift

own=$XDG_RUNTIME_DIR/sixstar-sound
# Made here because pipewire-pulse looks for `pulse` and then makes it, and dies when a program that
# wants to play makes it in between.
# shellcheck disable=SC2174 # the folder above them is there
mkdir -p -m 0700 "$own" "$XDG_RUNTIME_DIR/pulse"
export PULSE_SERVER="unix:$XDG_RUNTIME_DIR/pulse/native"

output='node.name = sixstar node.description = Sixstar audio.position = [ FL FR ]'
tunnel=
silence=
if [ "$sound" = out ]; then
    # When the pipe is full it drops what does not fit, and never waits.
    tunnel="{ name = libpipewire-module-pipe-tunnel args = {
        tunnel.mode = sink pipe.filename = /proc/self/fd/8
        audio.format = S32LE audio.rate = 48000 audio.channels = 2 $output } }"
else
    silence="{ factory = adapter args = {
        factory.name = support.null-audio-sink media.class = Audio/Sink $output } }"
fi

libraries='context.spa-libs = {
    audio.convert.* = audioconvert/libspa-audioconvert
    support.* = support/libspa-support
}'

cat >"$own/pipewire.conf" <<END
context.properties = {
    core.daemon = true
    core.name = pipewire-0
    default.clock.rate = 48000
    default.clock.quantum = 512
    default.clock.min-quantum = 512
    default.clock.max-quantum = 512
}
$libraries
context.modules = [
    { name = libpipewire-module-protocol-native }
    { name = libpipewire-module-metadata }
    { name = libpipewire-module-spa-node-factory }
    { name = libpipewire-module-client-node }
    { name = libpipewire-module-access }
    { name = libpipewire-module-adapter }
    { name = libpipewire-module-link-factory }
    { name = libpipewire-module-session-manager }
    $tunnel
]
context.objects = [
    { factory = spa-node-factory args = {
        factory.name = support.node.driver node.name = Clock
        node.group = pipewire.dummy priority.driver = 200000 } }
    $silence
]
END

cat >"$own/pipewire-pulse.conf" <<END
$libraries
context.modules = [
    { name = libpipewire-module-protocol-native }
    { name = libpipewire-module-client-node }
    { name = libpipewire-module-adapter }
    { name = libpipewire-module-metadata }
    { name = libpipewire-module-protocol-pulse }
]
pulse.properties = { server.address = [ "unix:native" ] }
END

# Whole seconds since the computer started.
now() {
    read -r seconds _ </proc/uptime
    echo "${seconds%%.*}"
}
deadline=$(($(now) + 15))

fail() {
    echo "$1" >&9
    exit 1
}

# Starts a program that goes on without being a child of the command: one that waits for all of its
# children would never end.
start() {
    (
        # What an earlier game left in its home does not decide how these start.
        unset XDG_CACHE_HOME XDG_CONFIG_HOME XDG_DATA_HOME XDG_STATE_HOME
        HOME=$own PIPEWIRE_CONFIG_DIR=$own "$1" >/dev/null 2>&1 9>&- &
        echo $! >"$own/$1.pid"
    )
    started="$started $1"
}

# Waits until "$2" succeeds. When that does not happen in time, it is the fault of the program "$1".
wait_for() {
    while :; do
        for program in $started; do
            kill -0 "$(cat "$own/$program.pid")" 2>/dev/null || fail "$program"
        done
        "$2" && return
        [ "$(now)" -lt "$deadline" ] || fail "$1"
        sleep 0.02
    done
}

graph_stands() {
    [ -S "$XDG_RUNTIME_DIR/pipewire-0" ]
}

server_answers() {
    timeout 2 pactl info >/dev/null 2>&1
}

# Nothing but the session manager connects a player with the output, so a short silence that plays to
# its end shows that it works.
sound_is_heard() {
    head -c 3840 /dev/zero | timeout 5 pacat --playback >/dev/null 2>&1 &&
        LC_ALL=C timeout 2 pactl info 2>/dev/null | grep -qx 'Default Sink: sixstar'
}

started=
start pipewire
wait_for pipewire graph_stands
start wireplumber 8>&-
start pipewire-pulse 8>&-
wait_for pipewire-pulse server_answers
wait_for wireplumber sound_is_heard

echo ready >&9
exec "$@" 8>&- 9>&-
