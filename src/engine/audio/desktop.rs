//! A stream to the sound server of the person's desktop, over the PulseAudio protocol: PulseAudio and
//! PipeWire both speak it, and no sound library has to be installed or loaded.

use std::ffi::{CStr, OsString};
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::{env, fs, mem};

use pulseaudio::protocol::{
    self, AuthParams, AuthReply, ChannelMap, Command, DESCRIPTOR_SIZE, Descriptor, DescriptorFlags,
    PlaybackStreamParams, Prop, Props, ProtocolError, PulseError, RecordStreamParams, SampleFormat,
    SampleSpec, SetClientNameReply, TagStructRead, TagStructReader,
    stream::{BufferAttr, StreamFlags},
};
use rustix::event::{PollFd, PollFlags};
use rustix::net::{self, AddressFamily, SocketAddrUnix, SocketFlags, SocketType};

use super::Way;
use super::bridge::{CHANNELS, Frame, RATE, loudness};

/// What the person reads in the volume mixer.
const NAME: &CStr = c"Sixstar";
const APPLICATION_ID: &CStr = c"io.github.uwuclxdy.sixstar";

const FRAME_BYTES: u32 = size_of::<Frame>() as u32;
/// What the server is asked to hold, 65 ms: this is how late the game, its sound system and the
/// launcher may be together before the sound breaks off.
const HELD: u32 = RATE * 65 / 1000 * FRAME_BYTES;
/// What it asks for at once, 12 ms. PipeWire also takes it as the pace for its devices.
const REQUEST: u32 = RATE * 12 / 1000 * FRAME_BYTES;

/// A recorded frame: whole numbers, so that no sample is louder than full scale.
type Recorded = [[u8; 4]; CHANNELS];
const RECORDED_BYTES: u32 = size_of::<Recorded>() as u32;
/// What a recording hands over at once, 10 ms. PipeWire also takes it as the pace for the input.
const FRAGMENT: u32 = RATE * 10 / 1000 * RECORDED_BYTES;
/// What the server keeps of a recording that the launcher did not take: what is older is lost.
const KEPT: u32 = RATE * 65 / 1000 * RECORDED_BYTES;
/// Recorded sound that waits here for the caller at most, besides a part of a frame. More from a
/// server is lost.
const MOST_RECORDED: usize = 64 * 1024;

/// PulseAudio refuses a cookie of any other length, and takes one of zeros from a program of the
/// same person, whom it knows by the socket (measured 2026-12-13, PulseAudio 17.0).
const COOKIE: usize = 256;

/// No message that a stream like this one gets comes near this length.
const LONGEST_MESSAGE: usize = 64 * 1024;
/// The channel that a command comes on. Sound comes on the channel of its stream.
const COMMAND: u32 = u32::MAX;

/// Where the desktop's sound server listens.
#[derive(Debug, Clone)]
pub(super) struct Address(pub(super) PathBuf);

impl Address {
    /// Finds it the way PulseAudio's own programs do, or `None` in a session without a runtime
    /// folder.
    pub(super) fn of_this_session() -> Option<Self> {
        Self::find(|name| env::var_os(name).filter(|value| !value.is_empty()))
    }

    /// Finds it in the session whose variables `variable` gives, each `None` when unset or empty.
    pub(super) fn find(variable: impl Fn(&str) -> Option<OsString>) -> Option<Self> {
        // A list of servers, each with `{machine}` before it when it counts on one machine only.
        // One that is no file is a server on another machine.
        let named = variable("PULSE_SERVER").and_then(|servers| {
            servers.to_str()?.split_whitespace().find_map(|server| {
                let server = server
                    .strip_prefix('{')
                    .and_then(|rest| Some(rest.split_once('}')?.1))
                    .unwrap_or(server);
                let path = server.strip_prefix("unix:").unwrap_or(server);
                path.starts_with('/').then(|| PathBuf::from(path))
            })
        });
        named
            .or_else(|| Some(PathBuf::from(variable("PULSE_RUNTIME_PATH")?).join("native")))
            .or_else(|| Some(PathBuf::from(variable("XDG_RUNTIME_DIR")?).join("pulse/native")))
            .map(Self)
    }
}

/// What the server says, in frames.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Event {
    /// The stream stands, and the server holds this much of it. A recording holds nothing.
    Opened(usize),
    Resized(usize),
    Asked(usize),
}

