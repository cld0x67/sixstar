//! Takes samples at the pace of one clock and gives them at the pace of another.
//!
//! The two clocks differ by some parts in a million, so the bridge stretches or shortens the sound by
//! as much: the number of frames on the way, and with it the delay, stays at one value. Only after a
//! standstill of one side is sound left out.

use std::collections::VecDeque;
use std::time::Duration;

use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{
    Adjustable, Async, FixedAsync, Resampler, SincInterpolationParameters, WindowFunction,
};

/// Frames in a second, on both sides.
pub(super) const RATE: u32 = 48_000;
pub(super) const CHANNELS: usize = 2;
pub(super) type Frame = [f32; CHANNELS];

/// Frames the resampler takes at once.
const CHUNK: usize = 64;

/// Frames on the way besides those the receiver holds when its buffer is full. They let the sender
/// come in packets.
const RESERVE: usize = frames(Duration::from_millis(10));
/// Frames above the target that only a standstill leaves behind. Fewer go away with the correction.
const SURPLUS: usize = frames(Duration::from_millis(35));
/// The surplus must last this long before it is left out.
const PATIENCE: Duration = Duration::from_millis(500);
/// Frames waiting here that say the receiver stands still.
const FULL: usize = frames(Duration::from_millis(150));
/// How long the sound takes to fade where it would break off.
const FADE: usize = frames(Duration::from_millis(5));

/// The strongest correction, 2.6 hundredths of a semitone. An ear notices about five.
const MAX_CORRECTION: f64 = 1.5e-3;
/// How fast an error in the delay is corrected: a tenth of it per second.
const PROPORTIONAL: f64 = 0.1;
/// A quarter of the square of [`PROPORTIONAL`]: the delay returns without swinging.
const INTEGRAL: f64 = 0.0025;
/// The delay jumps with each packet, so its mean over about this many seconds is judged.
const MEAN_OVER: f64 = 1.0;
/// A pause between two events counts no longer than this many seconds.
const LONGEST_PAUSE: f64 = 0.1;

/// A sample as a part of full scale.
pub(super) fn loudness(sample: [u8; 4]) -> f32 {
    i32::from_le_bytes(sample) as f32 / -(i32::MIN as f32)
}

const fn frames(time: Duration) -> usize {
    (time.as_millis() * RATE as u128 / 1000) as usize
}

pub(super) struct Bridge {
    resampler: Async<f32>,
    /// Samples on the sender's clock, fewer than the resampler takes at once.
    raw: Vec<f32>,
    resampled: Vec<f32>,
    /// On the receiver's clock.
    ready: VecDeque<Frame>,
    receiver: Receiver,
    flow: Flow,
    pace: Pace,
    /// What went out last.
    last: Frame,
}

/// The buffer on the other side, as its requests tell it.
struct Receiver {
    length: usize,
    /// Asked for and not given yet.
    owed: usize,
    /// What it usually asks for at once.
    step: usize,
}

impl Receiver {
    fn holds(&self) -> usize {
        self.length.saturating_sub(self.owed)
    }
}

enum Flow {
    /// Silence goes out until the target is reached.
    Filling,
    /// `faded_in` frames of sound went out, counted up to [`FADE`].
    Playing { faded_in: usize },
}

/// Finds the correction that keeps the frames on the way at the target.
struct Pace {
    now: Duration,
    mean: f64,
    integral: f64,
    /// The fewest frames on the way since `low_since`.
    low: usize,
    low_since: Duration,
}

impl Bridge {
    /// For a receiver with an empty buffer of `length` frames.
    pub(super) fn new(now: Duration, length: usize) -> Self {
        let parameters = SincInterpolationParameters::new(128, WindowFunction::BlackmanHarris2);
        let resampler = Async::new_sinc(
            1.0,
            2.0f64.mul_add(MAX_CORRECTION, 1.0),
            &parameters,
            CHUNK,
            CHANNELS,
            FixedAsync::Input,
        )
        .expect("the parameters are constants");
        Self {
            raw: Vec::with_capacity(CHUNK * CHANNELS),
            resampled: vec![0.0; resampler.output_frames_max() * CHANNELS],
            resampler,
            ready: VecDeque::new(),
            receiver: Receiver {
                length,
                owed: length,
                step: 0,
            },
            flow: Flow::Filling,
            pace: Pace {
                now,
                mean: 0.0,
                integral: 0.0,
                low: 0,
                low_since: now,
            },
            last: [0.0; CHANNELS],
        }
    }

