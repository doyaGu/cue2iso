use std::fmt;
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Msf {
    pub minute: u8,
    pub second: u8,
    pub frame: u8,
}

impl Msf {
    pub const FRAMES_PER_SECOND: u64 = 75;

    pub fn to_frames(self) -> u64 {
        (self.minute as u64 * 60 + self.second as u64) * Self::FRAMES_PER_SECOND + self.frame as u64
    }

    pub fn from_frames(frames: u64) -> Option<Self> {
        let total_seconds = frames / Self::FRAMES_PER_SECOND;
        let frame = (frames % Self::FRAMES_PER_SECOND) as u8;
        let minute = total_seconds / 60;
        let second = (total_seconds % 60) as u8;
        if minute > u8::MAX as u64 {
            return None;
        }
        Some(Self {
            minute: minute as u8,
            second,
            frame,
        })
    }
}

impl fmt::Display for Msf {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:02}:{:02}:{:02}", self.minute, self.second, self.frame)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MsfParseError(pub String);

impl fmt::Display for MsfParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid MSF: {}", self.0)
    }
}

impl std::error::Error for MsfParseError {}

impl FromStr for Msf {
    type Err = MsfParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let parts: Vec<&str> = s.split(':').collect();
        if parts.len() != 3 {
            return Err(MsfParseError(s.to_string()));
        }
        let minute: u8 = parts[0].parse().map_err(|_| MsfParseError(s.to_string()))?;
        let second: u8 = parts[1].parse().map_err(|_| MsfParseError(s.to_string()))?;
        let frame: u8 = parts[2].parse().map_err(|_| MsfParseError(s.to_string()))?;
        if second >= 60 || frame >= 75 {
            return Err(MsfParseError(s.to_string()));
        }
        Ok(Msf {
            minute,
            second,
            frame,
        })
    }
}

#[derive(Debug, Clone, Default)]
pub struct DiscMeta {
    pub title: Option<String>,
    pub performer: Option<String>,
    pub songwriter: Option<String>,
    pub catalog: Option<String>,
    pub rem: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default)]
pub struct TrackMeta {
    pub title: Option<String>,
    pub performer: Option<String>,
    pub songwriter: Option<String>,
    pub isrc: Option<String>,
    pub flags: Vec<String>,
    pub rem: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileType {
    Wave,
    Mp3,
    Aiff,
    Binary,
    Motorola,
    Other(String),
}

impl FileType {
    pub fn parse(token: &str) -> Self {
        match token.to_uppercase().as_str() {
            "WAVE" => Self::Wave,
            "MP3" => Self::Mp3,
            "AIFF" => Self::Aiff,
            "BINARY" => Self::Binary,
            "MOTOROLA" => Self::Motorola,
            other => Self::Other(other.to_string()),
        }
    }

    pub fn is_binary(&self) -> bool {
        matches!(self, Self::Binary | Self::Motorola)
    }

    pub fn is_audio(&self) -> bool {
        matches!(self, Self::Wave | Self::Aiff | Self::Mp3)
    }
}

impl fmt::Display for FileType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Wave => write!(f, "WAVE"),
            Self::Mp3 => write!(f, "MP3"),
            Self::Aiff => write!(f, "AIFF"),
            Self::Binary => write!(f, "BINARY"),
            Self::Motorola => write!(f, "MOTOROLA"),
            Self::Other(v) => write!(f, "{v}"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackMode {
    Audio,
    Mode1_2048,
    Mode1_2352,
    Mode2_2352,
    Mode2_2336,
}

impl TrackMode {
    pub fn is_audio(self) -> bool {
        matches!(self, Self::Audio)
    }

    /// Sector size in bytes for this track mode.
    pub fn sector_size(self) -> u64 {
        match self {
            Self::Mode1_2048 => 2048,
            Self::Mode2_2336 => 2336,
            _ => 2352,
        }
    }
}

impl fmt::Display for TrackMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            TrackMode::Audio => "audio",
            TrackMode::Mode1_2048 => "mode1_2048",
            TrackMode::Mode1_2352 => "mode1_2352",
            TrackMode::Mode2_2352 => "mode2_2352",
            TrackMode::Mode2_2336 => "mode2_2336",
        };
        write!(f, "{text}")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackIndex {
    pub number: u8,
    pub position: Msf,
}

#[derive(Debug, Clone)]
pub struct Track {
    pub number: u8,
    pub mode: TrackMode,
    pub indices: Vec<TrackIndex>,
    pub pregap: Option<Msf>,
    pub postgap: Option<Msf>,
    pub meta: TrackMeta,
}

impl Track {
    pub fn index_position(&self, number: u8) -> Option<Msf> {
        self.indices
            .iter()
            .find(|idx| idx.number == number)
            .map(|idx| idx.position)
    }
}

#[derive(Debug, Clone)]
pub struct CueFile {
    pub path: String,
    pub file_type: FileType,
    pub tracks: Vec<Track>,
}

#[derive(Debug, Clone)]
pub struct Cue {
    pub files: Vec<CueFile>,
    pub meta: DiscMeta,
}