/// A connection with one stream, that plays to the default output or records from the default
/// input. Nothing here blocks.
#[derive(Debug)]
pub(super) struct Desktop {
    socket: UnixStream,
    way: Way,
    version: u16,
    state: State,
    incoming: Vec<u8>,
    outgoing: Vec<u8>,
    /// What the server recorded and the caller did not take yet.
    recorded: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Greeting,
    Introducing,
    Opening,
    Open { channel: u32 },
}

/// The start of the server's answer to [`Command::CreatePlaybackStream`]. The rest names the device,
/// and there may be none.
#[derive(Debug)]
struct Opened {
    channel: u32,
    length: u32,
}

impl Desktop {
    /// A server whose queue of new connections is full fails at once, so it can be tried again.
    pub(super) fn connect(address: &Address, way: Way) -> io::Result<Self> {
        let flags = SocketFlags::NONBLOCK | SocketFlags::CLOEXEC;
        let socket = net::socket_with(AddressFamily::UNIX, SocketType::STREAM, flags, None)?;
        net::connect(&socket, &SocketAddrUnix::new(&address.0)?)?;
        let socket = UnixStream::from(socket);
        let mut desktop = Self {
            socket,
            way,
            version: protocol::MAX_VERSION,
            state: State::Greeting,
            incoming: Vec::new(),
            outgoing: Vec::new(),
            recorded: Vec::new(),
        };
        let found = pulseaudio::cookie_path_from_env().and_then(|path| fs::read(path).ok());
        desktop.say(&Command::Auth(AuthParams {
            version: protocol::MAX_VERSION,
            supports_shm: false,
            supports_memfd: false,
            cookie: cookie(found),
        }))?;
        Ok(desktop)
    }

