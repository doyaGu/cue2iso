use std::collections::HashSet;
use std::fmt;
use std::fs::{self, File};
use std::io::ErrorKind;
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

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
    pub end_frame: u64,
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

// ---------------------------------------------------------------------------
// TrackSource – unifies LayoutTrack / PlanItem for shared frame logic
// ---------------------------------------------------------------------------

/// Common interface over track-source structs, eliminating duplication
/// in frame-range and total-frame calculations.
pub(crate) trait TrackSource {
    fn track_number(&self) -> u8;
    fn mode(&self) -> TrackMode;
    fn file_type(&self) -> &FileType;
    fn source_path(&self) -> &Path;
    fn start_frame(&self) -> u64;
    /// Known end frame, or `None` to infer from file size.
    fn end_frame_hint(&self) -> Option<u64>;
}

impl TrackSource for LayoutTrack {
    fn track_number(&self) -> u8 {
        self.track_number
    }
    fn mode(&self) -> TrackMode {
        self.mode
    }
    fn file_type(&self) -> &FileType {
        &self.file_type
    }
    fn source_path(&self) -> &Path {
        &self.source_path
    }
    fn start_frame(&self) -> u64 {
        self.start_frame
    }
    fn end_frame_hint(&self) -> Option<u64> {
        self.end_frame
    }
}

impl TrackSource for PlanItem {
    fn track_number(&self) -> u8 {
        self.track_number
    }
    fn mode(&self) -> TrackMode {
        self.mode
    }
    fn file_type(&self) -> &FileType {
        &self.file_type
    }
    fn source_path(&self) -> &Path {
        &self.source_path
    }
    fn start_frame(&self) -> u64 {
        self.start_frame
    }
    fn end_frame_hint(&self) -> Option<u64> {
        Some(self.end_frame)
    }
}

// ---------------------------------------------------------------------------
// Unified frame helpers (replaces 4 near-duplicate functions)
// ---------------------------------------------------------------------------

fn resolve_total_frames(track: &impl TrackSource, sector_size: u64) -> Result<u64, ExtractError> {
    if track.mode().is_audio() && track.file_type().is_audio() {
        return audio_total_frames(track.source_path(), track.file_type());
    }
    if !track.file_type().is_binary() {
        return Err(ExtractError::UnsupportedSourceType {
            track: track.track_number(),
            file_type: track.file_type().clone(),
        });
    }
    total_frames(track.source_path(), sector_size)
}

