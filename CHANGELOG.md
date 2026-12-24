# Changelog

## 1.0.0 — unreleased

- Installed copies appear under "Open with" for images and comic archives, and
  own `.oxeye-collage` files. The default program for a format never changes. On
  macOS files opened from Finder now arrive in the window.
- Settings, reading progress, and collage files keep working across all 1.x
  versions, older and newer. A setting that a version does not know is ignored
  instead of resetting everything.
- `oxeye --version`.
- Release builds can sign for Windows and sign and notarize for macOS, and write
  package files for winget, Homebrew, and the AUR.

## 0.7.0 — unreleased

- GIF frames (`A`): delete, reorder, and retime frames, choose the size and
  whether it repeats, with undo and playback of the selection.
- Make a GIF from images: click previews, pick files, or add everything that
  follows in the folder. Images of another shape are shown whole between
  transparent edges. Always saved as a new file.
- A collage arrangement can be saved as an `.oxeye-collage` file and opened
  again. It names the images, relative to itself where possible.

## 0.6.0 — unreleased

- Rename the shown file with `F2`. An existing file is never replaced, and the
  name must keep a picture extension.
- Move the shown file to the system trash with `Delete`, always after a
  confirmation. The next picture is shown.
- New setting "Sort folders by": name, newest, oldest, largest, or smallest.
- Names with numbers now sort in counting order: `page2` before `page10`.
- AVIF pictures open: 8, 10 and 12 bit, transparency, grids, rotation, colour
  profiles, and HDR shown at normal brightness. They can be edited and saved in
  another format. Animated AVIF shows its still picture.

## 0.5.0 — unreleased

- Saved PNG, JPEG, and WebP files keep their colour profile, EXIF, and XMP. The
  orientation and size are corrected, and embedded previews are removed because
  they could still show what was cropped away.
- New setting "Photo details when saving": keep EXIF and XMP, or remove them
  (camera, date, location). The colour profile always stays.
- Pictures with a colour profile (Display P3, Adobe RGB, …) are shown in their
  real colours, also in thumbnails, collages, and on the clipboard.
- JPEG turns, flips, and crops along the block grid lose no quality: the stored
  data is rearranged instead of encoded again. The save dialog says when.
- Settings schema v5; older settings files are read as before.

## 0.4.0 — unreleased

- The interface now runs on GPUI instead of egui: Vulkan/OpenGL ES on Linux,
  Metal on macOS, Direct3D 11 on Windows. Features, shortcuts, settings, and
  reading progress carry over. File dialogs on Linux use the desktop portal.
- Collage (`G`): 2, 3, or 4 cells or your own columns, with gap, background,
  canvas shape and size. Each picture can be fitted, filled, zoomed, moved, and
  turned. Saves a new PNG/JPEG/WebP/BMP and never replaces a source picture.
- Animated GIFs can be edited: crop, rotate, and flip apply to every frame, and
  timing and looping are kept. Frames store only what changed. Colours stay
  exact up to 255; beyond that they are reduced, and the save dialog says so.
- Saving an animation as a still format asks first instead of quietly keeping
  one frame.
- Dragging right after entering crop draws a new selection.
- `Ctrl`/`Cmd`+`Q` also closes the window. Large folders and archives open
  without freezing the window.
- Undo and showing large images are several times faster.
- What the graphics stack reports now goes to stderr (`OXEYE_LOG=info` for more).
- Oxeye is now licensed under the WTFPL instead of MIT.

### Requirements

- macOS 12 or later (was 11). Building needs Rust 1.98.
- Linux needs a Vulkan driver, or EGL with OpenGL ES.

## 0.3.0 — 2026-11-18

- Lightweight, non-destructive editing for single static PNG/JPEG/WebP/BMP
  images: crop with Free/1:1/4:3/3:2/16:9/Original presets, 90° rotate, flip,
  and undo (up to 16 steps).