    /// What to wait for: what the server says, and room for what waits for it to read on.
    pub(super) fn poll_fd(&self) -> PollFd<'_> {
        let mut wanted = PollFlags::IN;
        wanted.set(PollFlags::OUT, !self.outgoing.is_empty());
        PollFd::new(self, wanted)
    }

    pub(super) fn play(&mut self, frames: &[Frame]) -> io::Result<()> {
        let State::Open { channel } = self.state else {
            return Ok(());
        };
        let samples = frames.as_flattened();
        if samples.is_empty() {
            return Ok(());
        }
        let descriptor = Descriptor {
            length: u32::try_from(size_of_val(samples)).map_err(io::Error::other)?,
            channel,
            offset: 0,
            flags: DescriptorFlags::empty(),
        };
        protocol::write_descriptor(&mut self.outgoing, &descriptor).map_err(io::Error::other)?;
        self.outgoing
            .extend(samples.iter().flat_map(|sample| sample.to_le_bytes()));
        self.send()
    }

    /// Sends what the server has room for.
    pub(super) fn send(&mut self) -> io::Result<()> {
        let mut sent = 0;
        let result = loop {
            match self.socket.write(&self.outgoing[sent..]) {
                Ok(0) => break Ok(()),
                Ok(count) => sent += count,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break Ok(()),
                Err(error) => break Err(error),
            }
        };
        self.outgoing.drain(..sent);
        result
    }

    /// Reads what the server said. An error means that the stream is gone.
    pub(super) fn listen(&mut self) -> io::Result<Vec<Event>> {
        let mut events = Vec::new();
        let mut buffer = [0; 4096];
        loop {
            match self.socket.read(&mut buffer) {
                Ok(0) => return Err(io::ErrorKind::ConnectionAborted.into()),
                Ok(count) => {
                    self.incoming.extend(&buffer[..count]);
                    while let Some((channel, message)) = self.next_message()? {
                        if channel == COMMAND {
                            events.extend(self.understand(&message).map_err(io::Error::other)?);
                        } else {
                            self.keep(channel, &message)?;
                        }
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(error) => return Err(error),
            }
        }
        self.send()?;
        Ok(events)
    }

    /// Appends the whole frames that were recorded, and keeps the rest for the next time.
    pub(super) fn take_recorded(&mut self, out: &mut Vec<Frame>) {
        let (samples, _) = self.recorded.as_chunks();
        let (frames, _) = samples.as_chunks::<CHANNELS>();
        out.extend(frames.iter().map(|frame| frame.map(loudness)));
        let taken = size_of_val(frames);
        self.recorded.drain(..taken);
    }

    /// Takes the next whole message, and the channel it came on, without its descriptor.
    fn next_message(&mut self) -> io::Result<Option<(u32, Vec<u8>)>> {
        let Some(mut descriptor) = self.incoming.get(..DESCRIPTOR_SIZE) else {
            return Ok(None);
        };
        let descriptor = protocol::read_descriptor(&mut descriptor).map_err(io::Error::other)?;
        let length = descriptor.length as usize;
        if length > LONGEST_MESSAGE {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let end = DESCRIPTOR_SIZE + length;
        if self.incoming.len() < end {
            return Ok(None);
        }
        let rest = self.incoming.split_off(end);
        let mut message = mem::replace(&mut self.incoming, rest);
        message.drain(..DESCRIPTOR_SIZE);
        Ok(Some((descriptor.channel, message)))
    }

    /// Keeps the sound that came on `channel`, which must be the open recording's.
    fn keep(&mut self, channel: u32, sound: &[u8]) -> io::Result<()> {
        if self.way != Way::Microphone || self.state != (State::Open { channel }) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        // A server that sends faster than the launcher takes loses the oldest whole frames: what
        // is late is worth least.
        let excess = (self.recorded.len() + sound.len()).saturating_sub(MOST_RECORDED);
        let whole = self.recorded.len() - self.recorded.len() % RECORDED_BYTES as usize;
        let cut = excess.next_multiple_of(RECORDED_BYTES as usize).min(whole);
        self.recorded.drain(..cut);
        self.recorded.extend(sound);
        Ok(())
    }

    fn understand(&mut self, message: &[u8]) -> Result<Option<Event>, ProtocolError> {
        let mut rest = message;
        let (_, command) = match Command::read_tag_prefixed(&mut rest, self.version) {
            // Newer servers say things that are no concern of a stream.
            Err(ProtocolError::Unimplemented(..)) => return Ok(None),
            command => command?,
        };
        match command {
            Command::Error(error) => Err(ProtocolError::ServerError(error)),
            Command::Reply => self.proceed(rest),
            Command::PlaybackStreamKilled(_) | Command::RecordStreamKilled(_) => {
                Err(ProtocolError::ServerError(PulseError::Killed))
            }
            Command::Request(request) => Ok(Some(Event::Asked(in_frames(request.length)))),
            Command::PlaybackStreamMoved(moved) => Ok(Some(Event::Resized(in_frames(
                moved.buffer_attr.target_length,
            )))),
            Command::PlaybackBufferAttrChanged(changed) => Ok(Some(Event::Resized(in_frames(
                changed.buffer_attr.target_length,
            )))),
            _ => Ok(None),
        }
    }

    /// The server answered the one question that is open.
    fn proceed(&mut self, mut answer: &[u8]) -> Result<Option<Event>, ProtocolError> {
        let mut answer = TagStructReader::new(&mut answer, self.version);
        match self.state {
            State::Greeting => {
                self.version = answer.read::<AuthReply>()?.version.min(self.version);
                self.state = State::Introducing;
                self.say(&Command::SetClientName(names()))?;
                Ok(None)
            }
            State::Introducing => {
                answer.read::<SetClientNameReply>()?;
                self.state = State::Opening;
                self.say(&match self.way {
                    Way::Speakers => Command::CreatePlaybackStream(stream()),
                    Way::Microphone => Command::CreateRecordStream(recording()),
                })?;
                Ok(None)
            }
            State::Opening => {
                let opened = match self.way {
                    Way::Speakers => answer.read::<Opened>()?,
                    // The rest names the device and the buffer, which the launcher does not need.
                    Way::Microphone => Opened {
                        channel: answer.read_u32()?,
                        length: 0,
                    },
                };
                self.state = State::Open {
                    channel: opened.channel,
                };
                Ok(Some(Event::Opened(in_frames(opened.length))))
            }
            State::Open { .. } => Ok(None),
        }
    }

    fn say(&mut self, command: &Command) -> io::Result<()> {
        protocol::write_command_message(&mut self.outgoing, 0, command, self.version)
            .map_err(io::Error::other)?;
        self.send()
    }
}

impl AsFd for Desktop {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.socket.as_fd()
    }
}

impl TagStructRead for Opened {
    fn read(ts: &mut TagStructReader<'_>, _version: u16) -> Result<Self, ProtocolError> {
        let channel = ts.read_u32()?;
        let _stream = ts.read_u32()?;
        let _asked = ts.read_u32()?;
        let _longest = ts.read_u32()?;
        let length = ts.read_u32()?;
        Ok(Self { channel, length })
    }
}

fn names() -> Props {
    let mut names = Props::new();
    names.set(Prop::ApplicationName, NAME);
    names.set(Prop::ApplicationId, APPLICATION_ID);
    names.set(Prop::ApplicationIconName, APPLICATION_ID);
    names
}

/// No device is named, so the stream goes wherever the desktop's default output is.
fn stream() -> PlaybackStreamParams {
    let mut props = names();
    // No role: PulseAudio then remembers one volume for all programs with that role.
    props.set(Prop::MediaName, NAME);
    PlaybackStreamParams {
        sample_spec: SampleSpec {
            format: SampleFormat::Float32Le,
            channels: CHANNELS as u8,
            sample_rate: RATE,
        },
        channel_map: ChannelMap::stereo(),
        buffer_attr: BufferAttr {
            target_length: HELD,
            pre_buffering: HELD / 2,
            minimum_request_length: REQUEST,
            ..Default::default()
        },
        flags: StreamFlags {
            early_requests: true,
            ..Default::default()
        },
        props,
        ..Default::default()
    }
}

/// No device is named, so the stream records from wherever the desktop's default input is.
fn recording() -> RecordStreamParams {
    let mut props = names();
    props.set(Prop::MediaName, NAME);
    RecordStreamParams {
        sample_spec: SampleSpec {
            format: SampleFormat::S32Le,
            channels: CHANNELS as u8,
            sample_rate: RATE,
        },
        channel_map: ChannelMap::stereo(),
        buffer_attr: BufferAttr {
            max_length: KEPT,
            fragment_size: FRAGMENT,
            ..Default::default()
        },
        flags: StreamFlags {
            adjust_latency: true,
            ..Default::default()
        },
        props,
        ..Default::default()
    }
}

/// The cookie of the person's sound server where one was found, else zeros.
fn cookie(found: Option<Vec<u8>>) -> Vec<u8> {
    found
        .filter(|cookie| cookie.len() == COOKIE)
        .unwrap_or_else(|| vec![0; COOKIE])
}

fn in_frames(bytes: u32) -> usize {
    (bytes / FRAME_BYTES) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_is_found_where_pulseaudio_looks_for_it() {
        let runtime = ("XDG_RUNTIME_DIR", "/run/user/7");
        let older = ("PULSE_RUNTIME_PATH", "/run/pulse-7");
        for (variables, expected) in [
            (vec![], None),
            (vec![runtime], Some("/run/user/7/pulse/native")),
            (vec![runtime, older], Some("/run/pulse-7/native")),
            (
                vec![runtime, older, ("PULSE_SERVER", "unix:/s/one")],
                Some("/s/one"),
            ),
            (vec![("PULSE_SERVER", "/s/one")], Some("/s/one")),
            (
                vec![("PULSE_SERVER", "{4f1c}unix:/s/one tcp:far unix:/s/two")],
                Some("/s/one"),
            ),
            (
                vec![("PULSE_SERVER", "tcp:far unix:/s/two")],
                Some("/s/two"),
            ),
            (
                vec![runtime, ("PULSE_SERVER", "tcp:far:4713")],
                Some("/run/user/7/pulse/native"),
            ),
        ] {
            let found = Address::find(|name| {
                let (_, value) = variables.iter().find(|(other, _)| *other == name)?;
                Some(value.into())
            });
            assert_eq!(
                found.map(|address| address.0),
                expected.map(PathBuf::from),
                "{variables:?}"
            );
        }
    }

    #[test]
    fn cookie_has_the_length_that_pulseaudio_takes() {
        let own = vec![7; COOKIE];
        for (found, expected) in [
            (None, vec![0; COOKIE]),
            (Some(Vec::new()), vec![0; COOKIE]),
            (Some(vec![7; 3]), vec![0; COOKIE]),
            (Some(own.clone()), own),
        ] {
            assert_eq!(cookie(found.clone()), expected, "{found:?}");
        }
    }

    /// A connection in `state` to a server that the test plays.
    fn connected(way: Way, state: State) -> (Desktop, UnixStream) {
        let (socket, server) = UnixStream::pair().unwrap();
        socket.set_nonblocking(true).unwrap();
        let desktop = Desktop {
            socket,
            way,
            version: protocol::MAX_VERSION,
            state,
            incoming: Vec::new(),
            outgoing: Vec::new(),
            recorded: Vec::new(),
        };
        (desktop, server)
    }

    /// The descriptor of `length` bytes of sound on `channel`.
    fn sound_on(channel: u32, length: u32) -> Vec<u8> {
        [
            length.to_be_bytes(),
            channel.to_be_bytes(),
            [0; 4],
            [0; 4],
            [0; 4],
        ]
        .concat()
    }

    #[test]
    fn server_that_speaks_nonsense_is_left() {
        let long = [[0xff; 4], [0; 4], [0; 4], [0; 4], [0; 4]].concat();
        let unknown = [&[0, 0, 0, 1][..], &[0xff; 4], &[0; 12], b"?"].concat();
        for nonsense in [long, unknown] {
            let (mut desktop, mut server) = connected(Way::Speakers, State::Greeting);
            let (start, end) = nonsense.split_at(7);
            server.write_all(start).unwrap();
            assert_eq!(desktop.listen().unwrap(), [], "half a message says nothing");
            server.write_all(end).unwrap();
            desktop.listen().unwrap_err();
        }
    }

    #[test]
    fn recorded_sound_comes_as_whole_frames_no_louder_than_full_scale() {
        let (mut desktop, mut server) = connected(Way::Microphone, State::Open { channel: 3 });
        // Half of full scale, the loudest sample there is, silence, and half a frame.
        let sound = [0x4000_0000, i32::MIN, 0, i32::MAX, 0x4000_0000]
            .map(i32::to_le_bytes)
            .concat();
        let (start, end) = sound.split_at(6);
        for part in [start, end] {
            server
                .write_all(&sound_on(3, u32::try_from(part.len()).unwrap()))
                .unwrap();
            server.write_all(part).unwrap();
        }
        assert_eq!(desktop.listen().unwrap(), []);
        let mut frames = Vec::new();
        desktop.take_recorded(&mut frames);
        // The loudest positive whole number is full scale too, as near as an `f32` comes.
        assert_eq!(frames, [[0.5, -1.0], [0.0, 1.0]]);
        assert_eq!(desktop.recorded, 0x4000_0000_i32.to_le_bytes());
    }

    #[test]
    fn sound_from_a_server_that_floods_is_lost_beyond_its_bound() {
        let (mut desktop, mut server) = connected(Way::Microphone, State::Open { channel: 3 });
        // Nobody takes what was recorded in between. Each part has a number of its own.
        for number in 0..32 {
            server.write_all(&sound_on(3, 4096)).unwrap();
            server.write_all(&[number; 4096]).unwrap();
            desktop.listen().unwrap();
        }
        let kept: Vec<u8> = desktop.recorded.chunks(4096).map(|part| part[0]).collect();
        assert_eq!(kept, (16..32).collect::<Vec<u8>>());
        assert_eq!(desktop.recorded.len(), MOST_RECORDED);
    }

    #[test]
    fn oldest_sound_goes_in_whole_frames() {
        let (mut desktop, mut server) = connected(Way::Microphone, State::Open { channel: 3 });
        // Half a frame first: the frames from then on are cut in the middle of each part.
        server.write_all(&sound_on(3, 4)).unwrap();
        server.write_all(&[1; 4]).unwrap();
        desktop.listen().unwrap();
        for _ in 0..16 {
            server.write_all(&sound_on(3, 4096)).unwrap();
            server.write_all(&[2; 4096]).unwrap();
            desktop.listen().unwrap();
        }
        // 4 + 16 * 4096 bytes are 4 over the bound: the first whole frame goes, half of it the
        // first part's.
        assert_eq!(desktop.recorded.len(), MOST_RECORDED - 4);
        assert_eq!(desktop.recorded, vec![2; MOST_RECORDED - 4]);
    }

    #[test]
    fn sound_on_any_other_channel_is_nonsense() {
        for (way, state, channel) in [
            (Way::Microphone, State::Open { channel: 3 }, 4),
            (Way::Microphone, State::Opening, 3),
            (Way::Speakers, State::Open { channel: 3 }, 3),
        ] {
            let (mut desktop, mut server) = connected(way, state);
            server.write_all(&sound_on(channel, 8)).unwrap();
            server.write_all(&[0; 8]).unwrap();
            desktop.listen().unwrap_err();
            assert_eq!(desktop.recorded, [] as [u8; 0]);
        }
    }
}
