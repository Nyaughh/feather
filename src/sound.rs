//! Theme sounds: playing the sound a theme names in its `[sound]` section,
//! only ever when the user has turned theme sounds on.
//!
//! Three parts, so the deciding can be tested without a speaker:
//!
//! - [`Director`] runs in the window, every frame, and decides *what* should
//!   play: whether a sound played once starts now, whether a loop should be
//!   heard, at what volume. It does no work at all while sounds are off.
//! - [`Engine`] runs on a thread of its own and turns that into playing,
//!   fading, pausing and stopping, through an [`Output`].
//! - [`RodioOutput`] is the real [`Output`]: the computer's sound device,
//!   opened only while something plays and closed again after.
//!
//! Every Feather window is its own process, so two rules keep them from
//! playing over each other. A sound played once starts at start-up only in
//! the first window opened (later windows hold a shared lock on a file that
//! the first one checks), and otherwise only in the window you are using.
//! And only one window at a time has the *turn* to play: an exclusive lock
//! on another file, taken while a sound is heard and given back when it
//! stops or pauses.

mod cues;
mod meter;
mod private_music;
pub use cues::Cue;

use meter::{History, Metered};
use std::fs::{File, OpenOptions};
use std::io::{Cursor, Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::settings::{Settings, SoundPlay};
use crate::theme_files::{MAX_SOUND_BYTES, Play, Sound, SoundFile, SoundKind};

/// Held (exclusively) by the window playing a theme sound.
const TURN_FILE: &str = "sound-turn.lock";
/// Held (shared) by every open window, so a new one knows whether it is the
/// first.
const WINDOWS_FILE: &str = "sound-windows.lock";

/// The shortest fade, so starting, pausing and stopping never click.
const MIN_RAMP: f32 = 0.05;
/// How often the volume is set while it is fading.
const FRAME: Duration = Duration::from_millis(15);
/// How often a playing sound is looked at otherwise: for a loop, to queue
/// the next time round; for one played once, to notice its end.
const IDLE: Duration = Duration::from_millis(250);
/// How often a loop that wants to be heard asks again for the turn another
/// window has.
const RETRY: Duration = Duration::from_secs(1);

// ── What should play ───────────────────────────────────────────────────────

/// A theme's sound with the user's settings applied.
#[derive(Clone, Debug, PartialEq)]
pub struct Resolved {
    pub file: SoundFile,
    pub looped: bool,
    pub fade_in: f32,
    pub fade_out: f32,
    pub delay: f32,
    pub pause_unfocused: bool,
    /// The theme's volume times the user's.
    pub volume: f32,
}

impl Resolved {
    /// The same sound, played the same way, whatever the volume.
    fn same_but_volume(&self, other: &Self) -> bool {
        self.file == other.file
            && self.looped == other.looped
            && self.fade_in == other.fade_in
            && self.fade_out == other.fade_out
            && self.delay == other.delay
            && self.pause_unfocused == other.pause_unfocused
    }
}

/// What plays for `sound` with these settings: nothing unless theme sounds
/// are on, the theme has a sound, and it isn't set to play "off".
pub fn resolve(sound: Option<&Sound>, settings: &Settings) -> Option<Resolved> {
    if !settings.theme_sounds {
        return None;
    }
    let sound = sound?;
    let play = match settings.sound_play {
        SoundPlay::Theme => sound.play,
        SoundPlay::Once => Play::Once,
        SoundPlay::Loop => Play::Loop,
    };
    let looped = match play {
        Play::Off => return None,
        Play::Once => false,
        Play::Loop => true,
    };
    Some(Resolved {
        file: sound.file.clone(),
        looped,
        fade_in: sound.fade_in,
        fade_out: sound.fade_out,
        delay: sound.delay,
        pause_unfocused: sound.pause_unfocused,
        volume: (sound.volume * settings.sound_volume).clamp(0.0, 1.0),
    })
}

/// What the player thread is asked to do.
#[derive(Clone, Debug, PartialEq)]
pub struct Want {
    /// Goes up each time the sound should start again from its beginning.
    pub track: u64,
    pub sound: Resolved,
    /// Whether it should be heard now: a loop that pauses while Feather
    /// isn't the active window isn't. A sound played once always is.
    pub active: bool,
}

/// Decides, in the window, when a sound starts and whether it is heard.
pub struct Director {
    /// No other Feather window was open when this one started.
    first_window: bool,
    started: bool,
    manually_paused: bool,
    /// What was asked for last, to tell a new sound from a volume change.
    current: Option<Resolved>,
    track: u64,
    want: Option<Want>,
}

impl Director {
    pub fn new(first_window: bool) -> Self {
        Self {
            first_window,
            started: false,
            manually_paused: false,
            current: None,
            track: 0,
            want: None,
        }
    }

    pub fn want(&self) -> Option<&Want> {
        self.want.as_ref()
    }

    fn toggle(&mut self, ended: Option<u64>) {
        let Some(sound) = &self.current else { return };
        if let Some(want) = &mut self.want
            && Some(want.track) != ended
        {
            self.manually_paused = want.active;
            want.active = !self.manually_paused;
        } else {
            self.manually_paused = false;
            self.track += 1;
            self.want = Some(Want {
                track: self.track,
                sound: sound.clone(),
                active: true,
            });
        }
    }

    /// Takes what should play now and whether this window is the one being
    /// used (focused, not minimised). Returns whether [`Self::want`]
    /// changed.
    ///
    /// A loop plays whenever it is asked for (heard only while the window is
    /// in use, unless it says otherwise). A sound played once starts when
    /// Feather starts, if this is the first window, and when it is asked for
    /// anew (the theme chosen, sounds turned on, the file edited) while this
    /// window is in use; never because another window changed a setting.
    pub fn step(&mut self, sound: Option<&Resolved>, focused: bool) -> bool {
        let first = !std::mem::replace(&mut self.started, true);
        let Some(sound) = sound else {
            self.current = None;
            return self.want.take().is_some();
        };
        let before = self.want.clone();
        let new = !self
            .current
            .as_ref()
            .is_some_and(|current| current.same_but_volume(sound));
        if new {
            self.manually_paused = false;
            self.current = Some(sound.clone());
            let start = sound.looped || if first { self.first_window } else { focused };
            self.want = start.then(|| {
                self.track += 1;
                Want {
                    track: self.track,
                    sound: sound.clone(),
                    active: true,
                }
            });
        }
        if let Some(want) = &mut self.want {
            want.sound.volume = sound.volume;
            want.active =
                !self.manually_paused && (!sound.looped || !sound.pause_unfocused || focused);
        }
        self.want != before
    }
}

// ── Playing it ─────────────────────────────────────────────────────────────

/// Where sound goes. [`RodioOutput`] plays it; tests use a fake.
pub trait Output {
    /// Takes the one turn to play theme sounds, so two windows never play
    /// at once. False while another window has it.
    fn claim(&mut self) -> bool;
    /// Gives the turn back.
    fn release(&mut self);
    /// Starts `file` from its beginning, silent until [`Self::set_gain`].
    /// Returns how long it is, if that can be told.
    fn start(&mut self, file: &SoundFile, looped: bool) -> Result<Option<Duration>, String>;
    fn set_gain(&mut self, gain: f32);
    fn pause(&mut self);
    fn resume(&mut self);
    /// How far into the sound it is.
    fn position(&self) -> Duration;
    /// Whether a sound played once has reached its end.
    fn finished(&self) -> bool;
    /// For a loop: queues the next time round when it is needed.
    fn keep_looping(&mut self);
    /// Stops, and lets go of the sound device.
    fn close(&mut self);
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Idle,
    /// Waiting out the delay, or for a loop to be wanted heard.
    Waiting {
        until: Instant,
    },
    /// Heard; `since` is when the fade in started.
    Playing {
        since: Instant,
    },
    /// Fading down before pausing at the current position.
    Pausing {
        since: Instant,
        from: f32,
    },
    Paused,
    /// Fading down to stop, for good.
    Stopping {
        since: Instant,
        from: f32,
    },
    /// Played through (or couldn't be played); quiet until asked again.
    Done,
}

/// What the engine's thread does next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// Look again after this long, or sooner if asked something new.
    Wait(Duration),
    /// Nothing to do until asked something new.
    Sleep,
    /// Nothing playing and nothing wanted: the thread can end.
    Exit,
}

