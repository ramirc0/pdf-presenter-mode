# Changelog

This file lists the notable changes to ppm.
It follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and ppm uses [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Changed

- The interface runs on gpui instead of egui, and draws with Vulkan.
  Outside NixOS, a Nix build needs nixGL's `nixVulkanIntel` instead of `nixGLIntel`.
- Settings and recent decks live in `$XDG_DATA_HOME/ppm/settings.json`. Those in eframe's `app.ron` are not read.
- The audience window keeps the screen awake too, so idle stays off while it covers the presenter.
- A monitor plugged in or out is seen at once, without the one-second poll.
- The start page draws with gpui-kit's widgets, in its dark colors.
- Identify shows the names on overlays, so the start page keeps the keyboard.
- Enter in a timer field starts the talk, as it does in the deck field.
- The notes render through gpui-kit, and each slide's notes start scrolled to the top.
  Strong and emphasized words look like the rest, since the interface font has no bold or italic.

### Fixed

- The start page's map shows the monitors at their true sizes and places under fractional scaling.

## [0.1.1] - 2026-11-13

### Fixed

- A step back no longer flashes black before the slide appears.
  ppm now pre-renders the slide before each one on screen, as it did the slide after.

## [0.1.0] - 2026-11-11

### Added

- **Presenting:** `ppm DECK` shows the audience view fullscreen on the projector, and the presenter view on the laptop.
  - Pages render at each window's exact pixel size, onto white, letterboxed on black.
  - A worker thread renders what is on screen first, then the slides ahead, then the overview's thumbnails.
- **Monitors:**
  - The audience goes to the first external monitor. `--audience` names another, such as `DP-6`.
  - With one monitor, ppm shows the presenter view only.
  - `--windowed-audience` shows the audience in a normal window, for rehearsal and screen sharing.
  - `--presenter` puts the presenter view fullscreen on a named monitor, and again when that monitor comes back.
  - A projector plugged in mid-talk gets the audience. The audience window closes when its monitor goes.
  - Alt+`m` moves the audience to the next monitor. Alt+`x` swaps the two windows' views.
- **Speaker notes:**
  - ppm reads a pdfpc notes file given with `--notes`, else one attached to the PDF, else `<deck>.pdfpc` beside it.
  - Notes render as Markdown, unless the file sets `disableMarkdown`.
- **Presenter view:**
  - Two layouts, slides first and notes first, switched with Alt+`v`.
  - Panels resize at their seams. The layout, the panel sizes and the notes size (Alt+`+`, Alt+`-`) persist.
  - The status bar shows the clock, elapsed and remaining time, the slide number, and the BLANK, FROZEN and LASER badges.
- **Timer:**
  - It starts on the first slide change or on Alt+`s`. Alt+`p` pauses it and Alt+`r` resets it.
  - The countdown comes from the notes file's `duration` or `endTime`, or from `--duration` or `--end-time`.
  - Remaining time turns amber at `lastMinutes` and red when time is up.
- **Navigation:**
  - One key table drives every action, and `?` shows it. Keys without a modifier navigate, and the rest sit behind Alt.
  - Arrows, Space, PageUp, PageDown and `hjkl` step through the slides. Home and End jump to either end.
  - `g`, a number and Enter go to that slide. `q` pressed twice quits.
  - Tab opens an overview of every slide.
  - `b` or `.` blanks the audience, and Alt+`f` freezes it. `f` toggles fullscreen for the window that got the key.
- **Laser:** Alt+`l` shows a red dot on both views where the mouse points at the current slide.
  A drag draws ink, which stays with its slide until Alt+`e` erases it.
- **Links:** on the presenter's current slide, a link to another slide goes there.
  Web and mail links open in the default browser, and so do links in the notes.
- **Start page:** `ppm` without a deck opens one.
  - It has a deck field with Open… and paste, and the five most recent decks.
  - A map of the monitors places the audience. Identify shows each other monitor's name on it.
  - Its timer fields follow the deck's notes until edited.
  - A deck on the command line that does not open shows the start page with the error.
- **Reload:** ppm reloads the deck and notes when their files change, and keeps the slide.
  A half-written PDF leaves the old deck up until a whole one arrives.
- **Warnings and log:**
  - The presenter view warns about a failed reload, ignored notes, and requested monitors that are not connected.
    A click copies a warning.
  - Each run logs to `$XDG_STATE_HOME/ppm/ppm.log`, and keeps the last run's log in `ppm.log.1`. Panics go there too.
- **Desktop:**
  - The screen stays awake during a talk.
  - Copy and paste go through the desktop's clipboard.
  - The interface uses the ProggyForever font, with square corners.
- **Packaging:**
  - A Nix flake builds ppm, with a desktop entry and a pixel `p` icon.
  - `ppm --install-desktop-entry` writes both for Cargo installs.

[unreleased]: https://github.com/ramirc0/pdf-presenter-mode/compare/v0.1.1...HEAD
[0.1.1]: https://github.com/ramirc0/pdf-presenter-mode/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/ramirc0/pdf-presenter-mode/tree/v0.1.0
