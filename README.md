# Oxeye

[English](README.md) | [简体中文](README.zh-CN.md) | [日本語](README.ja.md)

A lightweight desktop image viewer and editor built with Rust and GPUI. It focuses on fast folder browsing, large-image viewing, quick crop/rotate/flip edits, collages, and a minimal cross-platform UI.

## Features

- Fast folder browsing with a bottom preview strip.
- Read CBZ/ZIP, CBR/RAR, and CB7/7z archives as virtual folders without extraction.
- Large images shown with original detail, using tiled rendering.
- Zoom, pan, fit-to-window, actual size, 90° rotation, and fullscreen.
- Lightweight, non-destructive editing: crop with aspect presets, rotate, flip, and undo. The preview updates before anything is written.
- Overwrite the original with explicit confirmation, or use Save As for PNG/JPEG/WebP/BMP/GIF. Writes are atomic; a failed save leaves the original untouched.
- Edit animated GIFs: crop, rotate, and flip every frame at once, keeping timing and looping.
- Delete, reorder, and retime GIF frames, or make a GIF from images.
- Collages: 2, 3, or 4 cells or your own columns, with gap, background, and per-picture fit, zoom, and rotation. Arrangements can be saved and opened again.
- Read AVIF, including 10-bit and HDR pictures.
- Rename files, move them to the trash, and sort a folder by name, date, or size.
- Copy the current image to the clipboard.
- Right-to-left Book mode with paired pages, automatic wide-page detection, and `W` override.
- Resume reading progress in archives.
- Decoded neighbor preload for quicker navigation.
- Simple, uncluttered interface.
- Appears under "Open with" for its formats after installing, and never makes itself the default.

## Editing and saving

- Editing supports PNG, JPEG, WebP, BMP, and GIF images, including archive members (saved as a copy only). AVIF can be edited too, but only saved in another format. TIFF and ICO stay read-only; Oxeye rejects editing them instead of silently flattening a multi-page file.
- Edits to an animated GIF apply to every frame. GIF frames hold up to 255 colors here; frames with more are reduced, and soft transparency becomes hard. The save dialog says so.
- `G` opens a collage of the current picture and the ones after it. Drag to move a picture in its cell, scroll to zoom. A collage is always saved as a new file. "Save arrangement" writes an `.oxeye-collage` file instead, which names the images and opens like a picture.
- `A` shows a GIF as a row of frames, or starts one from the current image. Click a preview to add it after the selected frame; `Shift` selects several. The result is always a new GIF.
- Enter editing with `C`; the current display rotation is baked in once, and exiting restores the original image and direction. Crop presets are Free, 1:1, 4:3, 3:2, 16:9, and Original.
- `Ctrl`/`Cmd`+`S` overwrites the original only after a confirmation that names the full path and target format. `Ctrl`/`Cmd`+`Shift`+`S` writes a copy; an unknown extension is an error, not a guessed format.
- Overwriting uses a same-directory temporary file, `fsync`, and an atomic rename. Cancelling or failing a save leaves the original bytes and permissions unchanged.
- PNG, JPEG, and WebP files keep their color profile, EXIF, and XMP. The orientation is corrected and embedded previews, which could still show what you cropped away, are removed. Settings can remove EXIF and XMP (camera, date, location) instead. BMP and GIF cannot hold any of this; their colors are converted to sRGB.
- Rotating, flipping, or cropping a JPEG along its block grid (8 or 16 pixels) loses no quality at all, and the save dialog says when that applies. Other JPEG edits are re-encoded (quality defaults to 90). WebP is written lossless and may become larger.

## Roadmap

Everything up to 1.0.0 is done but not released yet. See [docs/roadmap.md](docs/roadmap.md) for details and current status.

## Download

Installers are distributed through [GitHub Releases](https://github.com/wang1zhen/oxeye/releases).
Windows MSI is unsigned and may trigger SmartScreen. The macOS DMG
(macOS 12 or later from 0.4.0) has only an ad-hoc
signature (no Developer ID/notarization): use right-click **Open** or allow it in System Settings if Gatekeeper blocks it.
Linux x86_64 packages target Ubuntu 22.04 / glibc 2.35 or newer; AppImage still needs
a host Vulkan driver (or EGL with OpenGL ES), X11/Wayland libraries, and a desktop portal.
Third-party notices: [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

## Quick start

```sh
cargo run --release --locked -- path/to/image.png
```

Without a path, Oxeye opens an empty window. Use Open, `Ctrl`/`Cmd`+`O`, or drop a file onto the window.

## Formats

- Writable after editing: PNG, JPEG, WebP, BMP, and GIF (animated too). Oxeye asks before saving an animation in a still format.
- Edited but saved in another format: AVIF.
- Read-only: TIFF and ICO.
- Archives: CBZ/ZIP, CBR/RAR, and CB7/7z are read as virtual folders without extracting files. Members can be edited into a new copy via Save As, but cannot be overwritten in place.
- Solid RAR/7z pages may require decoding earlier pages. Progress fingerprints use archive path, length, and modification time, so same-metadata replacements can be missed.

## Controls

| Action | Keys |
| --- | --- |
| Open | `Ctrl`+`O` / `Cmd`+`O` |
| Previous / next | `PgUp` / `PgDn` |
| Jump 10 files | `Up` / `Down` |
| Toggle Book mode | `M` |
| Toggle wide page | `W` |
| Fit / actual size | `1` or `9` / `0` |
| Zoom | `+`, `-`, or wheel |
| Copy image | `Ctrl`+`C` / `Cmd`+`C` |
| Rotate | `Ctrl`+`R` / `Ctrl`+`L` (`Cmd` on macOS); display rotation while viewing, image rotation while editing |
| Enter editing and crop | `C` |
| Apply / cancel crop | `Enter` / `Esc` |
| Flip horizontally / vertically | `X` / `Y` |
| Open / close collage | `G` |
| GIF frames | `A` |
| Rename | `F2` |
| Move to trash (with confirmation) | `Delete` (`Cmd`+`Backspace` also works on macOS) |
| Undo edit | `Ctrl`+`Z` / `Cmd`+`Z` |
| Save (overwrite, with confirmation) | `Ctrl`+`S` / `Cmd`+`S` |
| Save As | `Ctrl`+`Shift`+`S` / `Cmd`+`Shift`+`S` |
| Fullscreen | `F11` or `Alt`+`Enter` |
| Settings | `Ctrl`+`,` / `Cmd`+`,` |
| Quit | `Ctrl`+`W` or `Ctrl`+`Q` (`Cmd` on macOS) |

`Esc` closes Settings, then cancels a crop selection, then leaves editing, then cancels queued navigation, then leaves fullscreen. Full keyboard details: [docs/development.md](docs/development.md#keyboard-map).

## Build

Rust 1.98 or newer; the first build fetches GPUI from GitHub. Oxeye runs on Linux, macOS 12+, and Windows. Platform packages and build details are in [docs/development.md](docs/development.md#platform-prerequisites).
