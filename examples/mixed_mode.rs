//! Generate a tiny layout for exercising cue2iso without a disc image.
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;

fn main() -> io::Result<()> {
    let dir = Path::new("target/cue2iso-demo");
    fs::create_dir_all(dir.parent().unwrap())?;
    // Refuse to replace a previous demo, including any extracted files.
    fs::create_dir(dir)?;
    let mut image = File::create(dir.join("mixed.bin"))?;
    image.write_all(&[0x41; 2048])?;
    image.write_all(&[0x42; 2048])?;
    image.write_all(&[0; 2352])?; // Stored INDEX 00 pause
    image.write_all(&[0; 2352 * 75])?; // One second of silence
    fs::write(
        dir.join("mixed.cue"),
        r#"FILE "mixed.bin" BINARY
  TRACK 01 MODE1/2048
    INDEX 01 00:00:00
  TRACK 02 AUDIO
    INDEX 00 00:00:02
    INDEX 01 00:00:03
"#,
    )?;
    println!("Created {}", dir.join("mixed.cue").display());
    Ok(())
}