fn compute_frame_range(
    track: &impl TrackSource,
    sector_size: u64,
) -> Result<(u64, u64, u64), ExtractError> {
    let total = resolve_total_frames(track, sector_size)?;
    let start = track.start_frame();
    let end = track.end_frame_hint().unwrap_or(total);

    if start >= end || end > total {
        return Err(ExtractError::InvalidRange(
            track.source_path().display().to_string(),
        ));
    }

    Ok((start, end, total))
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
        let output_kind = determine_output_kind(track, mode2_sample, mode2_detect_during_extract)?;
        let extension = output_kind.extension();
        let file_name = format!(
            "track{:02}_{}.{}",
            track.track_number, track.mode, extension
        );
        let output_path = out_dir.join(file_name);

        let sector_size = track.mode.sector_size();
        let (start, end, _total) = compute_frame_range(track, sector_size)?;
        let frame_count = end - start;

        plan.push(PlanItem {
            track_number: track.track_number,
            mode: track.mode,
            file_type: track.file_type.clone(),
            source_path: track.source_path.clone(),
            start_frame: start,
            end_frame: end,
            frame_count,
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

    let mut outputs = Vec::new();

    for item in plan {
        if let Some(parent) = item.output_path.parent() {
            fs::create_dir_all(parent)?;
        }

        let output_item = match item.output_kind {
            OutputKind::Wav => {
                extract_audio_2352_to_wav(item, &item.output_path)?;
                OutputItem {
                    track_number: item.track_number,
                    kind: OutputKind::Wav,
                    path: item.output_path.clone(),
                }
            }
            OutputKind::Iso => {
                match item.mode {
                    TrackMode::Mode1_2048 => extract_mode1_2048(item, &item.output_path)?,
                    TrackMode::Mode1_2352 => extract_mode1_2352_to_iso(item, &item.output_path)?,
                    TrackMode::Mode2_2352 => extract_mode2_form1_to_iso(item, &item.output_path)?,
                    TrackMode::Mode2_2336 => extract_raw_bin(item, &item.output_path)?,
                    TrackMode::Audio => extract_audio_2352_to_wav(item, &item.output_path)?,
                }
                OutputItem {
                    track_number: item.track_number,
                    kind: OutputKind::Iso,
                    path: item.output_path.clone(),
                }
            }
            OutputKind::Bin => {
                extract_raw_bin(item, &item.output_path)?;
                OutputItem {
                    track_number: item.track_number,
                    kind: OutputKind::Bin,
                    path: item.output_path.clone(),
                }
            }
            OutputKind::AutoMode2 => extract_mode2_auto_single_pass(item, overwrite)?,
        };

        outputs.push(output_item);
    }

    Ok(outputs)
}

// ---------------------------------------------------------------------------
// Output-kind determination and Mode2 detection
// ---------------------------------------------------------------------------

fn determine_output_kind(
    track: &impl TrackSource,
    mode2_sample: Option<u64>,
    mode2_detect_during_extract: bool,
) -> Result<OutputKind, ExtractError> {
    if !track.file_type().is_binary() && !track.mode().is_audio() {
        return Err(ExtractError::UnsupportedSourceType {
            track: track.track_number(),
            file_type: track.file_type().clone(),
        });
    }
    let kind = match track.mode() {
        TrackMode::Audio => OutputKind::Wav,
        TrackMode::Mode1_2048 | TrackMode::Mode1_2352 => OutputKind::Iso,
        TrackMode::Mode2_2336 => OutputKind::Bin,
        TrackMode::Mode2_2352 => {
            if mode2_detect_during_extract {
                OutputKind::AutoMode2
            } else if detect_mode2_form1(track, mode2_sample)? {
                OutputKind::Iso
            } else {
                OutputKind::Bin
            }
        }
    };
    Ok(kind)
}

fn detect_mode2_form1(track: &impl TrackSource, sample: Option<u64>) -> Result<bool, ExtractError> {
    let (start, end, _total) = compute_frame_range(track, MODE2_SECTOR_SIZE)?;
    let frames = end - start;

    let mut input = open_source(track.source_path())?;
    let mut buffer = vec![0u8; MODE2_SECTOR_SIZE as usize];

    if let Some(sample_count) = sample {
        for frame in sample_frames(start, frames, sample_count) {
            input.seek(SeekFrom::Start(frame * MODE2_SECTOR_SIZE))?;
            input.read_exact(&mut buffer)?;
            if !is_mode2_form1_sector(&buffer) {
                return Ok(false);
            }
        }
        return Ok(true);
    }

    input.seek(SeekFrom::Start(start * MODE2_SECTOR_SIZE))?;
    for _ in 0..frames {
        input.read_exact(&mut buffer)?;
        if !is_mode2_form1_sector(&buffer) {
            return Ok(false);
        }
    }

    Ok(true)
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

fn sample_frames(start: u64, frames: u64, sample_count: u64) -> Vec<u64> {
    let mut count = sample_count.max(1);
    if frames == 0 {
        return Vec::new();
    }
    count = count.min(frames);
    if count == 1 {
        return vec![start];
    }

    let last = start + frames - 1;
    let step = (frames - 1) / (count - 1);
    (0..count).map(|i| (start + i * step).min(last)).collect()
}

// ---------------------------------------------------------------------------
// Sector extraction helpers
// ---------------------------------------------------------------------------

fn extract_mode1_2048(track: &PlanItem, out_path: &Path) -> Result<(), ExtractError> {
    extract_fixed_sector(track, out_path, 2048, 0, 2048)
}

fn extract_mode1_2352_to_iso(track: &PlanItem, out_path: &Path) -> Result<(), ExtractError> {
    extract_fixed_sector(track, out_path, 2352, 16, 2048)
}

fn extract_mode2_form1_to_iso(track: &PlanItem, out_path: &Path) -> Result<(), ExtractError> {
    extract_fixed_sector(track, out_path, 2352, 24, 2048)
}

fn extract_audio_2352_to_wav(track: &PlanItem, out_path: &Path) -> Result<(), ExtractError> {
    if track.file_type.is_audio() {
        return extract_audio_file_to_wav(track, out_path);
    }

    let sector_size = 2352u64;
    let (start, end, _total) = compute_frame_range(track, sector_size)?;
    let frames = end - start;
    let data_len = frames * sector_size;

    if data_len > u32::MAX as u64 {
        return Err(ExtractError::OutputTooLarge(out_path.display().to_string()));
    }

    let mut input = open_source(&track.source_path)?;
    input.seek(SeekFrom::Start(start * sector_size))?;

    let output = File::create(out_path)?;
    let mut writer = BufWriter::new(output);
    write_wav_header(&mut writer, data_len as u32)?;

    let mut buffer = vec![0u8; sector_size as usize];
    for _ in 0..frames {
        input.read_exact(&mut buffer)?;
        if track.file_type == FileType::Motorola {
            swap_endianness_16(&mut buffer);
        }
        writer.write_all(&buffer)?;
    }
    writer.flush()?;

    Ok(())
}

fn extract_raw_bin(track: &PlanItem, out_path: &Path) -> Result<(), ExtractError> {
    let sector_size = track.mode.sector_size() as usize;
    extract_fixed_sector(track, out_path, sector_size, 0, sector_size)
}

fn extract_fixed_sector(
    track: &PlanItem,
    out_path: &Path,
    sector_size: usize,
    data_offset: usize,
    data_len: usize,
) -> Result<(), ExtractError> {
    let sector_size_u64 = sector_size as u64;
    let (start, end, _total) = compute_frame_range(track, sector_size_u64)?;
    let frames = end - start;

    let mut input = open_source(&track.source_path)?;
    input.seek(SeekFrom::Start(start * sector_size_u64))?;

    let output = File::create(out_path)?;
    let mut writer = BufWriter::new(output);

    let mut buffer = vec![0u8; sector_size];
    for _ in 0..frames {
        input.read_exact(&mut buffer)?;
        writer.write_all(&buffer[data_offset..data_offset + data_len])?;
    }
    writer.flush()?;

    Ok(())
}

// ---------------------------------------------------------------------------
// Mode2 auto (single-pass detect + extract)
// ---------------------------------------------------------------------------

fn auto_output_paths(item: &PlanItem) -> Result<(PathBuf, PathBuf), ExtractError> {
    let out_dir = item
        .output_path
        .parent()
        .ok_or_else(|| ExtractError::InvalidRange(item.output_path.display().to_string()))?;
    let iso_name = format!("track{:02}_{}.iso", item.track_number, item.mode);
    let bin_name = format!("track{:02}_{}.bin", item.track_number, item.mode);
    Ok((out_dir.join(iso_name), out_dir.join(bin_name)))
}

fn extract_mode2_auto_single_pass(
    item: &PlanItem,
    overwrite: bool,
) -> Result<OutputItem, ExtractError> {
    let (start, end, _total) = compute_frame_range(item, MODE2_SECTOR_SIZE)?;
    let frames = end - start;

    let (iso_path, bin_path) = auto_output_paths(item)?;
    let iso_tmp = iso_path.with_extension("iso.tmp");
    let bin_tmp = bin_path.with_extension("bin.tmp");

    if overwrite {
        let _ = fs::remove_file(&iso_path);
        let _ = fs::remove_file(&bin_path);
    }

    let mut input = open_source(&item.source_path)?;
    input.seek(SeekFrom::Start(start * MODE2_SECTOR_SIZE))?;

    let mut iso_writer = BufWriter::new(File::create(&iso_tmp)?);
    let mut bin_writer = BufWriter::new(File::create(&bin_tmp)?);

    let mut buffer = vec![0u8; MODE2_SECTOR_SIZE as usize];
    let mut all_form1 = true;
    for _ in 0..frames {
        input.read_exact(&mut buffer)?;
        if all_form1 && !is_mode2_form1_sector(&buffer) {
            all_form1 = false;
        }
        bin_writer.write_all(&buffer)?;
        if all_form1 {
            iso_writer.write_all(&buffer[24..24 + 2048])?;
        }
    }

    iso_writer.flush()?;
    bin_writer.flush()?;

    if all_form1 {
        let _ = fs::remove_file(&bin_tmp);
        fs::rename(&iso_tmp, &iso_path)?;
        Ok(OutputItem {
            track_number: item.track_number,
            kind: OutputKind::Iso,
            path: iso_path,
        })
    } else {
        let _ = fs::remove_file(&iso_tmp);
        fs::rename(&bin_tmp, &bin_path)?;
        Ok(OutputItem {
            track_number: item.track_number,
            kind: OutputKind::Bin,
            path: bin_path,
        })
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
    for chunk in buffer.chunks_exact_mut(2) {
        chunk.swap(0, 1);
    }
}

fn total_frames(path: &Path, sector_size: u64) -> Result<u64, ExtractError> {
    let metadata = fs::metadata(path).map_err(|err| {
        if err.kind() == ErrorKind::NotFound {
            ExtractError::MissingSource(path.display().to_string())
        } else {
            ExtractError::Io(err)
        }
    })?;
    let len = metadata.len();
    if len % sector_size != 0 {
        return Err(ExtractError::InvalidRange(path.display().to_string()));
    }
    Ok(len / sector_size)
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
fn extract_audio_file_to_wav(track: &PlanItem, _out_path: &Path) -> Result<(), ExtractError> {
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
            end_frame: 2,
            frame_count: 2,
            output_kind: OutputKind::Iso,
            output_path: dir.path().join("out.iso"),
        };

        extract_mode1_2352_to_iso(&track, &track.output_path).expect("extract");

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
            end_frame: 1,
            frame_count: 1,
            output_kind: OutputKind::Wav,
            output_path: dir.path().join("out.wav"),
        };

        extract_audio_2352_to_wav(&track, &track.output_path).expect("extract");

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
            end_frame: 1,
            frame_count: 1,
            output_kind: OutputKind::Wav,
            output_path: dir.path().join("out.wav"),
        };

        extract_audio_2352_to_wav(&track, &track.output_path).expect("extract");

        let out = fs::read(&track.output_path).expect("read output");
        assert_eq!(&out[44..48], &[0x01, 0x00, 0x03, 0x02]);
    }
}
