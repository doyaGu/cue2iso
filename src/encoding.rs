use chardetng::EncodingDetector;
use encoding_rs::Encoding;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum EncodingError {
    #[error("Failed to decode with detected encoding: {encoding}")]
    DetectionFailed { encoding: String },
    #[error("Failed to decode with encoding: {encoding}")]
    DecodeFailed { encoding: String },
    #[error("Unknown encoding: {name}")]
    UnknownEncoding { name: String },
}

/// Decode raw bytes into a CUE sheet string.
///
/// When `encoding` is `"auto"`, tries UTF-8 first, then uses charset
/// detection. Otherwise interprets the label via `encoding_rs`.
pub fn decode_cue_text(bytes: &[u8], encoding: &str) -> Result<String, EncodingError> {
    if encoding.eq_ignore_ascii_case("auto") {
        if let Ok(text) = std::str::from_utf8(bytes) {
            return Ok(text.strip_prefix('\u{feff}').unwrap_or(text).to_string());
        }
        let mut detector = EncodingDetector::new();
        detector.feed(bytes, true);
        let guessed = detector.guess(None, true);
        let (decoded, _used, had_errors) = guessed.decode(bytes);
        if had_errors {
            return Err(EncodingError::DetectionFailed {
                encoding: guessed.name().to_string(),
            });
        }
        return Ok(decoded.into_owned());
    }

    let enc =
        Encoding::for_label(encoding.as_bytes()).ok_or_else(|| EncodingError::UnknownEncoding {
            name: encoding.to_string(),
        })?;
    let (decoded, _used, had_errors) = enc.decode(bytes);
    if had_errors {
        return Err(EncodingError::DecodeFailed {
            encoding: enc.name().to_string(),
        });
    }
    Ok(decoded.into_owned())
}
