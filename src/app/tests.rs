use super::*;
use crate::{
    comic::is_wide, model::source::source_identity, navigation, settings::PrefetchSettings,
};
use viewer::MAX_TILE;

fn copied_image(ctx: &Ctx) -> RgbaImage {
    ctx.take_commands()
        .into_iter()
        .find_map(|command| match command {
            Command::CopyImage(image) => Some(image),
            _ => None,
        })
        .expect("an image was copied")
}

fn load_work(path: PathBuf) -> Work {
    let prefetch = Prefetcher::new(PrefetchSettings {
        memory_mib: 0,
        ..Default::default()
    });
    requested_work(path, &prefetch, ReadingMode::Single)
}

fn requested_work(path: PathBuf, prefetch: &Prefetcher, mode: ReadingMode) -> Work {
    requested_source_work(SourceRef::file(&path), prefetch, mode)
}

fn requested_source_work(path: SourceRef, prefetch: &Prefetcher, mode: ReadingMode) -> Work {
    requested_source_work_spread(path, prefetch, mode, vec![0])
}

fn requested_source_work_spread(
    path: SourceRef,
    prefetch: &Prefetcher,
    mode: ReadingMode,
    spread: Vec<usize>,
) -> Work {
    let foreground = prefetch.foreground_requested_source(&path);
    Work::Load(
        path,
        prefetch.clone(),
        foreground,
        MAX_TILE,
        mode,
        settings::FolderOrder::Name,
        spread,
        Language::English,
        0,
    )
}

pub(super) fn write_test_gif(path: &Path) {
    let file = std::fs::File::create(path).unwrap();
    let mut encoder = gif::Encoder::new(file, 1, 1, &[255, 0, 0, 0, 255, 0]).unwrap();
    encoder.set_repeat(gif::Repeat::Infinite).unwrap();
    for index in [0, 1] {
        let frame = gif::Frame {
            width: 1,
            height: 1,
            delay: 2,
            buffer: std::borrow::Cow::Owned(vec![index]),
            ..Default::default()
        };
        encoder.write_frame(&frame).unwrap();
    }
}

fn test_settings() -> AppSettings {
    AppSettings {
        language: Language::English,
        prefetch: PrefetchSettings {
            before: 0,
            after: 2,
            memory_mib: 8,
        },
        ..Default::default()
    }
}

pub(super) fn test_app() -> Oxeye {
    // A path that must not exist: these tests never persist progress.
    test_app_at(Path::new("oxeye-test-progress.json"))
}

fn test_app_at(progress: &Path) -> Oxeye {
    Oxeye::from_parts(
        None,
        test_settings(),
        None,
        ProgressStore::load_from(progress),
    )
}

pub(super) fn wait_until(mut condition: impl FnMut() -> bool) {
    // Slow machines need a while for full-size work in unoptimized builds.
    let deadline = Instant::now() + Duration::from_secs(60);
    while !condition() {
        assert!(Instant::now() < deadline, "background UI work timed out");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn finish_load(app: &mut Oxeye, ctx: &Ctx) {
    wait_until(|| {
        app.poll_workers(ctx);
        !app.loader.running && app.loader.pending.is_none()
    });
    if app.candidate.is_some() {
        app.commit_candidate(ctx);
    }
    if let Some(nav) = app.nav.take() {
        assert!(app.navigation.crossed_frame(nav.ticket));
    }
    app.sync_prefetch(ctx);
}

fn png_bytes(color: u8) -> Vec<u8> {
    png_of(2, 3, color)
}

pub(super) fn png_of(width: u32, height: u32, color: u8) -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    RgbaImage::from_pixel(width, height, image::Rgba([color, 20, 30, 255]))
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}

fn write_comic(path: &Path) {
    let first = png_bytes(1);
    let second = png_bytes(2);
    let tenth = png_bytes(10);
    model::source::test_support::write_zip(
        path,
        &[
            ("chapter/page10.png", &tenth),
            ("chapter/page2.png", &second),
            ("chapter/page1.png", &first),
            ("readme.txt", b"not a page"),
        ],
    );
}

#[test]
fn archives_open_navigate_pair_preview_preload_and_copy_entry_pixels() {
    let directory = tempfile::tempdir().unwrap();
    for extension in ["cbz", "zip"] {
        let archive = directory.path().join(format!("comic.{extension}"));
        write_comic(&archive);
        let ctx = Ctx::default();
        let mut app = test_app();
        app.thumb_width = 3. * CELL_WIDTH;
        app.open_path(archive.clone(), &ctx);
        let sources = app.siblings.clone();
        assert_eq!(
            sources
                .iter()
                .map(SourceRef::display_name)
                .collect::<Vec<_>>(),
            ["page1.png", "page2.png", "page10.png"]
        );
        assert!(
            sources
                .iter()
                .all(|source| source.archive_root() == Some(archive.as_path()))
        );
        finish_load(&mut app, &ctx);
        assert_eq!(app.selected, Some(sources[0].clone()));
        assert_eq!(app.displayed_paths(), vec![sources[0].clone()]);
        assert_eq!(app.position_label(), "1 / 3");
        assert_eq!(app.display_name(), format!("comic.{extension} / page1.png"));
        assert!(app.error.is_none());

        wait_until(|| {
            sources[1..].iter().all(|source| {
                app.prefetch
                    .peek_source(source, &AtomicBool::new(false))
                    .is_some()
            })
        });
        let cached = app
            .prefetch
            .peek_source(&sources[1], &AtomicBool::new(false))
            .unwrap();
        assert_eq!(cached.source, sources[1]);
        assert_eq!(cached.frames[0].pixels.get_pixel(0, 0).0[0], 2);
        assert!(
            app.prefetch
                .peek_source(&SourceRef::file(&archive), &AtomicBool::new(false))
                .is_none()
        );
        wait_until(|| {
            sources
                .iter()
                .all(|source| app.thumbnails.get_source(source).is_some())
        });
        app.sync_thumbnails(&ctx);
        assert_eq!(app.thumb_requests, sources);
        assert_eq!(app.thumb_textures.map.len(), 3);
        for (source, color) in sources.iter().zip([1, 2, 10]) {
            assert_eq!(app.thumb_textures.map[source].get_pixel(0, 0).0[0], color);
        }

        let action = key_action(Key::PageDown, Modifiers::NONE).unwrap();
        app.perform(action, Rect::NOTHING, &ctx);
        finish_load(&mut app, &ctx);
        assert_eq!(app.selected, Some(sources[1].clone()));
        assert_eq!(app.position_label(), "2 / 3");
        assert_eq!(app.neighbor(false), Some(sources[0].clone()));
        assert_eq!(app.neighbor(true), Some(sources[2].clone()));
        assert!(
            Arc::ptr_eq(app.media.as_ref().unwrap(), &cached),
            "foreground uses the entry cache key"
        );

        assert!(app.transition_to_mode(ReadingMode::Book, &ctx));
        finish_load(&mut app, &ctx);
        assert_eq!(app.displayed_paths(), sources[1..]);
        assert_eq!(app.position_label(), "2–3 / 3");
        app.copy_current_view(&ctx);
        let copied = copied_image(&ctx);
        assert_eq!(copied.dimensions(), (4 + viewer::BOOK_GAP, 3));
        assert_eq!(copied.get_pixel(0, 0).0, [10, 20, 30, 255]);
        assert_eq!(
            copied.get_pixel(2 + viewer::BOOK_GAP, 0).0,
            [2, 20, 30, 255]
        );

        app.edge(false, &ctx);
        finish_load(&mut app, &ctx);
        assert_eq!(
            app.displayed_paths(),
            vec![sources[0].clone()],
            "Book cover is single"
        );
        app.edge(true, &ctx);
        finish_load(&mut app, &ctx);
        assert_eq!(app.displayed_paths(), sources[1..]);
    }
}

#[test]
fn reopening_an_archive_restores_the_last_committed_page() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("comic.cbz");
    write_comic(&archive);
    let progress = directory.path().join("progress.json");
    let ctx = Ctx::default();

    let mut app = test_app_at(&progress);
    app.open_path(archive.clone(), &ctx);
    let sources = app.siblings.clone();
    finish_load(&mut app, &ctx);
    app.load(&ctx, sources[2].clone(), false);
    finish_load(&mut app, &ctx);
    assert_eq!(app.selected, Some(sources[2].clone()));
    app.flush_progress(&ctx, true).unwrap();
    assert!(progress.exists());

    let mut reopened = test_app_at(&progress);
    reopened.open_path(archive, &ctx);
    assert_eq!(reopened.selected, Some(sources[2].clone()));
    finish_load(&mut reopened, &ctx);
    assert_eq!(reopened.displayed, Some(sources[2].clone()));
    assert_eq!(reopened.position_label(), "3 / 3");
}

#[test]
fn progress_records_on_commit_and_waits_for_the_debounce() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("comic.cbz");
    write_comic(&archive);
    let progress = directory.path().join("progress.json");
    let ctx = Ctx::default();

    let mut app = test_app_at(&progress);
    app.open_path(archive, &ctx);
    let sources = app.siblings.clone();
    finish_load(&mut app, &ctx);
    assert!(app.progress_dirty);
    assert!(app.progress_due.is_some());

    app.flush_progress(&ctx, false).unwrap();
    assert!(app.progress_dirty, "a pending debounce must not write yet");
    assert!(!progress.exists());

    app.flush_progress(&ctx, true).unwrap();
    assert!(!app.progress_dirty);
    assert!(app.progress_due.is_none());
    let store = ProgressStore::load_from(&progress);
    let restored = store.restore(&sources[0]).unwrap();
    assert_eq!(restored.entry_index, 2);
    assert_eq!(restored.entry_name, "chapter/page1.png");
}

#[test]
fn changed_archive_fingerprint_ignores_saved_progress() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("comic.cbz");
    write_comic(&archive);
    let progress = directory.path().join("progress.json");
    let ctx = Ctx::default();

    let mut app = test_app_at(&progress);
    app.open_path(archive.clone(), &ctx);
    let sources = app.siblings.clone();
    finish_load(&mut app, &ctx);
    app.load(&ctx, sources[2].clone(), false);
    finish_load(&mut app, &ctx);
    app.flush_progress(&ctx, true).unwrap();

    let first = png_bytes(1);
    let second = png_bytes(2);
    let third = png_bytes(3);
    let tenth = png_bytes(10);
    model::source::test_support::write_zip(
        &archive,
        &[
            ("chapter/page10.png", &tenth),
            ("chapter/page2.png", &second),
            ("chapter/page1.png", &first),
            ("readme.txt", b"not a page"),
            ("chapter/page3.png", &third),
        ],
    );

    let mut reopened = test_app_at(&progress);
    reopened.open_path(archive, &ctx);
    let pages = reopened.siblings.clone();
    assert!(
        reopened.progress.restore(&pages[0]).is_none(),
        "the rewritten archive has a new fingerprint"
    );
    assert_eq!(
        reopened.selected,
        Some(pages[0].clone()),
        "stale progress must not select the old page"
    );
    finish_load(&mut reopened, &ctx);
    assert_eq!(reopened.display_name(), "comic.cbz / page1.png");
}

#[test]
fn closing_saves_a_pending_reading_position() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("comic.cbz");
    write_comic(&archive);
    let progress = directory.path().join("progress.json");
    let ctx = Ctx::default();

    let mut app = test_app_at(&progress);
    app.open_path(archive, &ctx);
    let sources = app.siblings.clone();
    finish_load(&mut app, &ctx);
    app.load(&ctx, sources[2].clone(), false);
    finish_load(&mut app, &ctx);
    assert!(app.progress_dirty);

    app.request_close(&ctx);
    assert!(!app.progress_dirty);
    let restored = ProgressStore::load_from(&progress)
        .restore(&sources[2])
        .unwrap();
    assert_eq!(
        (restored.entry_index, restored.entry_name.as_str()),
        (0, "chapter/page10.png")
    );
}

#[test]
fn folder_open_ignores_saved_progress() {
    let directory = tempfile::tempdir().unwrap();
    let first = directory.path().join("1.png");
    let second = directory.path().join("2.png");
    std::fs::write(&first, png_bytes(1)).unwrap();
    std::fs::write(&second, png_bytes(2)).unwrap();
    let progress = directory.path().join("progress.json");
    let ctx = Ctx::default();

    let mut app = test_app_at(&progress);
    app.open_path(first.clone(), &ctx);
    finish_load(&mut app, &ctx);
    app.flush_progress(&ctx, true).unwrap();

    let mut reopened = test_app_at(&progress);
    reopened.open_path(second.clone(), &ctx);
    assert_eq!(reopened.selected, Some(SourceRef::file(&second)));
    finish_load(&mut reopened, &ctx);
    assert_eq!(reopened.display_name(), "2.png");
}

#[test]
fn queued_next_page_does_not_replace_progress_when_its_load_fails() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("comic.cbz");
    let cover = png_bytes(1);
    model::source::test_support::write_zip(
        &archive,
        &[("cover.png", &cover), ("next.png", b"not an image")],
    );
    let progress = directory.path().join("progress.json");
    let ctx = Ctx::default();

    let mut app = test_app_at(&progress);
    app.open_path(archive, &ctx);
    // Queue the next page while the cover is still loading.
    app.perform(Action::Next, Rect::NOTHING, &ctx);
    finish_load(&mut app, &ctx);
    finish_load(&mut app, &ctx);
    assert!(
        app.error.is_some(),
        "the queued next page must fail to decode"
    );
    app.flush_progress(&ctx, true).unwrap();

    let cover_source = app.siblings[0].clone();
    let restored = ProgressStore::load_from(&progress)
        .restore(&cover_source)
        .unwrap();
    assert_eq!(restored.entry_name, "cover.png");
}

#[test]
fn final_close_flushes_progress_committed_while_settings_save_was_pending() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("comic.cbz");
    write_comic(&archive);
    let progress = directory.path().join("progress.json");
    let ctx = Ctx::default();

    let mut app = test_app_at(&progress);
    app.open_path(archive, &ctx);
    let sources = app.siblings.clone();
    finish_load(&mut app, &ctx);
    assert_eq!(app.selected, Some(sources[0].clone()));

    // A page is in flight when closing starts; a settings save is pending.
    app.load(&ctx, sources[1].clone(), false);
    app.save_revision = 1;
    app.request_close(&ctx);
    assert!(
        app.close_state.requested,
        "the settings save should gate the close"
    );

    // The in-flight page commits while the close waits for the save.
    finish_load(&mut app, &ctx);
    assert_eq!(app.selected, Some(sources[1].clone()));
    assert!(app.progress_dirty);

    app.save_tx
        .send(SaveDone {
            revision: 1,
            result: Ok(()),
        })
        .unwrap();
    wait_until(|| {
        app.poll_saves(&ctx);
        !app.close_state.requested
    });
    assert!(!app.progress_dirty);
    let restored = ProgressStore::load_from(&progress)
        .restore(&sources[1])
        .unwrap();
    assert_eq!(restored.entry_name, "chapter/page2.png");
}

#[test]
fn book_layout_uses_known_dimensions_for_spreads_and_anchors() {
    let directory = tempfile::tempdir().unwrap();
    let mut app = test_app();
    app.siblings = (0..6)
        .map(|index| SourceRef::file(&directory.path().join(format!("{index}.png"))))
        .collect();
    app.settings.reading_mode = ReadingMode::Book;
    app.page_dimensions = HashMap::from([(0, (400, 100)), (2, (400, 100))]);
    let layout = app.layout();
    assert_eq!(layout.pages(0), [0], "cover stays single even when wide");
    assert_eq!(
        layout.pages(1),
        [1],
        "a wide next page cannot be a left page"
    );
    assert_eq!(layout.pages(2), [2]);
    assert_eq!(layout.pages(3), [3, 4]);
    assert_eq!(layout.anchor(4), Some(3));
    assert_eq!(layout.destination(0, Navigation::Next), Some(1));
    assert_eq!(layout.destination(1, Navigation::Next), Some(2));
    assert_eq!(layout.destination(2, Navigation::Next), Some(3));
    assert_eq!(layout.destination(3, Navigation::Next), Some(5));
}

#[test]
fn queued_navigation_targets_dynamic_spread_anchors() {
    let directory = tempfile::tempdir().unwrap();
    let sources: Vec<_> = (0..6)
        .map(|index| {
            let path = directory.path().join(format!("{index}.png"));
            std::fs::write(&path, png_bytes(index as u8 + 1)).unwrap();
            SourceRef::file(&path)
        })
        .collect();
    let ctx = Ctx::default();
    let mut app = test_app();
    app.siblings = sources.clone();
    app.settings.reading_mode = ReadingMode::Book;
    app.page_dimensions = HashMap::from([(2, (400, 100))]);
    app.selected = Some(sources[0].clone());
    // Keep the loader busy so enqueueing does not start a real decode.
    app.loader
        .request(load_work(directory.path().join("blocked.png")));
    app.enqueue_navigation(Navigation::Next, &ctx);
    app.enqueue_navigation(Navigation::Next, &ctx);
    assert_eq!(app.navigation_paths, sources);
    let first = app.navigation.start_next(10).unwrap();
    assert_eq!(first.index, 1);
    app.navigation.failed(10);
    let second = app.navigation.start_next(11).unwrap();
    assert_eq!(second.index, 2, "a wide page is its own anchor");
}

#[test]
fn book_load_uses_dynamic_spread_pages_in_reading_order() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("comic.cbz");
    let pages: Vec<_> = (0..6)
        .map(|index| (format!("p{index}.png"), png_bytes(index as u8 + 1)))
        .collect();
    let entries: Vec<_> = pages
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect();
    model::source::test_support::write_zip(&archive, &entries);
    let ctx = Ctx::default();
    let mut app = test_app_at(&directory.path().join("progress.json"));
    app.settings.reading_mode = ReadingMode::Book;
    app.open_path(archive, &ctx);
    let sources = app.siblings.clone();
    finish_load(&mut app, &ctx);
    app.page_dimensions.insert(2, (400, 100));
    app.load(&ctx, sources[4].clone(), false);
    finish_load(&mut app, &ctx);
    assert_eq!(app.selected, Some(sources[3].clone()));
    assert_eq!(
        app.displayed_paths(),
        vec![sources[3].clone(), sources[4].clone()]
    );
    assert_eq!(app.position_label(), "4–5 / 6");
}

