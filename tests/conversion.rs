use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use tempfile::tempdir;

const MODE2: &str = "FILE disc.bin BINARY\nTRACK 01 MODE2/2352\nINDEX 01 00:00:00";
const ISO: &str = "track01_mode2_2352.iso";
const BIN: &str = "track01_mode2_2352.bin";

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

fn sector(form2: bool) -> Vec<u8> {
    let mut bytes = vec![0; 2352];
    bytes[1..11].fill(0xff);
    bytes[15] = 2;
    bytes[18] = if form2 { 0x28 } else { 8 };
    bytes[22] = bytes[18];
    bytes[24..].fill(0x53);
    bytes
}

#[test]
fn overwrite_never_truncates_a_source() {
    let dir = tempdir().unwrap();
    let input = dir.path().join("track01_mode1_2048.iso");
    fs::write(&input, [7; 2048]).unwrap();
    let cue = "FILE track01_mode1_2048.iso BINARY\nTRACK 01 MODE1/2048\nINDEX 01 00:00:00";
    let output = run(dir.path(), cue, &["--overwrite"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("source file"));
    assert_eq!(fs::read(input).unwrap(), [7; 2048]);
}

#[test]
fn single_pass_checks_both_destinations_before_overwrite() {
    let dir = tempdir().unwrap();
    let base = dir.path();
    let input = base.join(BIN);
    fs::write(&input, sector(false)).unwrap();
    let cue = MODE2.replace("disc.bin", BIN);
    let output = run(base, &cue, &["--overwrite", "--mode2-detect-extract"]);
    assert!(!output.status.success());
    assert_eq!(fs::read(input).unwrap(), sector(false));
    assert!(!base.join(ISO).exists());
}

#[test]
fn protects_unselected_sources_and_checks_all_outputs_first() {
    let dir = tempdir().unwrap();
    let base = dir.path();
    fs::write(base.join("disc.bin"), [9; 4096]).unwrap();
    let other = base.join("track02_mode1_2048.iso");
    fs::write(&other, [7; 2048]).unwrap();
    let cue = "FILE disc.bin BINARY\nTRACK 01 MODE1/2048\nINDEX 01 00:00:00\n\
               TRACK 02 MODE1/2048\nINDEX 01 00:00:01\n\
               FILE track02_mode1_2048.iso BINARY\nTRACK 03 MODE1/2048\nINDEX 01 00:00:00";
    let output = run(base, cue, &["--overwrite", "--tracks", "1-2"]);
    assert!(!output.status.success());
    assert!(!base.join("track01_mode1_2048.iso").exists());
    assert_eq!(fs::read(other).unwrap(), [7; 2048]);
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

#[test]
fn samples_reach_the_last_sector() {
    let dir = tempdir().unwrap();
    let raw = [sector(false).repeat(349), sector(true)].concat();
    fs::write(dir.path().join("disc.bin"), &raw).unwrap();
    let plan = convert(dir.path(), MODE2, &["--dry-run"]);
    assert!(plan.contains(BIN) && !plan.contains(ISO));
    convert(dir.path(), MODE2, &[]);
    assert_eq!(fs::read(dir.path().join(BIN)).unwrap(), raw);
}

#[test]
fn form2_between_samples_keeps_the_entire_raw_track() {
    let dir = tempdir().unwrap();
    let raw = [sector(false), sector(true), sector(false)].concat();
    fs::write(dir.path().join("disc.bin"), &raw).unwrap();
    convert(dir.path(), MODE2, &["--mode2-sample", "2"]);
    assert!(!dir.path().join(ISO).exists());
    assert_eq!(fs::read(dir.path().join(BIN)).unwrap(), raw);
}

#[test]
fn mode2_temp_and_unselected_files_are_preserved() {
    let dir = tempdir().unwrap();
    let base = dir.path();
    for name in [ISO, BIN] {
        fs::write(base.join(format!("{name}.tmp")), b"keep").unwrap();
    }
    fs::write(base.join("disc.bin"), sector(false)).unwrap();
    convert(base, MODE2, &["--mode2-detect-extract"]);
    assert_eq!(fs::read(base.join(ISO)).unwrap(), [0x53; 2048]);
    assert!(!base.join(BIN).exists());
    fs::write(base.join("disc.bin"), sector(true)).unwrap();
    convert(base, MODE2, &["--mode2-detect-extract", "--overwrite"]);
    assert_eq!(fs::read(base.join(ISO)).unwrap(), [0x53; 2048]);
    assert_eq!(fs::read(base.join(BIN)).unwrap(), sector(true));
    for name in [ISO, BIN] {
        assert_eq!(fs::read(base.join(format!("{name}.tmp"))).unwrap(), b"keep");
    }
    assert_eq!(fs::read_dir(base).unwrap().count(), 6);
}

#[test]
fn synthetic_pregaps_do_not_move_source_boundaries() {
    let dir = tempdir().unwrap();
    let base = dir.path();
    let pcm = [[1; 2352], [2; 2352], [3; 2352]].concat();
    fs::write(base.join("disc.bin"), &pcm).unwrap();
    let cue = "FILE disc.bin BINARY\nTRACK 01 AUDIO\nPREGAP 00:00:01\nINDEX 01 00:00:00\n\
               TRACK 02 AUDIO\nPREGAP 00:00:01\nINDEX 01 00:00:02";
    let plan = convert(base, cue, &["--pregap", "include", "--dry-run"]);
    assert!(plan.contains("3 output frames including a 1-frame generated pregap"));
    convert(base, cue, &["--pregap", "include"]);
    assert_eq!(
        wav_data(&base.join("track01_audio.wav")),
        [&[0; 2352][..], &pcm[..4704]].concat()
    );
    assert_eq!(
        wav_data(&base.join("track02_audio.wav")),
        [&[0; 2352][..], &pcm[4704..]].concat()
    );
    convert(base, cue, &["--overwrite"]);
    assert_eq!(wav_data(&base.join("track01_audio.wav")), pcm[..4704]);
    assert_eq!(wav_data(&base.join("track02_audio.wav")), pcm[4704..]);
}

#[test]
fn mixed_data_track_uses_its_physical_offset_for_detection_and_padding() {
    let dir = tempdir().unwrap();
    let base = dir.path();
    let raw = [vec![0; 2048], sector(false)].concat();
    fs::write(base.join("disc.bin"), raw).unwrap();
    let cue = "FILE disc.bin BINARY\nTRACK 01 MODE1/2048\nINDEX 01 00:00:00\n\
               TRACK 02 MODE2/2352\nPREGAP 00:00:01\nINDEX 01 00:00:01";
    convert(base, cue, &["--mode2-full", "--pregap", "include"]);
    assert_eq!(
        fs::read(base.join("track02_mode2_2352.iso")).unwrap(),
        [[0; 2048], [0x53; 2048]].concat()
    );
}

#[test]
fn mixed_sector_sizes_respect_index00_and_track_selection() {
    let dir = tempdir().unwrap();
    let base = dir.path();
    let data = vec![0x71; 2048];
    let audio = [[1; 2352], [2; 2352], [3; 2352]].concat();
    fs::write(base.join("disc.bin"), [&data[..], &audio].concat()).unwrap();
    let cue = "FILE disc.bin BINARY\nTRACK 01 MODE1/2048\nINDEX 01 00:00:00\n\
               TRACK 02 AUDIO\nINDEX 00 00:00:01\nINDEX 01 00:00:02";
    convert(base, cue, &["--tracks", "2"]);
    assert_eq!(wav_data(&base.join("track02_audio.wav")), audio[2352..]);
    convert(base, cue, &["--pregap", "include", "--overwrite"]);
    assert_eq!(fs::read(base.join("track01_mode1_2048.iso")).unwrap(), data);
    assert_eq!(wav_data(&base.join("track02_audio.wav")), audio);
}

#[cfg(feature = "audio-decode")]
#[test]
fn partial_final_pcm_sector_is_padded_only_at_the_end() {
    let dir = tempdir().unwrap();
    let base = dir.path();
    let samples = [0x12, 0x34, 0x56, 0x78].repeat(589);
    let size = samples.len() as u32;
    let mut wav = b"RIFF".to_vec();
    wav.extend((36 + size).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend([1, 0, 2, 0]);
    wav.extend(44100u32.to_le_bytes());
    wav.extend(176400u32.to_le_bytes());
    wav.extend([4, 0, 16, 0]);
    wav.extend(b"data");
    wav.extend(size.to_le_bytes());
    wav.extend(&samples);
    fs::write(base.join("source.wav"), wav).unwrap();
    let cue = "FILE source.wav WAVE\nTRACK 01 AUDIO\nINDEX 01 00:00:00\n\
               TRACK 02 AUDIO\nPREGAP 00:00:01\nINDEX 01 00:00:01";
    convert(base, cue, &["--pregap", "include"]);
    assert_eq!(wav_data(&base.join("track01_audio.wav")), samples[..2352]);
    let mut expected = vec![0; 4704];
    expected[2352..2356].copy_from_slice(&samples[2352..]);
    assert_eq!(wav_data(&base.join("track02_audio.wav")), expected);
}
