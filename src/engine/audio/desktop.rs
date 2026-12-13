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
    PlaybackStreamParams, Prop, Props, ProtocolError, PulseError, SampleFormat, SampleSpec,
    SetClientNameReply, TagStructRead, TagStructReader,
    stream::{BufferAttr, StreamFlags},
};

use super::bridge::{CHANNELS, Frame, RATE};

/// What the person reads in the volume mixer.
const NAME: &CStr = c"Sixstar";
const APPLICATION_ID: &CStr = c"io.github.uwuclxdy.sixstar";

const FRAME_BYTES: u32 = size_of::<Frame>() as u32;
/// What the server is asked to hold, 65 ms: this is how late the game, its sound system and the
/// launcher may be together before the sound breaks off.
const HELD: u32 = RATE * 65 / 1000 * FRAME_BYTES;
/// What it asks for at once, 12 ms. PipeWire also takes it as the pace for its devices.
const REQUEST: u32 = RATE * 12 / 1000 * FRAME_BYTES;

/// PulseAudio refuses a cookie of any other length, and takes one of zeros from a program of the
/// same person, whom it knows by the socket (measured 2026-12-13, PulseAudio 17.0).
const COOKIE: usize = 256;

/// No message that a stream like this one gets comes near this length.
const LONGEST_MESSAGE: usize = 64 * 1024;

/// Where the desktop's sound server listens.
#[derive(Debug, Clone)]
pub(super) struct Address(PathBuf);

impl Address {
    /// Finds it the way PulseAudio's own programs do, or `None` in a session without a runtime
    /// folder.
    pub(super) fn of_this_session() -> Option<Self> {
        Self::find(|name| env::var_os(name).filter(|value| !value.is_empty()))
    }

    fn find(variable: impl Fn(&str) -> Option<OsString>) -> Option<Self> {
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
    /// The stream stands, and the server holds this much of it.
    Opened(usize),
    Resized(usize),
    Asked(usize),
}

/// A connection with one playing stream. Nothing here blocks.
#[derive(Debug)]
pub(super) struct Desktop {
    socket: UnixStream,
    version: u16,
    state: State,
    incoming: Vec<u8>,
    outgoing: Vec<u8>,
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
    pub(super) fn connect(address: &Address) -> io::Result<Self> {
        let socket = UnixStream::connect(&address.0)?;
        socket.set_nonblocking(true)?;
        let mut desktop = Self {
            socket,
            version: protocol::MAX_VERSION,
            state: State::Greeting,
            incoming: Vec::new(),
            outgoing: Vec::new(),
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

    /// Whether something waits for the server to read on.
    pub(super) fn is_behind(&self) -> bool {
        !self.outgoing.is_empty()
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
                    while let Some(message) = self.next_message()? {
                        events.extend(self.understand(&message).map_err(io::Error::other)?);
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

    /// Takes the next whole message without its descriptor.
    fn next_message(&mut self) -> io::Result<Option<Vec<u8>>> {
        let Some(mut descriptor) = self.incoming.get(..DESCRIPTOR_SIZE) else {
            return Ok(None);
        };
        let length = protocol::read_descriptor(&mut descriptor)
            .map_err(io::Error::other)?
            .length as usize;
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
        Ok(Some(message))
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
            Command::PlaybackStreamKilled(_) => Err(ProtocolError::ServerError(PulseError::Killed)),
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
                self.say(&Command::CreatePlaybackStream(stream()))?;
                Ok(None)
            }
            State::Opening => {
                let opened = answer.read::<Opened>()?;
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

    #[test]
    fn server_that_speaks_nonsense_is_left() {
        let long = [[0xff; 4], [0; 4], [0; 4], [0; 4], [0; 4]].concat();
        let unknown = [&[0, 0, 0, 1][..], &[0xff; 4], &[0; 12], b"?"].concat();
        for nonsense in [long, unknown] {
            let (socket, mut server) = UnixStream::pair().unwrap();
            socket.set_nonblocking(true).unwrap();
            let mut desktop = Desktop {
                socket,
                version: protocol::MAX_VERSION,
                state: State::Greeting,
                incoming: Vec::new(),
                outgoing: Vec::new(),
            };
            let (start, end) = nonsense.split_at(7);
            server.write_all(start).unwrap();
            assert_eq!(desktop.listen().unwrap(), [], "half a message says nothing");
            server.write_all(end).unwrap();
            desktop.listen().unwrap_err();
        }
    }
}
