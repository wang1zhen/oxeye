//! Renaming the shown file and moving it to the trash.

use super::*;
use crate::text_field::TextField;

pub(super) enum Dialog {
    Trash,
    Rename(TextField),
}

struct Job {
    source: SourceRef,
    /// The new path after renaming, nothing after a removal.
    target: Option<PathBuf>,
    receiver: Receiver<Result<(), String>>,
}

#[derive(Default)]
pub(super) struct FileActions {
    pub dialog: Option<(SourceRef, Dialog)>,
    /// Whether the button that acts has the keyboard, rather than Cancel.
    pub act_focused: bool,
    /// Why the entered name cannot be used.
    pub problem: Option<String>,
    job: Option<Job>,
}

impl FileActions {
    pub fn running(&self) -> bool {
        self.job.is_some()
    }
}

/// Characters no file name may hold on this system, and the one that stands
/// for bytes that are not text.
fn forbidden(char: char) -> bool {
    char == char::REPLACEMENT_CHARACTER
        || if cfg!(windows) {
            r#"\/:*?"<>|"#.contains(char)
        } else {
            char == '/'
        }
}

/// Whether an existing `target` is `source` itself, which a file system that
/// ignores case finds under the new spelling too. Only the names that are
/// really in the folder can tell; links and file identity cannot.
fn only_changes_case(source: &Path, target: &Path) -> bool {
    let folded = |name: &std::ffi::OsStr| name.to_string_lossy().to_lowercase();
    let (Some(folder), Some(old), Some(new)) =
        (source.parent(), source.file_name(), target.file_name())
    else {
        return false;
    };
    let Ok(entries) = std::fs::read_dir(folder) else {
        return false;
    };
    let same: Vec<_> = entries
        .flatten()
        .map(|entry| entry.file_name())
        .filter(|name| folded(name) == folded(new))
        .collect();
    same == [old]
}

impl Oxeye {
    /// The one file that F2 and Delete are about, if there is one.
    pub(super) fn file_target(&self) -> Option<SourceRef> {
        let idle = !self.editing()
            && self.edit_pending.is_none()
            && self.settings_draft.is_none()
            && !self.close_state.requested
            && !self.files.running()
            && self.navigation.is_idle()
            && !self.loading_file;
        idle.then(|| mode_target(&self.current_file, &self.selected, &self.displayed))
            .flatten()
    }

    pub(super) fn ask_for_file_action(&mut self, rename: bool, ctx: &Ctx) {
        let Some(source) = self.file_target() else {
            return;
        };
        if source.is_archive() {
            let message = self.text().file_in_archive.to_owned();
            self.set_feedback(FeedbackKind::Error, message, ctx);
            return;
        }
        let dialog = if rename {
            let name = source.display_name();
            // Most renames keep the extension.
            let stem = Path::new(&name)
                .file_stem()
                .map_or(name.len(), std::ffi::OsStr::len);
            Dialog::Rename(TextField::new(&name, 0..stem))
        } else {
            Dialog::Trash
        };
        self.files.act_focused = rename;
        self.files.problem = None;
        self.files.dialog = Some((source, dialog));
        ctx.request_repaint();
    }

    pub(super) fn cancel_file_action(&mut self, ctx: &Ctx) {
        self.files.dialog = None;
        ctx.request_repaint();
    }

    pub fn name_field(&mut self) -> Option<&mut TextField> {
        match &mut self.files.dialog {
            Some((_, Dialog::Rename(field))) => Some(field),
            _ => None,
        }
    }

    pub fn shown_name_field(&self) -> Option<&TextField> {
        match &self.files.dialog {
            Some((_, Dialog::Rename(field))) => Some(field),
            _ => None,
        }
    }

    pub fn name_changed(&mut self, ctx: &Ctx) {
        self.files.problem = None;
        ctx.request_repaint();
    }

