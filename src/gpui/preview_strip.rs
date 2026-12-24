//! Bottom preview strip for the GPUI viewer.
//!
//! Presentation only. The worker decodes; this keeps one GPU texture per
//! visible cell, keyed by the full `SourceRef` (container fingerprint, entry
//! index and name) so two same-named members never share pixels, and re-uses a
//! texture until the decoded `Arc` changes. Hiding the strip is local viewer
//! state: it releases the textures and asks the worker for an empty window, and
//! no setting is touched.

use std::{collections::HashMap, ops::Range, sync::Arc};

use gpui::{AnyElement, App, ObjectFit, RenderImage, Window, div, img, prelude::*, px, rgb};
use image::RgbaImage;

use crate::model::source::SourceRef;
use crate::thumb_ui::{
    CELL_WIDTH, STRIP_HEIGHT, cell_at, clamp_offset, reveal_offset, visible_range,
};

pub(crate) const STRIP_BG: u32 = 0x151A22;
const CELL_BG: u32 = 0x0A0C10;
const CELL_ACTIVE_BG: u32 = 0x2B4364;
const BORDER: u32 = 0x2A3140;
const ACCENT: u32 = 0xF2B441;
const MUTED: u32 = 0x8B93A1;

struct Thumb {
    source: Arc<RgbaImage>,
    image: Arc<RenderImage>,
}

fn drop_thumb(source: SourceRef, thumb: Thumb, reason: &str, window: &mut Window, cx: &mut App) {
    eprintln!(
        "GPUI_VIEWER_THUMB_DROP name={} reason={reason}",
        crate::source_name(&source)
    );
    cx.drop_image(thumb.image, Some(window));
}

/// Local strip state: offset, request generation and visible textures.
pub(crate) struct PreviewStrip {
    /// Defaults to shown. Toggling never writes the settings file.
    pub(crate) visible: bool,
    offset: f32,
    width: f32,
    /// Absolute cell range last sent to the worker; `None` re-requests.
    sent: Option<Range<usize>>,
    generation: u64,
    /// Last worker revision, so the timer notifies once per change.
    pub(crate) revision: u64,
    /// A directory commit awaiting texture release in the next render.
    pending_reset: bool,
    /// Keyed by the full source identity: two members sharing a basename in
    /// different containers, or a rewritten container, never share a texture.
    thumbs: HashMap<SourceRef, Thumb>,
}

impl PreviewStrip {
    pub(crate) fn new() -> Self {
        Self {
            visible: true,
            offset: 0.,
            width: 0.,
            sent: None,
            generation: 0,
            revision: 0,
            pending_reset: false,
            thumbs: HashMap::new(),
        }
    }

    pub(crate) fn offset(&self) -> f32 {
        self.offset
    }

    pub(crate) fn width(&self) -> f32 {
        self.width
    }

    /// Records the measured strip width; a resize needs a fresh reveal.
    pub(crate) fn set_width(&mut self, width: f32) -> bool {
        if (width - self.width).abs() < 0.5 {
            return false;
        }
        self.width = width;
        true
    }

    pub(crate) fn range(&self, length: usize) -> Range<usize> {
        visible_range(length, self.offset, self.width)
    }

    pub(crate) fn clamp(&mut self, length: usize) -> bool {
        self.scroll_to(self.offset, length)
    }

    pub(crate) fn scroll_by(&mut self, points: f32, length: usize) -> bool {
        self.scroll_to(self.offset + points, length)
    }

    pub(crate) fn scroll_to(&mut self, offset: f32, length: usize) -> bool {
        let offset = clamp_offset(offset, length, self.width);
        if (offset - self.offset).abs() <= 0.01 {
            return false;
        }
        self.offset = offset;
        true
    }

    /// Drag keeps the cell under the press point under the pointer.
    pub(crate) fn drag_to(&mut self, start: f32, delta: f32, length: usize) -> bool {
        self.scroll_to(start - delta, length)
    }

    pub(crate) fn reveal(&mut self, index: usize, length: usize) -> bool {
        if length == 0 {
            return false;
        }
        let offset = reveal_offset(index, index, length, self.width, self.offset);
        if !self.scroll_to(offset, length) {
            return false;
        }
        eprintln!(
            "GPUI_VIEWER_STRIP_REVEAL index={index} offset={:.0}",
            self.offset
        );
        true
    }

