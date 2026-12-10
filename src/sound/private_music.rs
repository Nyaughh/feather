//! Personal tracks live beside the themes directory. Settings associate each
//! theme ID with an immutable copy so open windows can switch independently.
use crate::safe_fs::{self, ReadError};
use crate::settings::Settings;
use crate::theme_files::{MAX_SOUND_BYTES, Play, Sound, checked_sound};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write;
use std::path::Path;

fn io_error(e: std::io::Error) -> String {
    format!("Could not copy music: {e}")
}

pub(super) fn import(data: &Path, source: &Path) -> Result<String, String> {
    let ext = source
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !matches!(ext.as_str(), "ogg" | "mp3" | "flac" | "wav") {
        return Err("Choose an MP3, Ogg Vorbis, FLAC or WAV file.".into());
    }
    let root = source.parent().ok_or("Choose a music file.")?;
    let name = source.file_name().ok_or("Choose a music file.")?;
    let (file, _) = safe_fs::open_inside(root, Path::new(name)).map_err(|e| e.to_string())?;
    let bytes = safe_fs::read_bounded(file, MAX_SOUND_BYTES).map_err(|err| match err {
        ReadError::TooBig => "Music files can be up to 10 MB.".into(),
        ReadError::Io(e) => io_error(e),
    })?;
    let dir = data.join("private-music");
    fs::create_dir_all(&dir).map_err(io_error)?;
    if dir.canonicalize().map_err(io_error)?
        != data.canonicalize().map_err(io_error)?.join("private-music")
    {
        return Err("The private music folder must be inside Feather's data folder.".into());
    }
    let digest = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let name = format!("{digest}.{ext}");
    // Validate the staged bytes before making the selection available.
    let mut staged = tempfile::Builder::new()
        .suffix(&format!(".{ext}"))
        .tempfile_in(&dir)
        .map_err(io_error)?;
    staged.write_all(&bytes).map_err(io_error)?;
    checked_sound(
        &dir,
        staged.path().file_name().unwrap().into(),
        "Music file",
    )?;
    staged
        .persist(dir.join(&name))
        .map_err(|e| io_error(e.error))?;
    Ok(name)
}

#[derive(Default)]
pub(super) struct Selection {
    name: Option<String>,
    sound: Option<Sound>,
}

impl Selection {
    pub(super) fn track(&mut self, data: Option<&Path>, settings: &Settings) -> Option<&Sound> {
        let name = settings.private_music.get(&settings.theme_name);
        if self.name.as_ref() != name {
            self.name = name.cloned();
            self.sound = name.and_then(|name| {
                let (hash, ext) = name.split_once('.')?;
                if hash.len() != 64
                    || !hash.bytes().all(|b| b.is_ascii_hexdigit())
                    || !matches!(ext, "ogg" | "mp3" | "flac" | "wav")
                {
                    return None;
                }
                let file =
                    checked_sound(data?, Path::new("private-music").join(name), "Music file")
                        .ok()?;
                Some(Sound {
                    file,
                    play: Play::Loop,
                    volume: 1.0,
                    fade_in: 0.0,
                    fade_out: 0.0,
                    delay: 0.0,
                    pause_unfocused: true,
                })
            });
        }
        self.sound.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn personal_music_survives_source_removal_and_respects_switches() {
        let data = tempfile::tempdir().unwrap();
        let path = data.path().join("recording.wav");
        fs::write(&path, super::super::tests::silent_wav(0.1)).unwrap();
        let blob = import(data.path(), &path).unwrap();
        fs::remove_file(&path).unwrap();
        assert!(!data.path().join("themes").exists());
        let mut settings = Settings::default();
        settings.theme_name = "persona".into();
        settings
            .private_music
            .insert(settings.theme_name.clone(), blob);
        let mut selected = Selection::default();
        let track = selected.track(Some(data.path()), &settings).unwrap();
        settings.sound_effects = true;
        assert!(super::super::resolve(Some(track), &settings).is_none());
        settings.sound_effects = false;
        settings.theme_sounds = true;
        assert!(
            super::super::resolve(Some(track), &settings)
                .unwrap()
                .looped
        );
        settings.theme_name = "another".into();
        assert!(selected.track(Some(data.path()), &settings).is_none());
    }
}
