# Roadmap

## Unreleased: 0.4.0

- The GPUI application replaces egui; there is one binary and no egui code or
  dependency left. Existing behaviour is kept. macOS now needs version 12.
- Template collage: 2/3/4-cell and custom column layouts, gap and background
  colour, per-cell fit/crop/rotate, export to a new file.
- Animated GIF editing: crop, rotate, and flip every frame, then palette
  quantization where needed and frame differencing.
- Undo and switching large images no longer stall the window, and CI opens a real
  window on all three platforms.
- Not tagged or released. The remaining checks need real hardware; see
  [development notes](development.md#verification).

## Unreleased: 0.5.0

- Saved PNG, JPEG, and WebP files keep EXIF, XMP, and the ICC profile, corrected
  for the edit. A setting removes EXIF and XMP instead.
- Pictures with an RGB profile are shown, previewed, and copied in their real
  colours.
- JPEG turns, flips, and crops along the block grid rearrange the stored data
  without encoding it again.

## Unreleased: 0.6.0

- Rename and move to trash, natural name order, and sorting by date or size.
- AVIF reading in pure Rust, without system libraries.

## Unreleased: 0.7.0

- A frames mode that rearranges a GIF or builds one from images.
- Collage arrangements as files.

## Unreleased: 1.0.0

- Optional "Open with" registration on all three systems.
- Settings, progress, and collage files are kept compatible across 1.x, held in
  place by files in `tests/fixtures/compat`.
- Signing, notarization, and store files are built into the release workflow.
  They wait for certificates and for the first published release; see
  [development notes](development.md#signing).

## Next

Nothing is planned after 1.0.0 yet.

## Released

**v0.3.0** — 2026-11-18

- Lightweight non-destructive editing for static PNG/JPEG/WebP/BMP: crop with
  aspect presets, rotate, flip, undo, and live preview through the existing
  tiled candidate pipeline.
- Overwrite-first saving with an explicit confirmation (full path, format,
  metadata loss), plus Save As. Writes use a same-directory temp file, `fsync`,
  inherited permissions, and atomic persist; failure leaves the original intact.
- Format whitelist for writing: GIF/TIFF/ICO stay read-only, while archive
  members can be edited but only saved as a copy.
- Overwrite cache invalidation chain (`Prefetcher::forget_paths` → page
  dimensions → thumbnail generation → reload at turns=0).
- Closing the window waits for a running image save; the edit session restores
  the original frame and display rotation on exit.
- CI for commit `e45d84e` passed on Linux, macOS, and Windows (run
  44790382290); commit `8dffff8` also passed (run 44321681029). Packaging
  dry-run 44321689650 uploaded all four 0.3.0 installers (deb 5,450,296 B;
  AppImage 8,317,432 B; DMG 11,259,563 B; MSI 4,608,000 B). The macOS job needed
  two reruns because `macos-latest` was not assigned for 15 minutes each time;
  the third attempt passed.
- Tag workflow 44790389886 built the four installers from `e45d84e` and created
  a draft Release with deb 5,451,408 B / AppImage 8,321,528 B / DMG 11,260,076 B
  / MSI 4,608,000 B plus `SHA256SUMS`; all four hashes verified locally.
- Native editing acceptance ran on a real window on 2026-11-21 (app-only KWin
  captures, XTEST keyboard, DPI 1.25). It verified the edit toolbar, crop layer,
  rotate/flip/undo pixels, the confirmation dialog, Enter never confirming, a
  real overwrite, the failure path, GIF refusal, CBZ members, tiny-image
  handles, and 560 pt wrapping. Four defects it found are fixed (crop zoom hint
  units, dialog path wrapping, footer gating while editing, hint-row overflow)
  and the tag was rebuilt afterwards.
- The Release is still a draft. Pointer-driven crop drag/resize, light theme,
  the native Save As dialog, and Windows/macOS GUI runs remain unverified;
  Windows is unsigned and macOS is ad-hoc signed.

**v0.2.0** — 2026-11-18

- Virtual archive reading for CBZ/ZIP, CBR/RAR, and CB7/7z without extracting to
  disk. RAR uses pure-Rust `rars`; no UnRAR.
- `progress.json` v1 resume keyed by archive fingerprint, with per-page
  Auto/Single/Spread overrides and a bounded recent-book store.
- Dynamic ComicLayout: single cover, automatic wide pages, and `W` manual
  override. Settings schema v4 adds `auto_wide`.
- Third-party notices packaged with deb, AppImage, DMG, and MSI.
- Dry-run workflow 44252633961 and tag workflow 44254035119 succeeded; CI for
  commit c5a4d99 passed on Linux, macOS, and Windows.
- Assets: deb 5,339,784 B; AppImage 8,194,552 B; DMG 10,799,039 B; MSI
  4,464,640 B; SHA256SUMS verified all four.
- Release: https://github.com/wang1zhen/oxeye/releases/tag/v0.2.0
- Native archive/wide-page visual and interactive acceptance remains
  unverified; Windows is unsigned and macOS is ad-hoc signed.

**v0.1.0** — 2026-11-17

- Rust + egui/eframe viewer.
- Folder browsing, tiled large images, zoom/pan/fit/actual, rotation, fullscreen.
- Clipboard copy, Book mode, preview strip, bounded preload, settings.
- GIF animation, English/Simplified Chinese/Japanese UI.
- Windows MSI, macOS universal DMG, Linux deb/AppImage.
- Release: https://github.com/wang1zhen/oxeye/releases/tag/v0.1.0

## Deliberately out of scope

- Full layer editor, filters/color grading, video, cloud sync, plugin system.
- Automatic updates, and becoming the default program for a format.
- CBR writing/compression, encrypted archives, PDF, nested archives.
- Traditional Chinese remains unsupported; the UI and README are available in
  English, Simplified Chinese, and Japanese.

## Known limits

- TIFF and ICO cannot be edited. Archive members can only be saved as a copy,
  and AVIF only in another format.
- Crop, rotate, and flip apply to every GIF frame. The frames mode keeps all
  frames in memory, at most 512 MiB, and images in it at most 1280 px.
- JPEG edits off the block grid, and all edits of progressive JPEGs, are lossy
  re-encodes. WebP is lossless-only and may grow.
- Colours are shown as sRGB whatever the monitor's own profile says. CMYK and
  grey profiles are ignored.
- The atomic write does not fsync the parent directory, so a power loss right
  after rename may not guarantee persistence.
- macOS Unicode normalization (NFC/NFD) differences can defeat path identity
  checks when the source disappeared during editing.
- Archive reading is sequential; solid RAR/7z pages may require decoding
  predecessors. No arbitrary random access within a solid block.
- Length+mtime archive fingerprints can miss same-metadata replacements.
- Per-image, thumbnail, preload and progress limits are not a whole-process
  RSS cap.
- Native GUI interaction on Windows and macOS is
  not verified.
- Clipboard backend success cannot be detected; failed copies are silent.