#[test]
fn cached_prefetch_dimensions_fill_neighbors_without_io() {
    let directory = tempfile::tempdir().unwrap();
    let sources: Vec<_> = (0..5)
        .map(|index| {
            let path = directory.path().join(format!("{index}.png"));
            std::fs::write(&path, png_bytes(index as u8 + 1)).unwrap();
            SourceRef::file(&path)
        })
        .collect();
    let mut app = test_app();
    app.siblings = sources.clone();
    app.settings.reading_mode = ReadingMode::Single;
    app.selected = Some(sources[2].clone());
    app.page_dimensions.clear();
    app.prefetch.update_context_many_sources(
        app.siblings.clone(),
        app.selected.clone(),
        Vec::new(),
    );
    app.prefetch.set_allowed(true);
    wait_until(|| app.prefetch.cached_dimensions(&sources[3]).is_some());
    app.prefetch.set_allowed(false);
    app.fill_cached_dimensions();
    assert_eq!(app.page_dimensions.get(&3), Some(&(2, 3)));
    assert!(
        !app.page_dimensions.contains_key(&0),
        "pages outside the cached neighborhood are not probed"
    );
}

#[test]
fn auto_wide_correction_reloads_once_and_does_not_loop() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("comic.cbz");
    let normal = png_bytes(1);
    let wide = png_of(4, 1, 2);
    model::source::test_support::write_zip(
        &archive,
        &[
            ("p0.png", &normal),
            ("p1.png", &wide),
            ("p2.png", &normal),
            ("p3.png", &normal),
        ],
    );
    let ctx = Ctx::default();
    let mut app = test_app_at(&directory.path().join("progress.json"));
    app.settings.reading_mode = ReadingMode::Book;
    app.open_path(archive, &ctx);
    let sources = app.siblings.clone();
    finish_load(&mut app, &ctx);
    assert_eq!(app.displayed_paths(), vec![sources[0].clone()]);

    app.load(&ctx, sources[1].clone(), false);
    finish_load(&mut app, &ctx);
    finish_load(&mut app, &ctx);
    assert_eq!(app.displayed_paths(), vec![sources[1].clone()]);
    assert_eq!(app.selected, Some(sources[1].clone()));
    assert!(app.other_pages.is_empty());
    assert!(app.layout_retry.is_none());
    assert!(
        app.page_dimensions
            .get(&1)
            .is_some_and(|&(width, height)| is_wide(width, height))
    );
    assert!(!app.loader.running && app.loader.pending.is_none());
}

#[test]
fn wide_left_page_correction_keeps_the_requested_page_before_advancing() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("comic.cbz");
    let normal = png_bytes(1);
    let wide = png_of(4, 1, 2);
    model::source::test_support::write_zip(
        &archive,
        &[("p0.png", &normal), ("p1.png", &normal), ("p2.png", &wide)],
    );
    let ctx = Ctx::default();
    let mut app = test_app_at(&directory.path().join("progress.json"));
    app.settings.reading_mode = ReadingMode::Book;
    app.open_path(archive, &ctx);
    let sources = app.siblings.clone();
    finish_load(&mut app, &ctx);

    // Next requests page 1, which unknowingly forms [1, 2] with the wide page.
    app.perform(Action::Next, Rect::NOTHING, &ctx);
    finish_load(&mut app, &ctx);
    finish_load(&mut app, &ctx);
    assert_eq!(
        app.displayed_paths(),
        vec![sources[1].clone()],
        "the requested portrait page must display, not the wide page"
    );
    assert_eq!(app.selected, Some(sources[1].clone()));
    assert_eq!(app.position_label(), "2 / 3");
    assert!(app.layout_retry.is_none());

    // Only now does the wide page become its own spread.
    app.perform(Action::Next, Rect::NOTHING, &ctx);
    finish_load(&mut app, &ctx);
    assert_eq!(app.displayed_paths(), vec![sources[2].clone()]);
    assert!(app.other_pages.is_empty());
}

#[test]
fn auto_wide_correction_retargets_queued_next_to_the_new_single_page() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("comic.cbz");
    let normal = png_bytes(1);
    let wide = png_of(4, 1, 2);
    model::source::test_support::write_zip(
        &archive,
        &[
            ("p0.png", &normal),
            ("p1.png", &normal),
            ("p2.png", &wide),
            ("p3.png", &normal),
        ],
    );
    let ctx = Ctx::default();
    let mut app = test_app_at(&directory.path().join("progress.json"));
    app.settings.reading_mode = ReadingMode::Book;
    app.settings.prefetch.memory_mib = 0;
    app.prefetch.configure(app.settings.prefetch.clone());
    app.open_path(archive, &ctx);
    finish_load(&mut app, &ctx);
    let sources = app.siblings.clone();
    assert!(!app.page_dimensions.contains_key(&2));

    app.perform(Action::Next, Rect::NOTHING, &ctx);
    app.perform(Action::Next, Rect::NOTHING, &ctx);
    assert_eq!(app.navigation.pending_len(), 1);
    finish_load(&mut app, &ctx);
    assert_eq!(app.displayed_paths(), sources[1..3]);
    assert_eq!(app.layout_retry, Some((sources[1].clone(), vec![1])));
    finish_load(&mut app, &ctx);
    assert_eq!(
        app.displayed_paths(),
        vec![sources[1].clone()],
        "the corrected portrait page must commit before the queued Next"
    );
    assert_eq!(
        app.current_file,
        Some(sources[2].clone()),
        "queued Next must target the newly single wide page, not page 3"
    );
    finish_load(&mut app, &ctx);
    assert_eq!(app.displayed_paths(), vec![sources[2].clone()]);
    assert!(app.navigation.is_idle());
    assert!(app.layout_retry.is_none());
    assert!(!app.loader.running && app.loader.pending.is_none());
}

#[test]
fn cascading_wide_discovery_retries_changed_spreads_for_the_same_source_then_stops() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("comic.cbz");
    let normal = png_bytes(1);
    let wide = png_of(4, 1, 2);
    model::source::test_support::write_zip(
        &archive,
        &[
            ("p0.png", &normal),
            ("p1.png", &normal),
            ("p2.png", &normal),
            ("p3.png", &wide),
            ("p4.png", &normal),
            ("p5.png", &wide),
            ("p6.png", &normal),
        ],
    );
    let ctx = Ctx::default();
    let mut app = test_app_at(&directory.path().join("progress.json"));
    app.settings.reading_mode = ReadingMode::Book;
    app.settings.prefetch.memory_mib = 0;
    app.prefetch.configure(app.settings.prefetch.clone());
    app.open_path(archive, &ctx);
    finish_load(&mut app, &ctx);
    let sources = app.siblings.clone();
    let revision = app.loader.revision;
    app.load(&ctx, sources[4].clone(), false);
    finish_load(&mut app, &ctx);
    assert_eq!(app.displayed_paths(), sources[3..5]);
    assert_eq!(app.layout_retry, Some((sources[4].clone(), vec![4, 5])));
    assert!(!app.page_dimensions.contains_key(&5));

    finish_load(&mut app, &ctx);
    assert_eq!(app.displayed_paths(), sources[4..6]);
    assert_eq!(
        app.layout_retry,
        Some((sources[4].clone(), vec![4])),
        "learning page 5 is wide must allow a second correction of page 4"
    );
    finish_load(&mut app, &ctx);
    assert_eq!(app.displayed_paths(), vec![sources[4].clone()]);
    assert_eq!(app.current_file, Some(sources[4].clone()));
    assert_eq!(
        app.loader.revision,
        revision + 3,
        "exactly two corrective reloads"
    );
    assert!(app.layout_retry.is_none());
    assert!(app.navigation.is_idle());
    for _ in 0..3 {
        app.poll_workers(&ctx);
        app.advance_frames(&ctx);
    }
    assert_eq!(app.loader.revision, revision + 3);
    assert!(!app.loader.running && app.loader.pending.is_none());
}

#[test]
fn archive_overrides_translate_member_indices_to_sorted_positions() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("comic.cbz");
    let first = png_bytes(1);
    let second = png_bytes(2);
    let tenth = png_bytes(10);
    let twentieth = png_bytes(20);
    model::source::test_support::write_zip(
        &archive,
        &[
            ("page10.png", &tenth),     // member 0
            ("page1.png", &first),      // member 1
            ("readme.txt", b"note"),    // member 2
            ("page2.png", &second),     // member 3
            ("page20.png", &twentieth), // member 4
        ],
    );
    let sources = catalog_for(&archive).unwrap().items;
    assert_eq!(
        sources
            .iter()
            .map(SourceRef::display_name)
            .collect::<Vec<_>>(),
        ["page1.png", "page2.png", "page10.png", "page20.png"]
    );
    let progress = directory.path().join("progress.json");
    let mut store = ProgressStore::load_from(&progress);
    store
        .set_override(&sources[0], 3, PageOverride::Single)
        .unwrap();
    store.save().unwrap();

    let ctx = Ctx::default();
    let mut app = test_app_at(&progress);
    app.settings.reading_mode = ReadingMode::Book;
    app.open_path(archive, &ctx);
    finish_load(&mut app, &ctx);
    assert_eq!(
        app.page_overrides,
        BTreeMap::from([(1, PageOverride::Single)]),
        "member index 3 is page2 at sorted position 1"
    );
    let layout = app.layout();
    assert_eq!(layout.pages(1), [1], "page2 is single");
    assert_eq!(layout.pages(2), [2, 3], "page10 and page20 stay paired");
}

#[test]
fn wide_shortcut_requires_plain_w_and_does_not_repeat() {
    assert_eq!(
        key_action(Key::W, Modifiers::NONE),
        Some(Action::WideToggle)
    );
    for modifiers in [Modifiers::SHIFT, Modifiers::ALT] {
        assert_eq!(key_action(Key::W, modifiers), None);
    }
    assert_eq!(key_action(Key::W, Modifiers::COMMAND), Some(Action::Close));
    assert!(!action_allows_repeat(Action::WideToggle));
    assert_eq!(settings_key_action(Key::W, Modifiers::NONE), None);
}

#[test]
fn wide_toggle_cycles_persists_member_indices_and_restores_the_layout() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("comic.cbz");
    let page = png_bytes(1);
    model::source::test_support::write_zip(
        &archive,
        &[
            ("page10.png", &page),
            ("page1.png", &page),
            ("readme.txt", b"note"),
            ("page2.png", &page),
            ("page20.png", &page),
        ],
    );
    let progress = directory.path().join("progress.json");
    let ctx = Ctx::default();
    let mut app = test_app_at(&progress);
    app.open_path(archive.clone(), &ctx);
    finish_load(&mut app, &ctx);
    let sources = app.siblings.clone();
    app.load(&ctx, sources[1].clone(), false);
    finish_load(&mut app, &ctx);
    app.flush_progress(&ctx, true).unwrap();
    let bookmark = app.progress.restore(&sources[1]);
    let revision = app.loader.revision;
    for mode in [
        PageOverride::Single,
        PageOverride::Spread,
        PageOverride::Auto,
        PageOverride::Single,
    ] {
        app.perform(Action::WideToggle, Rect::NOTHING, &ctx);
        assert_eq!(
            app.page_overrides.get(&1).copied().unwrap_or_default(),
            mode
        );
        let expected = if mode == PageOverride::Auto {
            BTreeMap::new()
        } else {
            BTreeMap::from([(3, mode)])
        };
        assert_eq!(app.progress.overrides_for(&sources[1]), expected);
        assert_eq!(
            app.progress.restore(&sources[1]),
            bookmark,
            "W must not move the bookmark"
        );
        assert!(app.progress_dirty && app.progress_due.is_some());
        app.flush_progress(&ctx, false).unwrap();
        assert!(
            app.progress_dirty,
            "override saves use the progress debounce"
        );
        app.flush_progress(&ctx, true).unwrap();
        assert_eq!(
            ProgressStore::load_from(&progress).overrides_for(&sources[1]),
            expected
        );
    }
    assert_eq!(app.settings.reading_mode, ReadingMode::Single);
    assert_eq!(app.loader.revision, revision, "Single W never reloads");

    let mut reopened = test_app_at(&progress);
    reopened.settings.reading_mode = ReadingMode::Book;
    reopened.open_path(archive, &ctx);
    finish_load(&mut reopened, &ctx);
    assert_eq!(
        reopened.page_overrides,
        BTreeMap::from([(1, PageOverride::Single)])
    );
    assert_eq!(reopened.displayed_paths(), vec![sources[1].clone()]);
    assert_eq!(reopened.layout().pages(2), [2, 3]);
}

#[test]
fn wide_toggle_reloads_requested_spread_clears_queue_and_resets_retry() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("comic.cbz");
    let page = png_bytes(1);
    model::source::test_support::write_zip(
        &archive,
        &[
            ("p0.png", &page),
            ("p1.png", &page),
            ("p2.png", &page),
            ("p3.png", &page),
        ],
    );
    let ctx = Ctx::default();
    let mut app = test_app_at(&directory.path().join("progress.json"));
    app.settings.reading_mode = ReadingMode::Book;
    app.open_path(archive, &ctx);
    finish_load(&mut app, &ctx);
    let sources = app.siblings.clone();
    app.load(&ctx, sources[2].clone(), false);
    finish_load(&mut app, &ctx);
    assert_eq!(app.selected, Some(sources[1].clone()));
    app.navigation_paths = sources.clone();
    assert!(
        app.navigation
            .enqueue(Navigation::Next, 1, 4, ReadingMode::Book)
    );
    app.layout_retry = Some((sources[2].clone(), vec![1, 2]));
    let revision = app.loader.revision;
    app.perform(Action::WideToggle, Rect::NOTHING, &ctx);
    assert!(app.loader.revision > revision);
    assert!(app.navigation.is_idle() && app.navigation_paths.is_empty());
    assert!(app.layout_retry.is_none());
    assert_eq!(
        app.page_overrides,
        BTreeMap::from([(1, PageOverride::Single)])
    );
    assert_eq!(app.current_file, Some(sources[2].clone()));
    finish_load(&mut app, &ctx);
    assert_eq!(app.displayed_paths(), sources[2..]);
    assert!(app.navigation.is_idle());
    assert!(app.layout_retry.is_none());
}

#[test]
fn book_wide_toggle_cycles_single_spread_auto_through_real_reloads() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("comic.cbz");
    let normal = png_bytes(1);
    let wide = png_of(4, 1, 2);
    model::source::test_support::write_zip(
        &archive,
        &[("p0.png", &normal), ("p1.png", &wide), ("p2.png", &normal)],
    );
    let ctx = Ctx::default();
    let mut app = test_app_at(&directory.path().join("progress.json"));
    app.settings.reading_mode = ReadingMode::Book;
    app.open_path(archive, &ctx);
    finish_load(&mut app, &ctx);
    let sources = app.siblings.clone();
    app.page_dimensions.insert(1, (4, 1));
    app.load(&ctx, sources[1].clone(), false);
    finish_load(&mut app, &ctx);
    for (mode, pages) in [
        (PageOverride::Single, vec![sources[1].clone()]),
        (PageOverride::Spread, sources[1..].to_vec()),
        (PageOverride::Auto, vec![sources[1].clone()]),
    ] {
        app.perform(Action::WideToggle, Rect::NOTHING, &ctx);
        finish_load(&mut app, &ctx);
        assert_eq!(app.displayed_paths(), pages);
        assert_eq!(
            app.page_overrides.get(&1).copied().unwrap_or_default(),
            mode
        );
        assert_eq!(app.current_file, Some(sources[1].clone()));
        assert!(app.layout_retry.is_none());
        assert!(!app.loader.running && app.loader.pending.is_none());
    }
}

#[test]
fn single_wide_toggle_persists_for_the_file_without_reloading_or_changing_mode() {
    let directory = tempfile::tempdir().unwrap();
    let first = directory.path().join("1.png");
    let second = directory.path().join("2.png");
    std::fs::write(&first, png_bytes(1)).unwrap();
    std::fs::write(&second, png_of(4, 1, 2)).unwrap();
    let progress = directory.path().join("progress.json");
    let ctx = Ctx::default();
    let mut app = test_app_at(&progress);
    app.open_path(second.clone(), &ctx);
    finish_load(&mut app, &ctx);
    let revision = app.loader.revision;
    let media = app.media.clone().unwrap();
    app.navigation_paths = app.siblings.clone();
    assert!(
        app.navigation
            .enqueue(Navigation::Previous, 1, 2, ReadingMode::Single)
    );
    app.perform(Action::WideToggle, Rect::NOTHING, &ctx);
    assert_eq!(app.settings.reading_mode, ReadingMode::Single);
    assert_eq!(app.loader.revision, revision);
    assert!(Arc::ptr_eq(app.media.as_ref().unwrap(), &media));
    assert_eq!(app.layout().pages(1), [1]);
    assert!(app.navigation.is_idle() && app.navigation_paths.is_empty());
    app.request_close(&ctx);
    assert!(!app.progress_dirty, "close flushes the override");
    assert_eq!(
        ProgressStore::load_from(&progress).overrides_for(&SourceRef::file(&second)),
        BTreeMap::from([(0, PageOverride::Single)]),
    );
    let mut reopened = test_app_at(&progress);
    reopened.open_path(second.clone(), &ctx);
    finish_load(&mut reopened, &ctx);
    assert_eq!(
        reopened.page_overrides,
        BTreeMap::from([(1, PageOverride::Single)])
    );

    // In another order the choice moves along with the file.
    let mut reopened = test_app_at(&progress);
    reopened.settings.folder_order = settings::FolderOrder::Newest;
    let file = std::fs::File::options().write(true).open(&first).unwrap();
    file.set_modified(std::time::UNIX_EPOCH).unwrap();
    reopened.open_path(second, &ctx);
    finish_load(&mut reopened, &ctx);
    assert_eq!(
        reopened.page_overrides,
        BTreeMap::from([(0, PageOverride::Single)])
    );
}

