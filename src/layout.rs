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
    pub start_frame: u64,
    pub end_frame: Option<u64>,
}

#[derive(Debug, Error)]
pub enum LayoutError {
    #[error("Missing INDEX 01 for track {track}")]
    MissingIndex01 { track: u8 },
    #[error("INDEX 00 occurs after INDEX 01 for track {track}")]
    InvalidIndexOrder { track: u8 },
    #[error("PREGAP exceeds INDEX 01 for track {track}")]
    InvalidPregap { track: u8 },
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

        let mut start_frames = Vec::new();
        let mut index00_frames = Vec::new();
        for track in &file.tracks {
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
            let start_frame = match pregap_policy {
                PregapPolicy::Exclude => index01,
                PregapPolicy::Include => {
                    if let Some(index00_frame) = index00 {
                        index00_frame
                    } else if let Some(pregap) = track.pregap {
                        let pregap_frames = pregap.to_frames();
                        if pregap_frames > index01 {
                            return Err(LayoutError::InvalidPregap {
                                track: track.number,
                            });
                        }
                        index01 - pregap_frames
                    } else {
                        index01
                    }
                }
            };
            start_frames.push(start_frame);
            index00_frames.push(index00);
        }

        for (idx, track) in file.tracks.iter().enumerate() {
            let start_frame = start_frames[idx];
            let end_frame = if idx + 1 < start_frames.len() {
                match pregap_policy {
                    PregapPolicy::Exclude => match index00_frames.get(idx + 1).and_then(|v| *v) {
                        Some(index00) => Some(index00),
                        None => start_frames.get(idx + 1).copied(),
                    },
                    PregapPolicy::Include => start_frames.get(idx + 1).copied(),
                }
            } else {
                None
            };
            if let Some(end) = end_frame {
                if end <= start_frame {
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
        assert_eq!(layout[0].start_frame, 750);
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
