//! The sound the tests play, and what a recorder heard of it.

use std::collections::BTreeMap;
use std::f64::consts::TAU;
use std::io::Read;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

const RATE: f64 = 48_000.0;
/// Frames in a second, in the break at the start of each, and in the part of a tone that is judged.
const SECOND: usize = 48_000;
const BREAK: usize = 4_800;
const JUDGED: usize = 9_600;

/// The tone on the right: 1000 Hz at a quarter of full scale, without a break.
pub(crate) const STEADY: f64 = 1_000.0;

/// The tone on the left, at half of full scale: another one in each second, so no second is taken
/// for another.
pub(crate) fn pitch_of(second: usize) -> f64 {
    5.0f64.mul_add(second as f64, 400.0)
}

pub(crate) fn test_sound(seconds: u32) -> Vec<u8> {
    (0..seconds as usize * SECOND)
        .flat_map(|position| {
            let (second, within) = (position / SECOND, position % SECOND);
            // Starts at its peak, so the place where it starts stands out.
            let left = within.checked_sub(BREAK).map_or(0.0, |since| {
                0.5 * (TAU * pitch_of(second) * since as f64 / RATE).cos()
            });
            let right = 0.25 * (TAU * STEADY * position as f64 / RATE).sin();
            [left as f32, right as f32]
        })
        .flat_map(f32::to_le_bytes)
        .collect()
}

/// A running recording.
#[derive(Debug, Clone)]
pub(crate) struct Recording(Arc<Mutex<Heard>>);

#[derive(Debug, Default)]
pub(crate) struct Heard {
    pub(crate) left: Vec<f32>,
    pub(crate) right: Vec<f32>,
    /// How many frames there were at some moments.
    moments: Vec<(Instant, usize)>,
}

impl Recording {
    pub(crate) fn start(mut source: impl Read + Send + 'static) -> Self {
        let recording = Self(Arc::default());
        let heard = Arc::clone(&recording.0);
        thread::spawn(move || {
            let mut buffer = [0; 8192];
            let mut filled = 0;
            while let Ok(count @ 1..) = source.read(&mut buffer[filled..]) {
                let now = Instant::now();
                filled += count;
                let (samples, _) = buffer[..filled].as_chunks();
                let (frames, _) = samples.as_chunks::<2>();
                let mut heard = heard.lock().expect("no other thread failed");
                for frame in frames {
                    let [left, right] = frame.map(f32::from_le_bytes);
                    heard.left.push(left);
                    heard.right.push(right);
                }
                let count = heard.left.len();
                heard.moments.push((now, count));
                drop(heard);
                let used = size_of_val(frames);
                buffer.copy_within(used..filled, 0);
                filled -= used;
            }
        });
        recording
    }

    pub(crate) fn heard(&self) -> MutexGuard<'_, Heard> {
        self.0.lock().expect("no other thread failed")
    }

    /// Whether the newest tenth of a second holds a sound.
    pub(crate) fn is_loud(&self) -> bool {
        let heard = self.heard();
        let start = heard.right.len().saturating_sub(BREAK);
        loudest(&heard.right[start..]) > 0.1
    }

    /// Waits for whatever comes next.
    pub(crate) fn forget(&self) {
        *self.heard() = Heard::default();
    }
}

impl Heard {
    /// Where the tone on the left starts, for each second that was heard.
    pub(crate) fn starts(&self) -> BTreeMap<usize, usize> {
        let mut quiet = 0;
        let mut starts = BTreeMap::new();
        for (position, sample) in self.left.iter().enumerate() {
            if sample.abs() < 0.1 {
                quiet += 1;
                continue;
            }
            // The tone's own passage through zero is far shorter than the break.
            if quiet > BREAK / 2
                && let Some(tone) = self.left.get(position..position + JUDGED)
                && let Some(second) = second_of(tone)
            {
                // A hole in the tone makes it start again.
                starts.entry(second).or_insert(position);
            }
            quiet = 0;
        }
        starts
    }

    /// When each second's tone started.
    pub(crate) fn times(&self) -> BTreeMap<usize, Instant> {
        self.starts()
            .into_iter()
            .map(|(second, position)| (second, self.time_of(position)))
            .collect()
    }

