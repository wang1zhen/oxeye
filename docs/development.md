# Development notes

Architecture and acceptance notes for Oxeye's Rust + GPUI implementation.
Dependencies are pinned by `Cargo.lock`; no vendored sources are required.
Results that belong to a past release live in the [changelog](../CHANGELOG.md)
and the [roadmap](roadmap.md).

## Pinned versions

| Crate | Version | Notes |
| --- | --- | --- |
| `gpui`, `gpui_linux`, `gpui_macos`, `gpui_windows` | zed `610ea4b8` (v1.30.2) | Window, input, layout, painting |
| `arboard` | `3.7.0` | Image clipboard; GPUI's Linux clipboard is text only |
| `image` | `0.25.10` | Decoding, EXIF orientation, limits, still encoding |
| `moxcms` | `0.8.1` | Colour profile conversion; `image` uses it too |
| `gif` | `0.14.2` | GIF metadata, frame counting, and encoding |
| `color_quant` | `1.1.0` | NeuQuant palettes for GIF frames over 255 colours |
| `zip` | `9.7.0` | CBZ/ZIP virtual archive reading |
| `rars` | `0.13.0` | Pure-Rust CBR/RAR reading; no UnRAR |
| `sevenz-rust2` | `0.25.0` | CB7/7z virtual archive reading |
| `log` | `0.4.35` | Receives GPUI warnings and errors |
| `sys-locale` | `0.3.2` | One-time OS locale lookup |
| `serde`, `serde_json` | `1.0.229`, `1.0.154` | Settings persistence |
| `dirs` | `5.0.1` | User config directory |
| `re_rav1d` | `0.1.3` | AV1 decoding for AVIF, without assembly |
| `unicode-segmentation` | `1.13.3` | Caret steps in the name field |
| `libc`, `objc2-foundation`, `windows` | `0.2.189`, `0.3.2`, `0.62.2` | The trash of each system |
| `tempfile` | `3.27.0` | Same-directory atomic settings and image saves |

GPUI comes from the Zed repository by commit, so the first build needs network
access to GitHub. The per-OS crates are named directly instead of through
`gpui_platform`, which keeps its web backend out of the lockfile. The package
declares `rust-version = "1.98"`; packaging and CI use **1.98.1**, the toolchain
Zed pins at that commit.

## Module map

- `main.rs` — argument handling, the stderr log (`OXEYE_LOG=info` for more),
  and the module list.
- `app.rs` — the framework-free application core: actions, keyboard, navigation
  transactions, gestures, editing, saving, closing. Its tests are in
  `app/tests.rs`.
- `host.rs` — what the core needs from a window: repaint requests, frame number,
  pixel density, and a queue of commands (close, fullscreen, clipboard,
  dialogs).
- `app/ui.rs` — the GPUI shell: builds the views, forwards input, runs the
  queued commands. The only module that names GPUI types.
- `app/collage_mode.rs` — collage state, input, and background work.
- `app/collage_file.rs` — the `.oxeye-collage` file.
- `app/frames_mode.rs` — GIF frames: selection, order, delays, undo, saving.
- `collage.rs` — collage layout, placement, and rendering.
- `avif.rs` — AVIF container, grids, alpha, colour conversion, and HDR tone curve.
- `trash.rs` — the system trash: FreeDesktop on Linux, `NSFileManager` on macOS,
  `ITransferSource` on Windows.
- `text_field.rs` — one line of editable text with input-method composition.
- `app/file_actions.rs` — rename and move to trash: dialogs, work, results.
- `metadata.rs` — colour profiles, EXIF, and XMP. Frames keep the file's own
  colours; `Metadata::convert` makes them sRGB where they leave it (tiles,
  thumbnails, clipboard, collage, BMP, GIF).
- `jpeg.rs` — lossless JPEG turns and crops on the stored coefficients. Baseline,
  single-scan files only; everything else falls back to encoding. The source
  file is hashed when decoded, so a file that changed since is never used.
- `parallel.rs` — splits one large buffer across threads.
- `gif_export.rs` — animated GIF encoder: changed rectangles, transparency for
  unchanged pixels, exact or quantized palettes.
- `model.rs` — bounded image reads, static decode, GIF preflight/composition,
  EXIF orientation, format detection, source limits.