    pub(crate) fn hit(&self, x: f32, length: usize) -> Option<usize> {
        cell_at(self.offset, x, length)
    }

    /// New absolute range to hand the worker, or `None` when it is unchanged.
    pub(crate) fn next_request(&mut self, length: usize) -> Option<(Range<usize>, u64)> {
        let visible = if self.width > 0. {
            self.range(length)
        } else {
            0..0
        };
        if self.sent.as_ref() == Some(&visible) {
            return None;
        }
        self.generation = self.generation.wrapping_add(1);
        self.sent = Some(visible.clone());
        Some((visible, self.generation))
    }

    /// Hidden strip or empty folder: release textures and clear the worker once.
    ///
    /// The caller passes the current window: during `render` it is checked out
    /// of `App.windows`, so `drop_image(None)` would leave its atlas entry.
    pub(crate) fn clear(&mut self, window: &mut Window, cx: &mut App) -> Option<u64> {
        let generation = self.clear_request();
        self.release(window, cx, "clear");
        generation
    }

    pub(crate) fn clear_request(&mut self) -> Option<u64> {
        if self.sent == Some(0..0) {
            return None;
        }
        self.generation = self.generation.wrapping_add(1);
        self.sent = Some(0..0);
        Some(self.generation)
    }

    /// A committed directory replaces the cells: clear the worker's old window
    /// now (empty input empties its cache), and release the old textures on the
    /// next render, where the current window can be named.
    pub(crate) fn begin_reset(&mut self) -> u64 {
        self.offset = 0.;
        self.sent = Some(0..0);
        self.pending_reset = true;
        self.generation = self.generation.wrapping_add(1);
        self.generation
    }

    /// Consumes the one pending directory reset.
    pub(crate) fn take_reset(&mut self) -> bool {
        std::mem::take(&mut self.pending_reset)
    }

    /// A retry of the current failed item: re-send this window under a new
    /// generation so the worker revalidates the file and clears its failures.
    pub(crate) fn invalidate(&mut self) {
        self.sent = None;
        self.generation = self.generation.wrapping_add(1);
    }

    pub(crate) fn release(&mut self, window: &mut Window, cx: &mut App, reason: &str) {
        for (source, thumb) in self.thumbs.drain() {
            drop_thumb(source, thumb, reason, window, cx);
        }
    }

    pub(crate) fn retain(
        &mut self,
        items: &[SourceRef],
        visible: Range<usize>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let keep = &items[visible];
        let stale: Vec<SourceRef> = self
            .thumbs
            .keys()
            .filter(|source| !keep.contains(source))
            .cloned()
            .collect();
        for source in stale {
            if let Some(thumb) = self.thumbs.remove(&source) {
                drop_thumb(source, thumb, "retain", window, cx);
            }
        }
    }

    /// Uploads one thumbnail; the same decoded `Arc` is never uploaded twice.
    pub(crate) fn admit(
        &mut self,
        source_ref: &SourceRef,
        source: Arc<RgbaImage>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if self
            .thumbs
            .get(source_ref)
            .is_some_and(|thumb| Arc::ptr_eq(&thumb.source, &source))
        {
            return;
        }
        let (width, height) = source.dimensions();
        if width == 0 || height == 0 {
            self.discard(source_ref, window, cx);
            return;
        }
        let image = Arc::new(RenderImage::new(vec![crate::bgra_frame((*source).clone())]));
        if let Some(previous) = self
            .thumbs
            .insert(source_ref.clone(), Thumb { source, image })
        {
            drop_thumb(source_ref.clone(), previous, "replace", window, cx);
        }
        eprintln!(
            "GPUI_VIEWER_THUMB name={} width={width} height={height}",
            crate::source_name(source_ref)
        );
    }

    pub(crate) fn discard(&mut self, source: &SourceRef, window: &mut Window, cx: &mut App) {
        if let Some(thumb) = self.thumbs.remove(source) {
            drop_thumb(source.clone(), thumb, "discard", window, cx);
        }
    }

    /// Only the visible cells become elements; margins are the worker's job.
    pub(crate) fn cells(&self, items: &[SourceRef], selected: Option<usize>) -> Vec<AnyElement> {
        let range = self.range(items.len());
        let mut cells = Vec::with_capacity(range.len());
        for index in range {
            cells.push(self.cell(index, items, selected == Some(index)));
        }
        cells
    }