#[test]
fn apply_auto_wide_reloads_book_only_and_unrelated_settings_do_not_reload() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("comic.cbz");
    let normal = png_bytes(1);
    let wide = png_of(4, 1, 2);
    model::source::test_support::write_zip(
        &archive,
        &[("p0.png", &normal), ("p1.png", &wide), ("p2.png", &wide)],
    );
    let ctx = Ctx::default();
    let mut app = test_app_at(&directory.path().join("progress.json"));
    app.settings.reading_mode = ReadingMode::Book;
    // Keep saves queued so the test never writes the user's settings.
    assert!(app.saves.lock().unwrap().request(0, app.settings.clone()));
    app.open_path(archive, &ctx);
    finish_load(&mut app, &ctx);
    let sources = app.siblings.clone();
    app.page_dimensions.extend([(1, (4, 1)), (2, (4, 1))]);
    app.load(&ctx, sources[1].clone(), false);
    finish_load(&mut app, &ctx);
    assert_eq!(app.displayed_paths(), vec![sources[1].clone()]);

    let revision = app.loader.revision;
    app.open_settings(&ctx);
    let draft = app.settings_draft.as_mut().unwrap();
    draft.language = Language::Japanese;
    draft.prefetch.before = 0;
    draft.thumbnails_visible = false;
    draft.comic_arrow_direction = ComicArrowDirection::LeftNext;
    app.apply_settings(&ctx);
    assert_eq!(app.loader.revision, revision);
    assert_eq!(app.displayed_paths(), vec![sources[1].clone()]);

    app.open_settings(&ctx);
    app.settings_control = SETTING_AUTO_WIDE;
    app.activate_setting(&ctx);
    assert!(!app.settings_draft.as_ref().unwrap().auto_wide);
    assert!(app.settings.auto_wide, "the row edits only the draft");
    app.layout_retry = Some((sources[1].clone(), vec![1]));
    app.apply_settings(&ctx);
    assert!(app.loader.revision > revision);
    assert!(app.layout_retry.is_none());
    finish_load(&mut app, &ctx);
    assert_eq!(app.displayed_paths(), sources[1..], "Off pairs wide pages");

    app.open_settings(&ctx);
    app.step_setting(SETTING_AUTO_WIDE, false);
    app.apply_settings(&ctx);
    finish_load(&mut app, &ctx);
    assert_eq!(
        app.displayed_paths(),
        vec![sources[1].clone()],
        "Auto singles wide pages"
    );

    assert!(app.transition_to_mode(ReadingMode::Single, &ctx));
    finish_load(&mut app, &ctx);
    let revision = app.loader.revision;
    app.open_settings(&ctx);
    app.step_setting(SETTING_AUTO_WIDE, true);
    app.apply_settings(&ctx);
    assert_eq!(app.loader.revision, revision, "auto-wide is Book-only");
    assert!(!app.settings.auto_wide);
}

#[test]
fn mode_switch_keeps_the_explicitly_requested_spread_page() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("comic.cbz");
    let page = png_bytes(1);
    model::source::test_support::write_zip(
        &archive,
        &[
            ("p0.png", &page),
            ("p1.png", &page),
            ("p2.png", &page),
            ("p3.png", &page),
        ],
    );
    let ctx = Ctx::default();
    let mut app = test_app_at(&directory.path().join("progress.json"));
    app.settings.reading_mode = ReadingMode::Book;
    app.open_path(archive, &ctx);
    let sources = app.siblings.clone();
    finish_load(&mut app, &ctx);

    // Request the left page of the first pair; the anchor is page 1.
    app.load(&ctx, sources[2].clone(), false);
    finish_load(&mut app, &ctx);
    assert_eq!(
        app.displayed_paths(),
        vec![sources[1].clone(), sources[2].clone()]
    );
    assert_eq!(app.selected, Some(sources[1].clone()));
    assert_eq!(app.current_file, Some(sources[2].clone()));

    assert!(app.transition_to_mode(ReadingMode::Single, &ctx));
    finish_load(&mut app, &ctx);
    assert_eq!(app.selected, Some(sources[2].clone()));
    assert_eq!(app.displayed_paths(), vec![sources[2].clone()]);
    assert!(!app.loader.running && app.loader.pending.is_none());
    assert!(app.layout_retry.is_none());
}

#[test]
fn folder_open_keeps_selected_file_siblings_previews_and_copy() {
    let directory = tempfile::tempdir().unwrap();
    let first = directory.path().join("1.png");
    let second = directory.path().join("2.png");
    std::fs::write(&first, png_bytes(1)).unwrap();
    std::fs::write(&second, png_bytes(2)).unwrap();
    write_comic(&directory.path().join("comic.cbz"));
    let ctx = Ctx::default();
    let mut app = test_app();
    app.thumb_width = 2. * CELL_WIDTH;
    app.open_path(second.clone(), &ctx);
    finish_load(&mut app, &ctx);
    assert_eq!(
        app.siblings,
        vec![SourceRef::file(&first), SourceRef::file(&second)]
    );
    assert_eq!(app.selected, Some(SourceRef::file(&second)));
    assert_eq!(app.display_name(), "2.png");
    assert_eq!(app.position_label(), "2 / 2");
    wait_until(|| {
        app.thumbnails
            .get_source(&SourceRef::file(&second))
            .is_some()
    });
    app.copy_current_view(&ctx);
    let copied = copied_image(&ctx);
    assert_eq!(copied.dimensions(), (2, 3));
    assert_eq!(copied.get_pixel(0, 0).0, [2, 20, 30, 255]);
    app.perform(Action::Previous, Rect::NOTHING, &ctx);
    finish_load(&mut app, &ctx);
    assert_eq!(app.selected, Some(SourceRef::file(&first)));
}

#[test]
fn explicit_open_reserves_prefetched_file_and_archive_page_before_context_update() {
    let directory = tempfile::tempdir().unwrap();
    let first = directory.path().join("1.png");
    let second = directory.path().join("2.png");
    std::fs::write(&first, png_bytes(1)).unwrap();
    std::fs::write(&second, png_bytes(2)).unwrap();
    let archive = directory.path().join("comic.cbz");
    write_comic(&archive);
    for archive_mode in [false, true] {
        let ctx = Ctx::default();
        let mut app = test_app();
        app.settings.prefetch.before = 2;
        app.prefetch.configure(app.settings.prefetch.clone());
        app.open_path(
            if archive_mode {
                archive.clone()
            } else {
                first.clone()
            },
            &ctx,
        );
        finish_load(&mut app, &ctx);
        let target = if archive_mode {
            let first_page = app.siblings[0].clone();
            app.load(&ctx, app.siblings[1].clone(), false);
            finish_load(&mut app, &ctx);
            // Reopening now restores the committed page; this test checks
            // prefetch reuse, so start it without a saved position.
            app.progress = ProgressStore::load_from(Path::new("oxeye-test-progress.json"));
            app.progress_dirty = false;
            app.progress_due = None;
            first_page
        } else {
            SourceRef::file(&second)
        };
        let mut cached = None;
        wait_until(|| {
            cached = app.prefetch.peek_source(&target, &AtomicBool::new(false));
            cached.is_some()
        });
        app.open_path(
            if archive_mode {
                archive.clone()
            } else {
                second.clone()
            },
            &ctx,
        );
        finish_load(&mut app, &ctx);
        assert_eq!(app.displayed, Some(target));
        assert!(Arc::ptr_eq(
            app.media.as_ref().unwrap(),
            cached.as_ref().unwrap()
        ));
    }
}

#[cfg(unix)]
#[test]
fn readable_file_opens_when_its_directory_cannot_be_listed() {
    use std::os::unix::fs::PermissionsExt;

    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("image.png");
    std::fs::write(&file, png_bytes(42)).unwrap();
    let permissions = std::fs::metadata(directory.path()).unwrap().permissions();
    std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o111)).unwrap();
    if model::sibling_images(&file).is_ok() {
        std::fs::set_permissions(directory.path(), permissions).unwrap();
        eprintln!("skipping unlistable-directory test: process bypasses directory permissions");
        return;
    }
    let ctx = Ctx::default();
    let mut app = test_app();
    app.open_path(file.clone(), &ctx);
    finish_load(&mut app, &ctx);
    std::fs::set_permissions(directory.path(), permissions).unwrap();
    assert_eq!(app.selected, Some(SourceRef::file(&file)));
    assert_eq!(app.siblings, vec![SourceRef::file(&file)]);
    assert_eq!(
        app.media.as_ref().unwrap().frames[0]
            .pixels
            .get_pixel(0, 0)
            .0[0],
        42
    );
    assert!(app.error.is_none());
}

#[test]
fn replaced_archive_cancels_queued_navigation_before_load_and_after_worker_error() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("comic.cbz");
    for worker_started in [false, true] {
        write_comic(&archive);
        let ctx = Ctx::default();
        let mut app = test_app();
        app.open_path(archive.clone(), &ctx);
        finish_load(&mut app, &ctx);
        let previous = app.media.clone().unwrap();
        let sources = app.siblings.clone();
        app.navigation_paths = sources.clone();
        assert!(
            app.navigation
                .enqueue(Navigation::Next, 0, 3, ReadingMode::Single)
        );
        assert!(
            app.navigation
                .enqueue(Navigation::Next, 0, 3, ReadingMode::Single)
        );
        let work = if worker_started {
            let ticket = app.navigation.start_next(app.loader.revision + 1).unwrap();
            assert_eq!(ticket.index, 1);
            app.selected = Some(sources[1].clone());
            app.loading_file = true;
            app.loader.request(requested_source_work(
                sources[1].clone(),
                &app.prefetch,
                ReadingMode::Single,
            ));
            Some(app.loader.take().unwrap())
        } else {
            None
        };
        app.page_dimensions = HashMap::from([(0, (400, 100)), (2, (400, 100))]);
        app.page_overrides = BTreeMap::from([(2, PageOverride::Single)]);
        let changed = png_bytes(88);
        model::source::test_support::write_zip(
            &archive,
            &[
                ("chapter/page1.png", &changed),
                ("extra.txt", b"replacement archive"),
            ],
        );
        assert!(source_identity(&sources[1]).is_none());
        if let Some((revision, work, cancelled)) = work {
            let result = prepare(work, &cancelled);
            assert!(result.image.is_err());
            app.worker_tx.send(Completion { revision, result }).unwrap();
            app.poll_workers(&ctx);
        } else {
            app.start_navigation(&ctx);
        }
        assert!(app.navigation.is_idle());
        assert!(app.navigation_paths.is_empty());
        assert!(app.loader.pending.is_none());
        assert!(!app.loading_file);
        assert!(
            app.error
                .as_ref()
                .unwrap()
                .contains(app.text().archive_changed)
        );
        assert!(Arc::ptr_eq(app.media.as_ref().unwrap(), &previous));
        assert!(
            app.page_dimensions.is_empty(),
            "old archive dimensions must not survive a catalogue change"
        );
        assert!(app.page_overrides.is_empty());
        if worker_started {
            // The replacement catalogue was installed despite the old
            // source failing, so fresh indices can be navigated directly.
            let fresh = app.siblings.clone();
            assert_eq!(fresh.len(), 1);
            app.load(&ctx, fresh[0].clone(), false);
            finish_load(&mut app, &ctx);
            assert_eq!(app.displayed_paths(), vec![fresh[0].clone()]);
        } else {
            app.open_path(archive.clone(), &ctx);
            finish_load(&mut app, &ctx);
            assert_eq!(app.siblings.len(), 1);
            assert_eq!(app.displayed_paths(), vec![app.siblings[0].clone()]);
        }
    }
}

#[test]
fn archive_errors_are_localized_and_keep_last_image_without_old_siblings() {
    let directory = tempfile::tempdir().unwrap();
    let good = directory.path().join("good.cbz");
    write_comic(&good);
    let corrupt = directory.path().join("corrupt.zip");
    std::fs::write(&corrupt, b"not a ZIP").unwrap();
    let empty = directory.path().join("empty.cbz");
    model::source::test_support::write_zip(&empty, &[]);
    let text_only = directory.path().join("text.zip");
    model::source::test_support::write_zip(&text_only, &[("nested/readme.txt", b"text")]);
    for language in [
        Language::English,
        Language::SimplifiedChinese,
        Language::Japanese,
    ] {
        let ctx = Ctx::default();
        let mut app = test_app();
        app.language = language;
        app.open_path(good.clone(), &ctx);
        finish_load(&mut app, &ctx);
        let previous = app.media.clone().unwrap();
        for path in [&corrupt, &empty, &text_only] {
            app.open_path(path.clone(), &ctx);
            assert!(
                app.error.as_ref().unwrap().contains(
                    &app.text()
                        .could_not_open(&path.display().to_string(), false)
                )
            );
            if path != &corrupt {
                assert!(app.error.as_ref().unwrap().contains(app.text().no_images));
            }
            assert!(Arc::ptr_eq(app.media.as_ref().unwrap(), &previous));
            assert!(app.siblings.is_empty());
            assert!(app.navigation_paths.is_empty());
            assert!(app.selected.is_none());
            assert!(app.neighbor(true).is_none());
        }
    }
}

#[test]
fn explicit_archive_and_file_opens_supersede_queued_old_contexts() {
    let directory = tempfile::tempdir().unwrap();
    let first = directory.path().join("first.cbz");
    let second = directory.path().join("second.zip");
    write_comic(&first);
    write_comic(&second);
    let folder = directory.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    let file = folder.join("only.png");
    std::fs::write(&file, png_bytes(99)).unwrap();
    let ctx = Ctx::default();
    let mut app = test_app();
    app.thumb_width = 3. * CELL_WIDTH;
    app.open_path(first.clone(), &ctx);
    finish_load(&mut app, &ctx);
    wait_until(|| {
        app.siblings
            .iter()
            .all(|source| app.thumbnails.get_source(source).is_some())
    });
    app.sync_thumbnails(&ctx);
    let old_sources = app.siblings.clone();
    for target in [&second, &file] {
        app.enqueue_navigation(Navigation::Next, &ctx);
        app.enqueue_navigation(Navigation::Next, &ctx);
        assert!(!app.navigation.is_idle());
        app.open_path(target.clone(), &ctx);
        assert!(app.navigation.is_idle());
        assert!(app.navigation_paths.is_empty());
        let expected = catalog_for(target).unwrap().items;
        assert_eq!(app.siblings, expected);
        finish_load(&mut app, &ctx);
        assert_eq!(app.siblings, expected);
        assert_eq!(app.selected, expected.first().cloned());
        assert!(
            app.thumb_textures
                .map
                .keys()
                .all(|source| expected.contains(source))
        );
        assert!(
            old_sources
                .iter()
                .all(|source| !app.thumb_textures.map.contains_key(source))
        );
        assert!(
            app.displayed_paths()
                .iter()
                .all(|source| expected.contains(source))
        );
    }
    assert_eq!(
        app.media.as_ref().unwrap().frames[0]
            .pixels
            .get_pixel(0, 0)
            .0[0],
        99
    );
}

#[test]
fn fit_respects_both_axes_and_small_viewports() {
    assert_eq!(fit_scale((1000, 500), vec2(1048., 548.), 1.), 1.);
    assert_eq!(fit_scale((1000, 500), vec2(548., 548.), 1.), 0.5);
    assert_eq!(fit_scale((100, 50), vec2(1048., 548.), 2.), 0.5);
    assert!(fit_scale((1000, 500), vec2(0., 0.), 1.).is_finite());
    assert!(fit_scale((1000, 500), vec2(0., 0.), 1.) > 0.);
}

#[test]
fn zoom_keeps_the_image_point_under_the_pointer() {
    let pan = [20., -10.];
    let anchor = [100., 60.];
    let result = anchored_pan(pan, anchor, 2.5);
    for axis in 0..2 {
        assert!(((anchor[axis] - result[axis]) / 2.5 - (anchor[axis] - pan[axis])).abs() < 0.001);
    }
    assert_eq!(anchored_pan(pan, anchor, 1.), pan);
}

#[test]
fn actual_size_matches_physical_pixels_on_high_dpi() {
    for dpi in [1., 1.25, 1.5, 2., 3.] {
        assert!((400. * actual_scale(dpi) * dpi - 400.).abs() < 0.001);
    }
}

#[test]
fn manual_zoom_is_bounded_at_every_dpi() {
    for dpi in [1., 1.5, 2.] {
        assert_eq!(zoom_scale(1., 1_000_000., dpi), 32. / dpi);
        assert_eq!(zoom_scale(1., 0.000_001, dpi), 0.005 / dpi);
    }
}

#[test]
fn arrows_pan_only_on_overflowing_axis_and_stop_at_its_edges() {
    assert_eq!(arrow_pan(0., 100., 200., true), None);
    assert_eq!(arrow_pan(0., 600., 200., true), Some(-80.));
    assert_eq!(arrow_pan(0., 600., 200., false), Some(80.));
    assert_eq!(arrow_pan(-190., 600., 200., true), Some(-200.));
    assert_eq!(arrow_pan(190., 600., 200., false), Some(200.));
}

#[test]
fn navigation_does_not_wrap_at_either_end() {
    assert_eq!(adjacent_index(0, 3, false), None);
    assert_eq!(adjacent_index(2, 3, true), None);
    assert_eq!(adjacent_index(0, 1, true), None);
    assert_eq!(adjacent_index(0, 0, false), None);
    assert_eq!(adjacent_index(1, 3, false), Some(0));
    assert_eq!(adjacent_index(1, 3, true), Some(2));
}

#[test]
fn ordered_key_events_map_without_reordering() {
    let keys = [
        Key::PageDown,
        Key::PageDown,
        Key::ArrowUp,
        Key::ArrowDown,
        Key::Space,
        Key::PageUp,
        Key::Num1,
        Key::Num0,
    ];
    let actions: Vec<_> = keys
        .iter()
        .map(|key| key_action(*key, Modifiers::NONE).unwrap())
        .collect();
    assert_eq!(
        actions,
        vec![
            Action::Next,
            Action::Next,
            Action::JumpFiles(-10),
            Action::JumpFiles(10),
            Action::Pan {
                vertical: true,
                forward: true
            },
            Action::Previous,
            Action::Fit,
            Action::Actual,
        ]
    );
}

