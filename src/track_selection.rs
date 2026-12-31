use thiserror::Error;

#[derive(Debug, Error)]
pub enum TrackSelectionError {
    #[error("Invalid track number: {0}")]
    InvalidNumber(String),
    #[error("Invalid track range: {0}")]
    InvalidRange(String),
    #[error("Track numbers start at 1")]
    ZeroTrack,
    #[error("Track selection is empty")]
    Empty,
}

/// A set of track-number ranges parsed from user input like `"1,3-5"`.
#[derive(Debug, Clone)]
pub struct TrackSelection {
    ranges: Vec<TrackRange>,
}

#[derive(Debug, Clone, Copy)]
struct TrackRange {
    start: u8,
    end: u8,
}

impl TrackSelection {
    pub fn parse(input: &str) -> Result<Self, TrackSelectionError> {
        let mut ranges = Vec::new();
        for part in input.split(',') {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            if let Some((start, end)) = part.split_once('-') {
                let start = parse_track_number(start)?;
                let end = parse_track_number(end)?;
                if start > end {
                    return Err(TrackSelectionError::InvalidRange(part.to_string()));
                }
                ranges.push(TrackRange { start, end });
            } else {
                let value = parse_track_number(part)?;
                ranges.push(TrackRange {
                    start: value,
                    end: value,
                });
            }
        }

        if ranges.is_empty() {
            return Err(TrackSelectionError::Empty);
        }

        Ok(Self { ranges })
    }

    pub fn contains(&self, track_number: u8) -> bool {
        self.ranges
            .iter()
            .any(|r| (r.start..=r.end).contains(&track_number))
    }
}

fn parse_track_number(text: &str) -> Result<u8, TrackSelectionError> {
    let trimmed = text.trim();
    let value: u8 = trimmed
        .parse()
        .map_err(|_| TrackSelectionError::InvalidNumber(trimmed.to_string()))?;
    if value == 0 {
        return Err(TrackSelectionError::ZeroTrack);
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_single_track() {
        let sel = TrackSelection::parse("3").unwrap();
        assert!(sel.contains(3));
        assert!(!sel.contains(2));
    }

    #[test]
    fn parse_range() {
        let sel = TrackSelection::parse("2-5").unwrap();
        assert!(!sel.contains(1));
        assert!(sel.contains(2));
        assert!(sel.contains(5));
        assert!(!sel.contains(6));
    }

    #[test]
    fn parse_mixed() {
        let sel = TrackSelection::parse("1,3-5,8").unwrap();
        assert!(sel.contains(1));
        assert!(!sel.contains(2));
        assert!(sel.contains(4));
        assert!(sel.contains(8));
    }

    #[test]
    fn reject_zero() {
        assert!(TrackSelection::parse("0").is_err());
    }

    #[test]
    fn reject_empty() {
        assert!(TrackSelection::parse("").is_err());
    }

    #[test]
    fn reject_inverted_range() {
        assert!(TrackSelection::parse("5-2").is_err());
    }
}