    fn cell(&self, index: usize, items: &[SourceRef], active: bool) -> AnyElement {
        let source = &items[index];
        let left = index as f32 * CELL_WIDTH - self.offset;
        let height = STRIP_HEIGHT - 6.;
        let cell = div()
            .absolute()
            .left(px(left))
            .top(px(3.))
            .w(px(CELL_WIDTH))
            .h(px(height))
            .rounded(px(6.))
            .bg(rgb(if active { CELL_ACTIVE_BG } else { CELL_BG }))
            .cursor_pointer()
            .overflow_hidden();
        let cell = if active {
            cell.border_2()
        } else {
            cell.border_1()
        };
        cell.border_color(rgb(if active { ACCENT } else { BORDER }))
            .child(
                div()
                    .absolute()
                    .left(px(6.))
                    .top(px(4.))
                    .w(px(CELL_WIDTH - 12.))
                    .h(px(height - 26.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(match self.thumbs.get(source) {
                        Some(thumb) => img(thumb.image.clone())
                            .w_full()
                            .h_full()
                            .object_fit(ObjectFit::Contain)
                            .into_any_element(),
                        None => div()
                            .text_size(px(16.))
                            .text_color(rgb(MUTED))
                            .child("…")
                            .into_any_element(),
                    }),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(px(4.))
                    .px(px(4.))
                    .truncate()
                    .text_center()
                    .text_size(px(10.))
                    .text_color(rgb(if active { ACCENT } else { MUTED }))
                    // Members keep their in-container relative path; the
                    // toolbar adds the container name in front of it.
                    .child(crate::source_name(source)),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strip(width: f32) -> PreviewStrip {
        let mut strip = PreviewStrip::new();
        strip.set_width(width);
        strip
    }

    #[test]
    fn request_follows_the_visible_window_and_repeats_are_free() {
        let mut strip = strip(560.);
        assert_eq!(strip.next_request(100_000), Some((0..5, 1)));
        assert_eq!(strip.next_request(100_000), None);

        assert!(strip.scroll_by(112_000., 100_000));
        assert_eq!(strip.next_request(100_000), Some((1000..1005, 2)));
        assert_eq!(strip.next_request(100_000), None);
    }

    #[test]
    fn hidden_strip_clears_once_and_reshowing_requests_again() {
        let mut strip = strip(560.);
        strip.next_request(20);
        assert_eq!(strip.clear_request(), Some(2));
        assert_eq!(strip.clear_request(), None);
        assert_eq!(strip.next_request(20), Some((0..5, 3)));
    }

    #[test]
    fn directory_reset_clears_once_and_forces_a_new_window() {
        let mut strip = strip(560.);
        assert_eq!(strip.next_request(12), Some((0..5, 1)));
        assert_eq!(strip.begin_reset(), 2);
        assert!(strip.take_reset());
        assert!(!strip.take_reset());
        assert_eq!(strip.offset(), 0.);
        assert_eq!(strip.next_request(12), Some((0..5, 3)));
    }

    #[test]
    fn retry_invalidates_the_same_window_with_a_new_generation() {
        let mut strip = strip(560.);
        assert_eq!(strip.next_request(12), Some((0..5, 1)));
        strip.invalidate();
        assert_eq!(strip.next_request(12), Some((0..5, 3)));
        assert_eq!(strip.next_request(12), None);
    }

    #[test]
    fn reveal_and_hit_share_the_strip_offset() {
        let mut strip = strip(560.);
        assert!(strip.reveal(10, 100));
        assert_eq!(strip.offset(), 672.);
        assert_eq!(strip.hit(10., 100), Some(6));
        assert_eq!(strip.hit(12_000., 100), None);
        assert_eq!(strip.hit(0., 100), Some(6), "left edge cell");
        assert_eq!(strip.hit(560., 100), Some(11), "next cell boundary");

        assert!(strip.reveal(1, 100));
        assert_eq!(strip.offset(), 112.);
    }

    #[test]
    fn drag_and_clamp_stop_at_both_ends() {
        let mut strip = strip(560.);
        assert!(strip.drag_to(300., 150., 100));
        assert_eq!(strip.offset(), 150.);
        assert!(!strip.scroll_to(150., 100), "same offset is quiet");
        assert!(!strip.drag_to(150., 0., 100), "zero delta is quiet");
        strip.scroll_to(-80., 100);
        assert_eq!(strip.offset(), 0.);
        strip.scroll_to(f32::MAX, 2);
        assert_eq!(strip.offset(), 0.);
    }
}