#[test]
fn command_shortcuts_do_not_fire_for_plain_letters() {
    assert_eq!(key_action(Key::C, Modifiers::COMMAND), Some(Action::Copy));
    // Plain C is the edit entry point since 0.3.0.
    assert_eq!(key_action(Key::C, Modifiers::NONE), Some(Action::Edit));
    assert_eq!(
        key_action(Key::C, Modifiers::COMMAND | Modifiers::ALT),
        None
    );
    assert_eq!(settings_key_action(Key::C, Modifiers::COMMAND), None);
    assert_eq!(key_action(Key::O, Modifiers::COMMAND), Some(Action::Open));
    assert_eq!(key_action(Key::O, Modifiers::NONE), None);
    assert_eq!(key_action(Key::W, Modifiers::COMMAND), Some(Action::Close));
    assert_eq!(
        key_action(Key::R, Modifiers::COMMAND),
        Some(Action::RotateRight)
    );
    assert_eq!(
        key_action(Key::L, Modifiers::COMMAND),
        Some(Action::RotateLeft)
    );
    assert_eq!(
        key_action(Key::Equals, Modifiers::COMMAND),
        Some(Action::ZoomIn)
    );
    assert_eq!(
        key_action(Key::Minus, Modifiers::COMMAND),
        Some(Action::ZoomOut)
    );
    assert_eq!(key_action(Key::R, Modifiers::NONE), None);
    assert_eq!(
        key_action(Key::ArrowLeft, Modifiers::COMMAND),
        None,
        "modified arrows must not pan"
    );
    assert_eq!(
        key_action(Key::Enter, Modifiers::ALT),
        Some(Action::Fullscreen)
    );
    assert_eq!(
        key_action(Key::Comma, Modifiers::COMMAND),
        Some(Action::Settings)
    );
    assert_eq!(key_action(Key::Comma, Modifiers::NONE), None);
}

#[test]
fn commits_and_navigation_wait_for_a_later_output_frame() {
    assert!(!frame_advanced(4, 4));
    assert!(!frame_advanced(4, 3));
    assert!(frame_advanced(4, 5));
    let mut painted: Option<u64> = None;
    assert!(!painted.is_some_and(|frame| frame_advanced(frame, 7)));
    painted = Some(7);
    assert!(!painted.is_some_and(|frame| frame_advanced(frame, 7)));
    assert!(painted.is_some_and(|frame| frame_advanced(frame, 8)));
}

