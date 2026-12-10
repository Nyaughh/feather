//! A short cue can play over the background track, including while that track
//! is paused. It has its own voice and never changes the transport or meter.
use std::sync::{Arc, mpsc};
use std::time::Duration;

use crate::settings::Settings;
use crate::theme_files::{CueFile, Interaction, SoundKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cue {
    Hover,
    Activate,
    Back,
}

impl Cue {
    pub fn file(self, interaction: &Interaction) -> Option<&CueFile> {
        match self {
            Self::Hover => interaction.hover.as_ref(),
            Self::Activate => interaction.activate.as_ref(),
            Self::Back => interaction.back.as_ref(),
        }
    }
}

pub(super) fn decode(file: &CueFile) -> Result<super::MemoryDecoder, String> {
    let (bytes, kind) = match file {
        CueFile::Embedded(bytes) => (Arc::from(*bytes), SoundKind::Wav),
        CueFile::Local(file) => (super::read_sound(file)?, file.kind),
    };
    let len = bytes.len() as u64;
    super::decoder(std::io::Cursor::new(bytes), len, kind)
}

type Request = (CueFile, f32);

#[derive(Default)]
pub struct CuePlayer {
    sender: Option<mpsc::Sender<Request>>,
}

impl CuePlayer {
    pub fn dispatch(
        &mut self,
        event: Option<Cue>,
        interaction: Option<&Interaction>,
        settings: &Settings,
        focused: bool,
    ) {
        if !focused
            || !settings.sound_effects
            || settings.sound_volume <= 0.0
            || interaction.is_none_or(|theme| !theme.has_cues())
        {
            self.sender = None;
            return;
        }
        if let Some(file) = event.and_then(|cue| cue.file(interaction?)) {
            self.play(file, settings.sound_volume);
        }
    }

    fn play(&mut self, file: &CueFile, volume: f32) {
        if self.sender.is_none() {
            let (sender, receiver) = mpsc::channel();
            if std::thread::Builder::new()
                .name("feather-cues".into())
                .spawn(move || run(receiver))
                .is_err()
            {
                return;
            }
            self.sender = Some(sender);
        }
        if let Some(sender) = &self.sender {
            let _ = sender.send((file.clone(), volume.clamp(0.0, 1.0)));
        }
    }
}

fn run(receiver: mpsc::Receiver<Request>) {
    let mut device = None;
    let mut player: Option<rodio::Player> = None;
    loop {
        let mut request = if player.as_ref().is_some_and(|p| !p.empty()) {
            match receiver.recv_timeout(Duration::from_millis(200)) {
                Ok(request) => request,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        } else {
            drop(player.take());
            drop(device.take());
            let Ok(request) = receiver.recv() else { break };
            request
        };
        // Never play a backlog if opening a device or loading a file was slow.
        loop {
            match receiver.try_recv() {
                Ok(latest) => request = latest,
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => return,
            }
        }
        let Ok(source) = decode(&request.0) else {
            continue;
        };
        if device.is_none() {
            let Ok(mut sink) = rodio::DeviceSinkBuilder::open_default_sink() else {
                continue;
            };
            sink.log_on_drop(false);
            device = Some(sink);
        }
        if let Some(device) = &device {
            let voice = rodio::Player::connect_new(device.mixer());
            voice.set_volume(request.1);
            voice.append(source);
            player = Some(voice);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dispatch_obeys_the_master_switch_volume_and_window_focus() {
        let theme = &crate::theme_files::bundled().interaction;
        let mut settings = Settings::default();
        let capture = || {
            let (sender, rx) = mpsc::channel();
            (
                CuePlayer {
                    sender: Some(sender),
                },
                rx,
            )
        };
        let (mut player, rx) = capture();
        player.dispatch(Some(Cue::Hover), Some(theme), &settings, true);
        assert!(rx.recv().is_err());
        settings.sound_effects = true;
        let (mut player, rx) = capture();
        for event in [Cue::Hover, Cue::Activate, Cue::Back] {
            player.dispatch(Some(event), Some(theme), &settings, true);
            assert_eq!(
                rx.try_recv().unwrap(),
                (event.file(theme).unwrap().clone(), settings.sound_volume)
            );
        }
        player.dispatch(None, Some(theme), &settings, true);
        assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
        player.dispatch(Some(Cue::Back), Some(theme), &settings, false);
        assert!(rx.recv().is_err());
        let (mut player, rx) = capture();
        settings.sound_volume = 0.0;
        player.dispatch(Some(Cue::Activate), Some(theme), &settings, true);
        assert!(rx.recv().is_err());
    }

    #[test]
    fn each_bundled_cue_decodes_to_distinct_audible_samples() {
        let interaction = &crate::theme_files::bundled().interaction;
        let signals = [Cue::Hover, Cue::Activate, Cue::Back].map(|cue| {
            let source = decode(cue.file(interaction).unwrap()).unwrap();
            let samples: Vec<_> = source.collect();
            assert!(samples.iter().any(|v| v.abs() > 0.02));
            samples
        });
        assert!(signals[0] != signals[1] && signals[0] != signals[2] && signals[1] != signals[2]);
    }
}
