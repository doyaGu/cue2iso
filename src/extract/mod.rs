use std::collections::HashSet;
use std::fmt;
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use tempfile::NamedTempFile;
use thiserror::Error;

use crate::layout::LayoutTrack;
use crate::types::{FileType, TrackMode};

#[cfg(feature = "audio-decode")]
mod audio_decode;

#[cfg(feature = "audio-decode")]
use self::audio_decode::{audio_total_frames, extract_audio_file_to_wav};

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

const MODE2_SECTOR_SIZE: u64 = 2352;
const MODE2_FORM2_FLAG: u8 = 0x20;
const MODE2_SYNC: [u8; 12] = [
    0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00,
];

// ---------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputKind {
    Iso,
    Wav,
    Bin,
    AutoMode2,
}

impl fmt::Display for OutputKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Iso => write!(f, "iso"),
            Self::Wav => write!(f, "wav"),
            Self::Bin => write!(f, "bin"),
            Self::AutoMode2 => write!(f, "auto"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct OutputItem {
    pub track_number: u8,
    pub kind: OutputKind,
    pub path: PathBuf,
}

#[derive(Debug, Clone)]
pub struct PlanItem {
    pub track_number: u8,
    pub mode: TrackMode,
    pub file_type: FileType,
    pub source_path: PathBuf,
    pub start_frame: u64,
    pub start_byte: u64,
    pub padding_frames: u64,
    pub end_frame: u64,
    /// Output length, including generated pregap frames.
    pub frame_count: u64,
    pub output_kind: OutputKind,
    pub output_path: PathBuf,
}

#[derive(Debug, Error)]
pub enum ExtractError {
    #[error("Source file not found: {0}")]
    MissingSource(String),
    #[error("Output file already exists: {0}")]
    OutputExists(String),
    #[error("Output would overwrite a source file: {0}")]
    SourceCollision(String),
    #[error("Invalid track range for {0}")]
    InvalidRange(String),
    #[error("Unsupported output size: {0}")]
    OutputTooLarge(String),
    #[error("Unsupported source type for track {track}: {file_type}")]
    UnsupportedSourceType { track: u8, file_type: FileType },
    #[error("Audio decoding not available for {0}. Enable feature \"audio-decode\".")]
    AudioDecodeUnavailable(String),
    #[error("Invalid audio format for {0}: {1}")]
    InvalidAudioFormat(String, String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// Bound a track in source frames. Only the final track owns the remainder
/// of the file. Earlier tracks can be followed by a different sector size.
fn resolve_end_frame(track: &LayoutTrack) -> Result<u64, ExtractError> {
    let invalid = || ExtractError::InvalidRange(track.source_path.display().to_string());
    let limit = if track.mode.is_audio() && track.file_type.is_audio() {
        audio_total_frames(&track.source_path, &track.file_type)?
    } else if track.file_type.is_binary() {
        let size = track.mode.sector_size();
        let remaining = open_source(&track.source_path)?
            .get_ref()
            .metadata()?
            .len()
            .checked_sub(track.start_byte)
            .ok_or_else(invalid)?;
        if track.end_frame.is_none() && remaining % size != 0 {
            return Err(invalid());
        }
        track.start_frame + remaining / size
    } else {
        return Err(ExtractError::UnsupportedSourceType {
            track: track.track_number,
            file_type: track.file_type.clone(),
        });
    };
    let end = track.end_frame.unwrap_or(limit);
    if end <= track.start_frame || end > limit {
        return Err(invalid());
    }
    Ok(end)
}

// ---------------------------------------------------------------------------
// Planning
// ---------------------------------------------------------------------------

pub fn plan_outputs(
    layout: &[LayoutTrack],
    out_dir: &Path,
    mode2_sample: Option<u64>,
    mode2_detect_during_extract: bool,
) -> Result<Vec<PlanItem>, ExtractError> {
    let mut plan = Vec::with_capacity(layout.len());

    for track in layout {
        let end = resolve_end_frame(track)?;
        let frames = end - track.start_frame;
        let output_kind =
            determine_output_kind(track, frames, mode2_sample, mode2_detect_during_extract)?;
        let extension = output_kind.extension();
        let file_name = format!(
            "track{:02}_{}.{}",
            track.track_number, track.mode, extension
        );
        let output_path = out_dir.join(file_name);

        plan.push(PlanItem {
            track_number: track.track_number,
            mode: track.mode,
            file_type: track.file_type.clone(),
            source_path: track.source_path.clone(),
            start_frame: track.start_frame,
            start_byte: track.start_byte,
            padding_frames: track.padding_frames,
            end_frame: end,
            frame_count: frames + track.padding_frames,
            output_kind,
            output_path,
        });
    }

    Ok(plan)
}

// ---------------------------------------------------------------------------
// Extraction
// ---------------------------------------------------------------------------

pub fn extract_all(plan: &[PlanItem], overwrite: bool) -> Result<Vec<OutputItem>, ExtractError> {
    extract_all_with_sources(plan, overwrite, &[])
}

/// Additional sources include the CUE itself and tracks omitted by --tracks.
pub fn extract_all_with_sources(
    plan: &[PlanItem],
    overwrite: bool,
    additional_sources: &[PathBuf],
) -> Result<Vec<OutputItem>, ExtractError> {
    // Check the whole plan before publishing even the first track.
    let sources: HashSet<&Path> = plan
        .iter()
        .map(|item| item.source_path.as_path())
        .chain(additional_sources.iter().map(PathBuf::as_path))
        .collect();
    let mut destinations = HashSet::new();
    for item in plan {
        let paths = if item.output_kind == OutputKind::AutoMode2 {
            vec![
                item.output_path.with_extension("iso"),
                item.output_path.with_extension("bin"),
            ]
        } else {
            vec![item.output_path.clone()]
        };
        for path in paths {
            if !destinations.insert(path.clone()) {
                return Err(ExtractError::OutputExists(path.display().to_string()));
            }
            if path.try_exists()? {
                for source in &sources {
                    if source.try_exists()? && same_file::is_same_file(source, &path)? {
                        return Err(ExtractError::SourceCollision(path.display().to_string()));
                    }
                }
                if !overwrite {
                    return Err(ExtractError::OutputExists(path.display().to_string()));
                }
            }
        }
    }

    plan.iter()
        .map(|item| extract_one(item, overwrite))
        .collect()
}

fn extract_one(item: &PlanItem, overwrite: bool) -> Result<OutputItem, ExtractError> {
    let dir = item.output_path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    let (kind, file) = if item.output_kind == OutputKind::AutoMode2 {
        extract_mode2_auto_single_pass(item, dir)?
    } else {
        let mut file = NamedTempFile::new_in(dir)?;
        let mut writer = BufWriter::new(file.as_file_mut());
        match item.output_kind {
            OutputKind::Wav => extract_audio_2352_to_wav(item, &mut writer)?,
            OutputKind::Iso => {
                let offset = match item.mode {
                    TrackMode::Mode1_2048 => 0,
                    TrackMode::Mode1_2352 => 16,
                    TrackMode::Mode2_2352 => 24,
                    _ => {
                        return Err(ExtractError::InvalidRange(
                            item.source_path.display().to_string(),
                        ))
                    }
                };
                extract_fixed_sector(item, &mut writer, offset, 2048)?;
            }
            OutputKind::Bin => {
                extract_fixed_sector(item, &mut writer, 0, item.mode.sector_size() as usize)?
            }
            OutputKind::AutoMode2 => unreachable!(),
        }
        writer.flush()?;
        drop(writer);
        (item.output_kind, file)
    };

    // Publish only the selected, fully written file. A failed conversion
    // leaves existing outputs and the unused Mode 2 extension alone.
    let path = if item.output_kind == OutputKind::AutoMode2 {
        item.output_path.with_extension(kind.extension())
    } else {
        item.output_path.clone()
    };
    if overwrite {
        file.persist(&path)
    } else {
        file.persist_noclobber(&path)
    }
    .map_err(|error| ExtractError::Io(error.error))?;
    Ok(OutputItem {
        track_number: item.track_number,
        kind,
        path,
    })
}

// ---------------------------------------------------------------------------
// Output-kind determination and Mode2 detection
// ---------------------------------------------------------------------------

fn determine_output_kind(
    track: &LayoutTrack,
    frames: u64,
    mode2_sample: Option<u64>,
    mode2_detect_during_extract: bool,
) -> Result<OutputKind, ExtractError> {
    match track.mode {
        TrackMode::Audio => Ok(OutputKind::Wav),
        TrackMode::Mode1_2048 | TrackMode::Mode1_2352 => Ok(OutputKind::Iso),
        TrackMode::Mode2_2336 => Ok(OutputKind::Bin),
        TrackMode::Mode2_2352 if mode2_detect_during_extract => Ok(OutputKind::AutoMode2),
        TrackMode::Mode2_2352 => {
            let count = mode2_sample.unwrap_or(frames).clamp(1, frames);
            let mut input = open_source(&track.source_path)?;
            input.seek(SeekFrom::Start(track.start_byte))?;
            let mut buffer = [0u8; MODE2_SECTOR_SIZE as usize];
            for i in 0..count {
                if count < frames && i > 0 {
                    // Multiply before division to include the final sector.
                    let offset = (i as u128 * (frames - 1) as u128 / (count - 1) as u128) as u64;
                    input.seek(SeekFrom::Start(
                        track.start_byte + offset * MODE2_SECTOR_SIZE,
                    ))?;
                }
                input.read_exact(&mut buffer)?;
                if !is_mode2_form1_sector(&buffer) {
                    return Ok(OutputKind::Bin);
                }
            }
            // A partial sample can disprove Form 1, but cannot prove it.
            // Verify unsampled sectors while extracting before committing ISO.
            Ok(if count == frames {
                OutputKind::Iso
            } else {
                OutputKind::AutoMode2
            })
        }
    }
}

fn is_mode2_form1_sector(buffer: &[u8]) -> bool {
    if buffer.len() < 24 {
        return false;
    }
    if buffer[0..12] != MODE2_SYNC {
        return false;
    }
    if buffer[15] != 0x02 {
        return false;
    }
    (buffer[18] & MODE2_FORM2_FLAG) == 0
}

fn write_padding(
    writer: &mut impl Write,
    frames: u64,
    bytes_per_frame: usize,
) -> Result<(), ExtractError> {
    let zeros = [0; 2352];
    for _ in 0..frames {
        writer.write_all(&zeros[..bytes_per_frame])?;
    }
    Ok(())
}

fn extract_audio_2352_to_wav(
    track: &PlanItem,
    writer: &mut impl Write,
) -> Result<(), ExtractError> {
    let data_len = track
        .frame_count
        .checked_mul(2352)
        .filter(|&len| len <= u64::from(u32::MAX - 36))
        .ok_or_else(|| ExtractError::OutputTooLarge(track.output_path.display().to_string()))?;
    write_wav_header(&mut *writer, data_len as u32)?;
    if track.file_type.is_audio() {
        write_padding(writer, track.padding_frames, 2352)?;
        return extract_audio_file_to_wav(track, writer);
    }
    extract_fixed_sector(track, writer, 0, 2352)
}

fn extract_fixed_sector(
    track: &PlanItem,
    writer: &mut impl Write,
    data_offset: usize,
    data_len: usize,
) -> Result<(), ExtractError> {
    let mut input = open_source(&track.source_path)?;
    input.seek(SeekFrom::Start(track.start_byte))?;
    write_padding(writer, track.padding_frames, data_len)?;
    let mut buffer = vec![0u8; track.mode.sector_size() as usize];
    for _ in track.start_frame..track.end_frame {
        input.read_exact(&mut buffer)?;
        if track.mode.is_audio() && track.file_type == FileType::Motorola {
            swap_endianness_16(&mut buffer);
        }
        writer.write_all(&buffer[data_offset..data_offset + data_len])?;
    }
    Ok(())
}

fn extract_mode2_auto_single_pass(
    item: &PlanItem,
    dir: &Path,
) -> Result<(OutputKind, NamedTempFile), ExtractError> {
    let mut input = open_source(&item.source_path)?;
    input.seek(SeekFrom::Start(item.start_byte))?;
    let mut iso_file = NamedTempFile::new_in(dir)?;
    let mut bin_file = NamedTempFile::new_in(dir)?;
    let mut iso = BufWriter::new(iso_file.as_file_mut());
    let mut bin = BufWriter::new(bin_file.as_file_mut());
    write_padding(&mut iso, item.padding_frames, 2048)?;
    write_padding(&mut bin, item.padding_frames, 2352)?;

    let mut buffer = [0u8; MODE2_SECTOR_SIZE as usize];
    let mut all_form1 = true;
    for _ in item.start_frame..item.end_frame {
        input.read_exact(&mut buffer)?;
        bin.write_all(&buffer)?;
        all_form1 = all_form1 && is_mode2_form1_sector(&buffer);
        if all_form1 {
            iso.write_all(&buffer[24..24 + 2048])?;
        }
    }
    if all_form1 {
        iso.flush()?;
        drop(iso);
        Ok((OutputKind::Iso, iso_file))
    } else {
        bin.flush()?;
        drop(bin);
        Ok((OutputKind::Bin, bin_file))
    }
}

// ---------------------------------------------------------------------------
// Low-level helpers
// ---------------------------------------------------------------------------

impl OutputKind {
    fn extension(self) -> &'static str {
        match self {
            Self::Iso => "iso",
            Self::Wav => "wav",
            Self::Bin => "bin",
            Self::AutoMode2 => "auto",
        }
    }
}

fn swap_endianness_16(buffer: &mut [u8]) {
    let (samples, remainder) = buffer.as_chunks_mut::<2>();
    debug_assert!(remainder.is_empty());
    for sample in samples {
        sample.swap(0, 1);
    }
}

fn open_source(path: &Path) -> Result<BufReader<File>, ExtractError> {
    File::open(path).map(BufReader::new).map_err(|err| {
        if err.kind() == ErrorKind::NotFound {
            ExtractError::MissingSource(path.display().to_string())
        } else {
            ExtractError::Io(err)
        }
    })
}

pub(crate) fn write_wav_header(
    mut writer: impl Write,
    data_len: u32,
) -> Result<(), std::io::Error> {
    let riff_chunk_size = 36u32.saturating_add(data_len);
    let byte_rate = 44100u32 * 2 * 2;
    let block_align = 4u16;

    writer.write_all(b"RIFF")?;
    writer.write_all(&riff_chunk_size.to_le_bytes())?;
    writer.write_all(b"WAVE")?;

    writer.write_all(b"fmt ")?;
    writer.write_all(&16u32.to_le_bytes())?;
    writer.write_all(&1u16.to_le_bytes())?;
    writer.write_all(&2u16.to_le_bytes())?;
    writer.write_all(&44100u32.to_le_bytes())?;
    writer.write_all(&byte_rate.to_le_bytes())?;
    writer.write_all(&block_align.to_le_bytes())?;
    writer.write_all(&16u16.to_le_bytes())?;

    writer.write_all(b"data")?;
    writer.write_all(&data_len.to_le_bytes())?;

    Ok(())
}

// ---------------------------------------------------------------------------
// Feature-gated stubs (when audio-decode is disabled)
// ---------------------------------------------------------------------------

#[cfg(not(feature = "audio-decode"))]
fn audio_total_frames(path: &Path, _file_type: &FileType) -> Result<u64, ExtractError> {
    Err(ExtractError::AudioDecodeUnavailable(
        path.display().to_string(),
    ))
}

#[cfg(not(feature = "audio-decode"))]
fn extract_audio_file_to_wav(
    track: &PlanItem,
    _writer: &mut impl Write,
) -> Result<(), ExtractError> {
    Err(ExtractError::AudioDecodeUnavailable(
        track.source_path.display().to_string(),
    ))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::FileType;
    use tempfile::tempdir;

    fn write_sectors(path: &Path, sector_size: usize, sectors: usize, fill: u8) {
        let mut file = File::create(path).expect("create test file");
        let buffer = vec![fill; sector_size];
        for _ in 0..sectors {
            file.write_all(&buffer).expect("write sector");
        }
    }

    #[test]
    fn failed_extraction_preserves_previous_output_and_cleans_up() {
        let dir = tempdir().unwrap();
        let source = dir.path().join("disc.bin");
        write_sectors(&source, 2352, 2, 0x10);
        let track = LayoutTrack {
            track_number: 1,
            mode: TrackMode::Mode2_2352,
            file_type: FileType::Binary,
            source_path: source.clone(),
            start_frame: 0,
            start_byte: 0,
            padding_frames: 0,
            end_frame: None,
        };
        let plan = plan_outputs(&[track], dir.path(), None, true).unwrap();
        let output = plan[0].output_path.with_extension("bin");
        fs::write(&output, b"previous output").unwrap();
        // The second sector disappears between planning and extraction.
        write_sectors(&source, 2352, 1, 0x10);
        assert!(extract_all(&plan, true).is_err());
        assert_eq!(fs::read(output).unwrap(), b"previous output");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn extract_mode1_2352_iso() {
        let dir = tempdir().expect("tempdir");
        let bin_path = dir.path().join("disc.bin");
        write_sectors(&bin_path, 2352, 2, 0x10);

        let track = PlanItem {
            track_number: 1,
            mode: TrackMode::Mode1_2352,
            file_type: FileType::Binary,
            source_path: bin_path,
            start_frame: 0,
            start_byte: 0,
            padding_frames: 0,
            end_frame: 2,
            frame_count: 2,
            output_kind: OutputKind::Iso,
            output_path: dir.path().join("out.iso"),
        };

        extract_all(std::slice::from_ref(&track), false).expect("extract");

        let out = fs::read(&track.output_path).expect("read output");
        assert_eq!(out.len(), 4096);
    }

    #[test]
    fn extract_audio_wav_header() {
        let dir = tempdir().expect("tempdir");
        let bin_path = dir.path().join("audio.bin");
        write_sectors(&bin_path, 2352, 1, 0x01);

        let track = PlanItem {
            track_number: 1,
            mode: TrackMode::Audio,
            file_type: FileType::Binary,
            source_path: bin_path,
            start_frame: 0,
            start_byte: 0,
            padding_frames: 0,
            end_frame: 1,
            frame_count: 1,
            output_kind: OutputKind::Wav,
            output_path: dir.path().join("out.wav"),
        };

        extract_all(std::slice::from_ref(&track), false).expect("extract");

        let out = fs::read(&track.output_path).expect("read output");
        assert_eq!(&out[0..4], b"RIFF");
        assert_eq!(&out[8..12], b"WAVE");
        assert_eq!(&out[36..40], b"data");
    }

    #[test]
    fn extract_motorola_wav_endianness_swap() {
        let dir = tempdir().expect("tempdir");
        let bin_path = dir.path().join("audio.bin");
        let mut file = File::create(&bin_path).expect("create file");
        let mut buffer = vec![0u8; 2352];
        for i in (0..buffer.len()).step_by(4) {
            buffer[i] = 0x00;
            buffer[i + 1] = 0x01;
            buffer[i + 2] = 0x02;
            buffer[i + 3] = 0x03;
        }
        file.write_all(&buffer).expect("write sector");

        let track = PlanItem {
            track_number: 1,
            mode: TrackMode::Audio,
            file_type: FileType::Motorola,
            source_path: bin_path,
            start_frame: 0,
            start_byte: 0,
            padding_frames: 0,
            end_frame: 1,
            frame_count: 1,
            output_kind: OutputKind::Wav,
            output_path: dir.path().join("out.wav"),
        };

        extract_all(std::slice::from_ref(&track), false).expect("extract");

        let out = fs::read(&track.output_path).expect("read output");
        assert_eq!(&out[44..48], &[0x01, 0x00, 0x03, 0x02]);
    }
}