    /// A recorder delivers late by a varying time, so the fastest delivery of the two seconds after
    /// the frame tells when the frame was played.
    fn time_of(&self, position: usize) -> Instant {
        self.moments
            .iter()
            .filter_map(|(moment, count)| {
                let since = count.checked_sub(position)?;
                let since = Duration::from_secs_f64(since as f64 / RATE);
                moment
                    .checked_sub(since)
                    .filter(|_| since < Duration::from_secs(2))
            })
            .min()
            .expect("the frame was delivered")
    }
}

/// Notices when this computer is too busy to run a program in time.
#[derive(Debug)]
pub(crate) struct Watch(Arc<Mutex<Vec<(Instant, Instant)>>>);

impl Watch {
    pub(crate) fn start() -> Self {
        let held_up = Arc::<Mutex<Vec<_>>>::default();
        let found = Arc::clone(&held_up);
        thread::spawn(move || {
            let rest = Duration::from_millis(2);
            loop {
                let start = Instant::now();
                thread::sleep(rest);
                // The sound breaks off after a little more than this.
                if start.elapsed() > rest + Duration::from_millis(20) {
                    let held_up = (start, Instant::now());
                    found.lock().expect("no other thread failed").push(held_up);
                }
            }
        });
        Self(held_up)
    }

    /// Whether no program was held up in the second before `moment` and the one after it.
    pub(crate) fn kept_time_around(&self, moment: Instant) -> bool {
        let second = Duration::from_secs(1);
        let held_up = self.0.lock().expect("no other thread failed");
        held_up
            .iter()
            .all(|&(start, end)| end + second < moment || start > moment + second)
    }
}

/// Which second of the test's sound a tone on the left belongs to. One with a hole in it is none.
fn second_of(tone: &[f32]) -> Option<usize> {
    (0..100).find(|&second| loudness(tone, pitch_of(second)) > 0.42)
}

/// How loud a tone of `pitch` is in `samples`, as a part of full scale.
pub(crate) fn loudness(samples: &[f32], pitch: f64) -> f64 {
    let (cosine, sine) =
        samples
            .iter()
            .enumerate()
            .fold((0.0, 0.0), |(cosine, sine), (position, sample)| {
                let angle = TAU * pitch * position as f64 / RATE;
                let sample = f64::from(*sample);
                (
                    sample.mul_add(angle.cos(), cosine),
                    sample.mul_add(angle.sin(), sine),
                )
            });
    2.0 * f64::hypot(cosine, sine) / samples.len() as f64
}

/// How loud everything in `samples` is together, measured as a single tone. Unlike [`loudness`] it
/// does not shrink when a correction of the rate moves the pitch a little.
pub(crate) fn level(samples: &[f32]) -> f64 {
    let squares = samples.iter().map(|sample| f64::from(*sample).powi(2));
    (2.0 * squares.sum::<f64>() / samples.len() as f64).sqrt()
}

/// The pitch of a tone, from the places where it crosses zero upwards.
pub(crate) fn pitch(samples: &[f32]) -> f64 {
    let crossings: Vec<f64> = samples
        .windows(2)
        .enumerate()
        .filter(|(_, pair)| pair[0] < 0.0 && pair[1] >= 0.0)
        .map(|(position, pair)| position as f64 + f64::from(pair[0] / (pair[0] - pair[1])))
        .collect();
    match crossings.as_slice() {
        [first, .., last] => (crossings.len() - 1) as f64 * RATE / (last - first),
        _ => 0.0,
    }
}

pub(crate) fn loudest(samples: &[f32]) -> f32 {
    samples
        .iter()
        .fold(0.0, |most, sample| most.max(sample.abs()))
}

pub(crate) fn mean(values: &[f64]) -> f64 {
    values.iter().sum::<f64>() / values.len() as f64
}

/// The middle one, which a few seconds with a hole in them do not move.
pub(crate) fn median(values: impl Iterator<Item = f64>) -> f64 {
    let mut values: Vec<f64> = values.collect();
    values.sort_unstable_by(f64::total_cmp);
    values[values.len() / 2]
}
