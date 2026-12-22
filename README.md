# Carbon Disc

Carbon Disc is an open-source desktop video transcoder written in Rust and powered by
FFmpeg. It aims for HandBrake's approachable workflow while keeping the media backend
behind a small, testable Rust interface.

> Early development: probing, frame previews, start/end range cutting, audio-track
> selection, subtitle selection by language or track with burn-in, crop and
> resolution controls, frame rate targets, pre-encode size estimates, safe output
> replacement, hardware encoder discovery, custom presets, recursive batch import,
> persistent queues, progress, cancellation, and FFmpeg transcoding are implemented.
> Filters are planned next.

## Screenshots

<p>
  <img width="49.4%" src="docs/screenshots/editing.webp" alt="Trimming a clip on the timeline">
  <img width="49.4%" src="docs/screenshots/estimate.webp" alt="A measured size estimate in the settings panel">
  <br>
  <img width="49.4%" src="docs/screenshots/crop.webp" alt="Crop handles over the frame preview">
  <img width="49.4%" src="docs/screenshots/queue.webp" alt="Two encodes waiting in the queue">
</p>

The sample video is [Big Buck Bunny](https://peach.blender.org/), © Copyright
Blender Foundation, licensed CC-BY 3.0.

## Architecture

The dependency direction is deliberately one-way:

```text
gui ──commands──> queue/coordinator ──requests──> MediaEngine trait
                                                   │
                                                   └── FfmpegEngine adapter
model <──────────────── shared domain values ───────────────┘
```

- `model` owns backend-neutral media metadata and encode requests.
- `engine::MediaEngine` is the application/backend contract.
- `engine::ffmpeg` is the only module that knows FFmpeg/FFprobe arguments and output.
- `queue` owns background work and publishes immutable UI snapshots through events.
- `persistence` owns versioned JSON documents for custom presets and unfinished jobs.
- `gui` is built on [Rune](https://github.com/anomalyco/rune) and rune-kit (this branch;
  `main` uses egui). It owns no file I/O on the frame loop: the coordinator and Rune's
  `Latest` workers answer file questions, and explicit state machines (`preview`,
  `notice`) drive the timed parts.

This process boundary is intentional. It avoids unsafe libav FFI, isolates GPL tooling,
makes cancellation reliable, and allows a future libav or remote worker adapter without
rewriting the app.

## Install

Prebuilt downloads for Linux, Windows, and macOS are on the
[releases](https://github.com/peculiarnewbie/carbon-disc/releases) page. The
**slim** builds are small and do not include FFmpeg — the app shows per-platform
install instructions on first launch — while the full builds bundle FFmpeg and
need nothing else. The macOS build is x86_64 (it runs on Apple Silicon through
Rosetta) and is not code-signed: if macOS blocks it the first time, allow it under
System Settings → Privacy & Security → Open Anyway.

## Requirements

Building from source needs:

- a recent stable Rust (Rune pins its own builds to 1.99)
- `ffmpeg` and `ffprobe` on `PATH`
- on Linux, the xkbcommon and Wayland development headers (`libxkbcommon-dev` and
  `libwayland-dev` on Debian and Ubuntu)

Release bundles ship the tools beside the app binary, which Carbon Disc finds
automatically. Override the tools when developing against a custom build:

```bash
export CARBON_DISC_FFMPEG=/path/to/ffmpeg
export CARBON_DISC_FFPROBE=/path/to/ffprobe
cargo run
```

The local `/home/bolt/git/other/HandBrake` checkout is HandBrake source, not an FFmpeg
checkout. It is useful as a product/behavior reference, but is not linked into Carbon Disc.

## Run

```bash
cargo run --release
cargo run -- --probe /path/to/video.mkv
cargo run -- --capabilities
cargo test
```

The capabilities command performs a one-frame initialization check before reporting a
hardware encoder, avoiding devices that are compiled into FFmpeg but unusable on the
current machine. The GUI performs the same discovery in the background and limits its
encoder menu accordingly.

Custom presets and unfinished queue entries are saved as versioned JSON in the platform's
local application-data directory. Restored jobs never assume overwrite permission: a
missing source or existing destination is shown as a failed job that needs attention.
Batch files and folders use the active encode settings, select the first audio track, and
write a sibling `<source>-encoded.<container>` destination.

Set `CARBON_DISC_DATA_DIR` to keep that data somewhere else.

## Developing the GUI

Arguments after `--` go to Rune. Headless runs (`--snap`, `--tree`, `--script`…) read and
write no saved data unless `CARBON_DISC_DATA_DIR` is set.

```bash
cargo run -- -- --list-scenes
cargo run -- -- --scene loaded --snap /tmp/loaded.png --settle
cargo run -- /path/to/video.mkv -- --snap /tmp/real.png --settle --at 3
```

`src/gui/tests.rs` drives the window headless on a fake engine: opening, keyboard marks,
queueing, replace confirmation, presets and the quit-during-encode prompt.

Rune is pinned by git rev in `Cargo.toml`. When bumping it, move the `[patch.crates-io]`
entries to the same rev.

## License

MIT. Carbon Disc runs FFmpeg as a separate process and never links it, so the
app itself carries no FFmpeg license obligations — but if you distribute a
build that bundles an FFmpeg binary, that binary is still governed by its own
license and build configuration.