- `edit.rs` — edit session: base/preview, bounded op stack, crop/rotate/flip
  pixels, aspect fitting, memory-budget validation, and the `Pose`
  that all edits reduce to.
- `export.rs` — writable-format detection, encoding, atomic overwrite,
  permission inheritance.
- `source.rs` — virtual `SourceRef` files/archive entries, ZIP/RAR/7z catalogs,
  archive fingerprints, and bounded entry reads.
- `progress.rs` — `progress.json` v1 resume store and per-page layout overrides.
- `comic.rs` — dynamic Book layout with cover, wide-page, and manual overrides.
- `preload.rs` — one-worker nearest-first decoded-neighbor cache, promotion,
  cancellation, Weak identity bookkeeping.
- `settings.rs` — schema v5, migration, validation, atomic save, locale
  resolution.
- `navigation.rs` — file navigation math and the sequential navigation queue.
- `ui_state.rs` — selected index, horizontal direction, spread coverage.
- `thumbnails.rs` — bounded preview worker and still-thumbnail cache.
- `thumb_ui.rs` — preview-strip layout and reveal math.
- `spread_playback.rs` — independent GIF clocks for up to two Book pages.
- `viewer.rs` — tile layout, projection, and playback math.
- `ui_text.rs` — English, Simplified Chinese, and Japanese catalogs.

## Decoding and GIF composition

- The selected path is made absolute without resolving symlinks. Navigation
  keeps the selected file's directory and stored name.
- Encoded files are read into a bounded snapshot before decoder construction,
  because some decoders copy their whole input before honoring limits. The
  supported-extension filter applies to the selected path; format dispatch
  follows file contents.
- Static decodes set dimensions/allocator limits, inspect EXIF orientation, and
  validate the oriented dimensions and final RGBA size. Static media becomes
  one zero-delay frame in `LoopMode::Once`.
- GIF preflight uses the `gif` crate directly to read loop metadata and count
  frames without trusting the container. The compositor then produces full
  logical-screen RGBA frames. Zero delays normalize to 10 ms. A GIF is limited
  to 2,048 frames and 256 MiB of retained RGBA; exceeding either limit rejects
  the whole animation instead of truncating it.
- Cancellation is checked before/after decode and between GIF frames. A single
  static decode cannot be interrupted mid-flight. These are per-image bounds,
  not a whole-process memory guarantee.

## Keyboard map

`src/app.rs` is the source of truth; `README.md` mirrors the user-facing
bindings.

- `Ctrl`/`Cmd`+`O` opens, `Ctrl`/`Cmd`+`,` opens Settings, and `Ctrl`/`Cmd`+`W`
  or `Q` closes the window. On macOS the command modifier substitutes for Ctrl on
  those bindings, plus rotate `R`/`L`.
- `PgUp`/`PgDn` choose previous/next image, or previous/next spread in Book
  mode. `Up`/`Down` jump 10 files, clamp at the ends, and normalize to a spread
  in Book mode. `Home`/`End` jump to the first/last image.
- `Left`/`Right`: Single mode pans horizontally when possible, otherwise goes
  previous/next. Book mode always navigates spreads in the configured
  direction. `Space` pans down when possible, otherwise Single next / Book next
  spread.
- `M` toggles Single/Book (without Shift); `P` controls GIF playback.
- `Ctrl`/`Cmd`+`C` copies the current image. Single mode writes the current
  full-resolution displayed frame with display rotation; GIFs copy the current
  frame. Book mode writes both visible pages left-to-right with a transparent
  gap, capped at 256 MiB; if the composite exceeds the cap it falls back to the
  selected page with a localized notice.
- `1`/`9` fit, `0` actual size, `+`/`-` zoom, `Ctrl`/`Cmd`+`R`/`L` rotate,
  `F11` or `Alt`+`Enter` fullscreen, and drag or `Alt`+drag pans. While editing,
  `R`/`L` rotate the image itself (an edit op), not the display.
- `C` enters editing and starts crop mode; in edit mode it starts crop again
  without creating a new session. `Enter` applies the crop, `Esc` cancels it.
