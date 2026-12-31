use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use clap::{Parser, ValueEnum};

use cue2iso::cue::parser::parse_cue;
use cue2iso::encoding::decode_cue_text;
use cue2iso::extract::{extract_all_with_sources, plan_outputs, OutputKind, PlanItem};
use cue2iso::layout::resolve_layout;
use cue2iso::track_selection::TrackSelection;
use cue2iso::{Msf, PregapPolicy};

// ---------------------------------------------------------------------------
// CLI definition
// ---------------------------------------------------------------------------

#[derive(Parser, Debug)]
#[command(
    author,
    version,
    about = "Convert CUE/BIN images to ISO and WAV outputs"
)]
struct Cli {
    /// Path to a .cue file
    cue_path: PathBuf,
    /// Output directory (defaults to <cue_stem>_out next to the CUE file)
    #[arg(long)]
    out_dir: Option<PathBuf>,
    /// Overwrite existing output files
    #[arg(long)]
    overwrite: bool,
    /// List planned outputs without writing files
    #[arg(long, alias = "list")]
    dry_run: bool,
    /// Pre-scan N Mode2 sectors, verifying inconclusive samples during extraction
    #[arg(long, value_name = "SECTORS", env = "CUE2ISO_MODE2_SAMPLE")]
    mode2_sample: Option<u64>,
    /// Determine the Mode2/2352 output format up front with a full scan
    #[arg(long, conflicts_with = "mode2_sample")]
    mode2_full: bool,
    /// Detect Mode2 Form1 during extraction (single-pass, writes temp files)
    #[arg(long, conflicts_with = "mode2_full", conflicts_with = "mode2_sample")]
    mode2_detect_extract: bool,
    /// Decode the CUE as this encoding ("auto" tries UTF-8 then detection)
    #[arg(long, value_name = "ENC", default_value = "auto")]
    encoding: String,
    /// Only process selected track numbers (e.g. "1,3-5")
    #[arg(long, value_name = "LIST")]
    tracks: Option<String>,
    /// Include or exclude stored INDEX 00 frames and generated PREGAP padding
    #[arg(long, value_enum, default_value = "exclude")]
    pregap: CliPregapPolicy,
}

const DEFAULT_MODE2_SAMPLE: u64 = 200;

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliPregapPolicy {
    Exclude,
    Include,
}

impl From<CliPregapPolicy> for PregapPolicy {
    fn from(p: CliPregapPolicy) -> Self {
        match p {
            CliPregapPolicy::Exclude => Self::Exclude,
            CliPregapPolicy::Include => Self::Include,
        }
    }
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

fn main() -> Result<()> {
    let cli = Cli::parse();

    let cue_bytes = std::fs::read(&cli.cue_path)
        .with_context(|| format!("Failed to read cue file: {}", cli.cue_path.display()))?;

    let cue_text = decode_cue_text(&cue_bytes, &cli.encoding)
        .with_context(|| format!("Failed to decode cue file: {}", cli.cue_path.display()))?;

    let cue = parse_cue(&cue_text)
        .with_context(|| format!("Failed to parse cue file: {}", cli.cue_path.display()))?;

    let base_dir = cli.cue_path.parent().unwrap_or_else(|| Path::new("."));
    let mut layout = resolve_layout(&cue, base_dir, cli.pregap.into())?;
    let mut sources = vec![cli.cue_path.clone()];
    sources.extend(layout.iter().map(|track| track.source_path.clone()));

    if let Some(selection) = cli.tracks.as_deref() {
        let selector = TrackSelection::parse(selection)?;
        layout.retain(|track| selector.contains(track.track_number));
    }
    if layout.is_empty() {
        anyhow::bail!("No tracks matched the selection");
    }

    let out_dir = cli
        .out_dir
        .unwrap_or_else(|| default_out_dir(&cli.cue_path));

    let mode2_sample = if cli.mode2_full || cli.mode2_detect_extract {
        None
    } else {
        Some(cli.mode2_sample.unwrap_or(DEFAULT_MODE2_SAMPLE))
    };

    let plan = plan_outputs(&layout, &out_dir, mode2_sample, cli.mode2_detect_extract)?;

    if cli.dry_run {
        print_plan(&plan, &out_dir);
    } else {
        let outputs = extract_all_with_sources(&plan, cli.overwrite, &sources)?;
        println!("Wrote {} outputs to {}", outputs.len(), out_dir.display());
        for output in &outputs {
            println!(
                "- track {:02} -> {} ({})",
                output.track_number,
                output.path.display(),
                output.kind,
            );
        }
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn default_out_dir(cue_path: &Path) -> PathBuf {
    let stem = cue_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("output");
    cue_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!("{stem}_out"))
}

fn format_msf(frames: u64) -> String {
    Msf::from_frames(frames).map_or_else(|| format!("{frames}f"), |m| m.to_string())
}

fn print_plan(plan: &[PlanItem], out_dir: &Path) {
    println!("Planned {} outputs in {}", plan.len(), out_dir.display());
    for item in plan {
        let start = format_msf(item.start_frame);
        let end = format_msf(item.end_frame);
        let length = if item.padding_frames == 0 {
            format!("{} frames", item.frame_count)
        } else {
            format!(
                "{} output frames including a {}-frame generated pregap",
                item.frame_count, item.padding_frames
            )
        };

        if item.output_kind == OutputKind::AutoMode2 {
            let iso_path = out_dir.join(format!("track{:02}_{}.iso", item.track_number, item.mode));
            let bin_path = out_dir.join(format!("track{:02}_{}.bin", item.track_number, item.mode));
            println!(
                "- track {:02} {:<10} {start}..{end} ({length}) src={} -> {} or {} ({})",
                item.track_number,
                item.mode,
                item.source_path.display(),
                iso_path.display(),
                bin_path.display(),
                item.output_kind,
            );
        } else {
            println!(
                "- track {:02} {:<10} {start}..{end} ({length}) src={} -> {} ({})",
                item.track_number,
                item.mode,
                item.source_path.display(),
                item.output_path.display(),
                item.output_kind,
            );
        }
    }
}
