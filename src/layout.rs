use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::types::{Cue, FileType, TrackMode};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PregapPolicy {
    Exclude,
    Include,
}

#[derive(Debug, Clone)]
pub struct LayoutTrack {
    pub track_number: u8,
    pub mode: TrackMode,
    pub file_type: FileType,
    pub source_path: PathBuf,
    /// Source position, excluding any synthetic padding.
    pub start_frame: u64,
    pub start_byte: u64,
    pub padding_frames: u64,
    pub end_frame: Option<u64>,
}

#[derive(Debug, Error)]
pub enum LayoutError {
    #[error("Missing INDEX 01 for track {track}")]
    MissingIndex01 { track: u8 },
    #[error("INDEX 00 occurs after INDEX 01 for track {track}")]
    InvalidIndexOrder { track: u8 },
    #[error("Track {track} has non-monotonic index range")]
    NonMonotonicRange { track: u8 },
    #[error("No tracks found in FILE {path}")]
    EmptyFile { path: String },
}

pub fn resolve_layout(
    cue: &Cue,
    base_dir: &Path,
    pregap_policy: PregapPolicy,
) -> Result<Vec<LayoutTrack>, LayoutError> {
    let mut layout = Vec::new();

    for file in &cue.files {
        if file.tracks.is_empty() {
            return Err(LayoutError::EmptyFile {
                path: file.path.clone(),
            });
        }

        let resolved_path = resolve_path(base_dir, &file.path);

        // INDEX times address frames in this FILE. A change in sector size
        // takes effect at the next track's first stored index (00 or 01).
        let mut byte_offset = 0;
        let mut previous_frame = 0;
        let mut previous_size = file.tracks[0].mode.sector_size();
        for (idx, track) in file.tracks.iter().enumerate() {
            let msf = track.index_position(1).ok_or(LayoutError::MissingIndex01 {
                track: track.number,
            })?;
            let index01 = msf.to_frames();
            let index00 = track.index_position(0).map(|msf| msf.to_frames());
            if let Some(index00_frame) = index00 {
                if index00_frame >= index01 {
                    return Err(LayoutError::InvalidIndexOrder {
                        track: track.number,
                    });
                }
            }
            let first_stored = index00.unwrap_or(index01);
            let sector_size = track.mode.sector_size();
            byte_offset += (first_stored - previous_frame) * previous_size;
            previous_frame = first_stored;
            previous_size = sector_size;

            let (start_frame, padding_frames) = match pregap_policy {
                PregapPolicy::Exclude => (index01, 0),
                PregapPolicy::Include => (first_stored, track.pregap.map_or(0, |p| p.to_frames())),
            };
            let start_byte = byte_offset + (start_frame - first_stored) * sector_size;
            let end_frame = file
                .tracks
                .get(idx + 1)
                .and_then(|next| next.index_position(0).or_else(|| next.index_position(1)))
                .map(|msf| msf.to_frames());
            if let Some(end) = end_frame {
                if end <= index01 {
                    return Err(LayoutError::NonMonotonicRange {
                        track: track.number,
                    });
                }
            }
            layout.push(LayoutTrack {
                track_number: track.number,
                mode: track.mode,
                file_type: file.file_type.clone(),
                source_path: resolved_path.clone(),
                start_frame,
                start_byte,
                padding_frames,
                end_frame,
            });
        }
    }

    Ok(layout)
}

