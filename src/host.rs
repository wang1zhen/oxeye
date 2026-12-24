//! What the application core needs from a window system, without naming one.
//!
//! `app.rs` talks to [`Ctx`]: it can ask for another pass (now or later) and
//! queue window commands. The GPUI shell drains both. Worker threads hold
//! clones and wake the UI through a plain [`Waker`], so nothing here depends on
//! the UI toolkit and every state transition stays testable without a window.

use std::{
    future::poll_fn,
    path::PathBuf,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, AtomicU64, Ordering},
    },
    task::{Poll, Waker},
    time::{Duration, Instant},
};

use image::RgbaImage;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

pub const fn vec2(x: f32, y: f32) -> Vec2 {
    Vec2 { x, y }
}

/// A point in window coordinates (logical pixels).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pos2 {
    pub x: f32,
    pub y: f32,
}

impl Pos2 {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    pub fn distance_sq(self, other: Self) -> f32 {
        (self.x - other.x).powi(2) + (self.y - other.y).powi(2)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub min: Pos2,
    pub max: Pos2,
}

impl Rect {
    /// Before the first layout pass: inverted, so its size is never positive.
    pub const NOTHING: Self = Self {
        min: Pos2::new(f32::INFINITY, f32::INFINITY),
        max: Pos2::new(f32::NEG_INFINITY, f32::NEG_INFINITY),
    };

    pub const fn from_min_max(min: Pos2, max: Pos2) -> Self {
        Self { min, max }
    }

    pub fn from_min_size(min: Pos2, size: Vec2) -> Self {
        Self::from_min_max(min, Pos2::new(min.x + size.x, min.y + size.y))
    }

    pub fn from_center_size(center: Pos2, size: Vec2) -> Self {
        Self::from_min_size(
            Pos2::new(center.x - size.x / 2., center.y - size.y / 2.),
            size,
        )
    }

    pub fn width(&self) -> f32 {
        self.max.x - self.min.x
    }

    pub fn height(&self) -> f32 {
        self.max.y - self.min.y
    }

    pub fn size(&self) -> Vec2 {
        vec2(self.width(), self.height())
    }

    pub fn center(&self) -> Pos2 {
        Pos2::new(
            (self.min.x + self.max.x) / 2.,
            (self.min.y + self.max.y) / 2.,
        )
    }

    pub fn contains(&self, pos: Pos2) -> bool {
        self.min.x <= pos.x && pos.x <= self.max.x && self.min.y <= pos.y && pos.y <= self.max.y
    }

    pub fn intersect(&self, other: Self) -> Self {
        Self::from_min_max(
            Pos2::new(self.min.x.max(other.min.x), self.min.y.max(other.min.y)),
            Pos2::new(self.max.x.min(other.max.x), self.max.y.min(other.max.y)),
        )
    }
}

/// Keys the viewer reacts to. Everything else is ignored by the shell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    PageUp,
    PageDown,
    Home,
    End,
    ArrowLeft,
    ArrowRight,
    ArrowUp,
    ArrowDown,
    Space,
    Enter,
    Escape,
    Tab,
    Delete,
    Backspace,
    F2,
    F11,
    Plus,
    Equals,
    Minus,
    Comma,
    Num0,
    Num1,
    Num9,
    A,
    C,
    G,
    L,
    M,
    O,
    P,
    Q,
    R,
    S,
    W,
    X,
    Y,
    Z,
}