    pub(super) fn file_dialog_key(&mut self, key: Key, ctx: &Ctx) {
        match key {
            Key::Escape => self.cancel_file_action(ctx),
            Key::Tab => self.files.act_focused = !self.files.act_focused,
            Key::Enter | Key::Space if self.files.act_focused => self.confirm_file_action(ctx),
            Key::Enter | Key::Space => self.cancel_file_action(ctx),
            _ => {}
        }
        ctx.request_repaint();
    }

    fn checked_name(&self, source: &SourceRef, name: &str) -> Result<PathBuf, String> {
        let text = self.text();
        let trimmed = name.trim();
        let bad = trimmed.is_empty()
            || trimmed == "."
            || trimmed == ".."
            || trimmed.contains(forbidden)
            || (cfg!(windows) && trimmed.ends_with('.'));
        if bad {
            return Err(text.rename_bad_name.to_owned());
        }
        if !model::supported_path(Path::new(trimmed)) {
            return Err(text.rename_bad_extension.to_owned());
        }
        let target = source.path().with_file_name(trimmed);
        // The same file under another spelling is only a change of case.
        if target != source.path()
            && std::fs::symlink_metadata(&target).is_ok()
            && !only_changes_case(source.path(), &target)
        {
            return Err(text.rename_exists(trimmed));
        }
        Ok(target)
    }

    pub(super) fn confirm_file_action(&mut self, ctx: &Ctx) {
        let Some((source, dialog)) = &self.files.dialog else {
            return;
        };
        let source = source.clone();
        let target = match dialog {
            Dialog::Trash => None,
            // Also keeps names that cannot be shown as text as they are.
            Dialog::Rename(field) if field.text() == source.display_name() => {
                self.cancel_file_action(ctx);
                return;
            }
            Dialog::Rename(field) => match self.checked_name(&source, field.text()) {
                Ok(target) => Some(target),
                Err(problem) => {
                    self.files.problem = Some(problem);
                    ctx.request_repaint();
                    return;
                }
            },
        };
        self.files.dialog = None;
        if target.as_deref() == Some(source.path()) {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        let repaint = ctx.clone();
        let (from, to) = (source.path().to_path_buf(), target.clone());
        std::thread::spawn(move || {
            let result = match to {
                Some(to) => std::fs::rename(&from, to).map_err(|error| error.to_string()),
                None => crate::trash::trash(&from),
            };
            let _ = sender.send(result);
            repaint.request_repaint();
        });
        self.files.job = Some(Job {
            source,
            target,
            receiver,
        });
        ctx.request_repaint();
    }

    pub(super) fn poll_file_action(&mut self, ctx: &Ctx) {
        let Some(job) = &self.files.job else {
            return;
        };
        let result = match job.receiver.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err("the worker stopped".to_owned()),
        };
        let Job { source, target, .. } = self.files.job.take().expect("checked above");
        let name = source.display_name();
        match (result, target) {
            (Err(error), target) => {
                let message = self.text().file_failed(&name, target.is_none(), &error);
                self.set_feedback(FeedbackKind::Error, message, ctx);
            }
            (Ok(()), Some(target)) => {
                self.forget_file(&source);
                let renamed = SourceRef::file(&target);
                if let Some(index) = source_index(Some(&source), &self.siblings) {
                    self.siblings[index] = renamed.clone();
                }
                self.show_after_change(renamed, &source, false, ctx);
                let message = self.text().renamed_to(&target.display().to_string());
                self.set_feedback(FeedbackKind::Success, message, ctx);
            }
            (Ok(()), None) => {
                self.forget_file(&source);
                let index = source_index(Some(&source), &self.siblings).unwrap_or(0);
                self.siblings.retain(|other| *other != source);
                let next = index.min(self.siblings.len().saturating_sub(1));
                match self.siblings.get(next).cloned() {
                    Some(next) => self.show_after_change(next, &source, true, ctx),
                    None => self.show_nothing(ctx),
                }
                let message = self.text().moved_to_trash(&name);
                self.set_feedback(FeedbackKind::Success, message, ctx);
            }
        }
        if self.close_after_save {
            self.close_after_save = false;
            self.request_close(ctx);
        }
    }