- `X`/`Y` flip horizontally/vertically; `Ctrl`/`Cmd`+`Z` undoes the last edit.
  `Ctrl`/`Cmd`+`S` opens the overwrite confirmation; `Ctrl`/`Cmd`+`Shift`+`S`
  opens Save As. Enter never confirms the overwrite dialog; use the button, or
  `Tab` to it and press `Space`.
- `G` opens and closes the collage. Inside it, drag moves the picture in a cell,
  the wheel zooms it, and `Ctrl`/`Cmd`+`S` saves a new file.
- `A` opens and closes the GIF frames. Inside: arrows select, with `Shift` a
  range; `Ctrl`/`Cmd`+`Left`/`Right` move, `Delete` deletes, `+`/`-` retime,
  `Space` plays, `Ctrl`/`Cmd`+`A` selects all, `Z` undoes, `S` saves, `O` adds.
- `F2` renames the shown file and `Delete` moves it to the trash, both through a
  dialog; on macOS `Cmd`+`Backspace` works too. Not while editing, and not for
  archive members. The trash dialog starts on Cancel.
- `Escape` closes Settings first, then cancels a crop selection, then leaves the
  edit session (discarding unsaved edits), then cancels queued navigation, then
  leaves fullscreen. It never quits the app.
- During an edit session, navigation, preview-strip clicks, Book `M`, wide `W`,
  and drag-and-drop opening are ignored. Zoom/pan, `Ctrl`/`Cmd`+`C`
  (copies the committed preview), fullscreen, and closing remain available.

## Archive sources

- A `SourceRef` is either a filesystem file or an archive member carrying
  archive path, length/mtime fingerprint, format kind, entry index/name/size,
  and CRC. Archive names are labels, never filesystem paths.
- `source.rs` recognizes `.cbz`/`.zip`, `.cbr`/`.rar`, and `.cb7`/`.7z`.
  `zip 9.7.0`, pure-Rust `rars 0.13.0`, and `sevenz-rust2 0.25.0` scan image
  entries without extracting anything to disk. No UnRAR or native RAR code is
  linked.
- Catalog limits: at most 20,000 image entries, 16 MiB of archive metadata,
  256 MiB of archive work/output/workspace, and a 128 MiB RAR dictionary.
  Extracted entry bytes are also bounded by the model's per-image read cap.
- Reads reopen the archive, verify the fingerprint and entry identity, and
  stream the entry into the bounded decoder. Solid RAR/7z members may require
  earlier pages to be decoded; there is no arbitrary random access inside a
  solid block.
- Fingerprints are archive path + length + modification time. A replacement
  preserving both can miss changes; entry metadata checks catch most but not
  all unchanged-member substitutions.

## Third-party notices

[THIRD_PARTY_NOTICES.md](../THIRD_PARTY_NOTICES.md) lists every crate linked
into the release binaries on any supported platform. Regenerate its table when
`Cargo.lock` changes, with `python3 packaging/notices.py`; CI checks it. No linked crate is GPL-only: the `gpui*` crates are
Apache-2.0, unlike the Zed editor itself. It also points to
the RAR fixture provenance and license under `tests/fixtures/archives/`; no
UnRAR or native RAR code is included. The application LICENSE is WTFPL. The
notice file is packaged in deb/AppImage docs, DMG `Resources`, and the MSI as a
separate single-file component.

## Reading progress

- `progress.json` version 1 lives in the user config directory. Reads are
  capped at 1 MiB, saves are atomic and serialized, and the store keeps at most
  200 recently read books.
- Records store a native path unit plus archive fingerprint, entry index/name,
  last-read time, and per-page `Auto`/`Single`/`Spread` overrides. Opening an
  archive resumes the stored entry when the fingerprint still matches; ordinary
  folder images do not resume a stored position.
- A fingerprint change ignores stale resume data and removes old overrides.
  Corrupt or oversized progress files warn and are not auto-saved until the
  user acts on a valid store.
- `W` cycles the current page Auto → Single → Spread → Auto, persists the
  override, and refreshes the Book layout. The cover remains single even with a
  forced Spread.

## Book layout and whole-spread transaction

- Source file order never changes. Book mode treats page 1 as a cover shown
  alone, then pairs right-even / left-odd pages, with a final single page when
  the count is odd. For six files: 1; right 2 / left 3; right 4 / left 5; 6.