#[test]
fn corrupt_initial_image_does_not_prevent_sibling_navigation() {
    let directory = std::env::temp_dir().join(format!("oxeye-ui-test-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let corrupt = directory.join("01-corrupt.png");
    let other = directory.join("02-other.png");
    std::fs::write(&corrupt, b"not a PNG").unwrap();
    std::fs::write(&other, b"another listed image").unwrap();
    let result = prepare(load_work(corrupt.clone()), &AtomicBool::new(false));
    assert!(result.image.is_err());
    let (selected, siblings) = result.selection.unwrap();
    assert_eq!(selected, SourceRef::file(&corrupt));
    assert_eq!(
        siblings.unwrap(),
        vec![SourceRef::file(&corrupt), SourceRef::file(&other)]
    );
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn worker_is_bounded_and_only_latest_result_can_commit() {
    let mut loader = Loader::default();
    loader.request(load_work("first.png".into()));
    let (first, _, cancelled) = loader.take().unwrap();
    loader.request(load_work("second.png".into()));
    loader.request(load_work("third.png".into()));
    assert!(cancelled.load(Ordering::Relaxed));
    assert!(loader.take().is_none());
    assert!(!loader.finish(first));
    let (latest, work, _) = loader.take().unwrap();
    assert!(
        matches!(work, Work::Load(path, ..) if path == SourceRef::file(Path::new("third.png")))
    );
    assert!(loader.finish(latest));
    assert!(loader.take().is_none());
}

#[test]
fn queued_real_preparation_preserves_targets_and_continues_past_failed_files() {
    let directory = tempfile::tempdir().unwrap();
    let paths: Vec<_> = (0..5)
        .map(|index| directory.path().join(format!("{index}.png")))
        .collect();
    for path in &paths {
        RgbaImage::new(2, 2).save(path).unwrap();
    }
    std::fs::write(&paths[1], b"corrupt PNG").unwrap();
    let mut navigation = NavigationFlow::default();
    for _ in 0..4 {
        assert!(navigation.enqueue(Navigation::Next, 0, paths.len(), ReadingMode::Single));
    }
    std::fs::remove_file(&paths[2]).unwrap();
    let prefetch = Prefetcher::new(PrefetchSettings {
        memory_mib: 0,
        ..Default::default()
    });
    let mut loader = Loader::default();
    let sources: Vec<_> = paths.iter().map(|path| SourceRef::file(path)).collect();
    let mut displayed = sources[0].clone();
    let mut committed = Vec::new();
    let mut failed = Vec::new();
    for (index, path) in paths.iter().enumerate().skip(1) {
        let ticket = navigation.start_next(loader.revision + 1).unwrap();
        assert_eq!(ticket.index, index);
        let foreground = prefetch.foreground_requested_source(&sources[index]);
        prefetch.set_allowed(false);
        prefetch.update_context_many_sources(
            sources.clone(),
            Some(sources[index].clone()),
            Vec::new(),
        );
        loader.request(Work::Load(
            sources[index].clone(),
            prefetch.clone(),
            foreground,
            MAX_TILE,
            ReadingMode::Single,
            settings::FolderOrder::Name,
            vec![index],
            Language::English,
            0,
        ));
        let (revision, work, cancelled) = loader.take().unwrap();
        let result = prepare(work, &cancelled);
        assert!(loader.finish(revision));
        let (selected, siblings) = result.selection.unwrap();
        assert_eq!(selected, SourceRef::file(path));
        assert!(!siblings.unwrap().contains(&sources[2]));
        assert!(navigation.start_next(revision + 1).is_none());
        match result.image {
            Ok(prepared) => {
                assert_eq!(prepared.media.source, sources[index]);
                assert!(!prepared.tiled.tiles.is_empty());
                assert!(!navigation.crossed_frame(ticket));
                // Supply the two UI events explicitly; this test does not run a window.
                assert_eq!(navigation.painted(revision), Some(ticket));
                displayed = prepared.media.source.clone();
                committed.push(index);
                assert!(navigation.start_next(revision + 1).is_none());
                assert!(navigation.crossed_frame(ticket));
            }
            Err(_) => {
                assert_eq!(displayed, sources[0]);
                failed.push(index);
                assert!(navigation.failed(revision));
            }
        }
    }
    assert_eq!(failed, vec![1, 2]);
    assert_eq!(committed, vec![3, 4]);
    assert_eq!(displayed, sources[4]);
    assert!(navigation.is_idle());
    assert!(loader.take().is_none());
    prefetch.shutdown();
}

#[test]
fn close_gate_waits_for_latest_save_and_failure_needs_one_more_close() {
    let mut close = CloseState::default();
    assert!(close.request(0), "no saves pending closes immediately");
    assert!(!close.request(2), "a save revision blocks closing");
    assert!(close.requested);
    assert!(
        !close.saved(1, 2, true),
        "a stale save result cannot complete the latest revision"
    );
    assert!(close.requested, "still waiting after the stale result");
    assert!(close.saved(2, 2, true), "latest success closes");

    let mut close = CloseState::default();
    assert!(!close.request(1));
    assert!(!close.saved(1, 1, false), "failure keeps the window open");
    assert!(!close.requested);
    assert!(
        close.request(1),
        "closing again acknowledges the failed save"
    );
    assert_eq!(close.completed_save, 1);
}

#[test]
fn saving_reports_only_the_latest_pending_settings() {
    let mut queue = SaveQueue::default();
    let first = AppSettings {
        prefetch: PrefetchSettings {
            before: 1,
            ..Default::default()
        },
        ..Default::default()
    };
    assert!(queue.request(1, first));
    assert_eq!(queue.next().unwrap().0, 1);
    assert!(!queue.request(2, AppSettings::default()));
    let latest = AppSettings {
        thumbnails_visible: false,
        ..Default::default()
    };
    assert!(!queue.request(3, latest.clone()));
    let (revision, saved) = queue.next().unwrap();
    assert_eq!(revision, 3);
    assert_eq!(saved, latest);
    assert!(!saved.thumbnails_visible, "preview toggle is persisted");
    assert!(queue.next().is_none());
    assert!(queue.request(4, AppSettings::default()));
}

#[test]
fn drain_saves_reports_the_last_write_and_reopens_the_queue() {
    let saves = Arc::new(Mutex::new(SaveQueue::default()));
    let settings = AppSettings {
        prefetch: PrefetchSettings {
            before: 4,
            ..Default::default()
        },
        ..Default::default()
    };
    assert!(saves.lock().unwrap().request(7, settings));
    let mut written = Vec::new();
    let result = drain_saves(&saves, |settings| {
        written.push(settings.prefetch.before);
        Ok(())
    });
    assert_eq!(result, Some((7, Ok(()))));
    assert_eq!(written, vec![4]);
    assert!(saves.lock().unwrap().request(8, AppSettings::default()));
}

#[test]
fn success_feedback_expires_only_for_the_current_generation() {
    let mut feedback = Feedback::default();
    let old = feedback.replace(FeedbackKind::Success, "Saved".into());
    let progress = feedback.replace(FeedbackKind::Progress, "Saving".into());
    assert!(!feedback.expire(old));
    assert!(!feedback.expire(progress));
    let current = feedback.replace(FeedbackKind::Success, "Saved again".into());
    assert!(feedback.expire(current));
    assert!(feedback.notice.is_none());
}

#[test]
fn settings_controls_cycle_and_restore_resets_all_fields() {
    let mut control = 0;
    let mut seen = Vec::new();
    for _ in 0..SETTING_COUNT {
        seen.push(control);
        control = next_settings_control(control, false);
    }
    assert_eq!(seen, (0..SETTING_COUNT).collect::<Vec<_>>());
    assert_eq!(control, 0);
    assert_eq!(next_settings_control(0, true), SETTING_APPLY);
    assert_eq!(step_value(0, false, 1, 50), 0);
    assert_eq!(step_value(50, true, 1, 50), 50);
    assert_eq!(step_value(2040, true, 64, 2048), 2048);

    let mut draft = AppSettings {
        prefetch: PrefetchSettings {
            before: 0,
            after: 0,
            memory_mib: 0,
        },
        thumbnails_visible: false,
        reading_mode: settings::ReadingMode::Book,
        auto_wide: false,
        keep_details: false,
        folder_order: settings::FolderOrder::Newest,
        comic_arrow_direction: settings::ComicArrowDirection::LeftNext,
        language: Language::Japanese,
    };
    restore_defaults(&mut draft);
    assert_eq!(draft.prefetch, PrefetchSettings::default());
    assert!(draft.thumbnails_visible);
    assert_eq!(draft.reading_mode, ReadingMode::Single);
    assert!(draft.auto_wide);
    assert_eq!(draft.comic_arrow_direction, ComicArrowDirection::RightNext);
    assert_eq!(draft.language, Language::Automatic);
}

#[test]
fn reading_and_arrow_setting_toggles_stay_symmetric() {
    assert_eq!(toggled_reading_mode(ReadingMode::Single), ReadingMode::Book);
    assert_eq!(toggled_reading_mode(ReadingMode::Book), ReadingMode::Single);
    assert_eq!(
        toggled_arrow_direction(ComicArrowDirection::RightNext),
        ComicArrowDirection::LeftNext
    );
    assert_eq!(
        toggled_arrow_direction(ComicArrowDirection::LeftNext),
        ComicArrowDirection::RightNext
    );
}

#[test]
fn reading_mode_change_detection_ignores_other_settings() {
    let active = AppSettings::default();
    let mut draft = active.clone();
    draft.prefetch.before = 9;
    draft.thumbnails_visible = false;
    draft.comic_arrow_direction = ComicArrowDirection::LeftNext;
    assert!(!reading_mode_changed(&active, &draft));
    draft.reading_mode = ReadingMode::Book;
    assert!(reading_mode_changed(&active, &draft));
    let mut back = draft.clone();
    back.reading_mode = ReadingMode::Single;
    assert!(!reading_mode_changed(&active, &back));
}

#[test]
fn language_cycles_and_apply_does_not_require_a_media_reload() {
    assert_eq!(cycled_language(Language::Automatic), Language::English);
    assert_eq!(
        cycled_language(Language::English),
        Language::SimplifiedChinese
    );
    assert_eq!(
        cycled_language(Language::SimplifiedChinese),
        Language::Japanese
    );
    assert_eq!(cycled_language(Language::Japanese), Language::Automatic);

    let active = AppSettings::default();
    let mut draft = active.clone();
    draft.language = Language::Japanese;
    assert!(
        !reading_mode_changed(&active, &draft),
        "language-only Apply must not reload media or clocks"
    );
    let resolved = resolve_language(draft.language);
    assert_eq!(resolved, Language::Japanese);
    assert_eq!(
        ui_text::catalog(resolved).applying_saving,
        "適用しました・設定を保存中…",
        "feedback starts in the newly applied language"
    );
    draft.language = Language::English;
    assert_eq!(resolve_language(draft.language), Language::English);
}

#[test]
fn failed_load_retains_paused_controllers_for_recovery() {
    let mut spread = Some(SpreadPlayback::new(
        [
            Some(timing(&[20, 30, 50], model::LoopMode::Infinite)),
            Some(timing(&[100, 100], model::LoopMode::Infinite)),
        ],
        Duration::ZERO,
    ));
    let prior = spread.as_ref().unwrap().frame(0, ms(35));
    assert_eq!(prior, 1);
    let mut playback = None;

    pause_controllers(&mut playback, &mut spread, ReadingMode::Book, ms(35));
    assert!(
        spread.is_some(),
        "Book controller must not be dropped on load"
    );
    assert!(!spread.as_ref().unwrap().any_playing(ms(35)));
    assert!(animation_available(ReadingMode::Book, true, [1, 3]));
    assert!(!animation_available(ReadingMode::Book, false, [1, 3]));

    let spread = spread.as_mut().unwrap();
    assert_eq!(
        group_playback_action(spread.any_playing(ms(35)), spread.all_finished(ms(35))),
        GroupPlaybackAction::Resume
    );
    spread.resume(ms(35));
    assert!(spread.any_playing(ms(35)));
    assert_eq!(
        spread.frame(0, ms(35)),
        prior,
        "recovery resumes the prior frame, not frame 0"
    );

    let mut playback = Some(Playback::new(
        [ms(20), ms(30), ms(50)],
        model::LoopMode::Infinite,
        Duration::ZERO,
    ));
    let mut no_spread = None;
    let prior = playback.as_ref().unwrap().position(ms(35)).frame;
    pause_controllers(&mut playback, &mut no_spread, ReadingMode::Single, ms(35));
    assert!(playback.is_some(), "Single controller must not be dropped");
    assert!(!playback.as_ref().unwrap().playing(ms(35)));
    assert!(animation_available(ReadingMode::Single, false, [3]));
    playback.as_mut().unwrap().play(ms(35));
    assert_eq!(playback.as_ref().unwrap().position(ms(35)).frame, prior);
}

#[test]
fn keyboard_step_cycles_the_language_and_other_choices() {
    let mut draft = AppSettings::default();
    for expected in [
        Language::English,
        Language::SimplifiedChinese,
        Language::Japanese,
        Language::Automatic,
    ] {
        step_draft_setting(SETTING_LANGUAGE, true, &mut draft);
        assert_eq!(draft.language, expected);
    }
    step_draft_setting(SETTING_LANGUAGE, false, &mut draft);
    assert_eq!(draft.language, Language::English, "both arrows cycle");
    step_draft_setting(SETTING_PREVIEWS, false, &mut draft);
    assert!(!draft.thumbnails_visible);
    step_draft_setting(SETTING_AUTO_WIDE, false, &mut draft);
    assert!(!draft.auto_wide);
    step_draft_setting(SETTING_AUTO_WIDE, true, &mut draft);
    assert!(draft.auto_wide);
}

#[test]
fn settings_save_payload_carries_the_language_choice() {
    let mut queue = SaveQueue::default();
    let settings = AppSettings {
        language: Language::SimplifiedChinese,
        ..Default::default()
    };
    assert!(queue.request(11, settings.clone()));
    let (revision, saved) = queue.next().unwrap();
    assert_eq!(revision, 11);
    assert_eq!(saved, settings);
    assert_eq!(saved.language, Language::SimplifiedChinese);
}

#[test]
fn settings_draft_apply_cancel_and_restore_leave_active_until_committed() {
    let active = AppSettings::default();
    let mut draft = active.clone();
    draft.prefetch.before = 9;
    draft.thumbnails_visible = false;
    assert_ne!(active, draft, "editing only the draft");
    // Cancel: drop the draft.
    let cancelled = active.clone();
    assert_eq!(active, cancelled);
    // Apply: validate, then commit the draft.
    assert!(draft.validate().is_ok());
    let applied = draft.clone();
    assert_eq!(applied.prefetch.before, 9);
    assert!(!applied.thumbnails_visible);
    // Restore: all fields return to defaults in the draft only.
    restore_defaults(&mut draft);
    assert_eq!(draft, active);
    assert!(AppSettings::default().thumbnails_visible);
}

#[test]
fn settings_keys_tab_adjust_activate_and_escape() {
    assert_eq!(
        settings_key_action(Key::Tab, Modifiers::NONE),
        Some(SettingsKey::Next)
    );
    assert_eq!(
        settings_key_action(Key::Tab, Modifiers::SHIFT),
        Some(SettingsKey::Previous)
    );
    assert_eq!(
        settings_key_action(Key::ArrowLeft, Modifiers::NONE),
        Some(SettingsKey::Decrease)
    );
    assert_eq!(
        settings_key_action(Key::ArrowUp, Modifiers::NONE),
        Some(SettingsKey::Increase)
    );
    assert_eq!(
        settings_key_action(Key::Enter, Modifiers::NONE),
        Some(SettingsKey::Activate)
    );
    assert_eq!(
        settings_key_action(Key::Escape, Modifiers::NONE),
        Some(SettingsKey::Cancel)
    );
    assert_eq!(
        settings_key_action(Key::W, Modifiers::COMMAND),
        Some(SettingsKey::CloseWindow)
    );
    assert_eq!(settings_key_action(Key::R, Modifiers::NONE), None);
}

#[test]
fn explicit_jump_discards_queued_navigation_targets() {
    let mut flow = NavigationFlow::default();
    let mut paths: Vec<SourceRef> = ["0.png", "1.png", "2.png"]
        .map(|path| SourceRef::file(Path::new(path)))
        .into();
    assert!(flow.enqueue(Navigation::Next, 0, paths.len(), ReadingMode::Single));
    assert!(flow.enqueue(Navigation::Next, 0, paths.len(), ReadingMode::Single));
    assert!(!flow.is_idle());
    reset_navigation(&mut flow, &mut paths);
    assert!(flow.is_idle());
    assert_eq!(flow.pending_len(), 0);
    assert!(paths.is_empty());
}

#[test]
fn thumbnail_poll_stays_low_frequency_until_visible_placeholders_settle() {
    assert_eq!(
        thumbnail_poll_delay(0, true),
        Some(Duration::from_millis(250))
    );
    assert_eq!(
        thumbnail_poll_delay(1, false),
        Some(Duration::from_millis(250))
    );
    assert_eq!(thumbnail_poll_delay(2, true), Some(Duration::from_secs(1)));
    assert_eq!(thumbnail_poll_delay(2, false), None);
}

#[test]
fn thumbnail_pictures_retire_on_missing_source_and_hidden_strip() {
    let path = SourceRef::file(Path::new("a.png"));
    let mut thumbs = ThumbImages::default();
    thumbs.update(&path, Some(Arc::new(RgbaImage::new(2, 2))));
    assert!(thumbs.get(&path).is_some());
    thumbs.update(&path, None);
    assert!(thumbs.get(&path).is_none(), "stale picture is never shown");
    thumbs.update(&path, Some(Arc::new(RgbaImage::new(2, 2))));
    thumbs.retain(&[]);
    assert!(
        thumbs.map.is_empty(),
        "hidden strip or directory change retires"
    );
}

fn media(pixels: Arc<RgbaImage>) -> Arc<model::LoadedMedia> {
    Arc::new(model::LoadedMedia {
        source: model::source::SourceRef::file(Path::new("fixture.png")),
        frames: vec![model::MediaFrame {
            pixels,
            delay: Duration::ZERO,
        }],
        loop_mode: model::LoopMode::Once,
        metadata: Arc::default(),
    })
}

fn install_fixture(app: &mut Oxeye, turns: u8) -> Arc<RgbaImage> {
    let pixels = Arc::new(RgbaImage::from_fn(4, 3, |x, y| {
        image::Rgba([(y * 4 + x) as u8, 0, 0, 255])
    }));
    let media = media(Arc::clone(&pixels));
    let source = media.source.clone();
    let tiled = Arc::new(prepare_tiles(&pixels, MAX_TILE, &AtomicBool::new(false)).unwrap());
    app.media = Some(media);
    app.tiled = Some(tiled);
    app.selected = Some(source.clone());
    app.displayed = Some(source.clone());
    app.current_file = Some(source.clone());
    app.siblings = vec![source];
    app.dimensions = (4, 3);
    app.rotation.commit(turns);
    pixels
}

fn editing_fixture() -> Oxeye {
    let mut app = test_app();
    install_fixture(&mut app, 0);
    let rotation = app.rotation;
    let source = app.media.as_ref().unwrap().source.clone();
    app.begin_edit(&Ctx::default(), rotation, None, source, false);
    app
}

fn pending_book_fixture(crop: bool) -> Oxeye {
    let mut app = test_app();
    install_fixture(&mut app, 1);
    app.settings.reading_mode = ReadingMode::Book;
    app.display_mode = ReadingMode::Book;
    app.rotation.commit(1);
    app.request_edit(crop, &Ctx::default());
    app
}

fn animated_media(
    frames: Vec<Arc<RgbaImage>>,
    delays: &[u64],
    loop_mode: model::LoopMode,
) -> Arc<model::LoadedMedia> {
    Arc::new(model::LoadedMedia {
        source: model::source::SourceRef::file(Path::new("animation.gif")),
        frames: frames
            .into_iter()
            .zip(delays)
            .map(|(pixels, delay)| model::MediaFrame {
                pixels,
                delay: Duration::from_millis(*delay),
            })
            .collect(),
        loop_mode,
        metadata: Arc::default(),
    })
}

fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

fn timing(delays: &[u64], loop_mode: model::LoopMode) -> PageTiming {
    PageTiming {
        frame_count: delays.len(),
        delays: delays.iter().copied().map(ms).collect(),
        loop_mode,
    }
}

#[test]
fn superseded_rotation_then_failed_load_keeps_the_displayed_rotation_baseline() {
    let mut rotation = Rotation::default();
    let mut loader = Loader::default();
    let source = Arc::new(RgbaImage::new(1, 1));
    let turns = rotation.request(true);
    loader.request(Work::Frame {
        media: media(source),
        frame: 0,
        turns,
        cap: MAX_TILE,
    });
    let (rotating, _, _) = loader.take().unwrap();
    // A0 is displayed; opening corrupt B supersedes the in-flight A90 rotation.
    rotation.cancel();
    loader.request(load_work("corrupt-B.png".into()));
    assert!(!loader.finish(rotating));
    let (loading, _, _) = loader.take().unwrap();
    assert!(loader.finish(loading));
    rotation.cancel();
    assert_eq!(rotation.displayed, 0);
    assert_eq!(rotation.request(true), 1);
    rotation.commit(1);
    assert_eq!(rotation.displayed, 1);
}

#[test]
fn stale_playback_frame_is_replaced_with_requested_rotation() {
    let media = Arc::new(model::LoadedMedia {
        source: model::source::SourceRef::file(Path::new("clock.gif")),
        loop_mode: model::LoopMode::Infinite,
        metadata: Arc::default(),
        frames: (0..3)
            .map(|_| model::MediaFrame {
                pixels: Arc::new(RgbaImage::new(1, 1)),
                delay: Duration::from_millis(10),
            })
            .collect(),
    });
    let mut rotation = Rotation::default();
    let turns = rotation.request(true);
    let mut loader = Loader::default();
    loader.request(Work::Frame {
        media: media.clone(),
        frame: 1,
        turns,
        cap: MAX_TILE,
    });
    let (old_revision, _, _) = loader.take().unwrap();
    assert!(loader.finish(old_revision));
    loader.request(Work::Frame {
        media,
        frame: 2,
        turns: rotation.requested,
        cap: MAX_TILE,
    });
    assert_eq!(loader.revision, old_revision + 1);
    let (_, work, _) = loader.take().unwrap();
    assert!(matches!(
        work,
        Work::Frame {
            frame: 2,
            turns: 1,
            ..
        }
    ));
    assert!(loader.pending.is_none());
    assert!(loader.take().is_none());
    assert_eq!(rotation.displayed, 0);
}

#[test]
fn rotating_animation_prepares_only_the_requested_frame_without_resetting_progress() {
    let frames = (0..3)
        .map(|index| model::MediaFrame {
            pixels: Arc::new(RgbaImage::from_pixel(2, 1, image::Rgba([index, 0, 0, 255]))),
            delay: Duration::from_millis(20),
        })
        .collect();
    let media = Arc::new(model::LoadedMedia {
        source: model::source::SourceRef::file(Path::new("animation.gif")),
        frames,
        loop_mode: model::LoopMode::Finite(2),
        metadata: Arc::default(),
    });
    let clock = Playback::new(
        media.frames.iter().map(|frame| frame.delay),
        media.loop_mode,
        Duration::ZERO,
    );
    let position = clock.position(Duration::from_millis(85));
    assert_eq!(position.frame, 1);
    let prepared = prepare(
        Work::Frame {
            media: media.clone(),
            frame: position.frame,
            turns: 1,
            cap: MAX_TILE,
        },
        &AtomicBool::new(false),
    )
    .image
    .unwrap();
    assert!(Arc::ptr_eq(&prepared.media, &media));
    assert_eq!(prepared.frame, 1);
    assert_eq!(prepared.dimensions, (1, 2));
    assert_eq!(prepared.tiled.tiles.len(), 1);
    assert!(
        media
            .frames
            .iter()
            .all(|frame| frame.pixels.dimensions() == (2, 1))
    );
    assert_eq!(clock.position(Duration::from_millis(105)).frame, 2);
    assert!(clock.position(Duration::from_millis(180)).finished);
}

#[test]
fn closing_the_loader_cancels_its_in_flight_work() {
    let mut loader = Loader::default();
    loader.request(load_work("image.png".into()));
    let (_, _, cancelled) = loader.take().unwrap();
    assert!(!cancelled.load(Ordering::Relaxed));
    drop(loader);
    assert!(cancelled.load(Ordering::Relaxed));
}

#[test]
fn large_source_is_prepared_at_original_resolution_in_safe_tiles() {
    let directory =
        std::env::temp_dir().join(format!("oxeye-ui-limit-test-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("too-wide.png");
    RgbaImage::new(4097, 1).save(&path).unwrap();
    let result = prepare(load_work(path), &AtomicBool::new(false))
        .image
        .unwrap();
    assert_eq!(result.dimensions, (4097, 1));
    assert_eq!(result.media.frames[0].pixels.dimensions(), (4097, 1));
    assert!(result.tiled.tiles.len() > 1);
    assert!(
        result
            .tiled
            .tiles
            .iter()
            .all(|tile| tile.geometry.sample.width <= MAX_TILE)
    );
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn animation_uses_every_frame_in_single_mode() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("cover.gif");
    write_test_gif(&path);
    let prefetch = Prefetcher::new(PrefetchSettings {
        memory_mib: 0,
        ..Default::default()
    });
    prefetch.set_purpose(DecodePurpose::Animated);
    let prepared = prepare(
        requested_work(path, &prefetch, ReadingMode::Single),
        &AtomicBool::new(false),
    )
    .image
    .unwrap();
    assert_eq!(prepared.media.frames.len(), 2);
    assert!(prepared.loaded);
    prefetch.shutdown();
}

#[cfg(unix)]
#[test]
fn selected_symlink_keeps_navigation_in_the_selected_folder() {
    let directory =
        std::env::temp_dir().join(format!("oxeye-ui-symlink-test-{}", std::process::id()));
    let selected_folder = directory.join("selected");
    std::fs::create_dir_all(&selected_folder).unwrap();
    let target = directory.join("target.png");
    std::fs::write(&target, b"corrupt image").unwrap();
    let selected = selected_folder.join("alias.png");
    std::os::unix::fs::symlink(&target, &selected).unwrap();
    let result = prepare(load_work(selected.clone()), &AtomicBool::new(false));
    let (path, siblings) = result.selection.unwrap();
    assert_eq!(path, SourceRef::file(&selected));
    assert_eq!(siblings.unwrap(), vec![SourceRef::file(&selected)]);
    std::fs::remove_dir_all(directory).unwrap();
}
#[test]
fn book_pairing_covers_cover_spreads_tail_and_anchor_normalization() {
    let expected = [
        (0usize, Vec::<usize>::new()),
        (1, vec![0]),
        (2, vec![0, 1]),
        (3, vec![0, 1, 2]),
        (4, vec![0, 1, 2, 3]),
        (5, vec![0, 1, 2, 3, 4]),
        (6, vec![0, 1, 2, 3, 4, 5]),
        (7, vec![0, 1, 2, 3, 4, 5, 6]),
        (8, vec![0, 1, 2, 3, 4, 5, 6, 7]),
    ];
    for (length, files) in expected {
        if files.is_empty() {
            assert!(navigation::pages(0, 0, ReadingMode::Book).is_empty());
            continue;
        }
        let mut seen = Vec::new();
        for index in &files {
            let pages = navigation::pages(*index, length, ReadingMode::Book);
            assert_eq!(
                navigation::anchor(*index, length, ReadingMode::Book),
                pages.first().copied()
            );
            seen.extend(pages.iter().copied());
        }
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen, files, "length {length}");
        assert_eq!(navigation::pages(0, length, ReadingMode::Book), vec![0]);
        let tail = navigation::pages(length - 1, length, ReadingMode::Book);
        assert_eq!(tail.last().copied(), Some(length - 1));
    }
}

#[test]
fn book_arrows_pgup_dn_and_file_jumps_keep_their_own_meaning() {
    let length = 12;
    assert_eq!(
        navigation::destination(1, length, ReadingMode::Book, Navigation::Next),
        Some(3)
    );
    assert_eq!(
        navigation::destination(3, length, ReadingMode::Book, Navigation::Previous),
        Some(1)
    );
    assert_eq!(
        navigation::destination(0, length, ReadingMode::Book, Navigation::Next),
        Some(1)
    );
    assert_eq!(
        navigation::destination(0, length, ReadingMode::Book, Navigation::JumpFiles(10)),
        Some(9)
    );
    assert_eq!(
        navigation::destination(11, length, ReadingMode::Book, Navigation::JumpFiles(-10)),
        Some(1)
    );
    assert_eq!(
        key_action(Key::PageDown, Modifiers::NONE),
        Some(Action::Next)
    );
    assert_eq!(
        key_action(Key::PageUp, Modifiers::NONE),
        Some(Action::Previous)
    );
    assert_eq!(
        key_action(Key::ArrowRight, Modifiers::NONE),
        Some(Action::Pan {
            vertical: false,
            forward: true
        })
    );
    assert_eq!(
        horizontal_navigation(true, ComicArrowDirection::RightNext),
        Navigation::Next
    );
    assert_eq!(
        horizontal_navigation(true, ComicArrowDirection::LeftNext),
        Navigation::Previous
    );
    assert_eq!(
        horizontal_navigation(false, ComicArrowDirection::RightNext),
        Navigation::Previous
    );
    assert_eq!(
        horizontal_navigation(false, ComicArrowDirection::LeftNext),
        Navigation::Next
    );
}

#[test]
fn joint_spread_fit_actual_top_alignment_and_gap() {
    let dimensions = [(200, 400), (300, 250)];
    let (joint, centers) = spread_layout(&dimensions);
    assert_eq!(joint, (524, 400));
    let top = |index: usize| centers[index][1] - dimensions[index].1 as f32 / 2.;
    assert_eq!(top(0), top(1));
    let right_left = centers[0][0] - 200. / 2.;
    let left_right = centers[1][0] + 300. / 2.;
    assert_eq!(right_left - left_right, viewer::BOOK_GAP as f32);
    assert_eq!(fit_scale(joint, vec2(1048., 448.), 1.), 1.);
    assert_eq!(fit_scale(joint, vec2(524., 200.), 1.), 0.38);
    for dpi in [1., 1.25, 2.] {
        assert!((joint.0 as f32 * actual_scale(dpi) * dpi - joint.0 as f32).abs() < 0.001);
        assert!((joint.1 as f32 * actual_scale(dpi) * dpi - joint.1 as f32).abs() < 0.001);
    }
}

#[test]
fn book_whole_spread_preparation_is_atomic_and_keeps_previous_pages() {
    let directory = tempfile::tempdir().unwrap();
    let paths: Vec<_> = (0..3)
        .map(|index| directory.path().join(format!("{index}.png")))
        .collect();
    for path in &paths {
        RgbaImage::new(4, 3).save(path).unwrap();
    }
    let prefetch = Prefetcher::new(PrefetchSettings {
        memory_mib: 0,
        ..Default::default()
    });
    prefetch.set_purpose(DecodePurpose::Animated);
    let good = prepare(
        requested_source_work_spread(
            SourceRef::file(&paths[1]),
            &prefetch,
            ReadingMode::Book,
            vec![1, 2],
        ),
        &AtomicBool::new(false),
    )
    .image
    .unwrap();
    assert_eq!(good.others.len(), 1);
    std::fs::write(&paths[2], b"broken partner").unwrap();
    let failed = prepare(
        requested_source_work_spread(
            SourceRef::file(&paths[1]),
            &prefetch,
            ReadingMode::Book,
            vec![1, 2],
        ),
        &AtomicBool::new(false),
    );
    assert!(failed.image.is_err());
    assert_eq!(failed.selection.unwrap().0, SourceRef::file(&paths[1]));
    assert_eq!(good.others.len(), 1, "old spread remains intact");
    prefetch.shutdown();
}

#[test]
fn book_rotation_prepares_both_pages_and_preserves_source_pixels() {
    let first = media(Arc::new(RgbaImage::from_pixel(
        2,
        3,
        image::Rgba([255, 1, 2, 255]),
    )));
    let second = media(Arc::new(RgbaImage::from_pixel(
        4,
        2,
        image::Rgba([3, 200, 4, 128]),
    )));
    let image = prepare(
        Work::Spread {
            media: vec![first.clone(), second.clone()],
            frames: vec![0, 0],
            turns: 1,
            cap: MAX_TILE,
        },
        &AtomicBool::new(false),
    )
    .image
    .unwrap();
    assert_eq!(image.mode, ReadingMode::Book);
    assert_eq!(image.tiled.dimensions, (3, 2));
    assert_eq!(image.others[0].tiled.dimensions, (2, 4));
    assert_eq!(image.dimensions, (29, 4));
    assert_eq!(image.tiled.tiles[0].bgra[..4], [2, 1, 255, 255]);
    assert_eq!(image.others[0].tiled.tiles[0].bgra[..4], [4, 200, 3, 128]);
    assert_eq!(first.frames[0].pixels.dimensions(), (2, 3));
    assert_eq!(second.frames[0].pixels.dimensions(), (4, 2));
}

#[test]
fn book_keeps_animated_gif_frames_like_single() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("cover.gif");
    write_test_gif(&path);
    let prefetch = Prefetcher::new(PrefetchSettings {
        memory_mib: 0,
        ..Default::default()
    });
    prefetch.set_purpose(DecodePurpose::Animated);
    let book = prepare(
        requested_work(path.clone(), &prefetch, ReadingMode::Book),
        &AtomicBool::new(false),
    )
    .image
    .unwrap();
    assert_eq!(book.mode, ReadingMode::Book);
    assert_eq!(book.media.frames.len(), 2);
    assert!(page_timing(&book.media).is_some());
    let single = prepare(
        requested_work(path, &prefetch, ReadingMode::Single),
        &AtomicBool::new(false),
    )
    .image
    .unwrap();
    assert_eq!(single.media.frames.len(), 2);
    prefetch.shutdown();
}

#[test]
fn mode_shortcut_is_repeat_suppressed_and_persisted_in_the_queue() {
    assert_eq!(
        key_action(Key::M, Modifiers::NONE),
        Some(Action::ToggleMode)
    );
    assert_eq!(key_action(Key::M, Modifiers::COMMAND), None);
    assert_eq!(key_action(Key::M, Modifiers::SHIFT), None);
    assert!(!action_allows_repeat(Action::ToggleMode));
    assert!(action_allows_repeat(Action::Next));
    let mut flow = NavigationFlow::default();
    let mut paths: Vec<SourceRef> = ["0.png", "1.png", "2.png"]
        .map(|path| SourceRef::file(Path::new(path)))
        .into();
    assert!(flow.enqueue(Navigation::Next, 0, paths.len(), ReadingMode::Book));
    reset_navigation(&mut flow, &mut paths);
    assert!(flow.is_idle() && paths.is_empty());

    let mut queue = SaveQueue::default();
    let settings = AppSettings {
        reading_mode: ReadingMode::Book,
        ..Default::default()
    };
    assert!(queue.request(1, settings.clone()));
    assert_eq!(queue.next().unwrap(), (1, settings));

    let clicked = Some(SourceRef::file(Path::new("2.png")));
    let anchor = Some(SourceRef::file(Path::new("1.png")));
    assert_eq!(
        mode_target(&clicked, &anchor, &None),
        clicked,
        "switching layouts keeps the clicked page, not the spread anchor"
    );
    assert_eq!(mode_target(&None, &anchor, &clicked), anchor);
}
#[test]
fn animation_changes_only_pages_whose_target_moved() {
    assert_eq!(animation_changes(&[0, 0], &[0, 0]), Vec::new());
    assert_eq!(animation_changes(&[1, 0], &[0, 0]), vec![(0, 1)]);
    assert_eq!(animation_changes(&[1, 1], &[0, 0]), vec![(0, 1), (1, 1)]);
    assert!(animation_frame_is_current(2, 2, 0));
    assert!(!animation_frame_is_current(1, 2, 0), "target advanced");
    assert!(!animation_frame_is_current(0, 0, 0), "already committed");
}

#[test]
fn slow_preparation_rejects_stale_pages_and_resubmits_both_targets() {
    let requested = [1, 0];
    let now_targets = [2, 1];
    let committed = [0, 0];
    assert!(requested.iter().zip(now_targets).zip(committed).all(
        |((prepared, target), committed)| !animation_frame_is_current(*prepared, target, committed)
    ));
    assert_eq!(
        animation_changes(&now_targets, &committed),
        vec![(0, 2), (1, 1)],
        "both pages remain scheduled after stale preparation"
    );
}

#[test]
fn finite_page_finishes_while_infinite_partner_keeps_playing() {
    let spread = SpreadPlayback::new(
        [
            Some(timing(&[20, 30, 50], model::LoopMode::Once)),
            Some(timing(&[100, 100], model::LoopMode::Infinite)),
        ],
        Duration::ZERO,
    );
    assert_eq!(spread.targets(ms(500)), [2, 1]);
    assert!(spread_any_playing(
        &Some(SpreadPlayback::new(
            [
                Some(timing(&[20, 30, 50], model::LoopMode::Once)),
                Some(timing(&[100, 100], model::LoopMode::Infinite)),
            ],
            Duration::ZERO,
        )),
        ms(500)
    ));
    assert!(!spread.all_finished(ms(500)));
}

#[test]
fn group_playback_policy_pauses_resumes_and_restarts() {
    assert_eq!(
        group_playback_action(true, false),
        GroupPlaybackAction::Pause
    );
    assert_eq!(
        group_playback_action(false, true),
        GroupPlaybackAction::Restart
    );
    assert_eq!(
        group_playback_action(false, false),
        GroupPlaybackAction::Resume
    );
}

#[test]
fn rotation_keeps_current_page_frames_and_clock_progress() {
    let first = animated_media(
        (0..3)
            .map(|index| Arc::new(RgbaImage::from_pixel(2, 1, image::Rgba([index, 0, 0, 255]))))
            .collect(),
        &[20, 30, 50],
        model::LoopMode::Infinite,
    );
    let second = animated_media(
        (0..2)
            .map(|index| Arc::new(RgbaImage::from_pixel(3, 1, image::Rgba([0, index, 0, 255]))))
            .collect(),
        &[100, 100],
        model::LoopMode::Infinite,
    );
    let mut clocks = SpreadPlayback::new(
        [
            Some(timing(&[20, 30, 50], model::LoopMode::Infinite)),
            Some(timing(&[100, 100], model::LoopMode::Infinite)),
        ],
        Duration::ZERO,
    );
    clocks.pause(ms(35));
    let frames = clocks.targets(ms(35));
    assert_eq!(frames, [1, 0]);
    let prepared = prepare(
        Work::Spread {
            media: vec![first, second],
            frames: frames.clone(),
            turns: 1,
            cap: MAX_TILE,
        },
        &AtomicBool::new(false),
    )
    .image
    .unwrap();
    assert_eq!(prepared.frame, frames[0]);
    assert_eq!(prepared.others[0].frame, frames[1]);
    assert_eq!(prepared.tiled.dimensions, (1, 2));
    assert_eq!(prepared.others[0].tiled.dimensions, (1, 3));
    clocks.resume(ms(35));
    assert!(clocks.any_playing(ms(35)));
    assert_eq!(clocks.frame(0, ms(35)), 1, "rotation did not reset A");
    assert_eq!(clocks.frame(1, ms(35)), 0, "rotation did not reset B");
}

#[test]
fn animation_job_prepares_only_changed_pages_and_frame_indices() {
    let media = animated_media(
        (0..3)
            .map(|index| Arc::new(RgbaImage::from_pixel(2, 1, image::Rgba([index, 0, 0, 255]))))
            .collect(),
        &[20, 30, 50],
        model::LoopMode::Infinite,
    );
    let result = prepare(
        Work::AnimateSpread {
            generation: 7,
            pages: vec![AnimatePage {
                page: 0,
                media,
                frame: 2,
            }],
            turns: 0,
            cap: MAX_TILE,
        },
        &AtomicBool::new(false),
    );
    assert!(result.image.is_err(), "animation carries no whole image");
    let update = result.animation.unwrap().unwrap();
    assert_eq!(update.generation, 7);
    assert_eq!(update.pages.len(), 1);
    assert_eq!(update.pages[0].page, 0);
    assert_eq!(update.pages[0].frame, 2);
    assert_eq!(update.pages[0].tiled.dimensions, (2, 1));
    assert_eq!(update.pages[0].tiled.tiles[0].bgra[..4], [0, 0, 2, 255]);
}

#[test]
fn gif_plus_static_builds_one_clock_and_suppresses_background_while_playing() {
    let still = media(Arc::new(RgbaImage::new(2, 2)));
    let gif = animated_media(
        (0..2)
            .map(|index| Arc::new(RgbaImage::from_pixel(2, 2, image::Rgba([index, 0, 0, 255]))))
            .collect(),
        &[100, 100],
        model::LoopMode::Once,
    );
    assert!(page_timing(&still).is_none());
    assert!(page_timing(&gif).is_some());
    let spread = SpreadPlayback::new([page_timing(&still), page_timing(&gif)], Duration::ZERO);
    assert_eq!(spread.targets(ms(150)), [0, 1]);
    assert!(spread_any_playing(&Some(spread), ms(150)));
    assert!(!SpreadPlayback::new([None, None], Duration::ZERO).any_playing(Duration::ZERO));
}

#[test]
fn edit_shortcuts_distinguish_command_shift_and_keep_legacy_keys() {
    assert_eq!(key_action(Key::C, Modifiers::NONE), Some(Action::Edit));
    assert_eq!(
        key_action(Key::X, Modifiers::NONE),
        Some(Action::FlipHorizontal)
    );
    assert_eq!(
        key_action(Key::Y, Modifiers::NONE),
        Some(Action::FlipVertical)
    );
    assert_eq!(
        key_action(Key::Enter, Modifiers::NONE),
        Some(Action::CropApply)
    );
    assert_eq!(
        key_action(Key::Escape, Modifiers::NONE),
        Some(Action::Escape)
    );
    assert_eq!(
        key_action(Key::S, Modifiers::COMMAND),
        Some(Action::SaveOverwrite)
    );
    let command_shift = Modifiers {
        command: true,
        shift: true,
        ..Default::default()
    };
    assert_eq!(key_action(Key::S, command_shift), Some(Action::SaveAs));
    assert_eq!(
        key_action(Key::Z, Modifiers::COMMAND),
        Some(Action::UndoEdit)
    );
    assert_eq!(key_action(Key::S, Modifiers::NONE), None);
    // Existing shortcuts keep their meaning.
    assert_eq!(key_action(Key::C, Modifiers::COMMAND), Some(Action::Copy));
    assert_eq!(
        key_action(Key::W, Modifiers::NONE),
        Some(Action::WideToggle)
    );
    assert_eq!(
        key_action(Key::M, Modifiers::NONE),
        Some(Action::ToggleMode)
    );
    assert_eq!(key_action(Key::P, Modifiers::NONE), Some(Action::Playback));
    assert_eq!(
        key_action(Key::Enter, Modifiers::ALT),
        Some(Action::Fullscreen)
    );
    for action in [
        Action::Edit,
        Action::UndoEdit,
        Action::FlipHorizontal,
        Action::FlipVertical,
        Action::SaveOverwrite,
        Action::SaveAs,
        Action::CropApply,
        Action::CropCancel,
        Action::EditExit,
    ] {
        assert!(!action_allows_repeat(action), "{action:?} must not repeat");
    }
}

#[test]
fn editing_bakes_display_rotation_and_exit_restores_the_original_view() {
    let ctx = Ctx::default();
    let mut app = test_app();
    install_fixture(&mut app, 1);
    let original = app.media.clone().unwrap();
    let rotation = app.rotation;
    let source = app.media.as_ref().unwrap().source.clone();
    app.begin_edit(&ctx, rotation, None, source, false);
    assert!(app.editing());
    assert_eq!(app.rotation.displayed, 0);
    assert_eq!(app.rotation.requested, 0);
    assert_eq!(app.dimensions, (3, 4));
    assert_eq!(app.edit_ui.as_ref().unwrap().original_rotation.displayed, 1);

    app.perform(Action::RotateLeft, Rect::NOTHING, &ctx);
    assert!(app.edit_ui.as_ref().unwrap().session.dirty());
    assert_eq!(app.dimensions, (4, 3));
    app.perform(Action::FlipHorizontal, Rect::NOTHING, &ctx);
    assert_eq!(app.dimensions, (4, 3));

    app.perform(Action::UndoEdit, Rect::NOTHING, &ctx);
    assert_eq!(app.dimensions, (4, 3));
    assert!(app.edit_ui.as_ref().unwrap().session.dirty());
    app.perform(Action::UndoEdit, Rect::NOTHING, &ctx);
    assert_eq!(app.dimensions, (3, 4));
    assert!(!app.edit_ui.as_ref().unwrap().session.dirty());
    assert_eq!(app.rotation.displayed, 0);

    app.perform(Action::EditExit, Rect::NOTHING, &ctx);
    assert!(!app.editing());
    assert_eq!(app.rotation.displayed, 1);
    assert_eq!(app.rotation.requested, 1);
    assert_eq!(app.dimensions, (4, 3));
    assert!(Arc::ptr_eq(app.media.as_ref().unwrap(), &original));
}

#[test]
fn book_edit_remembers_and_restores_book_mode() {
    let ctx = Ctx::default();
    let mut app = test_app();
    install_fixture(&mut app, 0);
    app.settings.reading_mode = ReadingMode::Book;
    app.display_mode = ReadingMode::Book;
    let rotation = app.rotation;
    let source = app.media.as_ref().unwrap().source.clone();
    app.begin_edit(&ctx, rotation, Some(ReadingMode::Book), source, false);
    assert_eq!(
        app.edit_ui.as_ref().unwrap().restore_mode,
        Some(ReadingMode::Book)
    );
    app.perform(Action::EditExit, Rect::NOTHING, &ctx);
    assert!(!app.editing());
    assert_eq!(app.settings.reading_mode, ReadingMode::Book);
    app.loader.cancel();
}

#[test]
fn edit_rejects_read_only_formats_and_archive_overwrite() {
    use crate::model::source::ArchiveKind;
    let ctx = Ctx::default();
    for name in ["scan.tiff", "icon.ico"] {
        let mut app = test_app();
        install_fixture(&mut app, 0);
        let source = SourceRef::file(Path::new(name));
        app.media = Some(Arc::new(model::LoadedMedia {
            source: source.clone(),
            frames: vec![model::MediaFrame {
                pixels: Arc::new(RgbaImage::new(4, 3)),
                delay: Duration::ZERO,
            }],
            loop_mode: model::LoopMode::Once,
            metadata: Arc::default(),
        }));
        app.selected = Some(source.clone());
        app.displayed = Some(source.clone());
        app.current_file = Some(source);
        app.request_edit(false, &ctx);
        assert!(!app.editing(), "{name} must stay read-only");
        assert!(
            app.feedback
                .notice
                .as_ref()
                .is_some_and(|notice| notice.text.contains("PNG")),
            "{name} should explain the writable formats"
        );
    }

    let mut app = editing_fixture();
    let archive = SourceRef::Archive {
        archive: PathBuf::from("book.cbz"),
        archive_len: 1,
        archive_mtime_secs: 0,
        archive_mtime_nanos: 0,
        kind: ArchiveKind::Zip,
        index: 0,
        name: "page.png".into(),
        size: 0,
        crc: 0,
    };
    app.selected = Some(archive.clone());
    app.edit_ui.as_mut().unwrap().source = archive.clone();
    app.request_save_overwrite(&ctx);
    assert!(app.edit_ui.as_ref().unwrap().confirm.is_none());
    assert_eq!(
        app.feedback
            .notice
            .as_ref()
            .map(|notice| notice.text.as_str()),
        Some(app.text().archive_cannot_overwrite)
    );
    assert_eq!(editable_format(&archive), Some(export::ExportFormat::Png));
    let mut gif = archive;
    match &mut gif {
        SourceRef::Archive { name, .. } => *name = "page.gif".into(),
        SourceRef::File(_) => unreachable!(),
    }
    assert_eq!(editable_format(&gif), Some(export::ExportFormat::Gif));
    assert_eq!(
        editable_format(&SourceRef::file(Path::new("scan.tiff"))),
        None
    );
}

#[test]
fn crop_enter_applies_and_escape_cancels_without_touching_the_session() {
    let ctx = Ctx::default();
    let mut app = editing_fixture();
    app.perform(Action::CropApply, Rect::NOTHING, &ctx);
    assert!(!app.crop_active());
    assert!(!app.edit_ui.as_ref().unwrap().session.dirty());

    app.enter_crop();
    assert!(app.crop_active());
    if let Some(crop) = app.edit_ui.as_mut().and_then(|edit| edit.crop.as_mut()) {
        crop.rect = edit::PixelRect {
            x: 1,
            y: 0,
            w: 2,
            h: 2,
        };
    }
    app.perform(Action::CropApply, Rect::NOTHING, &ctx);
    assert!(!app.crop_active());
    assert_eq!(app.dimensions, (2, 2));
    assert!(app.edit_ui.as_ref().unwrap().session.dirty());

    app.enter_crop();
    assert!(app.crop_active());
    // Esc leaves crop mode but keeps the applied edit.
    app.perform(Action::Escape, Rect::NOTHING, &ctx);
    assert!(!app.crop_active());
    assert!(app.editing());
    assert_eq!(app.dimensions, (2, 2));
    assert!(app.edit_ui.as_ref().unwrap().session.dirty());

    app.perform(Action::Escape, Rect::NOTHING, &ctx);
    assert!(!app.editing());
    assert_eq!(app.dimensions, (4, 3));
}

#[test]
fn editing_swallows_navigation_mode_and_preview_shortcuts() {
    let ctx = Ctx::default();
    let mut app = editing_fixture();
    app.siblings.push(SourceRef::file(Path::new("next.png")));
    let source = app.selected.clone().unwrap();
    for action in [
        Action::Next,
        Action::Previous,
        Action::First,
        Action::Last,
        Action::JumpFiles(1),
        Action::Pan {
            vertical: false,
            forward: true,
        },
        Action::ToggleMode,
        Action::WideToggle,
        Action::Playback,
    ] {
        app.perform(action, Rect::NOTHING, &ctx);
    }
    assert_eq!(app.selected.as_ref(), Some(&source));
    assert!(app.navigation.is_idle());
    assert_eq!(app.settings.reading_mode, ReadingMode::Single);
    let visible = app.settings.thumbnails_visible;
    app.toggle_previews(&ctx);
    assert_eq!(app.settings.thumbnails_visible, visible);
}

#[test]
fn book_request_edit_defers_entry_until_the_single_frame_commits() {
    let ctx = Ctx::default();
    let mut app = test_app();
    install_fixture(&mut app, 0);
    app.settings.reading_mode = ReadingMode::Book;
    app.display_mode = ReadingMode::Book;
    app.request_edit(true, &ctx);
    assert!(!app.editing());
    assert!(app.edit_pending.is_some());
    let pending = app.edit_pending.as_ref().unwrap();
    assert_eq!(pending.restore, ReadingMode::Book);
    assert!(pending.crop);
    assert_eq!(pending.source, app.media.as_ref().unwrap().source);
    assert_eq!(app.settings.reading_mode, ReadingMode::Single);
    app.edit_pending = None;
    app.loader.cancel();
}

#[test]
fn overwrite_confirmation_targets_the_original_and_escape_cancels_it() {
    let ctx = Ctx::default();
    let mut app = editing_fixture();
    app.request_save_overwrite(&ctx);
    let confirm = app
        .edit_ui
        .as_ref()
        .unwrap()
        .confirm
        .as_ref()
        .expect("overwrite asks for confirmation");
    assert_eq!(confirm.format, export::ExportFormat::Png);
    assert!(confirm.path.ends_with("fixture.png"));
    assert!(confirm.overwrite);
    app.perform(Action::Escape, Rect::NOTHING, &ctx);
    assert!(app.edit_ui.as_ref().unwrap().confirm.is_none());
    assert!(app.editing());
}

#[test]
fn edit_rejects_when_the_selection_no_longer_matches_the_media() {
    let ctx = Ctx::default();
    let mut app = test_app();
    install_fixture(&mut app, 0);
    let failed = SourceRef::file(Path::new("failed-target.png"));
    app.selected = Some(failed.clone());
    app.request_edit(false, &ctx);
    assert!(!app.editing());
    assert_eq!(
        app.feedback
            .notice
            .as_ref()
            .map(|notice| notice.text.as_str()),
        Some(app.text().edit_source_mismatch)
    );
    // The frozen edit source is used for saves, not `selected`.
    let mut app = editing_fixture();
    let frozen = app.edit_ui.as_ref().unwrap().source.clone();
    app.selected = Some(failed);
    app.request_save_overwrite(&ctx);
    let confirm = app
        .edit_ui
        .as_ref()
        .unwrap()
        .confirm
        .as_ref()
        .expect("overwrite still targets the frozen source");
    assert_eq!(confirm.path.as_path(), frozen.path());
    assert!(confirm.overwrite);
}

#[test]
fn enter_never_confirms_an_overwrite_but_tab_and_space_do() {
    for modifiers in [
        Modifiers::NONE,
        Modifiers::SHIFT,
        Modifiers::COMMAND,
        Modifiers::ALT,
        Modifiers::COMMAND | Modifiers::SHIFT,
        Modifiers::COMMAND | Modifiers::ALT,
    ] {
        assert_eq!(confirm_key_action(Key::Enter, modifiers), None);
    }
    let directory = tempfile::tempdir().unwrap();
    let ctx = Ctx::default();
    let mut app = editing_fixture();
    app.edit_ui.as_mut().unwrap().source = SourceRef::file(&directory.path().join("fixture.png"));
    app.request_save_overwrite(&ctx);
    assert!(app.save_confirm().is_some());
    // Cancel is preselected, so even Enter after Tab writes nothing.
    app.key_pressed(Key::Tab, Modifiers::NONE, false, &ctx);
    app.key_pressed(Key::Enter, Modifiers::NONE, false, &ctx);
    assert_eq!(app.confirm_control, CONFIRM_REPLACE);
    assert!(app.save_confirm().is_some());
    assert!(app.edit_ui.as_ref().unwrap().saving.is_none());
    app.key_pressed(Key::Space, Modifiers::NONE, false, &ctx);
    assert!(app.save_confirm().is_none());
    assert!(app.edit_ui.as_ref().unwrap().saving.is_some());
    wait_until(|| {
        app.poll_save(&ctx);
        !app.editing()
    });
    assert!(directory.path().join("fixture.png").exists());
}

#[test]
fn animated_gif_edits_reach_every_frame_and_exit_restores_the_animation() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("a.gif");
    let frame = |tag: u8| {
        RgbaImage::from_fn(6, 4, |x, y| {
            image::Rgba([tag, (x * 10) as u8, (y * 10) as u8, 255])
        })
    };
    let frames = [frame(1), frame(2), frame(3)];
    let write = |path: &Path| {
        export::atomic_write_with(path, |file| {
            let sources: Vec<_> = frames.iter().collect();
            gif_export::encode(
                file,
                3,
                model::LoopMode::Infinite,
                Some(&sources),
                |index| Ok((frames[index].clone(), Duration::from_millis(200))),
            )
        })
        .unwrap()
    };
    write(&path);
    let original = std::fs::read(&path).unwrap();
    let ctx = Ctx::default();
    let mut app = test_app();
    app.open_path(path.clone(), &ctx);
    finish_load(&mut app, &ctx);
    assert!(app.has_animation());

    app.request_edit(false, &ctx);
    assert!(app.editing());
    assert_eq!(app.edit_frames(), 3);
    app.apply_edit_op(edit::EditOp::RotateCw, &ctx);
    app.step_edit_frame(false, &ctx);
    let edit = app.edit_ui.as_ref().unwrap();
    assert_eq!(edit.frame, 2, "stepping wraps");
    assert_eq!(
        **edit.session.preview(),
        model::rotate_image(&frames[2], true)
    );
    app.tick(&ctx);
    assert!(
        !app.busy(),
        "the paused animation asks for nothing while editing"
    );

    app.exit_edit(&ctx);
    assert!(app.has_animation(), "leaving without saving restores it");
    assert_eq!(app.frame, 0);
    assert_eq!(std::fs::read(&path).unwrap(), original);

    app.request_edit(false, &ctx);
    app.apply_edit_op(edit::EditOp::FlipHorizontal, &ctx);
    app.apply_edit_op(
        edit::EditOp::Crop(edit::PixelRect {
            x: 1,
            y: 1,
            w: 3,
            h: 2,
        }),
        &ctx,
    );
    app.request_save_overwrite(&ctx);
    assert_eq!(
        app.save_confirm().unwrap().format,
        export::ExportFormat::Gif
    );
    app.confirm_save(&ctx);
    wait_until(|| {
        app.poll_save(&ctx);
        !app.editing()
    });
    let saved = model::load_media(&path, &AtomicBool::new(false)).unwrap();
    assert_eq!(saved.loop_mode, model::LoopMode::Infinite);
    assert_eq!(saved.frames.len(), 3);
    for (saved, source) in saved.frames.iter().zip(&frames) {
        let flipped = image::imageops::flip_horizontal(source);
        let expected = image::imageops::crop_imm(&flipped, 1, 1, 3, 2).to_image();
        assert_eq!(*saved.pixels, expected);
        assert_eq!(saved.delay, Duration::from_millis(200));
    }
}

#[test]
fn crop_handles_scale_with_dpi_and_stay_grabbable() {
    assert_eq!(crop_handle_size(1.), 8.);
    assert_eq!(crop_handle_size(0.5), 8.);
    assert!((crop_handle_size(2.) - 9.5).abs() < 1e-4);
    assert_eq!(crop_handle_size(4.), 12.);
    assert!(crop_handle_size(2.) > crop_handle_size(1.));

    // The same point that is outside a 1x hit radius is inside a 2x one.
    let screen = [100., 100., 200., 100.];
    let edge = Pos2::new(100. + 200. + 7., 100. + 50.);
    assert_eq!(
        crop_handle_at(screen, edge, crop_handle_size(1.)),
        Some(CropHandle::East)
    );
    assert_eq!(crop_handle_at(screen, edge, 1.), None);
}

#[test]
fn crop_handle_points_push_outward_only_for_tiny_rects() {
    let screen = [100., 200., 300., 200.];
    let points = crop_handle_points(screen, 9.);
    let center_of = |handle: CropHandle| {
        points
            .iter()
            .find(|(candidate, _)| *candidate == handle)
            .map(|(_, pos)| *pos)
            .unwrap()
    };
    assert_eq!(center_of(CropHandle::NorthWest), Pos2::new(100., 200.));
    assert_eq!(center_of(CropHandle::SouthEast), Pos2::new(400., 400.));
    assert_eq!(center_of(CropHandle::North), Pos2::new(250., 200.));
    assert_eq!(center_of(CropHandle::West), Pos2::new(100., 300.));

    // A 1x1 crop at high zoom is a single point on screen; the corner and
    // edge handles must leave the rect, or all eight overlap.
    let tiny = crop_handle_points([100., 100., 0., 0.], 9.);
    for (handle, pos) in tiny {
        assert!(
            pos != Pos2::new(100., 100.),
            "{handle:?} is still stacked on the rect"
        );
        if matches!(handle, CropHandle::NorthWest | CropHandle::SouthEast) {
            assert!(
                pos.x <= 100. - 9. + 1e-4 || pos.x >= 100. + 9. - 1e-4,
                "{handle:?} {pos:?}"
            );
        }
    }
    let tiny_center_of = |handle: CropHandle| {
        tiny.iter()
            .find(|(candidate, _)| *candidate == handle)
            .map(|(_, pos)| *pos)
            .unwrap()
    };
    assert_eq!(tiny_center_of(CropHandle::NorthWest), Pos2::new(91., 91.));
    assert_eq!(tiny_center_of(CropHandle::SouthEast), Pos2::new(109., 109.));
}

#[test]
fn tiny_rect_handles_hit_their_own_centres() {
    use CropHandle::*;
    // A sub-pixel rect on screen: every handle is pushed out by `size`, so
    // neighbouring hit boxes overlap heavily.
    let screen = [100., 100., 0.1, 0.1];
    let size = 8.;
    let points = crop_handle_points(screen, size);
    for (handle, center) in points {
        assert_eq!(
            crop_handle_at(screen, center, size),
            Some(handle),
            "{handle:?} centre must hit itself, not a neighbour"
        );
    }
    // Off-centre clicks inside an overlap still resolve to the nearest one.
    let north = points
        .iter()
        .find(|(handle, _)| *handle == North)
        .unwrap()
        .1;
    let closer_to_north = Pos2::new(north.x - 1., north.y);
    assert_eq!(crop_handle_at(screen, closer_to_north, size), Some(North));
}

#[test]
fn resize_uses_the_pointer_delta_so_outward_handles_do_not_jump() {
    use CropHandle::*;
    let origin = edit::PixelRect {
        x: 10,
        y: 10,
        w: 2,
        h: 2,
    };
    for handle in [
        NorthWest, North, NorthEast, East, SouthEast, South, SouthWest, West,
    ] {
        assert_eq!(
            resize_crop(origin, handle, [0., 0.], (100, 100)),
            origin,
            "{handle:?} must not move before the pointer does"
        );
    }
    // The East handle of this 2px rect is drawn 8pt out, so the press point is
    // at ~20.5px, not at the 12px edge. One pixel of drag must add one pixel.
    let anchor = [20.5, 11.];
    let point = [21.5, 11.];
    let dragged = resize_crop(
        origin,
        East,
        [point[0] - anchor[0], point[1] - anchor[1]],
        (100, 100),
    );
    assert_eq!(dragged.w, 3, "the outward offset is not a boundary");
    assert_eq!(dragged, edit::PixelRect { w: 3, ..origin });

    // Edges stay in the image and the one-pixel minimum is preserved.
    assert_eq!(
        resize_crop(origin, NorthWest, [-50., -50.], (100, 100)),
        edit::PixelRect {
            x: 0,
            y: 0,
            w: 12,
            h: 12
        }
    );
    assert_eq!(
        resize_crop(origin, East, [-50., 0.], (100, 100)),
        edit::PixelRect {
            x: 0,
            y: 10,
            w: 1,
            h: 2
        }
    );
}

#[test]
fn crop_hover_maps_every_handle_to_a_resize_cursor() {
    use CropHandle::*;
    for (handle, icon) in [
        (NorthWest, Cursor::ResizeNwSe),
        (SouthEast, Cursor::ResizeNwSe),
        (NorthEast, Cursor::ResizeNeSw),
        (SouthWest, Cursor::ResizeNeSw),
        (North, Cursor::ResizeVertical),
        (South, Cursor::ResizeVertical),
        (East, Cursor::ResizeHorizontal),
        (West, Cursor::ResizeHorizontal),
    ] {
        assert_eq!(crop_cursor(handle), icon, "{handle:?}");
    }
}

#[test]
fn crop_zoom_hint_only_appears_below_half_a_pixel_per_pixel() {
    assert!(crop_needs_zoom(0.2, 1.));
    assert!(!crop_needs_zoom(0.5, 1.));
    assert!(!crop_needs_zoom(1., 1.));
    // The hint must agree with the footer's physical-pixel percentage.
    assert!(!crop_needs_zoom(0.45, 1.25));
    assert!(crop_needs_zoom(0.35, 1.25));
    assert!(crop_needs_zoom(0.2, 2.));
    assert!(!crop_needs_zoom(0.25, 2.));
}

#[test]
fn footer_navigation_buttons_disable_during_editing() {
    assert!(!footer_navigation_enabled(true, true));
    assert!(footer_navigation_enabled(false, true));
    assert!(!footer_navigation_enabled(false, false));
    assert!(!footer_navigation_enabled(true, false));
}

#[test]
fn indeterminate_progress_span_stays_inside_its_track() {
    for width in [80.0_f32, 460.] {
        let thumb = (width * 0.3).min(120.);
        for step in 0..10 {
            let (start, end) = indeterminate_span(step as f32 / 10., width);
            assert!(start >= 0. && end <= width + 1e-4, "{start}..{end}");
            assert!((end - start - thumb).abs() < 1e-4);
        }
        let (start, end) = indeterminate_span(0., width);
        assert!(
            start.abs() < 1e-4 && (end - thumb).abs() < 1e-4,
            "enters left"
        );
    }
    // Clamped phases never leave the track.
    let clamped = indeterminate_span(-1., 100.);
    assert!(clamped.0.abs() < 1e-4 && (clamped.1 - 30.).abs() < 1e-4);
    let clamped = indeterminate_span(2., 100.);
    assert!((clamped.0 - 70.).abs() < 1e-4 && (clamped.1 - 100.).abs() < 1e-4);
}

fn facts(format: export::ExportFormat) -> SaveFacts {
    SaveFacts {
        format,
        transparent: false,
        animated: false,
        lossless: false,
        details: None,
    }
}

#[test]
fn save_warnings_cover_details_undo_and_format_risks() {
    use export::ExportFormat::{Gif, Jpeg, Png};
    for text in [&ui_text::EN, &ui_text::ZH, &ui_text::JA] {
        let rows = |facts: SaveFacts| save_warning_rows(text, &facts, true);
        assert_eq!(rows(facts(Png)), [text.save_confirm_irreversible]);
        let details = |details, format| SaveFacts {
            details: Some(details),
            ..facts(format)
        };
        assert_eq!(rows(details(true, Png))[0], text.save_confirm_details_kept);
        assert_eq!(
            rows(details(false, Png))[0],
            text.save_confirm_details_removed
        );
        assert_eq!(rows(facts(Gif))[0], text.save_confirm_warning_gif);
        let lossless = SaveFacts {
            lossless: true,
            ..facts(Jpeg)
        };
        assert_eq!(rows(lossless)[1], text.save_confirm_lossless);
        assert!(save_warning_rows(text, &facts(Png), false).is_empty());
    }
}

#[test]
fn cancelling_a_pending_edit_restores_the_view_and_ignores_stale_work() {
    let ctx = Ctx::default();
    let mut app = pending_book_fixture(false);
    let revision = app.loader.revision;
    let selected = app.selected.clone();
    let displayed = app.displayed.clone();
    app.cancel_pending_edit(&ctx);
    assert!(app.edit_pending.is_none());
    assert!(!app.loading_file);
    assert!(app.candidate.is_none());
    assert_eq!(app.settings.reading_mode, ReadingMode::Book);
    assert_eq!(app.display_mode, ReadingMode::Book);
    assert_eq!(app.selected, selected);
    assert_eq!(app.displayed, displayed);
    assert_eq!(app.rotation.displayed, 1);
    assert!(
        !app.loader.finish(revision),
        "a stale completion must not commit"
    );
    // The same page can request editing again.
    app.request_edit(false, &ctx);
    assert!(app.edit_pending.is_some());
    app.cancel_pending_edit(&ctx);
}

#[test]
fn pending_edit_is_cancelled_when_the_source_changes_before_commit() {
    let ctx = Ctx::default();
    let mut app = pending_book_fixture(false);
    app.loader.cancel();
    app.loader.running = false;
    app.candidate = None;
    app.loading_file = false;
    let pixels = Arc::new(RgbaImage::new(2, 2));
    app.media = Some(Arc::new(model::LoadedMedia {
        source: SourceRef::file(Path::new("other.png")),
        frames: vec![model::MediaFrame {
            pixels,
            delay: Duration::ZERO,
        }],
        loop_mode: model::LoopMode::Once,
        metadata: Arc::default(),
    }));
    app.resolve_pending_edit(&ctx);
    assert!(app.edit_pending.is_none());
    assert!(!app.editing());
    assert_eq!(app.settings.reading_mode, ReadingMode::Book);
}

#[test]
fn opening_another_file_cancels_the_pending_edit_and_restores_the_mode() {
    let ctx = Ctx::default();
    let mut app = pending_book_fixture(false);
    app.open_path(PathBuf::from("notes.txt"), &ctx);
    assert!(app.edit_pending.is_none());
    assert!(!app.editing());
    assert_eq!(app.settings.reading_mode, ReadingMode::Book);
    assert!(!app.loading_file);
}

#[test]
fn save_as_risks_are_decided_before_starting_a_worker() {
    let text = &ui_text::EN;
    use export::ExportFormat::{Bmp, Gif, Jpeg, Png, Webp};
    let risks = |format, transparent, animated, details| {
        save_risks(
            text,
            &SaveFacts {
                transparent,
                animated,
                details,
                ..facts(format)
            },
        )
    };
    for (format, transparent, animated, expected) in [
        (Webp, false, false, vec![text.save_confirm_webp]),
        (Jpeg, true, false, vec![text.save_confirm_transparency]),
        (Jpeg, false, false, vec![]),
        (Png, true, false, vec![]),
        (Png, true, true, vec![text.save_confirm_one_frame]),
        (Gif, false, true, vec![text.save_confirm_gif]),
        (Gif, false, false, vec![text.save_confirm_gif]),
    ] {
        assert_eq!(risks(format, transparent, animated, None), expected);
    }
    assert_eq!(
        risks(Bmp, false, false, Some(true)),
        [text.save_confirm_details_lost]
    );
    // Nobody asked to keep them, so there is nothing to warn about.
    assert!(risks(Bmp, false, false, Some(false)).is_empty());
    assert!(risks(Png, false, false, Some(true)).is_empty());
}

#[test]
fn close_waits_for_a_running_image_save() {
    let ctx = Ctx::default();
    let mut app = editing_fixture();
    let (sender, receiver) = mpsc::channel();
    app.edit_ui.as_mut().unwrap().saving = Some(SaveJob {
        receiver,
        overwrite: false,
        path: PathBuf::from("copy.png"),
    });
    app.request_close(&ctx);
    assert!(app.close_after_save);
    assert!(!app.close_state.requested);
    // A repeated close attempt must not bypass the pending save.
    app.request_close(&ctx);
    assert!(app.close_after_save);
    assert!(!app.close_state.requested);
    sender.send(Ok(false)).unwrap();
    app.poll_save(&ctx);
    assert!(!app.close_after_save);
}

#[test]
fn save_as_target_identity_handles_dot_segments_symlinks_and_platform_case() {
    let dir = tempfile::TempDir::new().unwrap();
    let file = dir.path().join("a.png");
    std::fs::write(&file, b"x").unwrap();
    let dotted = dir.path().join(".").join("a.png");
    assert!(same_save_target(&file, &dotted));
    assert!(same_save_target(&dotted, &file));
    assert!(same_save_target(&file, &file));
    let other = dir.path().join("b.png");
    std::fs::write(&other, b"x").unwrap();
    assert!(!same_save_target(&file, &other));
    assert!(!same_save_target(
        Path::new("/tmp/x/../y/a.png"),
        Path::new("/tmp/x/a.png")
    ));

    // Nonexistent target behind a symlinked parent keeps one identity.
    #[cfg(unix)]
    {
        let alias = dir.path().join("alias");
        std::os::unix::fs::symlink(dir.path(), &alias).unwrap();
        assert!(same_save_target(
            &dir.path().join("future.png"),
            &alias.join("future.png")
        ));
        assert!(!same_save_target(
            &dir.path().join("future.png"),
            &alias.join("different.png")
        ));
    }

    // Relative and absolute spellings agree.
    let cwd = std::env::current_dir().unwrap();
    let relative = Path::new("oxeye-future-target.png");
    assert!(same_save_target(relative, &cwd.join(relative)));

    let case_insensitive = cfg!(any(target_os = "windows", target_os = "macos"));
    assert_eq!(
        same_save_target(Path::new("/tmp/x/A.PNG"), Path::new("/tmp/x/a.png")),
        case_insensitive,
        "case folding follows the platform's default filesystem"
    );
    assert_eq!(
        same_save_target(Path::new("/tmp/x/Ä.png"), Path::new("/tmp/x/ä.png")),
        case_insensitive,
        "non-ASCII case folding uses Unicode lowercasing"
    );
    assert!(
        !same_save_target(Path::new("/tmp/x/Ä.png"), Path::new("/tmp/x/ö.png")),
        "different names stay different"
    );
}

#[test]
fn successful_ops_drop_the_crop_but_failed_ops_keep_it() {
    let ctx = Ctx::default();
    let mut app = editing_fixture();
    app.enter_crop();
    assert!(app.crop_active());
    app.perform(Action::RotateRight, Rect::NOTHING, &ctx);
    assert!(!app.crop_active());
    assert!(app.edit_ui.as_ref().unwrap().session.dirty());

    app.enter_crop();
    let before = app.edit_ui.as_ref().unwrap().crop.as_ref().unwrap().rect;
    app.apply_edit_op(
        edit::EditOp::Crop(edit::PixelRect {
            x: 99,
            y: 99,
            w: 1,
            h: 1,
        }),
        &ctx,
    );
    let after = app.edit_ui.as_ref().unwrap().crop.as_ref().unwrap().rect;
    assert_eq!(before, after, "a rejected crop must not drop the selection");

    app.perform(Action::FlipHorizontal, Rect::NOTHING, &ctx);
    app.enter_crop();
    app.perform(Action::UndoEdit, Rect::NOTHING, &ctx);
    assert!(!app.crop_active(), "undo also changes dimensions");
}

#[test]
fn c_starts_crop_and_reuses_the_same_session() {
    let ctx = Ctx::default();
    let mut app = test_app();
    install_fixture(&mut app, 0);
    app.perform(Action::Edit, Rect::NOTHING, &ctx);
    assert!(app.editing());
    assert!(app.crop_active());
    app.perform(Action::FlipHorizontal, Rect::NOTHING, &ctx);
    assert!(app.edit_ui.as_ref().unwrap().session.dirty());
    app.perform(Action::Edit, Rect::NOTHING, &ctx);
    assert!(app.crop_active());
    assert!(
        app.edit_ui.as_ref().unwrap().session.dirty(),
        "pressing C in edit mode must not start a new session"
    );
}

#[test]
fn book_edit_restores_the_pre_entry_display_rotation() {
    let ctx = Ctx::default();
    let mut app = test_app();
    install_fixture(&mut app, 1);
    app.settings.reading_mode = ReadingMode::Book;
    app.display_mode = ReadingMode::Book;
    let rotation = app.rotation;
    let source = app.media.as_ref().unwrap().source.clone();
    app.begin_edit(&ctx, rotation, Some(ReadingMode::Book), source, false);
    assert_eq!(app.dimensions, (3, 4));
    app.perform(Action::EditExit, Rect::NOTHING, &ctx);
    assert_eq!(app.rotation.displayed, 1);
    assert_eq!(app.rotation.requested, 1);
    assert_eq!(app.settings.reading_mode, ReadingMode::Book);
    app.loader.cancel();
}

#[test]
fn slow_crop_moves_accumulate_subpixel_motion() {
    let origin = edit::PixelRect {
        x: 0,
        y: 0,
        w: 2,
        h: 2,
    };
    let anchor = [0., 0.];
    let first = moved_crop(origin, anchor, [0.2, 0.2], (100, 100));
    let middle = moved_crop(origin, anchor, [0.4, 0.4], (100, 100));
    let end = moved_crop(origin, anchor, [0.6, 0.6], (100, 100));
    assert_eq!(first.x, 0);
    assert_eq!(middle.x, 0);
    assert_eq!(end.x, 1, "the total delta must not be rounded per frame");
    assert_eq!(end.y, 1);
    // Clamping still applies to the composed delta.
    let clamped = moved_crop(origin, anchor, [500., 500.], (100, 100));
    assert_eq!(clamped.x, 98);
    assert_eq!(clamped.y, 98);
}

fn fixture_media(source: SourceRef, pixels: Arc<RgbaImage>) -> Arc<model::LoadedMedia> {
    Arc::new(model::LoadedMedia {
        source,
        frames: vec![model::MediaFrame {
            pixels,
            delay: Duration::ZERO,
        }],
        loop_mode: model::LoopMode::Once,
        metadata: Arc::default(),
    })
}

#[test]
fn overwrite_reload_applies_the_baked_rotation_only_once() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("rotated.png");
    let original = RgbaImage::from_fn(4, 3, |x, y| image::Rgba([(y * 4 + x + 1) as u8, 0, 0, 255]));
    original.save(&path).unwrap();
    let source = SourceRef::file(&path);
    let pixels = Arc::new(original);
    let mut app = test_app();
    app.settings.reading_mode = ReadingMode::Single;
    app.display_mode = ReadingMode::Single;
    app.media = Some(fixture_media(source.clone(), Arc::clone(&pixels)));
    app.tiled = Some(Arc::new(
        prepare_tiles(&pixels, MAX_TILE, &AtomicBool::new(false)).unwrap(),
    ));
    app.selected = Some(source.clone());
    app.displayed = Some(source.clone());
    app.current_file = Some(source.clone());
    app.siblings = vec![source.clone()];
    app.dimensions = (4, 3);
    app.rotation.commit(1);
    let ctx = Ctx::default();
    let rotation = app.rotation;
    app.begin_edit(&ctx, rotation, None, source.clone(), false);
    let saved = (**app.edit_ui.as_ref().unwrap().session.preview()).clone();
    assert_eq!(saved.dimensions(), (3, 4));
    export::atomic_write(
        &path,
        &saved,
        export::ExportFormat::Png,
        90,
        &metadata::Carried::default(),
    )
    .unwrap();

    // Hold the loader so the reload request is inspectable.
    app.loader.running = true;
    app.finish_overwrite(false, &ctx);
    assert_eq!(
        app.rotation.displayed, 0,
        "an overwrite must not keep the pre-edit display rotation"
    );
    assert_eq!(app.rotation.requested, 0);
    let turns = match app.loader.pending.as_ref().map(|(_, work)| work) {
        Some(Work::Load(.., turns)) => *turns,
        _ => panic!("overwrite did not queue a reload"),
    };
    assert_eq!(turns, 0, "the saved pixels already contain the rotation");
    let (revision, work) = app.loader.pending.take().unwrap();
    app.loader.running = false;
    let prepared = prepare(work, &AtomicBool::new(false)).image.unwrap();
    assert_eq!(prepared.turns, 0);
    assert_eq!(prepared.media.frames[0].pixels.as_ref(), &saved);
    app.candidate = Some(Candidate {
        revision,
        image: prepared,
        painted_frame: None,
    });
    app.commit_candidate(&ctx);
    assert_eq!(app.rotation.displayed, 0);
    assert_eq!(
        app.media.as_ref().unwrap().frames[0].pixels.as_ref(),
        &saved,
        "reload must show the once-rotated file, not rotate again"
    );
}

#[test]
fn layout_correction_reload_keeps_the_prepared_turns() {
    let wide = SourceRef::file(Path::new("wide.png"));
    let tall = SourceRef::file(Path::new("tall.png"));
    let wide_pixels = Arc::new(RgbaImage::from_pixel(40, 10, image::Rgba([1, 0, 0, 255])));
    let tall_pixels = Arc::new(RgbaImage::from_pixel(10, 40, image::Rgba([2, 0, 0, 255])));
    let mut app = test_app();
    app.settings.reading_mode = ReadingMode::Book;
    app.settings.auto_wide = true;
    app.display_mode = ReadingMode::Book;
    app.siblings = vec![wide.clone(), tall.clone()];
    app.selected = Some(wide.clone());
    app.displayed = Some(wide.clone());
    app.current_file = Some(wide.clone());
    let ctx = Ctx::default();
    let prepared = prepare_spread(
        vec![
            fixture_media(wide.clone(), wide_pixels),
            fixture_media(tall.clone(), tall_pixels),
        ],
        &[0, 0],
        1,
        true,
        MAX_TILE,
        &AtomicBool::new(false),
    )
    .unwrap();
    app.loader.running = true;
    app.candidate = Some(Candidate {
        revision: app.loader.revision,
        image: prepared,
        painted_frame: None,
    });
    app.commit_candidate(&ctx);
    let turns = match app.loader.pending.as_ref().map(|(_, work)| work) {
        Some(Work::Load(.., turns)) => *turns,
        _ => panic!("layout correction did not queue a reload"),
    };
    assert_eq!(
        turns, 1,
        "a correction reload must keep the displayed turns"
    );

    // Ordinary navigation still starts from an unrotated file.
    app.load(&ctx, tall, true);
    let turns = match app.loader.pending.as_ref().map(|(_, work)| work) {
        Some(Work::Load(.., turns)) => *turns,
        _ => panic!("navigation did not queue a load"),
    };
    assert_eq!(turns, 0);
}

#[test]
fn cancelling_a_committed_pending_edit_rebuilds_the_book_view() {
    let ctx = Ctx::default();
    let mut app = pending_book_fixture(false);
    app.loader.cancel();
    app.loader.running = false;
    app.candidate = None;
    app.loading_file = false;
    let pending = app.edit_pending.as_ref().unwrap();
    let source = pending.source.clone();
    let rotation = pending.rotation;
    let restore = pending.restore;
    let pixels = Arc::new(RgbaImage::new(2, 2));
    app.media = Some(Arc::new(model::LoadedMedia {
        source: source.clone(),
        frames: (0..2)
            .map(|_| model::MediaFrame {
                pixels: Arc::clone(&pixels),
                delay: Duration::ZERO,
            })
            .collect(),
        loop_mode: model::LoopMode::Once,
        metadata: Arc::default(),
    }));
    // The user moved on while the page was loading.
    app.selected = Some(SourceRef::file(Path::new("other.png")));
    app.displayed = Some(source.clone());
    app.current_file = Some(source.clone());
    app.display_mode = ReadingMode::Single;
    app.rotation = rotation;
    app.resolve_pending_edit(&ctx);
    assert!(app.edit_pending.is_none());
    assert_eq!(app.settings.reading_mode, restore);
    assert_eq!(app.display_mode, ReadingMode::Book);
    assert_eq!(app.rotation.displayed, rotation.displayed);
    assert_eq!(app.media.as_ref().unwrap().source, source);
    assert!(
        app.loading_file,
        "the Book view is rebuilt from the edited page"
    );
    app.loader.cancel();
}

#[test]
fn close_request_blocks_new_saves_and_failed_saves_stay_open() {
    let ctx = Ctx::default();
    let mut app = editing_fixture();
    app.close_state.requested = true;
    app.start_save(
        PathBuf::from("copy.png"),
        export::ExportFormat::Png,
        false,
        &ctx,
    );
    assert!(app.edit_ui.as_ref().unwrap().saving.is_none());
    assert_eq!(
        app.feedback
            .notice
            .as_ref()
            .map(|notice| notice.text.as_str()),
        Some(app.text().save_blocked_closing)
    );

    app.close_state.requested = false;
    let (sender, receiver) = mpsc::channel();
    app.edit_ui.as_mut().unwrap().saving = Some(SaveJob {
        receiver,
        overwrite: false,
        path: PathBuf::from("copy.png"),
    });
    app.request_close(&ctx);
    assert!(app.close_after_save);
    sender.send(Err("disk full".into())).unwrap();
    app.poll_save(&ctx);
    assert!(
        !app.close_after_save,
        "a failed save must keep the window open"
    );
    assert!(!app.close_state.requested);
    assert!(app.editing());
    assert!(!app.save_delays_close(&ctx));
}

#[test]
fn crop_drag_selects_first_then_moves_and_double_click_resets() {
    let ctx = Ctx::default();
    let mut app = editing_fixture();
    app.viewport = Rect::from_min_size(Pos2::new(0., 0.), vec2(400., 300.));
    app.enter_crop();
    let full = app.edit_ui.as_ref().unwrap().crop.as_ref().unwrap().rect;
    assert_eq!((full.w, full.h), app.dimensions);
    let screen = screen_rect(app.crop_screen(&ctx).unwrap());
    let at = |x: f32, y: f32| {
        Pos2::new(
            screen.min.x + screen.width() * x,
            screen.min.y + screen.height() * y,
        )
    };
    let rect = |app: &Oxeye| app.edit_ui.as_ref().unwrap().crop.as_ref().unwrap().rect;
    let drag = |app: &mut Oxeye, from: Pos2, to: Pos2| {
        app.canvas_press(from, 1, &ctx);
        app.pointer_moved(to, true, &ctx);
        app.pointer_released(None, &ctx);
        assert!(app.canvas_press.is_none());
    };
    drag(&mut app, at(0.3, 0.3), at(0.7, 0.7));
    let selected = rect(&app);
    assert!(selected.w < full.w && selected.h < full.h, "{selected:?}");
    assert_eq!(app.pan, [0., 0.], "cropping never pans");

    // A press without motion changes nothing.
    app.canvas_press(at(0.5, 0.5), 1, &ctx);
    app.pointer_released(None, &ctx);
    assert_eq!(rect(&app), selected);

    // Now the inside of the selection moves it.
    let center = screen_rect(app.crop_screen(&ctx).unwrap()).center();
    drag(&mut app, center, at(-1., -1.));
    let moved = rect(&app);
    assert_eq!((moved.w, moved.h), (selected.w, selected.h));
    assert_eq!((moved.x, moved.y), (0, 0));

    app.canvas_press(at(0.5, 0.5), 2, &ctx);
    assert_eq!(rect(&app), full);
}

#[test]
fn a_turned_jpeg_is_saved_without_encoding_it_again() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("photo.jpg");
    std::fs::write(
        &path,
        include_bytes!("../../tests/fixtures/jpeg/subsampled.jpg"),
    )
    .unwrap();
    let source = SourceRef::file(&path);
    let load = |source: &SourceRef| {
        model::load_media_for_source(source, &AtomicBool::new(false), DecodePurpose::Still).unwrap()
    };
    let media = load(&source);
    let rect = edit::PixelRect {
        x: 0,
        y: 0,
        w: 32,
        h: 16,
    };
    let whole = edit::Pose::new((40, 24), 0)
        .then(edit::EditOp::Crop(rect))
        .unwrap();
    let turned = whole.then(edit::EditOp::RotateCw).unwrap();
    let save = |pose: edit::Pose, name: &str| {
        let target = dir.path().join(name);
        let pixels = pose.bake(&media.frames[0].pixels);
        let format = export::format_for_path(&target).unwrap();
        let lossless = write_edited(&target, &media, pose, &pixels, format, 90, true).unwrap();
        let saved = load(&SourceRef::file(&target));
        assert_eq!(saved.frames[0].pixels.dimensions(), pose.dimensions());
        lossless
    };
    assert!(save(turned, "turned.jpg"));
    assert!(!save(turned, "turned.png"));
    // The bottom row is a partial unit, so this one has to be encoded.
    let sideways = edit::Pose::new((40, 24), 0)
        .then(edit::EditOp::RotateCw)
        .unwrap();
    assert!(!save(sideways, "sideways.jpg"));
}