    /// Someone may have moved on while the system was busy; then only the list
    /// of files changes.
    fn show_after_change(&mut self, next: SourceRef, changed: &SourceRef, gone: bool, ctx: &Ctx) {
        let shown = mode_target(&self.current_file, &self.selected, &self.displayed);
        if shown.as_ref() == Some(changed) && !self.editing() {
            self.cancel_navigation();
            if gone {
                // Should the next file be damaged, the removed one must not
                // stay on screen.
                self.show_nothing(ctx);
            }
            self.load(ctx, next, false);
        }
        self.reveal_thumbnails();
        ctx.request_repaint();
    }

    /// Drops everything remembered about a file that is not there any more.
    fn forget_file(&mut self, source: &SourceRef) {
        self.prefetch.forget_paths(std::slice::from_ref(source));
        // Both are kept by position, and positions are about to move.
        self.page_dimensions.clear();
        self.page_overrides.clear();
        self.reset_thumbnails();
    }

    fn show_nothing(&mut self, ctx: &Ctx) {
        self.cancel_navigation();
        self.loader.cancel();
        self.selected = None;
        self.displayed = None;
        self.current_file = None;
        self.media = None;
        self.tiled = None;
        self.other_pages.clear();
        self.candidate = None;
        self.playback = None;
        self.spread_playback = None;
        self.dimensions = (0, 0);
        self.frame = 0;
        self.error = None;
        self.sync_prefetch(ctx);
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{png_of, test_app, wait_until};

    fn settle(app: &mut Oxeye, ctx: &Ctx) {
        wait_until(|| {
            app.poll_file_action(ctx);
            app.poll_workers(ctx);
            !app.files.running() && !app.loader.running && app.loader.pending.is_none()
        });
        app.loading_file = false;
        app.candidate = None;
        app.navigation = NavigationFlow::default();
    }

    fn opened(names: &[&str], shown: usize) -> (tempfile::TempDir, Oxeye, Ctx) {
        let ctx = Ctx::default();
        let folder = tempfile::TempDir::new().unwrap();
        for (index, name) in names.iter().enumerate() {
            std::fs::write(folder.path().join(name), png_of(4, 3, index as u8)).unwrap();
        }
        let mut app = test_app();
        app.open_path(folder.path().join(names[shown]), &ctx);
        settle(&mut app, &ctx);
        (folder, app, ctx)
    }

    fn shown(app: &Oxeye) -> String {
        app.selected.as_ref().unwrap().display_name()
    }

    #[test]
    fn renaming_keeps_the_picture_open_and_never_replaces_a_file() {
        let (folder, mut app, ctx) = opened(&["1.png", "2.png", "3.png"], 1);
        app.ask_for_file_action(true, &ctx);
        assert!(app.modal_open());
        let field = app.name_field().unwrap();
        assert_eq!(field.selected_text(), "2");
        field.replace(None, "3");
        app.file_dialog_key(Key::Enter, &ctx);
        assert!(app.files.problem.is_some() && app.modal_open());
        for bad in ["", "..", "a/b.png", "note.txt"] {
            let field = app.name_field().unwrap();
            field.select_all();
            field.replace(None, bad);
            app.confirm_file_action(&ctx);
            assert!(app.modal_open(), "{bad} is not a usable name");
        }
        let field = app.name_field().unwrap();
        field.select_all();
        field.replace(None, "猫.png");
        app.confirm_file_action(&ctx);
        settle(&mut app, &ctx);
        assert_eq!(shown(&app), "猫.png");
        assert!(folder.path().join("猫.png").exists());
        assert!(!folder.path().join("2.png").exists());
        assert_eq!(
            std::fs::read(folder.path().join("3.png")).unwrap(),
            png_of(4, 3, 2)
        );
        assert_eq!(app.siblings.len(), 3);
    }

    #[test]
    fn removal_asks_first_with_cancel_focused() {
        let (folder, mut app, ctx) = opened(&["1.png", "2.png"], 0);
        app.perform(Action::Trash, Rect::NOTHING, &ctx);
        assert!(app.modal_open());
        app.file_dialog_key(Key::Enter, &ctx);
        assert!(!app.modal_open() && !app.files.running());
        assert!(folder.path().join("1.png").exists());
    }

    /// Finishes a removal without touching the trash of whoever runs the tests.
    fn remove(app: &mut Oxeye, folder: &Path, ctx: &Ctx) {
        let source = app.file_target().unwrap();
        std::fs::remove_file(folder.join(source.display_name())).unwrap();
        let (sender, receiver) = mpsc::channel();
        sender.send(Ok(())).unwrap();
        app.files.job = Some(Job {
            source,
            target: None,
            receiver,
        });
        settle(app, ctx);
    }

    #[test]
    fn after_a_removal_the_next_picture_follows_until_none_is_left() {
        let (folder, mut app, ctx) = opened(&["1.png", "2.png", "3.png"], 1);
        remove(&mut app, folder.path(), &ctx);
        assert_eq!(shown(&app), "3.png");
        remove(&mut app, folder.path(), &ctx);
        assert_eq!(shown(&app), "1.png");
        remove(&mut app, folder.path(), &ctx);
        assert!(app.selected.is_none() && app.tiled.is_none() && app.siblings.is_empty());
        assert!(app.file_target().is_none());
    }

    #[test]
    fn a_damaged_file_after_a_removal_can_be_removed_too() {
        let (folder, mut app, ctx) = opened(&["1.png", "2.png"], 0);
        std::fs::write(folder.path().join("2.png"), b"damaged").unwrap();
        app.prefetch.forget_paths(&app.siblings);
        remove(&mut app, folder.path(), &ctx);
        assert!(app.error.is_some() && app.tiled.is_none());
        assert_eq!(app.file_target().unwrap().display_name(), "2.png");
    }

    #[test]
    fn other_modes_wait_for_the_system() {
        let (_folder, mut app, ctx) = opened(&["1.png"], 0);
        let (_sender, receiver) = mpsc::channel();
        app.files.job = Some(Job {
            source: app.file_target().unwrap(),
            target: None,
            receiver,
        });
        app.request_edit(false, &ctx);
        app.toggle_collage(&ctx);
        app.toggle_frames(&ctx);
        assert!(app.edit_pending.is_none() && !app.editing());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn links_are_other_files_and_names_that_are_no_text_stay() {
        use std::os::unix::ffi::OsStrExt;
        let (folder, mut app, ctx) = opened(&["a.png"], 0);
        let link = folder.path().join("b.png");
        std::os::unix::fs::symlink(folder.path().join("a.png"), &link).unwrap();
        let link = SourceRef::file(&link);
        assert!(app.checked_name(&link, "a.png").is_err());
        assert!(app.checked_name(&link, "B.png").is_ok());

        let raw = std::ffi::OsStr::from_bytes(b"\x83\x4c.png");
        let raw = SourceRef::file(&folder.path().join(raw));
        app.current_file = Some(raw);
        app.ask_for_file_action(true, &ctx);
        app.confirm_file_action(&ctx);
        assert!(!app.modal_open() && !app.files.running());
        app.ask_for_file_action(true, &ctx);
        let field = app.name_field().unwrap();
        field.place(0, false);
        field.replace(None, "x");
        app.confirm_file_action(&ctx);
        assert!(app.files.problem.is_some());
    }

    #[test]
    fn a_failed_removal_changes_nothing_and_says_so() {
        let (_folder, mut app, ctx) = opened(&["1.png"], 0);
        let (sender, receiver) = mpsc::channel();
        sender.send(Err("no trash here".to_owned())).unwrap();
        app.files.job = Some(Job {
            source: app.file_target().unwrap(),
            target: None,
            receiver,
        });
        app.request_close(&ctx);
        assert!(!app.close_state.requested, "closing waits for the system");
        app.close_after_save = false;
        settle(&mut app, &ctx);
        assert_eq!(shown(&app), "1.png");
        let notice = app.feedback.notice.as_ref().unwrap();
        assert!(notice.kind == FeedbackKind::Error && notice.text.contains("no trash here"));
    }
}