- Layout is dynamic. `auto_wide` (default on) shows a page alone when it is
  wider than tall and `width * 5 > height * 6`; otherwise pages pair. `W`
  overrides the current page for the next layout. Dimension probes are lazy and
  limited to the current/neighbor range; the cover is always single.
- Every entry point normalizes the current file to its containing spread.
  Opening a page lands on that spread and keeps the clicked page as the anchor.
- The joint canvas top-aligns pages with different heights and keeps a shared
  gap. Fit/Actual size, zoom, pan, and rotation apply to the spread as one
  canvas.
- A Book preparation loads both visible pages before committing. The previous
  good pages stay visible until the whole spread is ready; partial or failed
  page work does not replace them. Candidate and GPU retirement follow the
  whole-spread transaction, not individual page uploads.
- Both Book pages may animate GIFs with independent clocks. Switching reading
  modes does not freeze Book GIFs.

## Spread playback

- Each visible page owns a `Playback` built from its `PageTiming`. Static pages
  have no clock, and invalid page indices fall back to page 0.
- Finite loop metadata means additional repetitions after the first
  play-through. Pause preserves elapsed positions; resume continues only
  unfinished clocks, so a finished page stays on its last frame. `restart_all`
  explicitly recreates every animated clock from frame 0.
- The group reports per-page frames, the earliest next deadline, whether any
  page is playing, and whether every animated page has finished. `P` controls
  the group in Book mode and the single animation in Single mode.

## Editing and export

- Editing is a temporary session over one static frame. The current display
  rotation is baked into the session base once on entry (`0/90/180/270` quarter
  turns), and `rotation` is zeroed so crop math always works in displayed
  orientation. Exiting restores the original media, tiled frame, and full
  rotation; the baked base is never treated as the on-disk original.
- Any mix of crops, turns, and flips equals one rectangle of the original in one
  of eight orientations. The session stores that `Pose` for each of up to 16
  steps and makes every preview in one multi-threaded pass from the untouched
  original, so undo costs the same as any other step (about 20 ms for 64
  megapixels). It holds at most three full RGBA buffers.
- Previews are wrapped as a single-frame `LoadedMedia` and committed through the
  existing `prepare_frame` → candidate → `commit_candidate` pipeline, so
  textures, dimensions, fit/pan, fullscreen, and normal viewing paths behave like
  ordinary images. Preview commits use `loaded=false`: they do not record
  reading progress or page dimensions.
- Overwrite/Save As use the pure `export.rs` API. The writable whitelist is
  PNG/JPEG/WebP/BMP/GIF; TIFF/ICO are rejected for editing instead of silently
  flattening. Archive members can be edited but only saved as a copy, never
  written back into the archive. Overwrite is same-directory temp file +
  `sync_all` + inherited permissions + atomic persist; cancel or failure leaves
  the original bytes unchanged.
- An animated GIF is edited on one frame and saved whole. Saving repeats the
  session's `Pose` on every composited frame, one at a time, and keeps delays and the loop count. `gif_export.rs`
  then stores only the rectangle that changed since the previous frame, with
  unchanged pixels transparent. All frames share one exact palette when the
  animation has at most 255 colours; otherwise each frame gets its own, exact
  when possible and NeuQuant without dithering when not. The confirmation says
  that colours may change. Saving an animation in a still format writes the
  shown frame, and asks first.
- `Ctrl`/`Cmd`+`S` always opens a confirmation (full path, format, and what
  will be lost). Enter never confirms; the pressed-Enter events are stripped
  before the modal's buttons are built. JPEG quality is adjustable (40–100,
  default 90). WebP is lossless-only and warned as potentially larger.
- Saving runs on one worker thread and is polled by the UI; a second save is
  refused while one is running. Closing the window is deferred while an image
  save runs and is re-requested only after a successful result. Save As onto the
  frozen source path is routed through the overwrite transaction; an unknown
  extension is an error.
- After a successful overwrite the disk is the only truth:
  `Prefetcher::forget_paths` drops cached pixels/dimensions (and marks in-flight
  decodes forgotten/epoch-invalid), the saved page index is removed from
  `page_dimensions`, thumbnail generation advances and caches clear, then the
  file is re-decoded and reloaded at turns=0. Applying the pre-edit rotation here
  would rotate the already-saved pixels a second time.
