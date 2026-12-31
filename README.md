# cue2iso

Convert CUE/BIN disc images into ISO and WAV outputs using a pure-Rust CLI.

## Features

- Parses common CUE sheet commands with tolerant whitespace and quoting.
- Supports multiple FILE entries.
- Extracts data tracks to .iso where possible.
- Extracts audio tracks to .wav (CDDA, 44.1kHz 16-bit stereo).
- Emits raw .bin for data modes that cannot be safely represented as ISO.
- Supports decoding WAVE/AIFF/MP3 sources for audio tracks when built with feature `audio-decode`.

## Usage

```shell
cargo run --manifest-path cue2iso/Cargo.toml -- <path/to/disc.cue>
```

Enable decoding for WAV/AIFF/MP3 sources:

```shell
cargo run --manifest-path cue2iso/Cargo.toml --features audio-decode -- <path/to/disc.cue>
```

Preview outputs without writing files:

```shell
cargo run --manifest-path cue2iso/Cargo.toml -- <path/to/disc.cue> --dry-run
```

Faster Mode2 detection (sample N sectors):

```shell
cargo run --manifest-path cue2iso/Cargo.toml -- <path/to/disc.cue> --mode2-sample 200
```

Full Mode2 scan (slow but accurate):

```shell
cargo run --manifest-path cue2iso/Cargo.toml -- <path/to/disc.cue> --mode2-full
```

Single-pass Mode2 detection (writes temporary outputs and keeps the correct one):

```shell
cargo run --manifest-path cue2iso/Cargo.toml -- <path/to/disc.cue> --mode2-detect-extract
```

Include pregap frames in extracted tracks:

```shell
cargo run --manifest-path cue2iso/Cargo.toml -- <path/to/disc.cue> --pregap include
```

Outputs are written to a directory next to the CUE file, named `<cue_stem>_out`.

## Notes

- Mixed-mode discs: audio tracks become WAV; data tracks become ISO when possible.
- MODE2/2352 tracks are written as raw .bin unless the track is detected as Form1.
- Mode2 detection samples 200 sectors by default (override with `CUE2ISO_MODE2_SAMPLE`).
- `--mode2-detect-extract` avoids pre-scans by writing temp ISO and BIN outputs and keeping the correct one.
- When decoding WAV/AIFF/MP3 sources, only 44.1kHz 16-bit stereo audio is supported.
