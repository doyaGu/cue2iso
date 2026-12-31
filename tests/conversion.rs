use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use tempfile::tempdir;

fn run(dir: &Path, cue: &str, args: &[&str]) -> Output {
    fs::write(dir.join("disc.cue"), cue).unwrap();
    Command::new(env!("CARGO_BIN_EXE_cue2iso"))
        .current_dir(dir)
        .env_remove("CUE2ISO_MODE2_SAMPLE")
        .args(["disc.cue", "--out-dir", "."])
        .args(args)
        .output()
        .unwrap()
}

fn convert(dir: &Path, cue: &str, args: &[&str]) -> String {
    let output = run(dir, cue, args);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn wav_data(path: &Path) -> Vec<u8> {
    let bytes = fs::read(path).unwrap();
    let length = |start| u32::from_le_bytes(bytes[start..start + 4].try_into().unwrap()) as usize;
    assert_eq!(length(4), bytes.len() - 8);
    assert_eq!(length(40), bytes.len() - 44);
    bytes[44..].to_vec()
}

#[test]
fn binary_pcm_stays_little_endian_with_utf8_bom() {
    let dir = tempdir().unwrap();
    let pcm = [0x34, 0x12, 0xcd, 0xab].repeat(588);
    fs::write(dir.path().join("disc.bin"), &pcm).unwrap();
    let cue = "\u{feff}FILE disc.bin BINARY\nTRACK 01 AUDIO\nINDEX 01 00:00:00";
    convert(dir.path(), cue, &[]);
    assert_eq!(wav_data(&dir.path().join("track01_audio.wav")), pcm);
}
