use std::path::PathBuf;

use carbon_disc::{MediaEngine, engine::ffmpeg::FfmpegEngine};
use clap::Parser;

#[derive(Debug, Parser)]
#[command(author, version, about)]
struct Args {
    /// Open this media file when the GUI starts.
    path: Option<PathBuf>,
    /// Probe a media file as JSON and exit without opening the GUI.
    #[arg(long, value_name = "FILE")]
    probe: Option<PathBuf>,
    /// Print encoders that FFmpeg can initialize on this machine and exit.
    #[arg(long)]
    capabilities: bool,
    /// Flags for the Rune UI framework after `--`, such as `-- --snap out.png` to render the
    /// window headless.
    #[arg(last = true)]
    rune: Vec<String>,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();
    if let Some(path) = args.probe {
        let info = FfmpegEngine::default().probe(&path)?;
        println!("{}", serde_json::to_string_pretty(&info)?);
        return Ok(());
    }
    if args.capabilities {
        for encoder in FfmpegEngine::default().capabilities()?.video_encoders {
            let kind = if encoder.is_hardware() {
                "hardware"
            } else {
                "software"
            };
            println!("{}\t{kind}", encoder.display_name());
        }
        return Ok(());
    }
    carbon_disc::gui::run(args.path, args.rune);
    Ok(())
}
