use crate::types::{
    Cue, CueFile, DiscMeta, FileType, Msf, Track, TrackIndex, TrackMeta, TrackMode,
};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum CueError {
    #[error("line {line}: {message}")]
    Parse { line: usize, message: String },
}

fn parse_error(line: usize, message: impl Into<String>) -> CueError {
    CueError::Parse {
        line,
        message: message.into(),
    }
}

fn tokenize(line: &str, line_number: usize) -> Result<Vec<String>, CueError> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;

    let chars = line.chars();
    for ch in chars {
        match ch {
            '"' => {
                if in_quotes {
                    tokens.push(current.clone());
                    current.clear();
                    in_quotes = false;
                } else {
                    if !current.trim().is_empty() {
                        tokens.push(current.clone());
                        current.clear();
                    }
                    in_quotes = true;
                }
            }
            ';' if !in_quotes => {
                break;
            }
            c if c.is_whitespace() && !in_quotes => {
                if !current.is_empty() {
                    tokens.push(current.clone());
                    current.clear();
                }
            }
            _ => current.push(ch),
        }
    }

    if in_quotes {
        return Err(parse_error(line_number, "Unclosed quote"));
    }

    if !current.is_empty() {
        tokens.push(current);
    }

    Ok(tokens)
}

fn parse_msf(token: &str, line: usize) -> Result<Msf, CueError> {
    let parts: Vec<&str> = token.split(':').collect();
    if parts.len() != 3 {
        return Err(parse_error(line, format!("Invalid MSF: {token}")));
    }
    let minute: u8 = parts[0]
        .parse()
        .map_err(|_| parse_error(line, format!("Invalid minute in MSF: {token}")))?;
    let second: u8 = parts[1]
        .parse()
        .map_err(|_| parse_error(line, format!("Invalid second in MSF: {token}")))?;
    let frame: u8 = parts[2]
        .parse()
        .map_err(|_| parse_error(line, format!("Invalid frame in MSF: {token}")))?;

    if second >= 60 || frame >= 75 {
        return Err(parse_error(line, format!("Out of range MSF: {token}")));
    }

    Ok(Msf {
        minute,
        second,
        frame,
    })
}

fn parse_track_mode(token: &str, line: usize) -> Result<TrackMode, CueError> {
    let mode = match token.to_uppercase().as_str() {
        "AUDIO" => TrackMode::Audio,
        "MODE1/2048" => TrackMode::Mode1_2048,
        "MODE1/2352" => TrackMode::Mode1_2352,
        "MODE2/2352" => TrackMode::Mode2_2352,
        "MODE2/2336" => TrackMode::Mode2_2336,
        other => {
            return Err(parse_error(
                line,
                format!("Unsupported track mode: {other}"),
            ))
        }
    };
    Ok(mode)
}

fn apply_disc_meta(meta: &mut DiscMeta, key: &str, value: String) {
    match key {
        "TITLE" => meta.title = Some(value),
        "PERFORMER" => meta.performer = Some(value),
        "SONGWRITER" => meta.songwriter = Some(value),
        "CATALOG" => meta.catalog = Some(value),
        _ => meta.rem.push((key.to_string(), value)),
    }
}

fn apply_track_meta(meta: &mut TrackMeta, key: &str, value: String) {
    match key {
        "TITLE" => meta.title = Some(value),
        "PERFORMER" => meta.performer = Some(value),
        "SONGWRITER" => meta.songwriter = Some(value),
        "ISRC" => meta.isrc = Some(value),
        _ => meta.rem.push((key.to_string(), value)),
    }
}