/// Turns what is wanted into what the [`Output`] does.
pub struct Engine<O: Output> {
    out: O,
    current: Option<Want>,
    phase: Phase,
    /// The fade's level, from 0 to 1, before the volume.
    level: f32,
    length: Option<Duration>,
    /// The last thing that went wrong, so it is said once, not every time.
    last_error: Option<String>,
}

fn ramp(seconds: f32) -> f32 {
    seconds.max(MIN_RAMP)
}

fn elapsed(since: Instant, now: Instant) -> f32 {
    now.saturating_duration_since(since).as_secs_f32()
}

impl<O: Output> Engine<O> {
    pub fn new(out: O) -> Self {
        Self {
            out,
            current: None,
            phase: Phase::Idle,
            level: 0.0,
            length: None,
            last_error: None,
        }
    }

    fn heard(&self) -> bool {
        matches!(
            self.phase,
            Phase::Playing { .. } | Phase::Pausing { .. } | Phase::Stopping { .. }
        )
    }

    fn set_level(&mut self, level: f32) {
        self.level = level.clamp(0.0, 1.0);
        let volume = self.current.as_ref().map_or(0.0, |w| w.sound.volume);
        self.out.set_gain(self.level * volume);
    }

    /// Stops at once and lets go of everything.
    fn halt(&mut self) {
        self.out.close();
        self.out.release();
        self.phase = Phase::Idle;
        self.current = None;
        self.level = 0.0;
        self.length = None;
    }

    /// Finished with this track: quiet, the turn and the device given back.
    fn done(&mut self) -> Next {
        self.out.close();
        self.out.release();
        self.phase = Phase::Done;
        self.level = 0.0;
        Next::Sleep
    }

    fn report(&mut self, error: String) {
        if self.last_error.as_ref() != Some(&error) {
            eprintln!("Feather: the theme's sound can't be played: {error}");
            self.last_error = Some(error);
        }
    }

