Carbon Disc — yet another FFmpeg wrapper (early development)

Quick start
  Extract anywhere and run carbon-disc (or carbon-disc.exe). FFmpeg ships
  beside the app, so nothing else is needed.

  macOS: this build is not code-signed. If macOS blocks it the first time,
  open System Settings > Privacy & Security and choose Open Anyway. It is an
  x86_64 build and runs natively on Intel Macs and through Rosetta on Apple
  Silicon.

  To build from source or report issues:
  https://github.com/peculiarnewbie/carbon-disc

Desktop integration (Linux)
  cp share/applications/carbon-disc.desktop ~/.local/share/applications/
  cp -r share/icons/* ~/.local/share/icons/
  (adjust the Exec line to the full path of this folder's carbon-disc)

Bundled software
  FFmpeg (GPL-2.0-or-later) is included — see THIRD-PARTY-NOTICES.md and
  COPYING.GPL-2.0 beside this file.
