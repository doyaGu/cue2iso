# cue2iso

[![CI](https://github.com/doyaGu/cue2iso/actions/workflows/ci.yml/badge.svg)](https://github.com/doyaGu/cue2iso/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

Extract individual tracks from a CUE sheet and its source files. This Rust CLI
writes ISO files for supported data tracks, WAV files for audio, and raw BIN
files for tracks that need the original sector data. It handles multiple
`FILE` entries and mixed sector sizes in the same file.

## Quick start

Download a prebuilt archive from [GitHub Releases](https://github.com/doyaGu/cue2iso/releases/latest).
Choose the filename that matches your system. All release binaries include
WAVE, AIFF and MP3 decoding.

| Platform | Intel / AMD 64-bit | ARM64 |
| --- | --- | --- |
| Windows | `x86_64-pc-windows-msvc.zip` | `aarch64-pc-windows-msvc.zip` |
| Linux (glibc) | `x86_64-unknown-linux-gnu.tar.gz` | `aarch64-unknown-linux-gnu.tar.gz` |
| macOS | `x86_64-apple-darwin.tar.gz` | `aarch64-apple-darwin.tar.gz` |

Each filename begins with `cue2iso-v<version>-`. For example, on Apple silicon,
choose `cue2iso-v0.1.0-aarch64-apple-darwin.tar.gz`. Download `SHA256SUMS`
from the same release and compare the archive's SHA-256 digest with its entry.
Use `Get-FileHash` in PowerShell, `sha256sum` on Linux or `shasum -a 256` on macOS.

Extract the archive and put the executable on your `PATH`. To run directly
from the extracted folder, use `.\cue2iso.exe` in PowerShell or `./cue2iso`
on Linux and macOS.

```sh
cue2iso disc.cue --dry-run
cue2iso disc.cue
```

Keep the source files where the CUE sheet expects them. Relative paths in
`FILE` entries resolve against the CUE file's directory. A sheet named
`disc.cue` produces one file per selected track inside `disc_out/` next to it.

### Install from source

With [Rust and Cargo](https://rustup.rs/), install the same feature set as
the release binaries. Omit `--features audio-decode` for raw BIN sources only.

```sh
cargo install --locked --git https://github.com/doyaGu/cue2iso.git --features audio-decode
```

## Try it without a disc image

From a fresh checkout, generate a [small mixed-mode example](examples/mixed_mode.rs)
and extract it.

```sh
git clone https://github.com/doyaGu/cue2iso.git
cd cue2iso
cargo run --locked --example mixed_mode
cargo run --locked -- target/cue2iso-demo/mixed.cue --dry-run
cargo run --locked -- target/cue2iso-demo/mixed.cue
```

Look in `target/cue2iso-demo/mixed_out/` for these two files.

| File | What to expect |
| --- | --- |
| `track01_mode1_2048.iso` | Two synthetic data sectors, 4,096 bytes. This example has no mountable filesystem. |
| `track02_audio.wav` | One second of stereo silence, 176,444 bytes including the WAV header. |

The generator refuses to reuse an existing `target/cue2iso-demo/` directory.
You can reuse the generated input and choose a new output directory.

## Common commands

```sh
cue2iso disc.cue --tracks 1,3-5 --out-dir extracted
cue2iso disc.cue --pregap include --dry-run
cue2iso disc.cue --encoding shift_jis
cue2iso disc.cue --mode2-full --dry-run
cue2iso --help
```

- `--dry-run` (alias `--list`) shows source ranges and proposed filenames without writing outputs. It still reads the source files.
- `--tracks` accepts comma-separated track numbers and inclusive ranges. Selection preserves the original track numbers and offsets.
- `--encoding auto` tries UTF-8 first, accepts a UTF-8 BOM and falls back to character set detection. Use an explicit encoding if a filename looks wrong.
- `--pregap include` keeps stored frames from `INDEX 00` and generates silence or zero-filled sectors for `PREGAP`. The default excludes both. `POSTGAP` is parsed but does not add output frames.

## Track formats

| CUE track | Output | Conversion |
| --- | --- | --- |
| `MODE1/2048` | ISO | Copy all 2,048 bytes per sector |
| `MODE1/2352` | ISO | Extract 2,048 bytes starting at byte 16 |
| `MODE2/2352` | ISO or BIN | Extract 2,048 bytes at byte 24 if every sector passes the Form 1 check. Otherwise keep the full sectors |
| `MODE2/2336` | BIN | Preserve the 2,336-byte sectors |
| `AUDIO` | WAV | Write 44.1 kHz, 16-bit stereo PCM |

Raw audio uses little-endian samples for `BINARY` and big-endian samples for
`MOTOROLA`. Decoded sources must be 44.1 kHz stereo. A partial final CD frame
is padded with silence to 588 stereo sample pairs. There are 75 CD frames per
second.

### Choosing a Mode 2 strategy

| Option | When to use it |
| --- | --- |
| Default or `--mode2-sample N` | Sample up to 200 sectors by default. A non-Form 1 sector immediately selects BIN. An inconclusive sample triggers verification during extraction. |
| `--mode2-full` | Determine the extension before writing. Useful for previews and limited free disk space. |
| `--mode2-detect-extract` | Skip the pre-scan and decide during a single read of the track. |

Set `CUE2ISO_MODE2_SAMPLE` to change the sample count. The three command-line
options are mutually exclusive. When detection runs during extraction, the
preview lists both extensions. Allow space for both temporary files.

## Existing files

By default, conversion stops if a planned output already exists. Use
`--overwrite` to replace a previous output. The CLI checks destination paths
against the CUE and its source files, including unselected tracks. It stages
each track in the destination directory and publishes the file after writing
succeeds. If a later track fails, earlier completed tracks remain in place.

## Development

See [CONTRIBUTING.md](CONTRIBUTING.md) for local checks and guidance on
reproducing conversion issues. The project uses the [MIT license](LICENSE).
