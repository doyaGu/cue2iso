# Contributing to cue2iso

## Reproduce a conversion problem

Run `cue2iso disc.cue --dry-run` and compare the frame ranges with the
`INDEX` entries. For a Mode 2 issue, repeat the preview with `--mode2-full`.

When filing an issue, include the command, version, operating system, enabled
features, relevant CUE lines, source sizes in bytes and expected output.
Remove personal paths. A small synthetic reproduction is usually sufficient.
There is no need to upload a disc image.

## Work on a fix

Use stable Rust with Clippy and rustfmt. Run these checks from the repository root.

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-targets
cargo test --locked --all-targets --all-features
```

The parser lives in [src/cue](src/cue), source offsets and gaps in
[src/layout.rs](src/layout.rs), and output selection and writing in
[src/extract](src/extract). Keep CLI behavior covered in
[tests/conversion.rs](tests/conversion.rs). The tests generate inputs in
temporary directories and run the compiled binary.

For sector changes, use distinct byte patterns across boundaries and check the
extracted bytes. For file handling changes, check what remains on disk after an
error. For audio changes, check both WAV length fields and the PCM payload.

Keep each fix and its regression test together. Describe any changes to
output names, format selection or required temporary space in the README.

## Publishing a release

1. Update the package version in `Cargo.toml`, refresh `Cargo.lock` and push the
   tested changes to `main`.
2. Use **Actions → Release → Run workflow** on `main` with `publish_tag`
   empty for a dry run. It builds
   six targets with `audio-decode` and checks the archives without publishing.
   The Intel Mac runner cross-compiles the Apple silicon binary and checks
   its architecture. Regular CI runs the tests on Apple silicon. The build
   artifacts are available for seven days.
3. Create an annotated `vMAJOR.MINOR.PATCH` tag on the tested commit.
   Write the release notes in the tag message. Push just that tag with
   `git push origin vMAJOR.MINOR.PATCH`, substituting the actual version.
4. Check the [Release workflow](https://github.com/doyaGu/cue2iso/actions/workflows/release.yml)
   and the published assets. The workflow checks the tag against the binary
   version, then publishes the six archives and `SHA256SUMS` together.

Re-run failed jobs for transient runner errors. If a workflow fix is needed
after tagging, push the fix to `main`, then run the workflow from `main` with
`publish_tag` set to the existing, unreleased tag. This rebuilds the tagged
sources with the corrected workflow. Keep published tags immutable.