    /// The receiver changed the length of its buffer. It asks for the difference on its own.
    pub(super) fn resize(&mut self, length: usize) {
        self.receiver.length = length;
    }

    /// What the receiver holds, as its requests tell it.
    pub(super) fn holds(&self) -> usize {
        self.receiver.holds()
    }

    /// Whether the receiver stands still: nothing more should be taken until it asks again.
    pub(super) fn is_full(&self) -> bool {
        self.ready.len() >= FULL
    }

    pub(super) fn take(&mut self, now: Duration, frames: impl IntoIterator<Item = Frame>) {
        self.advance(now);
        for frame in frames {
            self.raw.extend(frame);
            if self.raw.len() == CHUNK * CHANNELS {
                self.resample();
            }
        }
    }

    pub(super) fn ask(&mut self, now: Duration, frames: usize) {
        self.advance(now);
        let receiver = &mut self.receiver;
        receiver.owed = receiver.owed.saturating_add(frames);
        // One that ran dry asks for everything at once, which says nothing about its next step.
        if receiver.holds() > 0 {
            receiver.step = frames.max(receiver.step - receiver.step / 16);
        }
        self.keep_live();
    }

    /// While the receiver stands still, leaves out all but the newest sound it needs, for a sender
    /// that cannot be held up.
    pub(super) fn keep_live(&mut self) {
        if self.is_full() {
            self.leave_out(self.on_the_way().saturating_sub(self.target()));
        }
    }

    /// Appends what the receiver should get now.
    pub(super) fn give(&mut self, out: &mut Vec<Frame>) {
        let start = out.len();
        if matches!(self.flow, Flow::Filling) && self.on_the_way() >= self.target() {
            self.flow = Flow::Playing { faded_in: 0 };
            self.pace.settle(self.on_the_way());
        }
        if let Flow::Playing { faded_in } = &mut self.flow {
            let count = self.receiver.owed.min(self.ready.len());
            out.extend(self.ready.drain(..count).map(|frame| {
                let volume = portion(*faded_in);
                *faded_in = (*faded_in + 1).min(FADE);
                frame.map(|sample| sample * volume)
            }));
            self.receiver.owed -= count;
            self.last = out[start..].last().copied().unwrap_or(self.last);
        }
        let short = self.receiver.step.saturating_sub(self.receiver.holds());
        if short > 0 {
            self.fade_out(short, out);
        }
        for sample in out[start..].as_flattened_mut() {
            *sample = sample.clamp(-1.0, 1.0);
        }
    }

    /// The sender is late and the receiver's next step would run dry: the sound fades out, and
    /// silence follows, `frames` or more together.
    fn fade_out(&mut self, frames: usize, out: &mut Vec<Frame>) {
        let frames = frames.max(FADE).min(self.receiver.owed);
        out.extend((1..=frames).map(|position| {
            let volume = 1.0 - portion(position);
            self.last.map(|sample| sample * volume)
        }));
        self.last = [0.0; CHANNELS];
        self.receiver.owed -= frames;
        self.flow = Flow::Filling;
    }

    fn resample(&mut self) {
        let input = InterleavedSlice::new(self.raw.as_slice(), CHANNELS, CHUNK)
            .expect("the caller filled the chunk");
        let room = self.resampled.len() / CHANNELS;
        let mut output = InterleavedSlice::new_mut(self.resampled.as_mut_slice(), CHANNELS, room)
            .expect("the length is a multiple of the channels");
        let (_, count) = self
            .resampler
            .process_into_buffer(&input, &mut output, None)
            .expect("the buffers have the sizes the resampler names");
        self.raw.clear();
        let (frames, _) = self.resampled[..count * CHANNELS].as_chunks();
        self.ready.extend(frames);
    }