    /// Does what `want` asks, as far as it can by `now`.
    pub fn tick(&mut self, want: Option<&Want>, now: Instant) -> Next {
        let same = matches!((want, &self.current), (Some(w), Some(c)) if w.track == c.track);
        if !same {
            // Something else (or nothing) is wanted: fade out what is heard
            // first.
            if self.heard() && !matches!(self.phase, Phase::Stopping { .. }) {
                self.phase = Phase::Stopping {
                    since: now,
                    from: self.level,
                };
            }
            if let Phase::Stopping { since, from } = self.phase {
                let fade = ramp(self.current.as_ref().map_or(0.0, |w| w.sound.fade_out));
                let level = from * (1.0 - elapsed(since, now) / fade);
                if level > 0.0 {
                    self.set_level(level);
                    return Next::Wait(FRAME);
                }
            }
            self.halt();
            let Some(want) = want else {
                return Next::Exit;
            };
            self.current = Some(want.clone());
            self.phase = Phase::Waiting {
                until: now + Duration::from_secs_f32(want.sound.delay),
            };
        }
        let Some(want) = want else {
            return Next::Exit;
        };
        // The same track, perhaps louder or quieter, or paused.
        self.current = Some(want.clone());
        let sound = &want.sound;
        match self.phase {
            Phase::Idle | Phase::Done => Next::Sleep,
            Phase::Waiting { until } => {
                if now < until {
                    return Next::Wait(until - now);
                }
                if !want.active {
                    return Next::Sleep;
                }
                if !self.out.claim() {
                    // Another window is playing. A loop asks again; a sound
                    // played once isn't worth waiting for.
                    return if sound.looped {
                        Next::Wait(RETRY)
                    } else {
                        self.done()
                    };
                }
                match self.out.start(&sound.file, sound.looped) {
                    Ok(length) => {
                        self.length = length;
                        self.phase = Phase::Playing { since: now };
                        self.set_level(0.0);
                        self.tick(Some(want), now)
                    }
                    Err(e) => {
                        self.report(e);
                        self.done()
                    }
                }
            }
            Phase::Playing { since } => {
                if !sound.looped && self.out.finished() {
                    return self.done();
                }
                if !want.active {
                    self.phase = Phase::Pausing {
                        since: now,
                        from: self.level,
                    };
                    return self.tick(Some(want), now);
                }
                let mut level = elapsed(since, now) / ramp(sound.fade_in);
                let mut wait = if level < 1.0 { FRAME } else { IDLE };
                if !sound.looped
                    && sound.fade_out > 0.0
                    && let Some(length) = self.length
                {
                    let left = length.saturating_sub(self.out.position()).as_secs_f32();
                    level = level.min(left / sound.fade_out);
                    if left - sound.fade_out < IDLE.as_secs_f32() {
                        wait = FRAME;
                    }
                }
                self.set_level(level);
                if sound.looped {
                    self.out.keep_looping();
                }
                Next::Wait(wait)
            }
            Phase::Pausing { since, from } => {
                if want.active {
                    // Back before it went quiet: rise again from where it is.
                    let back = Duration::from_secs_f32(from * ramp(sound.fade_in));
                    self.phase = Phase::Playing {
                        since: now.checked_sub(back).unwrap_or(now),
                    };
                    return self.tick(Some(want), now);
                }
                let level = from * (1.0 - elapsed(since, now) / ramp(sound.fade_out));
                if level > 0.0 {
                    self.set_level(level);
                    return Next::Wait(FRAME);
                }
                self.set_level(0.0);
                self.out.pause();
                self.out.release();
                self.phase = Phase::Paused;
                Next::Sleep
            }
            Phase::Paused => {
                if !want.active {
                    return Next::Sleep;
                }
                if !self.out.claim() {
                    return Next::Wait(RETRY);
                }
                self.out.resume();
                self.phase = Phase::Playing { since: now };
                self.tick(Some(want), now)
            }
            // Only while changing tracks, handled above.
            Phase::Stopping { .. } => Next::Wait(FRAME),
        }
    }
}

// ── The real thing ─────────────────────────────────────────────────────────

/// A decoder over a sound held in memory.
type MemoryDecoder = rodio::Decoder<Cursor<Arc<[u8]>>>;

fn decoder<R: Read + Seek + Send + Sync + 'static>(
    data: R,
    len: u64,
    kind: SoundKind,
) -> Result<rodio::Decoder<R>, String> {
    rodio::Decoder::builder()
        .with_data(data)
        .with_byte_len(len)
        .with_hint(kind.extension())
        .with_gapless(true)
        .build()
        .map_err(|e| e.to_string())
}

/// Checks that a file starts like a sound Feather can play, reading only
/// what that takes.
pub fn probe(file: File, len: u64, kind: SoundKind) -> Result<(), String> {
    decoder(std::io::BufReader::new(file), len, kind).map(|_| ())
}

/// Reads a theme's sound file, through the same checks as when the theme
/// was read.
fn read_sound(file: &SoundFile) -> Result<Arc<[u8]>, String> {
    let (opened, _) = crate::safe_fs::open_inside(&file.root, &file.relative)
        .map_err(|e| format!("{} {e}", file.path.display()))?;
    match crate::safe_fs::read_bounded(opened, MAX_SOUND_BYTES) {
        Ok(bytes) => Ok(bytes.into()),
        Err(crate::safe_fs::ReadError::TooBig) => {
            Err(format!("{} has grown too big", file.path.display()))
        }
        Err(crate::safe_fs::ReadError::Io(e)) => Err(format!("{}: {e}", file.path.display())),
    }
}

/// How long a sound is: from its header if it says, else by decoding it.
fn length(bytes: &Arc<[u8]>, kind: SoundKind, first: &MemoryDecoder) -> Option<Duration> {
    use rodio::Source;
    if let Some(length) = first.total_duration() {
        return Some(length);
    }
    let decoded = decoder(Cursor::new(bytes.clone()), bytes.len() as u64, kind).ok()?;
    let per_second = u64::from(decoded.channels().get()) * u64::from(decoded.sample_rate().get());
    let samples = decoded.count() as u64;
    Some(Duration::from_secs_f64(samples as f64 / per_second as f64))
}