#[test]
fn avif_can_be_edited_but_only_saved_in_another_format() {
    let avif = SourceRef::file(Path::new("photo.AVIF"));
    assert!(can_edit(&avif) && editable_format(&avif).is_none());
    assert_eq!(export::default_file_name("photo.AVIF"), "photo.jpg");
    assert!(!can_edit(&SourceRef::file(Path::new("scan.tiff"))));
    let ctx = Ctx::default();
    let mut app = editing_fixture();
    app.edit_ui.as_mut().unwrap().source = avif;
    app.request_save_overwrite(&ctx);
    assert!(app.save_confirm().is_none());
    let notice = app.feedback.notice.as_ref().unwrap();
    assert_eq!(notice.text, app.text().format_cannot_overwrite);
}

#[test]
fn folders_are_listed_in_the_chosen_order() {
    use settings::FolderOrder::*;
    let dir = tempfile::TempDir::new().unwrap();
    let start = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
    // Name, age in days, and side: sorted differently by each.
    for (name, age, side) in [("2.png", 1, 30), ("10.png", 3, 9), ("a.png", 2, 90)] {
        let path = dir.path().join(name);
        std::fs::write(&path, png_of(side, side, 0)).unwrap();
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(start - Duration::from_secs(86_400 * age))
            .unwrap();
    }
    let listed = |order| {
        let items = catalog_for(&dir.path().join("a.png")).unwrap().items;
        let names: Vec<_> = model::in_order(items, order)
            .iter()
            .map(SourceRef::display_name)
            .collect();
        names.join(" ")
    };
    assert_eq!(listed(Name), "2.png 10.png a.png");
    assert_eq!(listed(Newest), "2.png a.png 10.png");
    assert_eq!(listed(Oldest), "10.png a.png 2.png");
    assert_eq!(listed(Largest), "a.png 2.png 10.png");
    assert_eq!(listed(Smallest), "10.png 2.png a.png");
}