- Book restore after editing uses the existing `load` path; a Book spread is
  rebuilt as a whole at turns=0, so only the edited page is guaranteed to carry
  the intended orientation. A layout-correction reload carries the turns of the
  just-prepared frame; ordinary navigation still loads at 0.
- Known limits: the atomic write does not fsync the parent directory; macOS
  NFC/NFD normalization is outside path identity checks.

## Collage

- `collage.rs` is pure: columns with a cell count each (up to 6 × 6), a canvas
  shape and size, a gap, and a background. Each cell has a placement: fit or
  fill, zoom up to 8×, centre, and quarter turns. Cells tile the canvas exactly;
  rounding never leaves a seam.
- The first visit takes the current picture and the ones after it. The preview
  uses copies of at most 1,024 px per side, so arranging stays quick; saving
  decodes each source again at full resolution.
- Decoding, archive listing, preview, and saving run on background threads.
  Changes made while a preview renders mark it stale and are drawn next.
- A collage is always a new PNG/JPEG/WebP/BMP file. It refuses to replace any of
  its own source pictures, and any missing picture fails the whole save.
- The arrangement survives leaving the mode. To keep it longer, it can be saved
  as `.oxeye-collage`: versioned JSON with the layout and the path of each
  picture, relative with `/` when the picture is in the same folder or below.
  Unknown versions and values are refused. Such a file opens like a picture.

## GIF frames

- Every frame is held decoded, so saving never reads a source again and undo is
  only a list of references. Still pictures are shrunk to 1,280 px when added.
- The first frame sets the shape of the GIF. Others are fitted inside it, with
  transparent edges.
- Frames that keep their size share one exact palette when it has at most 255
  colours, as in GIF editing; otherwise each frame brings its own.

## Prefetch

- Defaults are 5 previous, 5 next, and a 256 MiB decoded-pixel budget. Counts
  are 0–50 per direction; the budget is 0–2,048 MiB. Zero counts disable that
  side, and a zero budget disables prefetch entirely.
- Fill order is nearest first, alternating next and previous at each distance,
  without folder wrap. Counts and decoded bytes both limit retention.
- Both visible Book pages are excluded from speculative ownership, as are the
  current Single image, candidates, GPU textures, temporary decode buffers, and
  the foreground reservation. The budget is not an RSS cap.
- One worker performs at most one speculative decode. Results carry the
  original length + modification-time identity. Cache, reservation, and joined
  handoff use strong decoded entries; delivered/previous identity memory is
  Weak, so abandoned history cannot retain pixels.
- Foreground-token validation and reservation/target promotion are atomic under
  the prefetch state mutex. Whole-spread candidate commit and GPU retirement
  remain UI-thread responsibilities outside that mutex.
- GIF playback pauses new speculative and thumbnail work. Metadata identity is
  path + length + modification time; a replacement preserving both can be
  missed.

## Settings

- Settings are stored at `dirs::config_dir()/oxeye/settings.json`. The file is
  capped at 64 KiB, must use flat schema version 5, and every field is
  validated. A file from a newer major version falls back to defaults with a
  warning.
- **Compatibility across 1.x.** `settings.json` stays at version 5,
  `progress.json` and `.oxeye-collage` at version 1. Fields are only added, and
  always optional. Unknown fields are ignored, and an unknown choice reads as the
  default one, so an older 1.x can use a newer file; it drops what it does not
  know when it saves. The files in `tests/fixtures/compat` must never change.
- Version-1 through version-3 files migrate by preserving existing custom cache
  and reading values; missing newer fields take defaults, including
  `auto_wide = true`. Loading never rewrites the file. A migrated file is
  written as v5 only on an explicit save.
- Fields: `before`, `after`, `memory_mib`, `thumbnails_visible`,
  `reading_mode`, `comic_arrow_direction`, `auto_wide`, `keep_details`,
  `folder_order`, and `language`.
- Saves validate first, write and sync a same-directory `tempfile`, then persist
  atomically. Serialization prevents an older result from winning, and a failed
  save keeps the previous file.