impl Key {
    /// `key` is the toolkit's lowercase key name; `typed` is the text the
    /// keystroke would insert, which finds `+`/`-` on any keyboard layout.
    pub fn from_name(key: &str, typed: Option<&str>) -> Option<Self> {
        Some(match key {
            "pageup" => Self::PageUp,
            "pagedown" => Self::PageDown,
            "home" => Self::Home,
            "end" => Self::End,
            "left" => Self::ArrowLeft,
            "right" => Self::ArrowRight,
            "up" => Self::ArrowUp,
            "down" => Self::ArrowDown,
            "space" | " " => Self::Space,
            "enter" => Self::Enter,
            "escape" => Self::Escape,
            "tab" => Self::Tab,
            "delete" => Self::Delete,
            "backspace" => Self::Backspace,
            "f2" => Self::F2,
            "f11" => Self::F11,
            "+" | "add" => Self::Plus,
            "=" => Self::Equals,
            "-" | "subtract" => Self::Minus,
            "," => Self::Comma,
            "0" => Self::Num0,
            "1" => Self::Num1,
            "9" => Self::Num9,
            "a" => Self::A,
            "c" => Self::C,
            "g" => Self::G,
            "l" => Self::L,
            "m" => Self::M,
            "o" => Self::O,
            "p" => Self::P,
            "q" => Self::Q,
            "r" => Self::R,
            "s" => Self::S,
            "w" => Self::W,
            "x" => Self::X,
            "y" => Self::Y,
            "z" => Self::Z,
            _ => match typed? {
                "+" => Self::Plus,
                "-" => Self::Minus,
                _ => return None,
            },
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub alt: bool,
    pub shift: bool,
    /// Ctrl on Linux/Windows; on macOS Cmd, with Ctrl accepted as well.
    pub command: bool,
}

#[cfg(test)]
impl Modifiers {
    pub const NONE: Self = Self {
        alt: false,
        shift: false,
        command: false,
    };
    pub const ALT: Self = Self {
        alt: true,
        ..Self::NONE
    };
    pub const SHIFT: Self = Self {
        shift: true,
        ..Self::NONE
    };
    pub const COMMAND: Self = Self {
        command: true,
        ..Self::NONE
    };
}

#[cfg(test)]
impl std::ops::BitOr for Modifiers {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self {
            alt: self.alt || other.alt,
            shift: self.shift || other.shift,
            command: self.command || other.command,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cursor {
    Crosshair,
    Grab,
    Grabbing,
    ResizeNwSe,
    ResizeNeSw,
    ResizeVertical,
    ResizeHorizontal,
}

/// Why an open dialog was requested, echoed back with its answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickPurpose {
    Open,
    CollageCell(usize),
    /// One or more pictures for the frames mode.
    Frame,
}

/// Window work the core cannot do itself.
#[derive(Debug)]
pub enum Command {
    Close,
    Fullscreen(bool),
    CopyImage(RgbaImage),
    PickOpen(PickPurpose),
    PickSave { directory: PathBuf, name: String },
}

#[derive(Default)]
struct Shared {
    due: Option<Instant>,
    waker: Option<Waker>,
    commands: Vec<Command>,
}

#[derive(Default)]
struct Inner {
    shared: Mutex<Shared>,
    frame: AtomicU64,
    /// Bits of the scale factor; zero means "not reported yet" and reads as 1.
    dpi: AtomicU32,
}

/// Cheap to clone and usable from any thread.
#[derive(Clone, Default)]
pub struct Ctx(Arc<Inner>);

impl Ctx {
    pub fn request_repaint(&self) {
        self.request_repaint_after(Duration::ZERO);
    }

    /// Keeps the earliest outstanding deadline.
    pub fn request_repaint_after(&self, delay: Duration) {
        let due = Instant::now() + delay;
        let waker = {
            let mut shared = self.0.shared.lock().unwrap();
            if shared.due.is_some_and(|current| current <= due) {
                return;
            }
            shared.due = Some(due);
            shared.waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    pub fn command(&self, command: Command) {
        self.0.shared.lock().unwrap().commands.push(command);
        self.request_repaint();
    }

    pub fn take_commands(&self) -> Vec<Command> {
        std::mem::take(&mut self.0.shared.lock().unwrap().commands)
    }

    /// Resolves when a requested pass is due, consuming the request. `timer`
    /// supplies the toolkit's own sleep for a deadline that is still ahead.
    pub async fn wait_until_due<T: Future<Output = ()>>(&self, timer: impl Fn(Duration) -> T) {
        let mut sleep: Option<(Instant, Pin<Box<T>>)> = None;
        poll_fn(|task| {
            loop {
                let due = {
                    let mut shared = self.0.shared.lock().unwrap();
                    match shared.due {
                        Some(due) if due <= Instant::now() => {
                            shared.due = None;
                            return Poll::Ready(());
                        }
                        due => {
                            shared.waker = Some(task.waker().clone());
                            due
                        }
                    }
                };
                let Some(due) = due else {
                    return Poll::Pending;
                };
                if sleep.as_ref().is_none_or(|(at, _)| *at != due) {
                    let delay = due.saturating_duration_since(Instant::now());
                    sleep = Some((due, Box::pin(timer(delay))));
                }
                let (_, future) = sleep.as_mut().expect("set above");
                match future.as_mut().poll(task) {
                    Poll::Pending => return Poll::Pending,
                    // The timer may fire a hair early; look at the clock again.
                    Poll::Ready(()) => sleep = None,
                }
            }
        })
        .await
    }

    /// Number of the output frame being built.
    pub fn frame(&self) -> u64 {
        self.0.frame.load(Ordering::Relaxed)
    }

    pub fn begin_frame(&self) {
        self.0.frame.fetch_add(1, Ordering::Relaxed);
    }

    pub fn pixels_per_point(&self) -> f32 {
        match self.0.dpi.load(Ordering::Relaxed) {
            0 => 1.,
            bits => f32::from_bits(bits),
        }
    }

    pub fn set_pixels_per_point(&self, dpi: f32) {
        self.0.dpi.store(dpi.max(0.1).to_bits(), Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::atomic::AtomicUsize, task::Context, task::Wake};

    #[derive(Default)]
    struct Count(AtomicUsize);

    impl Wake for Count {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn a_request_from_another_thread_wakes_the_waiting_shell_once() {
        let ctx = Ctx::default();
        let count = Arc::new(Count::default());
        let waker = Waker::from(count.clone());
        let mut task = Context::from_waker(&waker);
        let mut wait = Box::pin(ctx.wait_until_due(|_| std::future::pending()));
        assert!(wait.as_mut().poll(&mut task).is_pending());
        let remote = ctx.clone();
        std::thread::spawn(move || remote.request_repaint())
            .join()
            .unwrap();
        assert_eq!(count.0.load(Ordering::SeqCst), 1);
        assert!(wait.as_mut().poll(&mut task).is_ready());
        // The request was consumed; nothing is due until the next one.
        let mut again = Box::pin(ctx.wait_until_due(|_| std::future::pending()));
        assert!(again.as_mut().poll(&mut task).is_pending());
    }

    #[test]
    fn the_earliest_deadline_wins_and_a_later_one_does_not_postpone_it() {
        let ctx = Ctx::default();
        ctx.request_repaint_after(Duration::from_secs(60));
        ctx.request_repaint_after(Duration::from_secs(120));
        let asked = Mutex::new(Vec::new());
        let timer = |delay| {
            asked.lock().unwrap().push(delay);
            std::future::pending()
        };
        let mut wait = Box::pin(ctx.wait_until_due(timer));
        let mut task = Context::from_waker(Waker::noop());
        assert!(wait.as_mut().poll(&mut task).is_pending());
        ctx.request_repaint_after(Duration::from_secs(1));
        assert!(wait.as_mut().poll(&mut task).is_pending());
        let asked = asked.lock().unwrap();
        assert_eq!(asked.len(), 2, "a nearer deadline replaces the timer");
        assert!(asked[0] > Duration::from_secs(50) && asked[0] <= Duration::from_secs(60));
        assert!(asked[1] <= Duration::from_secs(1));
    }

    #[test]
    fn key_names_cover_layout_specific_plus_and_ignore_the_rest() {
        assert_eq!(Key::from_name("pagedown", None), Some(Key::PageDown));
        assert_eq!(Key::from_name("=", Some("+")), Some(Key::Equals));
        // A layout whose `+` sits on another key still zooms.
        assert_eq!(Key::from_name(";", Some("+")), Some(Key::Plus));
        assert_eq!(Key::from_name("k", Some("k")), None);
    }
}