- Entering editing bakes the current display rotation into the preview once;
  exiting restores the original frame and direction. Previews reuse the normal
  tiled candidate pipeline.
- Save strategy: overwrite-first with an explicit confirmation naming the full
  path and target format, plus Save As through the native file dialog. Ctrl/Cmd+S
  overwrites; Ctrl/Cmd+Shift+S writes a copy.
- Format whitelist for writing: PNG, JPEG, WebP, BMP. GIF, TIFF, and ICO are
  read-only and editing is rejected instead of silently flattening animation or
  multi-page files; archive members can be edited but only saved as a copy.
- Atomic writes: same-directory temporary file, `sync_all`, inherited
  permissions, then atomic persist. Cancel or failure leaves the original bytes
  and permissions unchanged.
- Successful overwrite invalidates caches and reloads at turns=0:
  `Prefetcher::forget_paths`, page dimensions, thumbnails, then a fresh decode.
  Closing the window waits for a running image save.
- Settings schema remains v4 (editing state is transient).

### Limits

- GIF, TIFF, and ICO cannot be edited in this version. Animated GIF editing is
  not silently downgraded to a still frame; it is not implemented yet.
- Template-based collage is deferred.
- EXIF, ICC/XMP metadata, and animation are not preserved.
- WebP is written lossless only; photographic sources may become larger.
- JPEG overwrite is a lossy re-encode (default quality 90).
- The atomic write does not fsync the parent directory; a power loss immediately
  after rename may not guarantee persistence.
- macOS filesystem Unicode normalization (NFC/NFD) differences can make the same
  path look different when the source was deleted during editing.
- Reloading a large image tiles synchronously; undo replays from the base image,
  so both may stall briefly on very large images.
- Native visual and interactive acceptance of the editing UI remains unverified.

## 0.2.0 — 2026-11-18

- Read CBZ/ZIP, CBR/RAR, and CB7/7z archives as virtual image folders without
  extracting files to disk. RAR support uses pure-Rust `rars`; no UnRAR.
- Resume reading progress from `progress.json`, keyed by archive fingerprint,
  with a bounded recent-book store and atomic saves.
- Dynamic ComicLayout: single cover, automatic wide pages, and `W` to cycle the
  current page through Auto / Single / Spread.
- New `auto_wide` setting in schema v4, with v1–v3 migration.
- Package third-party notices in deb, AppImage, DMG, and MSI installers.

### Limits

- Archive reading is sequential; solid RAR/7z pages can require decoding
  predecessors. There is no arbitrary random access inside a solid block.
- Archive progress uses a length+mtime fingerprint; same-metadata replacements
  can miss. Encrypted and nested archives are not supported.
- Windows is unsigned (SmartScreen may warn); macOS is ad-hoc signed without
  Developer ID or notarization (Gatekeeper may block opening).
- Native installer UI and real macOS Intel hardware remain unverified; published
  release artifacts require the tag-only workflow.

## 0.1.0 — 2026-11-17

- Initial read-only image viewer: folder navigation, preview strip, tiled
  large-image rendering, zoom/pan, display rotation, fullscreen, and clipboard copy.
- Right-to-left Book mode, animated GIF playback, bounded neighbor preloading,
  persistent settings, and English/Simplified Chinese/Japanese UI.
- Installer definitions for Windows x64 MSI, macOS universal DMG, and Linux
  x86_64 deb/AppImage; MIT license.

### Limits

- No editing, saved rotation, automatic updates, or OS file-association setup.
- Windows is unsigned (SmartScreen may warn); macOS is ad-hoc signed, without
  Developer ID or notarization (Gatekeeper may block opening).
- Linux baseline: Ubuntu 22.04 / glibc 2.35. AppImage needs host OpenGL/EGL,
  X11/Wayland libraries, and a desktop portal; it is not a fully bundled runtime.
- Native installer smoke tests passed in the three-platform release dry-run
  (`workflow_dispatch` run 44086841142); artifacts are not publicly released.