- Apply persists immediately; Cancel discards the draft; Restore defaults edits
  the draft only. Changing Reading mode reloads the containing view; changing
  Book direction only saves the setting. A successful save notice clears after
  about two seconds behind a generation guard; errors stay until dismissed. The
  delayed window-close gate waits for the serialized save.

## Thumbnails

- The preview strip requests only visible cells plus a small margin. The cache
  budget is 32 MiB with at most 512 entries; thumbnails are at most 160×120 and
  never upscale.
- Thumbnails are still images: borrow a prefetched still entry first, otherwise
  decode a still/first frame. No full-resolution frame is retained.
- Cache pixels may survive context changes, but `get` exposes only entries the
  worker revalidated for the current epoch; invalid or missing entries return a
  placeholder instead of stale pixels.
- Display textures cover only visible cells and are explicitly retired. There is
  no numeric GPU byte budget. This is separate from prefetch and is not RSS.

## Language

- `ui_text.rs` provides app-authored catalogs for English, Simplified Chinese,
  and Japanese. File names, paths, format names, key names, and raw technical
  diagnostics remain untranslated.
- `Automatic` resolves the OS locale once at startup with `sys-locale`; there is
  no live language watch. `en*` maps to English, `ja*` to Japanese, and `zh`,
  `zh-CN`, `zh-SG`, or `zh-Hans*` to Simplified Chinese.
- `zh-Hant` and unsupported locales map to English. Traditional Chinese is not
  provided. The README is available in English, Simplified Chinese, and Japanese.

## Tiling and GPU limits

- Source images are capped at 65,535 pixels per side and 256 MiB each for
  encoded input, decoded data, and final RGBA.
- Display textures use at most `min(4_096, renderer.max_texture_side)` pixels
  per side, with a 1-pixel filtering gutter. This is a texture bound, not a
  source cap; large images keep full resolution.
- Only visible cells upload textures, and retired textures are released
  explicitly. Renderer upload errors are reported but cannot be recovered by a
  retry path.
- GPUI renders with Vulkan (or OpenGL ES through EGL) on Linux, Metal on macOS,
  and Direct3D 11 on Windows.
- GPUI rounds partial images to whole texels, so tiles are painted at their full
  bounds inside a clip instead of being cropped.

## Verification

```sh
cargo fmt --all -- --check
cargo test --locked --all-targets
cargo clippy --locked --all-targets -- -D warnings
bash -n packaging/linux/package.sh
bash -n packaging/macos/package.sh
cargo build --locked --release
```

`a_file_goes_to_the_real_trash` is ignored because it leaves a file in the trash;
CI runs it on all three systems. The two ignored real-input tests are explicit:

```sh
export OXEYE_TEST_IMAGE_ROOT=/path/to/local/images
cargo test --locked real_input_images -- --ignored --nocapture
cargo test --locked real_input_preload -- --ignored --nocapture
```

Status of the unreleased 1.0.0 tree (2026-12-25):

- Formatting, strict Clippy, 428 tests, and the release build pass on Linux.
  Clippy also passes for Windows x64 and macOS arm64 when cross-checked.
- CI passes on Ubuntu, Windows, and macOS, including a real window and the real
  trash (run 51683083568, commit `a14471f`).
- The release dry run built and checked all four installers and wrote the store
  files (run 51683082814). Nothing was signed; the signing steps have never run.
- Driven with synthetic input on Xvfb, a throwaway KWin session, native Wayland,
  and Xwayland: every mode, saving through the KDE file dialogs, light and dark
  themes, 1.5x scaling, the 560 x 360 minimum window, and all three languages.
- Not verified: using the program by hand on Windows or macOS, file drop, input
  methods in the rename field, and a physical GPU/monitor session.

## Platform prerequisites

- Linux: Wayland or X11, a Vulkan driver (or EGL with OpenGL ES), and a desktop
  portal for file dialogs. Building needs `build-essential`, `pkg-config`, and
  the fontconfig, xkbcommon (core/X11), Wayland, and X11/XCB (render/shape/xfixes)
  development packages.
- Windows: the MSVC Rust toolchain and Windows SDK (its `fxc` compiles shaders).
- macOS 12 or later: Xcode with the Metal compiler. Xcode 26 ships it as a
  separate download (`xcodebuild -downloadComponent MetalToolchain`).

## Packaging