    /// Judges the time since the last event, during which nothing moved.
    fn advance(&mut self, now: Duration) {
        let on_the_way = self.on_the_way();
        let target = self.target();
        let pace = &mut self.pace;
        let pause = now.saturating_sub(pace.now).as_secs_f64();
        pace.now = now;
        // A standstill says nothing about the clocks.
        if matches!(self.flow, Flow::Filling) || self.ready.len() >= FULL {
            return;
        }
        let correction = pace.correct(pause.min(LONGEST_PAUSE), on_the_way, target);
        self.resampler
            .set_resample_ratio_relative(1.0 - correction, true)
            .expect("the correction is within the resampler's bounds");
        pace.low = pace.low.min(on_the_way);
        if now.saturating_sub(pace.low_since) >= PATIENCE {
            let surplus = pace.low.saturating_sub(target);
            if surplus > SURPLUS {
                self.leave_out(surplus);
            } else {
                pace.watch(on_the_way);
            }
        }
    }

    /// Cuts `frames` out of the sound and hides the cut in a fade from what was before it to what
    /// comes after it.
    fn leave_out(&mut self, frames: usize) {
        let frames = frames.min(self.ready.len().saturating_sub(FADE));
        if frames == 0 {
            return;
        }
        for position in 0..FADE {
            let after = self.ready[position + frames];
            let volume = portion(position + 1);
            for (sample, after) in self.ready[position].iter_mut().zip(after) {
                *sample = (after - *sample).mul_add(volume, *sample);
            }
        }
        self.ready.drain(FADE..FADE + frames);
        self.pace.settle(self.on_the_way());
    }

    /// Everything between the sender and the place where the receiver's buffer is read.
    fn on_the_way(&self) -> usize {
        self.receiver.holds() + self.ready.len() + self.raw.len() / CHANNELS
    }

    fn target(&self) -> usize {
        self.receiver.length + RESERVE
    }
}

impl Pace {
    /// Returns by which part the sound must be shortened.
    fn correct(&mut self, pause: f64, on_the_way: usize, target: usize) -> f64 {
        self.mean =
            (on_the_way as f64 - self.mean).mul_add(1.0 - (-pause / MEAN_OVER).exp(), self.mean);
        let late = (self.mean - target as f64) / f64::from(RATE);
        self.integral = (late * INTEGRAL)
            .mul_add(pause, self.integral)
            .clamp(-MAX_CORRECTION, MAX_CORRECTION);
        late.mul_add(PROPORTIONAL, self.integral)
            .clamp(-MAX_CORRECTION, MAX_CORRECTION)
    }

    /// Starts over at a delay that jumped. What was learnt about the two clocks stays.
    fn settle(&mut self, on_the_way: usize) {
        self.mean = on_the_way as f64;
        self.watch(on_the_way);
    }

    fn watch(&mut self, on_the_way: usize) {
        self.low = on_the_way;
        self.low_since = self.now;
    }
}

