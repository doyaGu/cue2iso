use std::fs::File;
use std::io::{ErrorKind, Write};
use std::path::Path;

use symphonia::core::audio::{AudioBufferRef, SampleBuffer};
use symphonia::core::codecs::{Decoder, DecoderOptions};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::{FormatOptions, FormatReader};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

use crate::extract::ExtractError;
use crate::extract::PlanItem;
use crate::types::FileType;

const CDDA_SAMPLE_RATE: u32 = 44_100;
const CDDA_CHANNELS: usize = 2;
const CDDA_SAMPLES_PER_FRAME: u64 = 588;

pub fn audio_total_frames(path: &Path, _file_type: &FileType) -> Result<u64, ExtractError> {
    let mut decoder = open_audio(path)?;
    let total_frames = decode_and_count_frames(path, &mut decoder)?;
    Ok(total_frames)
}

pub fn extract_audio_file_to_wav(
    track: &PlanItem,
    writer: &mut impl Write,
) -> Result<(), ExtractError> {
    let start_sample = track.start_frame * CDDA_SAMPLES_PER_FRAME;
    let end_sample = track.end_frame * CDDA_SAMPLES_PER_FRAME;
    let mut decoder = open_audio(&track.source_path)?;
    let mut current_frame = 0u64;

    loop {
        let packet = match decoder.format.next_packet() {
            Ok(packet) => packet,
            Err(err) => match err {
                SymphoniaError::IoError(io_err) if io_err.kind() == ErrorKind::UnexpectedEof => {
                    break;
                }
                SymphoniaError::ResetRequired => {
                    decoder.decoder.reset();
                    continue;
                }
                _ => return Err(map_audio_error(&track.source_path, err)),
            },
        };

        if packet.track_id() != decoder.track_id {
            continue;
        }

        let decoded = match decoder.decoder.decode(&packet) {
            Ok(decoded) => decoded,
            Err(err) => return Err(map_audio_error(&track.source_path, err)),
        };

        let channels = validate_audio_spec(&decoded, &track.source_path)?;
        let mut sample_buf = SampleBuffer::<i16>::new(decoded.capacity() as u64, *decoded.spec());
        sample_buf.copy_interleaved_ref(decoded);

        let samples = sample_buf.samples();
        let frames_in_buf = samples.len() / channels;
        let buf_start = current_frame;
        let buf_end = current_frame + frames_in_buf as u64;

        if buf_end <= start_sample {
            current_frame = buf_end;
            continue;
        }

        if buf_start >= end_sample {
            break;
        }

        let start_in_buf = if start_sample > buf_start {
            (start_sample - buf_start) as usize
        } else {
            0
        };
        let end_in_buf = if end_sample < buf_end {
            (end_sample - buf_start) as usize
        } else {
            frames_in_buf
        };

        for frame in start_in_buf..end_in_buf {
            let base = frame * channels;
            for ch in 0..channels {
                let sample = samples[base + ch];
                writer.write_all(&sample.to_le_bytes())?;
            }
        }

        current_frame = buf_end;
        if current_frame >= end_sample {
            break;
        }
    }

    // Only the final partial CDDA sector may need silence. A larger
    // shortfall means the input changed or decoding stopped unexpectedly.
    if current_frame < end_sample {
        let missing = end_sample - current_frame;
        if missing >= CDDA_SAMPLES_PER_FRAME {
            return Err(ExtractError::InvalidRange(
                track.source_path.display().to_string(),
            ));
        }
        writer.write_all(&[0; 2352][..missing as usize * 4])?;
    }
    Ok(())
}

struct AudioDecoder {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn Decoder>,
    track_id: u32,
}

fn open_audio(path: &Path) -> Result<AudioDecoder, ExtractError> {
    let file = File::open(path)?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let hint = Hint::new();
    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|err| map_audio_error(path, err))?;

    let format = probed.format;
    let track = format.default_track().ok_or_else(|| {
        ExtractError::InvalidAudioFormat(path.display().to_string(), "no default track".to_string())
    })?;
    let track_id = track.id;
    let codec_params = track.codec_params.clone();

    let decoder = symphonia::default::get_codecs()
        .make(&codec_params, &DecoderOptions::default())
        .map_err(|err| map_audio_error(path, err))?;

    Ok(AudioDecoder {
        format,
        decoder,
        track_id,
    })
}

fn decode_and_count_frames(path: &Path, decoder: &mut AudioDecoder) -> Result<u64, ExtractError> {
    let mut total_sample_frames = 0u64;

    loop {
        let packet = match decoder.format.next_packet() {
            Ok(packet) => packet,
            Err(err) => match err {
                SymphoniaError::IoError(io_err) if io_err.kind() == ErrorKind::UnexpectedEof => {
                    break;
                }
                SymphoniaError::ResetRequired => {
                    decoder.decoder.reset();
                    continue;
                }
                _ => return Err(map_audio_error(path, err)),
            },
        };

        if packet.track_id() != decoder.track_id {
            continue;
        }

        let decoded = match decoder.decoder.decode(&packet) {
            Ok(decoded) => decoded,
            Err(err) => return Err(map_audio_error(path, err)),
        };

        validate_audio_spec(&decoded, path)?;
        total_sample_frames += decoded.frames() as u64;
    }

    Ok(total_sample_frames.div_ceil(CDDA_SAMPLES_PER_FRAME))
}

fn validate_audio_spec(decoded: &AudioBufferRef<'_>, path: &Path) -> Result<usize, ExtractError> {
    let spec = decoded.spec();
    let channels = spec.channels.count();
    if spec.rate != CDDA_SAMPLE_RATE {
        return Err(ExtractError::InvalidAudioFormat(
            path.display().to_string(),
            format!("expected {CDDA_SAMPLE_RATE} Hz sample rate"),
        ));
    }
    if channels != CDDA_CHANNELS {
        return Err(ExtractError::InvalidAudioFormat(
            path.display().to_string(),
            format!("expected {CDDA_CHANNELS} channels"),
        ));
    }
    Ok(channels)
}

fn map_audio_error(path: &Path, err: SymphoniaError) -> ExtractError {
    match err {
        SymphoniaError::IoError(io_err) => ExtractError::Io(io_err),
        _ => ExtractError::InvalidAudioFormat(path.display().to_string(), err.to_string()),
    }
}