fn resolve_path(base_dir: &Path, path: &str) -> PathBuf {
    let candidate = PathBuf::from(path);
    if candidate.is_absolute() {
        candidate
    } else {
        base_dir.join(candidate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{
        Cue, CueFile, DiscMeta, FileType, Msf, Track, TrackIndex, TrackMeta, TrackMode,
    };

    #[test]
    fn resolve_layout_basic() {
        let track1 = Track {
            number: 1,
            mode: TrackMode::Mode1_2352,
            indices: vec![TrackIndex {
                number: 1,
                position: Msf {
                    minute: 0,
                    second: 0,
                    frame: 0,
                },
            }],
            pregap: None,
            postgap: None,
            meta: TrackMeta::default(),
        };
        let track2 = Track {
            number: 2,
            mode: TrackMode::Audio,
            indices: vec![TrackIndex {
                number: 1,
                position: Msf {
                    minute: 0,
                    second: 2,
                    frame: 0,
                },
            }],
            pregap: None,
            postgap: None,
            meta: TrackMeta::default(),
        };
        let cue = Cue {
            files: vec![CueFile {
                path: "disc.bin".to_string(),
                file_type: FileType::Binary,
                tracks: vec![track1, track2],
            }],
            meta: DiscMeta::default(),
        };

        let layout = resolve_layout(&cue, Path::new("."), PregapPolicy::Exclude).expect("layout");
        assert_eq!(layout.len(), 2);
        assert_eq!(layout[0].start_frame, 0);
        assert_eq!(layout[0].end_frame, Some(150));
        assert_eq!(layout[1].start_frame, 150);
        assert_eq!(layout[1].end_frame, None);
    }

    #[test]
    fn resolve_layout_uses_index00_boundary() {
        let track1 = Track {
            number: 1,
            mode: TrackMode::Mode1_2352,
            indices: vec![TrackIndex {
                number: 1,
                position: Msf {
                    minute: 0,
                    second: 0,
                    frame: 0,
                },
            }],
            pregap: None,
            postgap: None,
            meta: TrackMeta::default(),
        };
        let track2 = Track {
            number: 2,
            mode: TrackMode::Audio,
            indices: vec![
                TrackIndex {
                    number: 0,
                    position: Msf {
                        minute: 0,
                        second: 1,
                        frame: 0,
                    },
                },
                TrackIndex {
                    number: 1,
                    position: Msf {
                        minute: 0,
                        second: 2,
                        frame: 0,
                    },
                },
            ],
            pregap: None,
            postgap: None,
            meta: TrackMeta::default(),
        };
        let cue = Cue {
            files: vec![CueFile {
                path: "disc.bin".to_string(),
                file_type: FileType::Binary,
                tracks: vec![track1, track2],
            }],
            meta: DiscMeta::default(),
        };

        let layout = resolve_layout(&cue, Path::new("."), PregapPolicy::Exclude).expect("layout");
        assert_eq!(layout[0].start_frame, 0);
        assert_eq!(layout[0].end_frame, Some(75));
        assert_eq!(layout[1].start_frame, 150);
        assert_eq!(layout[1].end_frame, None);
    }

    #[test]
    fn resolve_layout_includes_pregap_when_enabled() {
        let track1 = Track {
            number: 1,
            mode: TrackMode::Audio,
            indices: vec![TrackIndex {
                number: 1,
                position: Msf {
                    minute: 0,
                    second: 20,
                    frame: 0,
                },
            }],
            pregap: Some(Msf {
                minute: 0,
                second: 10,
                frame: 0,
            }),
            postgap: None,
            meta: TrackMeta::default(),
        };
        let track2 = Track {
            number: 2,
            mode: TrackMode::Audio,
            indices: vec![TrackIndex {
                number: 1,
                position: Msf {
                    minute: 0,
                    second: 30,
                    frame: 0,
                },
            }],
            pregap: None,
            postgap: None,
            meta: TrackMeta::default(),
        };
        let cue = Cue {
            files: vec![CueFile {
                path: "disc.bin".to_string(),
                file_type: FileType::Binary,
                tracks: vec![track1, track2],
            }],
            meta: DiscMeta::default(),
        };

        let layout = resolve_layout(&cue, Path::new("."), PregapPolicy::Include).expect("layout");
        assert_eq!(layout.len(), 2);
        assert_eq!(layout[0].start_frame, 1500);
        assert_eq!(layout[0].padding_frames, 750);
        assert_eq!(layout[0].end_frame, Some(2250));
        assert_eq!(layout[1].start_frame, 2250);
        assert_eq!(layout[1].end_frame, None);
    }

    #[test]
    fn resolve_layout_excludes_pregap_by_default() {
        let track1 = Track {
            number: 1,
            mode: TrackMode::Audio,
            indices: vec![TrackIndex {
                number: 1,
                position: Msf {
                    minute: 0,
                    second: 5,
                    frame: 0,
                },
            }],
            pregap: Some(Msf {
                minute: 0,
                second: 2,
                frame: 0,
            }),
            postgap: None,
            meta: TrackMeta::default(),
        };
        let cue = Cue {
            files: vec![CueFile {
                path: "disc.bin".to_string(),
                file_type: FileType::Binary,
                tracks: vec![track1],
            }],
            meta: DiscMeta::default(),
        };

        let layout = resolve_layout(&cue, Path::new("."), PregapPolicy::Exclude).expect("layout");
        assert_eq!(layout.len(), 1);
        assert_eq!(layout[0].start_frame, 375);
        assert_eq!(layout[0].end_frame, None);
    }

    #[test]
    fn resolve_layout_handles_multi_file_audio() {
        let track1 = Track {
            number: 1,
            mode: TrackMode::Audio,
            indices: vec![TrackIndex {
                number: 1,
                position: Msf {
                    minute: 0,
                    second: 0,
                    frame: 0,
                },
            }],
            pregap: None,
            postgap: None,
            meta: TrackMeta::default(),
        };
        let track2 = Track {
            number: 2,
            mode: TrackMode::Audio,
            indices: vec![TrackIndex {
                number: 1,
                position: Msf {
                    minute: 0,
                    second: 0,
                    frame: 0,
                },
            }],
            pregap: None,
            postgap: None,
            meta: TrackMeta::default(),
        };
        let cue = Cue {
            files: vec![
                CueFile {
                    path: "disc1.bin".to_string(),
                    file_type: FileType::Binary,
                    tracks: vec![track1],
                },
                CueFile {
                    path: "disc2.bin".to_string(),
                    file_type: FileType::Binary,
                    tracks: vec![track2],
                },
            ],
            meta: DiscMeta::default(),
        };

        let base = Path::new("base");
        let layout = resolve_layout(&cue, base, PregapPolicy::Exclude).expect("layout");
        assert_eq!(layout.len(), 2);
        assert!(layout[0].source_path.ends_with("disc1.bin"));
        assert!(layout[1].source_path.ends_with("disc2.bin"));
    }
}