/// How far a fade has come after `frames`.
fn portion(frames: usize) -> f32 {
    (frames as f32 / FADE as f32).min(1.0)
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use super::*;

    /// What the desktop holds, and the packets of the two sides.
    const LENGTH: usize = 3_120;
    const PACKET: usize = 512;
    const PITCH: f64 = 1_000.0;
    /// A step off the tone that is far below a click: one lost frame makes 0.06.
    const CLEAN: f64 = 1e-3;
    /// The same for a place where the sound fades. Broken off at its peak, the tone makes 0.5.
    const FADED: f64 = 0.15;

    /// A game and a desktop with a clock each, and the bridge between them.
    struct Pair {
        bridge: Bridge,
        now: f64,
        /// When the game's next packet is due, and when the desktop plays the next one.
        sends_at: f64,
        plays_at: f64,
        /// How many parts in a million the game's clock is fast.
        drift: f64,
        game_stands: bool,
        desktop_stands: bool,
        sent: u64,
        seed: u64,
        /// What the desktop has and did not play yet.
        held: VecDeque<Frame>,
        started: bool,
        ear: Ear,
    }

    /// Follows the sound as it is played.
    #[derive(Debug, Default)]
    struct Ear {
        position: f64,
        last: [f64; 2],
        worst_break: f64,
        ran_dry: usize,
        crossings: usize,
        counted_from: Option<f64>,
        lowest: Option<f64>,
        highest: Option<f64>,
    }

    impl Ear {
        fn hear(&mut self, sample: f32) {
            let sample = f64::from(sample);
            let [before, here] = self.last;
            let turn = 2.0 * (TAU * PITCH / f64::from(RATE)).cos();
            self.worst_break = self
                .worst_break
                .max(turn.mul_add(-here, before + sample).abs());
            self.position += 1.0;
            self.last = [here, sample];
            if here < 0.0 && sample >= 0.0 {
                self.crossings += 1;
                if self.crossings.is_multiple_of(100) {
                    let at = self.position + here / (here - sample);
                    if let Some(from) = self.counted_from.replace(at) {
                        let pitch = 100.0 * f64::from(RATE) / (at - from);
                        self.lowest = Some(self.lowest.map_or(pitch, |low| low.min(pitch)));
                        self.highest = Some(self.highest.map_or(pitch, |high| high.max(pitch)));
                    }
                }
            }
        }
    }

    impl Pair {
        /// One that has played for two seconds.
        fn playing(drift: f64) -> Self {
            let mut pair = Self {
                bridge: Bridge::new(Duration::ZERO, LENGTH),
                now: 0.0,
                sends_at: 0.0,
                plays_at: 0.003,
                drift,
                game_stands: false,
                desktop_stands: false,
                sent: 0,
                seed: 1,
                held: VecDeque::new(),
                started: false,
                ear: Ear::default(),
            };
            pair.run(2.0);
            pair.ear = Ear {
                last: pair.ear.last,
                ..Ear::default()
            };
            pair
        }

        /// The sound on the way, in milliseconds.
        fn delay(&self) -> f64 {
            let frames = self.held.len() + self.bridge.ready.len();
            frames as f64 * 1000.0 / f64::from(RATE)
        }

        fn run(&mut self, seconds: f64) {
            let packet = PACKET as f64 / f64::from(RATE);
            let end = self.now + seconds;
            while self.now < end {
                // The game's packets are up to 8 ms late, each by another time.
                let late = (self.seed >> 33) as f64 / f64::from(1_u32 << 31) * 0.008;
                if self.sends_at + late < self.plays_at {
                    self.now = self.now.max(self.sends_at + late);
                    self.sends_at += packet / self.drift.mul_add(1e-6, 1.0);
                    self.seed = self
                        .seed
                        .wrapping_mul(6_364_136_223_846_793_005)
                        .wrapping_add(1);
                    self.send();
                } else {
                    self.now = self.plays_at;
                    self.plays_at += packet;
                    self.play();
                }
                let mut frames = Vec::new();
                self.bridge.give(&mut frames);
                self.held.extend(frames);
                self.started |= self.held.len() >= LENGTH / 2;
            }
        }

        fn send(&mut self) {
            let start = self.sent;
            self.sent += PACKET as u64;
            // What the full pipe does not take is lost.
            if self.game_stands || self.bridge.is_full() {
                return;
            }
            let tone = (start..self.sent).map(|position| {
                let turns = position as f64 * PITCH / f64::from(RATE);
                [(0.5 * (TAU * turns.fract()).sin()) as f32; CHANNELS]
            });
            self.bridge.take(Duration::from_secs_f64(self.now), tone);
        }

        fn play(&mut self) {
            if self.desktop_stands || !self.started {
                return;
            }
            if self.held.len() < PACKET {
                self.ear.ran_dry += 1;
                return;
            }
            for [left, _] in self.held.drain(..PACKET) {
                self.ear.hear(left);
            }
            self.bridge.ask(Duration::from_secs_f64(self.now), PACKET);
        }
    }

    fn loudest<'a>(frames: impl IntoIterator<Item = &'a Frame>) -> f32 {
        frames
            .into_iter()
            .fold(0.0, |most, [left, _]| most.max(left.abs()))
    }

    #[test]
    fn clocks_that_drift_apart_for_an_hour_are_not_heard() {
        let mut pair = Pair::playing(500.0);
        // Nothing asks more of the correction than a drift that turns around.
        for drift in [500.0, -500.0] {
            pair.drift = drift;
            for second in 0..1_800 {
                pair.run(1.0);
                let delay = pair.delay();
                // It swings with each packet, and with how late it is.
                assert!((50.0..100.0).contains(&delay), "{delay} ms at {second}");
            }
        }
        let ear = pair.ear;
        assert_eq!(ear.ran_dry, 0);
        assert!(ear.worst_break < CLEAN, "{ear:?}");
        // An ear tells pitches apart from five hundredths of a semitone on.
        let range = 997.1..1_002.9;
        assert!(
            ear.lowest.is_some_and(|low| range.contains(&low)),
            "{ear:?}"
        );
        assert!(
            ear.highest.is_some_and(|high| range.contains(&high)),
            "{ear:?}"
        );
    }

    #[test]
    fn late_sender_fades_out_and_in_and_is_live_again() {
        let mut pair = Pair::playing(0.0);
        pair.game_stands = true;
        pair.run(1.0);
        assert_eq!(pair.ear.last.map(f64::to_bits), [0, 0], "silence");
        pair.game_stands = false;
        pair.run(0.5);
        let delay = pair.delay();
        assert!((60.0..90.0).contains(&delay), "{delay} ms");
        assert!(loudest(&pair.held) > 0.49);
        assert_eq!(pair.ear.ran_dry, 0);
        assert!(pair.ear.worst_break < FADED, "{:?}", pair.ear);
    }

    #[test]
    fn receiver_that_stood_still_gets_live_sound_at_once() {
        let mut pair = Pair::playing(0.0);
        pair.desktop_stands = true;
        pair.run(20.0);
        assert!(pair.bridge.is_full());
        assert!(pair.bridge.ready.len() < FULL + PACKET + CHUNK);
        pair.desktop_stands = false;
        pair.run(0.5);
        let delay = pair.delay();
        assert!((60.0..90.0).contains(&delay), "{delay} ms");
        assert_eq!(pair.ear.ran_dry, 0);
        assert!(pair.ear.worst_break < FADED, "{:?}", pair.ear);
    }

    #[test]
    fn surplus_is_left_out_only_when_it_is_large_and_lasts() {
        // Both are too short for the bridge to fill up.
        for (stood, first, then) in [(2, 96.0, 96.0), (6, 139.0, 75.0)] {
            let mut pair = Pair::playing(0.0);
            pair.desktop_stands = true;
            pair.run(f64::from(stood * PACKET as u32) / f64::from(RATE));
            pair.desktop_stands = false;
            for expected in [first, then] {
                // A mean over the swing that each packet makes.
                let delays = [(); 30].map(|()| {
                    pair.run(0.01);
                    pair.delay()
                });
                let delay = delays.iter().sum::<f64>() / 30.0;
                assert!(
                    (delay - expected).abs() < 6.0,
                    "{stood} packets: {delay} ms, not {expected}"
                );
                pair.run(0.5);
            }
            assert!(pair.ear.worst_break < FADED, "{:?}", pair.ear);
        }
    }

    #[test]
    fn longer_buffer_of_the_receiver_is_filled() {
        let mut pair = Pair::playing(0.0);
        pair.bridge.resize(LENGTH + 4 * PACKET);
        pair.bridge
            .ask(Duration::from_secs_f64(pair.now), 4 * PACKET);
        // The correction brings the 43 ms in half a minute.
        pair.run(60.0);
        let delay = pair.delay();
        assert!((103.0..133.0).contains(&delay), "{delay} ms");
    }

    #[test]
    fn sound_is_never_louder_than_full_scale() {
        let mut bridge = Bridge::new(Duration::ZERO, LENGTH);
        // The resampler swings beyond a square wave.
        let square = (0..LENGTH * 2).map(|position| match position / 24 % 2 {
            0 => [1.0; CHANNELS],
            _ => [-1.0; CHANNELS],
        });
        bridge.take(Duration::ZERO, square);
        assert!(loudest(&bridge.ready) > 1.1);
        let mut out = Vec::new();
        bridge.give(&mut out);
        assert_eq!(out.len(), LENGTH);
        assert_eq!(loudest(&out).to_bits(), 1.0_f32.to_bits());
    }
}