Release builds use Rust **1.98.1** with `--locked`; install that toolchain before
running a packaging script. Run each script on its native OS from a checkout
containing `assets/icons/oxeye-{1024,512,256}.png` and `assets/icons/oxeye.ico`.
Build tools and installer definitions are separate from application source.

| Platform | Command | Tools |
| --- | --- | --- |
| Linux x86_64 | `bash packaging/linux/package.sh` | Ubuntu 22.04, cargo-deb **3.8.0**, appimagetool **1.9.1**, type2-runtime **20251108**, curl, dpkg tools |
| macOS universal | `bash packaging/macos/package.sh` | Xcode CLI tools: lipo, sips, iconutil, codesign, hdiutil; arm64 + x86_64 Rust targets |
| Windows x64 | `pwsh -File packaging/windows/package.ps1` | MSVC/Windows SDK (including dumpbin), .NET SDK **8.0.408** in CI, WiX **7.0.1**, WixToolset.UI.wixext **7.0.1** |

Scripts keep cargo-deb, WiX executables, and AppImage downloads in `.tools/`;
AppImage tool/runtime downloads are SHA-256 checked. Windows tooling explicitly accepts
the user-approved WiX 7 EULA/OSMF terms with `--acceptEula wix7`. WiX 7 retains
the `http://wixtoolset.org/schemas/v4/wxs` XML namespace; this is not WiX 3
authoring. Keep the checked-in MSI UpgradeCode unchanged between releases.

Outputs in `dist/`:

- `oxeye-<version>-windows-x86_64.msi` — per-machine Program Files install, Start
  Menu shortcut, WTFPL license UI, and separate single-file third-party notices
  component. Static CRT build; dumpbin checks for VC++ runtime imports.
