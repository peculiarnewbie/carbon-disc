//! Text the window shows for times, sizes, tracks and settings. No Rune here, so all of it is
//! tested on its own.

use std::path::Path;

use rune_kit::{CodecDraft, NumberFieldCodec};

use crate::{
    EncodeSettings, SubtitleSelection,
    model::{AudioEncoder, MediaInfo},
};

/// Resolutions the "Resolution" picker offers as upper limits.
pub const RESOLUTION_LIMITS: [(&str, u32, u32); 5] = [
    ("2160p (4K)", 3840, 2160),
    ("1440p", 2560, 1440),
    ("1080p", 1920, 1080),
    ("720p", 1280, 720),
    ("480p", 854, 480),
];

pub fn plural(count: usize, word: &str) -> String {
    if count == 1 {
        word.to_owned()
    } else {
        format!("{word}s")
    }
}

pub fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

pub fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// `HH:MM:SS`, with `.mmm` when `precise`.
pub fn timecode(seconds: f64, precise: bool) -> String {
    let seconds = seconds.max(0.0);
    let total = seconds as u64;
    let clock = format!(
        "{:02}:{:02}:{:02}",
        total / 3600,
        total / 60 % 60,
        total % 60
    );
    if precise {
        let millis = ((seconds.fract() * 1000.0).round() as u64).min(999);
        format!("{clock}.{millis:03}")
    } else {
        clock
    }
}

/// Accepts `90`, `90.5`, `1:30`, `1:30.5` and `0:01:30.500`.
pub fn parse_timecode(text: &str) -> Option<f64> {
    let parts: Vec<_> = text.trim().split(':').collect();
    if parts.len() > 3 {
        return None;
    }
    let mut seconds = 0.0;
    for (index, part) in parts.iter().enumerate() {
        let value: f64 = part.trim().parse().ok()?;
        let is_last = index == parts.len() - 1;
        if !value.is_finite() || value < 0.0 || (!is_last && value.fract() != 0.0) {
            return None;
        }
        seconds = seconds * 60.0 + value;
    }
    Some(seconds)
}

pub fn eta(seconds: f64) -> String {
    let total = seconds.max(0.0).round() as u64;
    if total >= 3600 {
        format!("{}h {:02}m", total / 3600, total / 60 % 60)
    } else if total >= 60 {
        format!("{}m {:02}s", total / 60, total % 60)
    } else {
        format!("{total}s")
    }
}

pub fn bytes(value: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut n = value as f64;
    let mut unit = 0;
    while n >= 1000.0 && unit < UNITS.len() - 1 {
        n /= 1000.0;
        unit += 1;
    }
    format!("{n:.1} {}", UNITS[unit])
}

pub fn language(code: Option<&str>) -> String {
    match code.unwrap_or("und") {
        "eng" | "en" => "English".into(),
        "jpn" | "ja" => "Japanese".into(),
        "spa" | "es" => "Spanish".into(),
        "fre" | "fra" | "fr" => "French".into(),
        "ger" | "deu" | "de" => "German".into(),
        "ita" | "it" => "Italian".into(),
        "por" | "pt" => "Portuguese".into(),
        "rus" | "ru" => "Russian".into(),
        "chi" | "zho" | "zh" => "Chinese".into(),
        "kor" | "ko" => "Korean".into(),
        "und" | "" => "Unknown language".into(),
        other => other.to_uppercase(),
    }
}

pub fn channels(count: Option<u32>) -> String {
    match count {
        Some(1) => "Mono".into(),
        Some(2) => "Stereo".into(),
        Some(6) => "5.1".into(),
        Some(8) => "7.1".into(),
        Some(count) => format!("{count} ch"),
        None => "? ch".into(),
    }
}

/// The size `width`×`height` comes out at after the settings' resolution limit: only ever
/// smaller, keeping its shape, and even on both sides as encoders need.
pub fn scaled_dimensions(width: u32, height: u32, settings: &EncodeSettings) -> (u32, u32) {
    let limit =
        |max: Option<u32>, size: u32| max.map_or(1.0, |max| f64::from(max) / f64::from(size));
    let scale = limit(settings.max_width, width)
        .min(limit(settings.max_height, height))
        .min(1.0);
    let scaled = |size: u32| ((f64::from(size) * scale).round() as u32).max(2) & !1;
    (scaled(width), scaled(height))
}

pub fn settings_summary(settings: &EncodeSettings) -> String {
    let mut parts = vec![
        settings.video_encoder.display_name().to_owned(),
        format!("Q{}", settings.quality),
        settings.speed.display_name().to_owned(),
    ];
    if let (Some(width), Some(height)) = (settings.max_width, settings.max_height) {
        parts.push(
            RESOLUTION_LIMITS
                .iter()
                .find(|(_, w, h)| (*w, *h) == (width, height))
                .map_or_else(
                    || format!("≤{width}×{height}"),
                    |(name, _, _)| format!("≤{name}"),
                ),
        );
    }
    if let Some(fps) = settings.frame_rate {
        parts.push(format!("{fps} fps"));
    }
    match settings.subtitle_selection {
        SubtitleSelection::None => {}
        SubtitleSelection::Manual => parts.push("subs: manual".to_owned()),
        SubtitleSelection::FirstMatching => parts.push("subs: first match".to_owned()),
        SubtitleSelection::AllMatching => parts.push("subs: all matches".to_owned()),
    }
    if settings.burn_subtitle && settings.subtitle_selection != SubtitleSelection::None {
        parts.push("burned-in".to_owned());
    }
    parts.push(match settings.audio_encoder {
        AudioEncoder::Copy => "audio passthrough".to_owned(),
        encoder => format!(
            "{} {} kb/s",
            encoder.display_name(),
            settings.audio_bitrate_kbps
        ),
    });
    parts.push(settings.container.display_name().to_owned());
    parts.join(" · ")
}