/// Plays through the computer's sound device, with the turn kept in a lock
/// file in Feather's data folder.
pub struct RodioOutput {
    history: History,
    turn_path: Option<PathBuf>,
    turn: Option<File>,
    device: Option<rodio::MixerDeviceSink>,
    player: Option<rodio::Player>,
    sound: Option<(Arc<[u8]>, SoundKind)>,
    looped: bool,
}

impl RodioOutput {
    pub fn new(data_dir: Option<&Path>) -> Self {
        Self {
            history: History::default(),
            turn_path: data_dir.map(|dir| dir.join(TURN_FILE)),
            turn: None,
            device: None,
            player: None,
            sound: None,
            looped: false,
        }
    }

    fn queue_once_more(&self) {
        if let (Some(player), Some((bytes, kind))) = (&self.player, &self.sound)
            && let Ok(next) = decoder(Cursor::new(bytes.clone()), bytes.len() as u64, *kind)
        {
            player.append(Metered::new(next, self.history.clone()));
        }
    }
}

impl Output for RodioOutput {
    fn claim(&mut self) -> bool {
        if self.turn.is_some() {
            return true;
        }
        let Some(path) = &self.turn_path else {
            // Nowhere to agree with other windows: just play.
            return true;
        };
        let file = match OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path)
        {
            Ok(file) => file,
            Err(_) => return true,
        };
        match file.try_lock() {
            Ok(()) => {
                self.turn = Some(file);
                true
            }
            Err(std::fs::TryLockError::WouldBlock) => false,
            // Locks that don't work here: play rather than never.
            Err(std::fs::TryLockError::Error(_)) => true,
        }
    }

    fn release(&mut self) {
        // Closing the file gives the lock back.
        self.turn = None;
    }

    fn start(&mut self, file: &SoundFile, looped: bool) -> Result<Option<Duration>, String> {
        self.player = None;
        let bytes = read_sound(file)?;
        let first = decoder(Cursor::new(bytes.clone()), bytes.len() as u64, file.kind)?;
        let length = if looped {
            None
        } else {
            length(&bytes, file.kind, &first)
        };
        if self.device.is_none() {
            let mut device = rodio::DeviceSinkBuilder::open_default_sink()
                .map_err(|e| format!("no sound device ({e})"))?;
            device.log_on_drop(false);
            self.device = Some(device);
        }
        let Some(device) = &self.device else {
            return Err("no sound device".to_owned());
        };
        let player = rodio::Player::connect_new(device.mixer());
        player.set_volume(0.0);
        self.history.store(0, Ordering::Relaxed);
        player.append(Metered::new(first, self.history.clone()));
        self.player = Some(player);
        self.sound = Some((bytes, file.kind));
        self.looped = looped;
        if looped {
            // The next time round is always queued, so there is no gap.
            self.queue_once_more();
        }
        Ok(length)
    }

    fn set_gain(&mut self, gain: f32) {
        if let Some(player) = &self.player {
            player.set_volume(gain);
        }
    }

    fn pause(&mut self) {
        if let Some(player) = &self.player {
            player.pause();
        }
    }

    fn resume(&mut self) {
        if let Some(player) = &self.player {
            player.play();
        }
    }

    fn position(&self) -> Duration {
        self.player.as_ref().map_or(Duration::ZERO, |p| p.get_pos())
    }

    fn finished(&self) -> bool {
        self.player.as_ref().is_none_or(|p| p.empty())
    }

    fn keep_looping(&mut self) {
        if self.looped && self.player.as_ref().is_some_and(|p| p.len() < 2) {
            self.queue_once_more();
        }
    }

    fn close(&mut self) {
        self.player = None;
        self.device = None;
        self.sound = None;
    }
}

// ── The thread, and the window's handle on it ──────────────────────────────

struct State {
    ended: Option<u64>,
    audible: bool,
    gain: f32,
    want: Option<Want>,
    /// Goes up with every change to `want`.
    version: u64,
    /// The thread is running and will read `want`.
    alive: bool,
}