- `oxeye-<version>-macos-universal.dmg` — `Oxeye.app` plus `/Applications` link,
  macOS 12.0 minimum, hardened runtime, ad-hoc signed unless
  [signing](#signing) is set up; `Resources/` contains `LICENSE` and
  `THIRD_PARTY_NOTICES.md`.
- `oxeye-<version>-linux-amd64.deb` — binary, desktop entry, icons, copyright,
  `/usr/share/doc/oxeye/THIRD_PARTY_NOTICES.md`, and explicit
  Vulkan/EGL/Wayland/portal dependencies.
- `oxeye-<version>-linux-x86_64.AppImage` — thin AppDir with LICENSE and third-party
  notices under `usr/share/doc/oxeye`; preserves the caller's working directory
  for relative image paths. Needs host graphics and portal libraries; does not
  bundle graphics drivers or promise arbitrary-distro compatibility.

Linux binaries use Ubuntu **22.04 / glibc 2.35** as their build baseline.

### File types

Every installer offers Oxeye for its formats without becoming the default: MIME
types in the desktop entry, `OpenWithProgids` and `Capabilities` in the MSI, and
the `Alternate` handler rank in `Info.plist`. Only `.oxeye-collage` belongs to
Oxeye. macOS delivers files as events, which `app/ui.rs` turns into the same call
as a dropped file.

### Signing

Without the values below Windows is unsigned and may trigger SmartScreen, and
macOS Gatekeeper asks for approval in System Settings. The packaging scripts sign
as soon as they exist in the repository's Actions settings.

| System | Needs | Secrets | Variables |
| --- | --- | --- | --- |
| Windows | Azure Artifact Signing account and an app registration with the *Certificate Profile Signer* role | `AZURE_TENANT_ID`, `AZURE_CLIENT_ID`, `AZURE_CLIENT_SECRET` | `AZURE_SIGNING_ENDPOINT`, `AZURE_SIGNING_ACCOUNT`, `AZURE_SIGNING_PROFILE` |
| macOS | Apple Developer Program: a *Developer ID Application* certificate and an App Store Connect API key | `MACOS_CERTIFICATE` (`.p12`, base64), `MACOS_CERTIFICATE_PASSWORD`, `MACOS_NOTARY_KEY` (`.p8`, base64), `MACOS_NOTARY_KEY_ID`, `MACOS_NOTARY_ISSUER` | |

Neither path has run yet, because no certificate exists.

### Stores

`packaging/stores.py` writes the files for winget, Homebrew, and the AUR from the
finished installers. The release workflow keeps them as the `store-files`
artifact. After the release is public (they point to its downloads):

- winget: copy `winget/manifests` into a fork of `microsoft/winget-pkgs` and open
  a pull request.
- Homebrew: put `homebrew/Casks/oxeye.rb` into the repository
  `wang1zhen/homebrew-tap`; then `brew install --cask wang1zhen/tap/oxeye`. The
  official repository only takes notarized apps.
- AUR: push `aur/PKGBUILD` and `aur/.SRCINFO` to `oxeye-bin`.

### Installer verification and release flow

The version appears in `Cargo.toml`, the three packaging scripts, `Info.plist`,
`main.wxs`, and `release.yml`; change them together.
`python3 packaging/notices.py` refreshes the list of linked crates.

`.github/workflows/release.yml` builds on Ubuntu 22.04, macOS, and Windows with
pinned Rust/tools/Actions. It checks deb metadata/install/remove and bundled
notices, AppImage extract-and-run under Xvfb without FUSE (`packaging/smoke.py`
checks the drawn pixels) plus notices, DMG
integrity/mount/universal architectures/signature plus notices and a picture
opened the way Finder does it, and MSI silent install/uninstall/Start Menu/
"Open with" registration/executable DLL imports plus notices.
Installer execution does not replace interactive GUI or real-hardware checks; no
macOS Intel hardware run, Gatekeeper/SmartScreen approval, or installer UI
verification has been performed.

Use `workflow_dispatch` for a dry run; it uploads Actions artifacts
**without creating a Release**. After successful smoke tests and independent
review, push the `v<version>` tag for the tag-only publish job. The tag must match
Cargo.toml. The publish job requires exactly four installers, writes
`SHA256SUMS`, and runs `gh release create --verify-tag --draft --generate-notes`;
it never publishes automatically. Check downloads with
`sha256sum --check SHA256SUMS` (Linux), `shasum -a 256` (macOS), or
`Get-FileHash -Algorithm SHA256` (PowerShell). Only after user review should a
maintainer run `gh release edit v<version> --draft=false`.

## CI

- `.github/workflows/ci.yml` runs format, check, tests, strict Clippy, and a
  release build on Ubuntu, macOS, and Windows. Then `packaging/smoke.py` opens a
  picture in a real window, checks that it is on the screen, and keeps the
  screenshot as an artifact.
- The workflow uses `macos-15` because its Xcode still includes the Metal
  compiler GPUI's build needs.

## Known limits

- TIFF and ICO cannot be edited. Archive members can only be saved as a copy,
  and AVIF only in another format.
- GIF has no partial transparency, so soft edges become hard.
- JPEG edits off the block grid, and all edits of progressive JPEGs, are lossy
  re-encodes. WebP is lossless-only and may grow.
- Everything is shown as sRGB; the monitor's own profile is not used. CMYK and
  grey profiles are ignored and not written back.
- The atomic write does not fsync the parent directory, so a power loss right
  after rename may not guarantee persistence.
- macOS Unicode normalization (NFC/NFD) differences can defeat path identity
  checks when the source disappeared during editing.
- No OS-level decode priority and no interruptible single static decode.
- File identity is length + modification time; same-metadata replacements and
  metadata-identical symlink retargets can be missed.
- Per-image, thumbnail, and prefetch bounds are separate and are not a
  process-wide RSS cap.
- Archive reading is sequential; solid RAR/7z pages may require decoding
  predecessors. No arbitrary random access exists inside a solid block.
- Archive fingerprints are length + modification time; same-metadata
  replacements can be missed. Encrypted and nested archives are unsupported.
- Renderer upload errors cannot be recovered by retry.
- GPUI shows an empty X11 window with the software Vulkan driver of Mesa 23.2
  (Ubuntu 22.04). Without a GPU, Oxeye therefore uses OpenGL ES on X11; set
  `VK_DRIVER_FILES` yourself to override that.
- Clipboard backend success cannot be detected; a failed copy is not
  distinguishable from a successful one at the UI level.
- Raw technical diagnostics, file names, paths, and format/key names remain
  untranslated.
- Traditional Chinese is not translated. The README is available in English,
  Simplified Chinese, and Japanese.
- Native GUI runs of the GPUI version on Windows/macOS remain unverified.