/// The shape the video is shown at, for sizing preview frames and the box they sit in.
pub fn display_aspect(media: &MediaInfo) -> f64 {
    media
        .video_stream()
        .and_then(|video| Some(f64::from(video.width?) / f64::from(video.height?.max(1))))
        .filter(|aspect| aspect.is_finite() && *aspect > 0.1)
        .unwrap_or(16.0 / 9.0)
}

/// The one-line FFmpeg install for this platform, shown on the setup screen.
pub fn install_command() -> &'static str {
    if cfg!(target_os = "windows") {
        "winget install --id Gyan.FFmpeg -e --source winget"
    } else if cfg!(target_os = "macos") {
        "brew install ffmpeg"
    } else {
        "sudo apt install ffmpeg"
    }
}

/// A [`rune_kit::NumberField`] codec for a point in the video: typed as any form
/// [`parse_timecode`] reads, shown as `HH:MM:SS.mmm`, stepped (and scrubbed) a tenth of a
/// second at a time and kept within `0..=max`.
pub struct TimecodeCodec {
    pub max: f64,
}

impl TimecodeCodec {
    const STEP: f64 = 0.1;

    fn clamp(&self, seconds: f64) -> f64 {
        seconds.clamp(0.0, self.max.max(0.0))
    }
}

impl NumberFieldCodec for TimecodeCodec {
    fn parse_draft(&self, text: &str) -> CodecDraft {
        if text.trim().is_empty() {
            return CodecDraft::Invalid;
        }
        if text.trim_end().ends_with([':', '.']) {
            return CodecDraft::Intermediate;
        }
        match parse_timecode(text) {
            Some(seconds) if seconds <= self.max => CodecDraft::Valid(timecode(seconds, true)),
            _ => CodecDraft::Invalid,
        }
    }

    fn commit(&self, text: &str, previous: Option<&str>) -> Option<String> {
        parse_timecode(text)
            .map(|seconds| timecode(self.clamp(seconds), true))
            .or_else(|| previous.map(str::to_owned))
    }

    fn step(&self, current: Option<&str>, steps: i64) -> Option<String> {
        let now = current.and_then(parse_timecode).unwrap_or(0.0);
        // Round to whole tenths so stepping from 1.234 lands on 1.3, not 1.334.
        let tenths = (now / Self::STEP).round() + steps as f64;
        Some(timecode(self.clamp(tenths * Self::STEP), true))
    }

    fn allow_empty(&self) -> bool {
        false
    }

    fn at_min(&self, current: Option<&str>) -> bool {
        current.and_then(parse_timecode).is_some_and(|s| s <= 0.0)
    }

    fn at_max(&self, current: Option<&str>) -> bool {
        current
            .and_then(parse_timecode)
            .is_some_and(|s| s >= self.max)
    }

    fn to_f64(&self, text: &str) -> Option<f64> {
        parse_timecode(text)
    }

    fn range_f64(&self) -> Option<(f64, f64)> {
        Some((0.0, self.max.max(0.0)))
    }

    fn step_f64(&self) -> Option<f64> {
        Some(Self::STEP)
    }

    fn from_f64(&self, value: f64) -> Option<String> {
        value.is_finite().then(|| timecode(self.clamp(value), true))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timecodes_parse_in_common_forms() {
        assert_eq!(parse_timecode("90"), Some(90.0));
        assert_eq!(parse_timecode("1:30.5"), Some(90.5));
        assert_eq!(parse_timecode("01:01:30.250"), Some(3690.25));
        assert_eq!(parse_timecode(&timecode(75.125, true)), Some(75.125));
        assert_eq!(parse_timecode("1.5:00"), None);
        assert_eq!(parse_timecode("abc"), None);
        assert_eq!(parse_timecode("1:2:3:4"), None);
    }

    #[test]
    fn eta_is_compact() {
        assert_eq!(eta(42.0), "42s");
        assert_eq!(eta(192.0), "3m 12s");
        assert_eq!(eta(3720.0), "1h 02m");
    }

    #[test]
    fn scaling_only_shrinks_and_stays_even() {
        let settings = EncodeSettings {
            max_width: Some(1280),
            max_height: Some(720),
            ..EncodeSettings::default()
        };
        assert_eq!(scaled_dimensions(1920, 800, &settings), (1280, 532));
        assert_eq!(scaled_dimensions(640, 360, &settings), (640, 360));
    }

    #[test]
    fn the_timecode_codec_clamps_steps_and_keeps_drafts_editable() {
        let codec = TimecodeCodec { max: 20.0 };
        assert_eq!(codec.parse_draft("1:"), CodecDraft::Intermediate);
        assert_eq!(
            codec.parse_draft("0:05"),
            CodecDraft::Valid("00:00:05.000".into())
        );
        assert_eq!(codec.parse_draft("0:25"), CodecDraft::Invalid);
        assert_eq!(codec.commit("99", None).as_deref(), Some("00:00:20.000"));
        assert_eq!(
            codec.commit("nonsense", Some("00:00:03.000")).as_deref(),
            Some("00:00:03.000")
        );
        assert_eq!(
            codec.step(Some("00:00:01.234"), 1).as_deref(),
            Some("00:00:01.300")
        );
        assert_eq!(
            codec.step(Some("00:00:00.000"), -5).as_deref(),
            Some("00:00:00.000")
        );
    }
}