struct Shared {
    ctx: eframe::egui::Context,
    history: History,
    state: Mutex<State>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

fn run<O: Output>(shared: &Shared, mut engine: Engine<O>) {
    loop {
        let (want, seen) = {
            let state = shared.lock();
            (state.want.clone(), state.version)
        };
        let next = engine.tick(want.as_ref(), Instant::now());
        let mut state = shared.lock();
        let ended = engine
            .current
            .as_ref()
            .filter(|_| matches!(engine.phase, Phase::Done))
            .map(|w| w.track);
        let gain = engine.level * engine.current.as_ref().map_or(0.0, |w| w.sound.volume);
        let audible = engine.heard() && gain > 0.0;
        if state.ended != ended || state.audible != audible {
            shared.ctx.request_repaint();
        }
        state.ended = ended;
        state.audible = audible;
        state.gain = gain;
        if state.version != seen {
            continue;
        }
        match next {
            Next::Exit => {
                state.alive = false;
                return;
            }
            Next::Wait(wait) => {
                drop(
                    shared
                        .changed
                        .wait_timeout_while(state, wait, |s| s.version == seen),
                );
            }
            Next::Sleep => {
                drop(shared.changed.wait_while(state, |s| s.version == seen));
            }
        }
    }
}

/// Whether this is the first Feather window open, and the file that tells
/// windows opened later that it isn't: held, shared, while this one is open.
fn first_window(dir: Option<&Path>) -> (bool, Option<File>) {
    let Some(dir) = dir else {
        return (true, None);
    };
    let Ok(file) = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(WINDOWS_FILE))
    else {
        return (true, None);
    };
    // Nobody else holds it, even shared: no other window is open.
    let first = file.try_lock().is_ok();
    if first {
        let _ = file.unlock();
    }
    // Another window starting this very moment may hold it alone for an
    // instant, so try a few times.
    for _ in 0..20 {
        if file.try_lock_shared().is_ok() {
            return (first, Some(file));
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    (first, None)
}

/// The window's theme sound player: one per window (so one per process).
pub struct Control {
    pub playing: bool,
    pub audible: bool,
    pub bars: [f32; 8],
}

pub struct Player {
    pub cues: cues::CuePlayer,
    ctx: eframe::egui::Context,
    director: Director,
    private_music: private_music::Selection,
    data_dir: Option<PathBuf>,
    shared: Option<Arc<Shared>>,
    /// Held while the window is open; see [`first_window`].
    _windows: Option<File>,
}

impl Player {
    pub fn new(ctx: eframe::egui::Context) -> Self {
        let data_dir = crate::paths::data_dir();
        let (first, windows) = first_window(data_dir.as_deref());
        Self {
            ctx,
            cues: Default::default(),
            director: Director::new(first),
            private_music: Default::default(),
            data_dir,
            shared: None,
            _windows: windows,
        }
    }

    pub fn import_music(&self, source: &Path) -> Result<String, String> {
        let dir = self
            .data_dir
            .as_deref()
            .ok_or("Cannot locate Feather data folder")?;
        private_music::import(dir, source)
    }

    /// Called every frame with the current theme's sound. Cheap: with
    /// sounds off it compares a flag; on, it hands the player thread
    /// anything that changed.
    pub fn update(&mut self, sound: Option<&Sound>, settings: &Settings, focused: bool) {
        let track = self.private_music.track(self.data_dir.as_deref(), settings);
        let resolved = resolve(track.or(sound), settings);
        if self.director.step(resolved.as_ref(), focused) {
            let want = self.director.want().cloned();
            self.send(want);
        }
    }

    pub fn control(&self) -> Option<Control> {
        self.director.current.as_ref()?;
        let mut playing = self.director.want().is_some_and(|w| w.active);
        let mut bars = [0.0; 8];
        let mut audible = false;
        if let Some(shared) = &self.shared {
            let state = shared.lock();
            if let Some(want) = self.director.want() {
                playing &= state.ended != Some(want.track);
            }
            audible = state.audible && playing;
            if audible {
                bars = shared
                    .history
                    .load(Ordering::Relaxed)
                    .to_be_bytes()
                    .map(|level| (f32::from(level) / 255.0 * state.gain).sqrt());
            }
        }
        Some(Control {
            playing,
            audible,
            bars,
        })
    }

    pub fn toggle(&mut self) {
        let ended = self.shared.as_ref().and_then(|shared| shared.lock().ended);
        self.director.toggle(ended);
        self.send(self.director.want().cloned());
    }

    fn send(&mut self, want: Option<Want>) {
        if let Some(shared) = &self.shared {
            let mut state = shared.lock();
            if state.alive {
                state.want = want;
                state.version += 1;
                shared.changed.notify_one();
                return;
            }
        }
        // No thread running: start one, only if there is something to play.
        self.shared = None;
        let Some(want) = want else {
            return;
        };
        let output = RodioOutput::new(self.data_dir.as_deref());
        let shared = Arc::new(Shared {
            ctx: self.ctx.clone(),
            history: output.history.clone(),
            state: Mutex::new(State {
                ended: None,
                audible: false,
                gain: 0.0,
                want: Some(want),
                version: 0,
                alive: true,
            }),
            changed: Condvar::new(),
        });
        let theirs = shared.clone();
        let started = std::thread::Builder::new()
            .name("feather-sound".to_owned())
            .spawn(move || run(&theirs, Engine::new(output)));
        match started {
            Ok(_) => self.shared = Some(shared),
            Err(e) => eprintln!("Feather: couldn't start the theme sound player: {e}"),
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.send(None);
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::theme_files::Play;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn file(name: &str) -> SoundFile {
        SoundFile {
            root: PathBuf::from("themes"),
            relative: PathBuf::from(name),
            path: PathBuf::from(name),
            kind: SoundKind::Wav,
            len: 100,
            modified: None,
        }
    }

    fn sound(play: Play) -> Sound {
        Sound {
            file: file("water.wav"),
            play,
            volume: 0.8,
            fade_in: 0.0,
            fade_out: 0.0,
            delay: 0.0,
            pause_unfocused: true,
        }
    }

    fn on() -> Settings {
        Settings {
            theme_sounds: true,
            sound_volume: 0.5,
            ..Settings::default()
        }
    }

    #[test]
    fn nothing_plays_unless_sounds_are_turned_on() {
        let loop_sound = sound(Play::Loop);
        assert_eq!(resolve(Some(&loop_sound), &Settings::default()), None);
        let resolved = resolve(Some(&loop_sound), &on()).unwrap();
        assert!(resolved.looped);
        assert!((resolved.volume - 0.4).abs() < 1e-6);
        assert_eq!(resolve(None, &on()), None);
        // "off" in the theme is off unless the user picks a way to play it.
        let off = sound(Play::Off);
        assert_eq!(resolve(Some(&off), &on()), None);
        let once = Settings {
            sound_play: SoundPlay::Once,
            ..on()
        };
        assert!(!resolve(Some(&off), &once).unwrap().looped);
        let looped = Settings {
            sound_play: SoundPlay::Loop,
            ..on()
        };
        assert!(resolve(Some(&sound(Play::Once)), &looped).unwrap().looped);
    }

    fn resolved(play: Play) -> Resolved {
        resolve(Some(&sound(play)), &on()).unwrap()
    }

    #[test]
    fn a_sound_played_once_starts_in_the_first_window_only() {
        let once = resolved(Play::Once);
        let mut first = Director::new(true);
        assert!(first.step(Some(&once), false));
        assert_eq!(first.want().unwrap().track, 1);
        // Frames after that change nothing.
        assert!(!first.step(Some(&once), true));

        let mut second = Director::new(false);
        assert!(!second.step(Some(&once), true));
        assert!(second.want().is_none());
    }

    #[test]
    fn a_sound_played_once_starts_again_only_where_it_was_asked_for() {
        let once = resolved(Play::Once);
        let mut window = Director::new(false);
        window.step(None, true);
        // Turned on (or the theme chosen) in this window: plays.
        assert!(window.step(Some(&once), true));
        assert_eq!(window.want().unwrap().track, 1);
        // Louder: the same play, not a new one.
        let louder = Resolved {
            volume: 0.9,
            ..once.clone()
        };
        assert!(window.step(Some(&louder), true));
        assert_eq!(window.want().unwrap().track, 1);
        assert_eq!(window.want().unwrap().sound.volume, 0.9);
        // Changed from another window, while this one isn't in use: quiet.
        let other = Resolved {
            file: file("rain.wav"),
            ..once.clone()
        };
        let mut background = Director::new(false);
        background.step(Some(&once), false);
        assert!(background.want().is_none());
        assert!(!background.step(Some(&other), false));
        assert!(background.want().is_none());
        // Turned off: nothing wanted.
        assert!(window.step(None, true));
        assert!(window.want().is_none());
    }

    #[test]
    fn a_loop_is_heard_while_the_window_is_in_use() {
        let looped = resolved(Play::Loop);
        let mut window = Director::new(false);
        window.step(Some(&looped), true);
        assert!(window.want().unwrap().active);
        assert!(window.step(Some(&looped), false));
        let want = window.want().unwrap();
        assert!(!want.active);
        assert_eq!(want.track, 1);
        // Unless it asks to keep playing.
        let always = Resolved {
            pause_unfocused: false,
            ..looped
        };
        window.step(Some(&always), false);
        let want = window.want().unwrap();
        assert!(want.active);
        assert_eq!(want.track, 2);
    }

    /// Stands in for the sound device; `turn` is the lock other windows
    /// would share.
    struct Fake {
        id: usize,
        turn: Arc<Mutex<Option<usize>>>,
        playing: Option<(PathBuf, bool)>,
        paused: bool,
        gain: f32,
        position: Duration,
        length: Option<Duration>,
        starts: usize,
        closed: usize,
        fail: Option<String>,
    }

    impl Fake {
        fn new(turn: &Arc<Mutex<Option<usize>>>) -> Self {
            static IDS: AtomicUsize = AtomicUsize::new(0);
            Self {
                id: IDS.fetch_add(1, Ordering::Relaxed),
                turn: turn.clone(),
                playing: None,
                paused: false,
                gain: 0.0,
                position: Duration::ZERO,
                length: Some(Duration::from_secs(2)),
                starts: 0,
                closed: 0,
                fail: None,
            }
        }
    }

    impl Output for Fake {
        fn claim(&mut self) -> bool {
            let mut turn = self.turn.lock().unwrap();
            match *turn {
                Some(id) if id != self.id => false,
                _ => {
                    *turn = Some(self.id);
                    true
                }
            }
        }
        fn release(&mut self) {
            let mut turn = self.turn.lock().unwrap();
            if *turn == Some(self.id) {
                *turn = None;
            }
        }
        fn start(&mut self, file: &SoundFile, looped: bool) -> Result<Option<Duration>, String> {
            if let Some(e) = &self.fail {
                return Err(e.clone());
            }
            self.starts += 1;
            self.playing = Some((file.path.clone(), looped));
            self.paused = false;
            self.position = Duration::ZERO;
            Ok(self.length)
        }
        fn set_gain(&mut self, gain: f32) {
            self.gain = gain;
        }
        fn pause(&mut self) {
            self.paused = true;
        }
        fn resume(&mut self) {
            self.paused = false;
        }
        fn position(&self) -> Duration {
            self.position
        }
        fn finished(&self) -> bool {
            self.length.is_some_and(|l| self.position >= l)
        }
        fn keep_looping(&mut self) {}
        fn close(&mut self) {
            self.playing = None;
            self.closed += 1;
        }
    }

    fn ms(start: Instant, ms: u64) -> Instant {
        start + Duration::from_millis(ms)
    }

    fn want(track: u64, sound: Resolved) -> Want {
        Want {
            track,
            sound,
            active: true,
        }
    }

    #[test]
    fn a_sound_played_once_fades_in_plays_through_and_lets_go() {
        let turn = Arc::new(Mutex::new(None));
        let mut engine = Engine::new(Fake::new(&turn));
        let sound = Resolved {
            fade_in: 1.0,
            fade_out: 0.5,
            delay: 0.2,
            ..resolved(Play::Once)
        };
        let wanted = want(1, sound);
        let t = Instant::now();
        // The delay first.
        let Next::Wait(wait) = engine.tick(Some(&wanted), t) else {
            panic!("waits out the delay");
        };
        assert!((wait.as_secs_f32() - 0.2).abs() < 1e-3, "{wait:?}");
        assert_eq!(engine.out.starts, 0);
        engine.tick(Some(&wanted), ms(t, 201));
        assert_eq!(engine.out.starts, 1);
        assert_eq!(engine.out.gain, 0.0);
        // Rising over a second, to the volume.
        engine.tick(Some(&wanted), ms(t, 700));
        assert!(
            (engine.out.gain - 0.5 * 0.4).abs() < 1e-3,
            "{}",
            engine.out.gain
        );
        engine.tick(Some(&wanted), ms(t, 1300));
        assert!((engine.out.gain - 0.4).abs() < 1e-3);
        // Falling over the last half second.
        engine.out.position = Duration::from_millis(1750);
        engine.tick(Some(&wanted), ms(t, 1950));
        assert!(
            (engine.out.gain - 0.5 * 0.4).abs() < 1e-3,
            "{}",
            engine.out.gain
        );
        // At the end it closes the device and gives the turn back...
        engine.out.position = Duration::from_secs(2);
        assert_eq!(engine.tick(Some(&wanted), ms(t, 2200)), Next::Sleep);
        assert!(engine.out.playing.is_none());
        assert_eq!(*turn.lock().unwrap(), None);
        // ...and doesn't play it again for the same ask.
        engine.tick(Some(&wanted), ms(t, 5000));
        assert_eq!(engine.out.starts, 1);
        // Nothing wanted: the thread can end.
        assert_eq!(engine.tick(None, ms(t, 5000)), Next::Exit);
    }

    #[test]
    fn manual_pause_survives_refocus_and_resumes_a_one_shot_in_place() {
        let turn = Arc::new(Mutex::new(None));
        let mut engine = Engine::new(Fake::new(&turn));
        let mut director = Director::new(true);
        let song = resolved(Play::Once);
        let t = Instant::now();
        director.step(Some(&song), true);
        engine.tick(director.want(), t);
        engine.tick(director.want(), ms(t, 100));
        engine.out.position = Duration::from_millis(100);
        director.toggle(None);
        director.step(Some(&song), false);
        director.step(Some(&song), true);
        assert!(!director.want().unwrap().active);
        engine.tick(director.want(), ms(t, 110));
        engine.tick(director.want(), ms(t, 1200));
        assert!(engine.out.paused);
        director.toggle(None);
        engine.tick(director.want(), ms(t, 1500));
        assert!(!engine.out.paused);
        assert_eq!(engine.out.starts, 1);
        assert_eq!(engine.out.position, Duration::from_millis(100));
        engine.out.position = engine.out.length.unwrap();
        engine.tick(director.want(), ms(t, 4000));
        director.toggle(Some(director.want().unwrap().track));
        engine.tick(director.want(), ms(t, 4010));
        assert_eq!(engine.out.starts, 2);
    }

    #[test]
    fn two_windows_never_play_at_once() {
        let turn = Arc::new(Mutex::new(None));
        let mut a = Engine::new(Fake::new(&turn));
        let mut b = Engine::new(Fake::new(&turn));
        let t = Instant::now();
        let once = want(1, resolved(Play::Once));
        a.tick(Some(&once), t);
        assert_eq!(a.out.starts, 1);
        // B's once is skipped, not saved for later.
        assert_eq!(b.tick(Some(&once), t), Next::Sleep);
        assert_eq!(b.out.starts, 0);
        assert_eq!(b.tick(Some(&once), ms(t, 5000)), Next::Sleep);
        assert_eq!(b.out.starts, 0);

        // A loop waits for its turn.
        let looped = want(1, resolved(Play::Loop));
        let mut c = Engine::new(Fake::new(&turn));
        assert_eq!(c.tick(Some(&looped), t), Next::Wait(RETRY));
        assert_eq!(c.out.starts, 0);
        a.out.position = Duration::from_secs(2);
        a.tick(Some(&once), ms(t, 2000));
        c.tick(Some(&looped), ms(t, 3000));
        assert_eq!(c.out.starts, 1);
    }

    #[test]
    fn a_loop_pauses_quietly_and_carries_on() {
        let turn = Arc::new(Mutex::new(None));
        let mut engine = Engine::new(Fake::new(&turn));
        let sound = Resolved {
            fade_out: 0.4,
            ..resolved(Play::Loop)
        };
        let mut wanted = want(1, sound);
        let t = Instant::now();
        engine.tick(Some(&wanted), t);
        engine.tick(Some(&wanted), ms(t, 500));
        assert!((engine.out.gain - 0.4).abs() < 1e-3);
        // The window loses focus: fade, then pause and give the turn back.
        wanted.active = false;
        engine.tick(Some(&wanted), ms(t, 1000));
        engine.tick(Some(&wanted), ms(t, 1200));
        assert!((engine.out.gain - 0.2).abs() < 1e-3, "{}", engine.out.gain);
        assert!(!engine.out.paused);
        assert_eq!(engine.tick(Some(&wanted), ms(t, 1400)), Next::Sleep);
        assert!(engine.out.paused);
        assert_eq!(*turn.lock().unwrap(), None);
        // Back: resumes where it was, not from the start.
        wanted.active = true;
        engine.tick(Some(&wanted), ms(t, 3000));
        assert!(!engine.out.paused);
        assert_eq!(engine.out.starts, 1);
        assert!(turn.lock().unwrap().is_some());
    }

    #[test]
    fn a_new_sound_fades_the_old_one_out_first() {
        let turn = Arc::new(Mutex::new(None));
        let mut engine = Engine::new(Fake::new(&turn));
        let old = want(
            1,
            Resolved {
                fade_out: 0.2,
                ..resolved(Play::Loop)
            },
        );
        let t = Instant::now();
        engine.tick(Some(&old), t);
        engine.tick(Some(&old), ms(t, 300));
        let new = want(
            2,
            Resolved {
                file: file("rain.wav"),
                ..resolved(Play::Loop)
            },
        );
        assert_eq!(engine.tick(Some(&new), ms(t, 400)), Next::Wait(FRAME));
        assert_eq!(engine.out.starts, 1);
        engine.tick(Some(&new), ms(t, 700));
        assert_eq!(engine.out.starts, 2);
        assert_eq!(engine.out.playing, Some((PathBuf::from("rain.wav"), true)));
    }

    #[test]
    fn no_sound_device_is_said_once_and_does_no_harm() {
        let turn = Arc::new(Mutex::new(None));
        let mut fake = Fake::new(&turn);
        fake.fail = Some("no sound device".to_owned());
        let mut engine = Engine::new(fake);
        let t = Instant::now();
        let wanted = want(1, resolved(Play::Loop));
        assert_eq!(engine.tick(Some(&wanted), t), Next::Sleep);
        assert_eq!(engine.last_error.as_deref(), Some("no sound device"));
        assert_eq!(*turn.lock().unwrap(), None);
        assert_eq!(engine.tick(None, t), Next::Exit);
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("feather-sound-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The real sound device, kept silent: the file is silence and the
    /// volume is 0 throughout. Ignored by default, since build machines
    /// have no sound device; run it with `cargo test real_device --
    /// --ignored`.
    #[test]
    #[ignore]
    fn the_real_device_plays_silently_to_the_end() {
        let dir = temp_dir("real");
        let theme = dir.join("sea");
        std::fs::create_dir_all(&theme).unwrap();
        std::fs::write(
            theme.join(crate::theme_files::MANIFEST),
            "name = \"Sea\"\n[dark]\npanel = \"#101010\"\ntext = \"#eeeeee\"\n\
             [sound]\nfile = \"water.wav\"\nfade_in = 0.1\nfade_out = 0.1\n",
        )
        .unwrap();
        std::fs::write(theme.join("water.wav"), silent_wav(0.5)).unwrap();
        let scan = crate::theme_files::scan(&dir);
        assert!(scan.problems.is_empty(), "{:?}", scan.problems);
        let settings = Settings {
            sound_volume: 0.0,
            ..on()
        };
        let resolved = resolve(scan.themes[0].sound.as_ref(), &settings).unwrap();
        assert_eq!(resolved.volume, 0.0);
        let wanted = want(1, resolved);
        let mut engine = Engine::new(RodioOutput::new(Some(&dir)));
        let start = Instant::now();
        loop {
            match engine.tick(Some(&wanted), Instant::now()) {
                Next::Sleep => break,
                Next::Wait(wait) => std::thread::sleep(wait),
                Next::Exit => unreachable!(),
            }
            assert!(start.elapsed() < Duration::from_secs(5), "never ended");
        }
        assert_eq!(engine.last_error, None);
        // It really played: the half second went by before it ended.
        assert!(
            start.elapsed() >= Duration::from_millis(400),
            "{:?}",
            start.elapsed()
        );
        assert!(engine.out.device.is_none(), "the device is closed after");
        assert_eq!(engine.tick(None, Instant::now()), Next::Exit);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_the_first_window_is_first() {
        let dir = temp_dir("windows");
        let (first, held) = first_window(Some(&dir));
        assert!(first);
        assert!(held.is_some());
        let (second, also_held) = first_window(Some(&dir));
        assert!(!second);
        assert!(also_held.is_some());
        drop(held);
        let (third, third_held) = first_window(Some(&dir));
        assert!(!third, "the second window is still open");
        drop(also_held);
        drop(third_held);
        assert!(first_window(Some(&dir)).0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_turn_is_one_windows_at_a_time() {
        let dir = temp_dir("turn");
        let mut a = RodioOutput::new(Some(&dir));
        let mut b = RodioOutput::new(Some(&dir));
        assert!(a.claim());
        assert!(a.claim());
        assert!(!b.claim());
        a.release();
        assert!(b.claim());
        b.release();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A WAV of silence, built here for the test; never shipped.
    pub fn silent_wav(seconds: f32) -> Vec<u8> {
        let rate: u32 = 8000;
        let samples = (rate as f32 * seconds) as u32;
        let data = samples * 2;
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes()); // PCM
        out.extend_from_slice(&1u16.to_le_bytes()); // mono
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&(rate * 2).to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data.to_le_bytes());
        out.resize(out.len() + data as usize, 0);
        out
    }

    /// Decoding, without a sound device: the length is found, and what
    /// isn't sound is refused.
    #[test]
    fn sounds_are_decoded_and_measured() {
        let bytes: Arc<[u8]> = silent_wav(1.5).into();
        let first = decoder(
            Cursor::new(bytes.clone()),
            bytes.len() as u64,
            SoundKind::Wav,
        )
        .unwrap();
        let length = length(&bytes, SoundKind::Wav, &first).unwrap();
        assert!((length.as_secs_f32() - 1.5).abs() < 0.01, "{length:?}");
        let junk: Arc<[u8]> = vec![7u8; 4096].into();
        assert!(decoder(Cursor::new(junk), 4096, SoundKind::Ogg).is_err());
    }
}