pub fn parse_cue(input: &str) -> Result<Cue, CueError> {
    let mut cue = Cue {
        files: Vec::new(),
        meta: DiscMeta::default(),
    };
    let mut current_file: Option<usize> = None;
    let mut current_track: Option<(usize, usize)> = None;

    for (idx, raw_line) in input.lines().enumerate() {
        let line_number = idx + 1;
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with(';') {
            continue;
        }

        let tokens = tokenize(line, line_number)?;
        if tokens.is_empty() {
            continue;
        }
        let cmd = tokens[0].to_uppercase();

        match cmd.as_str() {
            "FILE" => {
                if tokens.len() < 3 {
                    return Err(parse_error(line_number, "FILE requires path and type"));
                }
                let file_type = FileType::parse(tokens.last().unwrap());
                let path = tokens[1..tokens.len() - 1].join(" ");
                let file = CueFile {
                    path,
                    file_type,
                    tracks: Vec::new(),
                };
                cue.files.push(file);
                current_file = Some(cue.files.len() - 1);
                current_track = None;
            }
            "TRACK" => {
                let file_idx =
                    current_file.ok_or_else(|| parse_error(line_number, "TRACK without FILE"))?;
                if tokens.len() < 3 {
                    return Err(parse_error(line_number, "TRACK requires number and mode"));
                }
                let number: u8 = tokens[1]
                    .parse()
                    .map_err(|_| parse_error(line_number, "Invalid track number"))?;
                let mode = parse_track_mode(tokens[2].as_str(), line_number)?;
                let track = Track {
                    number,
                    mode,
                    indices: Vec::new(),
                    pregap: None,
                    postgap: None,
                    meta: TrackMeta::default(),
                };
                cue.files[file_idx].tracks.push(track);
                current_track = Some((file_idx, cue.files[file_idx].tracks.len() - 1));
            }
            "INDEX" => {
                let (file_idx, track_idx) =
                    current_track.ok_or_else(|| parse_error(line_number, "INDEX without TRACK"))?;
                if tokens.len() < 3 {
                    return Err(parse_error(line_number, "INDEX requires number and MSF"));
                }
                let number: u8 = tokens[1]
                    .parse()
                    .map_err(|_| parse_error(line_number, "Invalid index number"))?;
                let position = parse_msf(tokens[2].as_str(), line_number)?;

                let track = &mut cue.files[file_idx].tracks[track_idx];
                if track.indices.iter().any(|idx| idx.number == number) {
                    return Err(parse_error(line_number, "Duplicate INDEX"));
                }
                track.indices.push(TrackIndex { number, position });
            }
            "PREGAP" => {
                let (file_idx, track_idx) = current_track
                    .ok_or_else(|| parse_error(line_number, "PREGAP without TRACK"))?;
                if tokens.len() < 2 {
                    return Err(parse_error(line_number, "PREGAP requires MSF"));
                }
                let msf = parse_msf(tokens[1].as_str(), line_number)?;
                cue.files[file_idx].tracks[track_idx].pregap = Some(msf);
            }
            "POSTGAP" => {
                let (file_idx, track_idx) = current_track
                    .ok_or_else(|| parse_error(line_number, "POSTGAP without TRACK"))?;
                if tokens.len() < 2 {
                    return Err(parse_error(line_number, "POSTGAP requires MSF"));
                }
                let msf = parse_msf(tokens[1].as_str(), line_number)?;
                cue.files[file_idx].tracks[track_idx].postgap = Some(msf);
            }
            "TITLE" | "PERFORMER" | "SONGWRITER" | "ISRC" | "CATALOG" => {
                if tokens.len() < 2 {
                    return Err(parse_error(line_number, format!("{cmd} requires a value")));
                }
                let value = tokens[1..].join(" ");
                if let Some((file_idx, track_idx)) = current_track {
                    apply_track_meta(&mut cue.files[file_idx].tracks[track_idx].meta, &cmd, value);
                } else {
                    apply_disc_meta(&mut cue.meta, &cmd, value);
                }
            }
            "FLAGS" => {
                let (file_idx, track_idx) =
                    current_track.ok_or_else(|| parse_error(line_number, "FLAGS without TRACK"))?;
                if tokens.len() < 2 {
                    return Err(parse_error(line_number, "FLAGS requires values"));
                }
                let track = &mut cue.files[file_idx].tracks[track_idx];
                track.meta.flags.extend(tokens[1..].iter().cloned());
            }
            "REM" => {
                if tokens.len() < 2 {
                    continue;
                }
                let key = tokens[1].to_uppercase();
                let value = tokens[2..].join(" ");
                if let Some((file_idx, track_idx)) = current_track {
                    cue.files[file_idx].tracks[track_idx]
                        .meta
                        .rem
                        .push((key, value));
                } else {
                    cue.meta.rem.push((key, value));
                }
            }
            "CDTEXTFILE" => {
                if tokens.len() >= 2 {
                    cue.meta
                        .rem
                        .push(("CDTEXTFILE".to_string(), tokens[1..].join(" ")));
                }
            }
            _ => {
                // Ignore unrecognized commands for tolerance.
            }
        }
    }

    if cue.files.is_empty() {
        return Err(parse_error(1, "No FILE entries found"));
    }

    Ok(cue)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_basic_cue() {
        let input = r#"
PERFORMER "Test Artist"
TITLE "Test Album"
FILE "disc.bin" BINARY
  TRACK 01 MODE1/2352
    INDEX 01 00:00:00
  TRACK 02 AUDIO
    INDEX 00 05:00:00
    INDEX 01 05:02:00
"#;
        let cue = parse_cue(input).expect("parse cue");
        assert_eq!(cue.files.len(), 1);
        assert_eq!(cue.files[0].tracks.len(), 2);
        assert_eq!(cue.files[0].tracks[0].mode, TrackMode::Mode1_2352);
        assert_eq!(cue.files[0].tracks[1].mode, TrackMode::Audio);
        assert_eq!(cue.meta.title.as_deref(), Some("Test Album"));
    }

    #[test]
    fn parse_inline_comment() {
        let input = r#"
FILE "disc.bin" BINARY
  TRACK 01 MODE1/2352
    INDEX 01 00:00:00 ; comment
"#;
        let cue = parse_cue(input).expect("parse cue");
        assert_eq!(cue.files.len(), 1);
        assert_eq!(cue.files[0].tracks.len(), 1);
    }

    #[test]
    fn parse_unclosed_quote() {
        let input = r#"FILE "disc.bin BINARY"#;
        let err = parse_cue(input).expect_err("parse error");
        assert!(matches!(err, CueError::Parse { .. }));
    }
}
