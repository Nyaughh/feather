//! Shared by Feather's desktop importer and the registry's WebAssembly decoder.
use std::io::{self, Cursor};

const MAX_BYTES: usize = 2 * 1024 * 1024;
const MAX_SAMPLES: u64 = 128 * 1024 * 1024;

pub(super) fn valid_audio(data: &[u8], ext: &str) -> bool {
    use symphonia::core::{
        codecs::*,
        errors::Error,
        io::MediaSourceStream,
        meta::{Limit, MetadataOptions},
        probe::Hint,
    };
    let signature = match ext {
        "wav" => {
            data.starts_with(b"RIFF")
                && data.get(8..12) == Some(b"WAVE")
                && data.len() as u64
                    == 8 + u64::from(u32::from_le_bytes(data[4..8].try_into().unwrap()))
        }
        "flac" => data.starts_with(b"fLaC"),
        "ogg" => data.starts_with(b"OggS"),
        "mp3" => {
            data.starts_with(b"ID3")
                || data.starts_with(&[0xff]) && data.get(1).is_some_and(|b| b & 0xe0 == 0xe0)
        }
        _ => false,
    };
    if !signature || data.len() > MAX_BYTES {
        return false;
    }
    let source = MediaSourceStream::new(Box::new(Cursor::new(data.to_owned())), Default::default());
    let Ok(probe) = symphonia::default::get_probe().format(
        Hint::new().with_extension(ext),
        source,
        &Default::default(),
        &MetadataOptions {
            limit_metadata_bytes: Limit::Maximum(MAX_BYTES),
            limit_visual_bytes: Limit::Maximum(MAX_BYTES),
        },
    ) else {
        return false;
    };
    let mut format = probe.format;
    let Some(track) = format.default_track() else {
        return false;
    };
    let codec = track.codec_params.codec;
    if !match ext {
        "ogg" => codec == CODEC_TYPE_VORBIS,
        "flac" => codec == CODEC_TYPE_FLAC,
        "mp3" => codec == CODEC_TYPE_MP3,
        "wav" => matches!(
            codec,
            CODEC_TYPE_PCM_U8
                | CODEC_TYPE_PCM_S16LE
                | CODEC_TYPE_PCM_S24LE
                | CODEC_TYPE_PCM_S32LE
                | CODEC_TYPE_PCM_F32LE
                | CODEC_TYPE_PCM_F64LE
        ),
        _ => false,
    } {
        return false;
    }
    let id = track.id;
    let expected_frames = track.codec_params.n_frames;
    if let (Some(frames), Some(channels)) = (expected_frames, track.codec_params.channels) {
        if frames.saturating_mul(channels.count() as u64) > MAX_SAMPLES {
            return false;
        }
    }
    let Ok(mut decoder) = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions { verify: true })
    else {
        return false;
    };
    let mut frames = 0u64;
    let mut samples = 0u64;
    loop {
        match format.next_packet() {
            Ok(packet) if packet.track_id() == id => {
                let Ok(buf) = decoder.decode(&packet) else {
                    return false;
                };
                frames += buf.frames() as u64;
                samples += buf.frames() as u64 * buf.spec().channels.count() as u64;
                // Bound CPU work for tiny, very highly compressed files.
                if samples > MAX_SAMPLES {
                    return false;
                }
            }
            Ok(_) => return false,
            Err(Error::IoError(e)) if e.kind() == io::ErrorKind::UnexpectedEof => break,
            Err(_) => return false,
        }
    }
    frames > 0
        && expected_frames.is_none_or(|n| frames >= n)
        && decoder.finalize().verify_ok != Some(false)
}
