//! User-facing text in English, Simplified Chinese, and Japanese.
//!
//! Only app-authored wording lives here. File names, paths, format names, key
//! names, and raw technical diagnostics stay untranslated.

use crate::progress::PageOverride;
use crate::settings::{FolderOrder, Language};

pub struct Catalog {
    ui_language: Language,

    pub open: &'static str,
    pub open_tooltip: &'static str,
    pub fullscreen: &'static str,
    pub fullscreen_tooltip: &'static str,
    pub settings: &'static str,
    pub settings_tooltip: &'static str,
    pub previews_show: &'static str,
    pub previews_hide: &'static str,
    pub previews_tooltip: &'static str,

    pub open_image: &'static str,
    pub drop_hint: &'static str,
    pub formats: &'static str,
    pub opening_image: &'static str,
    pub reading_file: &'static str,
    pub rotating: &'static str,

    pub settings_title: &'static str,
    pub settings_desc: &'static str,
    pub before: &'static str,
    pub after: &'static str,
    pub memory: &'static str,
    pub preview_strip: &'static str,
    pub shown: &'static str,
    pub hidden: &'static str,
    pub preview_tooltip: &'static str,
    pub reading_mode: &'static str,
    pub single_image: &'static str,
    pub book_rtl: &'static str,
    pub reading_tooltip: &'static str,
    pub wide_pages: &'static str,
    pub auto_wide_auto: &'static str,
    pub auto_wide_off: &'static str,
    pub auto_wide_tooltip: &'static str,
    pub wide_auto: &'static str,
    pub wide_single: &'static str,
    pub wide_spread: &'static str,
    pub wide_tooltip: &'static str,
    pub book_next_spread: &'static str,
    pub right_arrow: &'static str,
    pub left_arrow: &'static str,
    pub arrow_tooltip: &'static str,
    pub language: &'static str,
    pub automatic: &'static str,
    pub settings_help: &'static str,
    pub restore_defaults: &'static str,
    pub restore_tooltip: &'static str,
    pub apply: &'static str,
    pub apply_tooltip: &'static str,
    pub cancel: &'static str,
    pub cancel_tooltip: &'static str,
    pub dismiss: &'static str,
    pub dismiss_tooltip: &'static str,
    pub increase: &'static str,
    pub decrease: &'static str,

    pub prev: &'static str,
    pub prev_tooltip: &'static str,
    pub next: &'static str,
    pub next_tooltip: &'static str,
    pub zoom_out_tooltip: &'static str,
    pub zoom_in_tooltip: &'static str,
    pub fit: &'static str,
    pub fit_tooltip: &'static str,
    pub actual: &'static str,
    pub actual_tooltip: &'static str,
    pub pause: &'static str,
    pub replay: &'static str,
    pub play: &'static str,
    pub playback_tooltip: &'static str,
    pub rotate_right: &'static str,
    pub rotate_right_tooltip: &'static str,
    pub rotate_left: &'static str,
    pub rotate_left_tooltip: &'static str,

    pub editing: &'static str,
    pub editing_unsaved: &'static str,
    pub edit_unsupported_format: &'static str,
    pub edit_frame_prefix: &'static str,
    pub edit_frame_tooltip: &'static str,
    pub edit_source_mismatch: &'static str,
    pub edit_failed_prefix: &'static str,
    pub edit_empty: &'static str,
    pub edit_too_large: &'static str,
    pub edit_too_many_ops: &'static str,
    pub crop_empty: &'static str,
    pub edit_discarded: &'static str,
    pub crop: &'static str,
    pub crop_tooltip: &'static str,
    pub crop_hint: &'static str,
    pub crop_zoom_hint: &'static str,
    pub crop_aspect_tooltip: &'static str,
    pub crop_apply: &'static str,
    pub crop_apply_tooltip: &'static str,
    pub crop_cancel: &'static str,
    pub crop_cancel_tooltip: &'static str,
    pub aspect_free: &'static str,
    pub aspect_square: &'static str,
    pub aspect_four_three: &'static str,
    pub aspect_three_two: &'static str,
    pub aspect_sixteen_nine: &'static str,
    pub aspect_original: &'static str,
    pub flip_h: &'static str,
    pub flip_h_tooltip: &'static str,
    pub flip_v: &'static str,
    pub flip_v_tooltip: &'static str,
    pub undo: &'static str,
    pub undo_tooltip: &'static str,
    pub save: &'static str,
    pub save_tooltip: &'static str,
    pub save_as: &'static str,
    pub save_as_tooltip: &'static str,
    pub edit_exit: &'static str,
    pub edit_exit_tooltip: &'static str,
    pub edit_rotate_tooltip: &'static str,
    pub saving_image: &'static str,
    pub save_blocked_closing: &'static str,
    pub archive_cannot_overwrite: &'static str,
    pub saved: &'static str,
    pub saved_as_prefix: &'static str,
    pub reopen_folder: &'static str,
    pub export_failed_prefix: &'static str,
    pub unknown_save_format_prefix: &'static str,
    pub save_confirm_format_prefix: &'static str,
    pub folder_order: &'static str,
    pub folder_order_tooltip: &'static str,
    pub order_by_name: &'static str,
    pub order_newest: &'static str,
    pub order_oldest: &'static str,
    pub order_largest: &'static str,
    pub order_smallest: &'static str,
    pub format_cannot_overwrite: &'static str,
    pub rename: &'static str,
    pub rename_tooltip: &'static str,
    pub rename_bad_name: &'static str,
    pub rename_bad_extension: &'static str,
    pub renamed_to_prefix: &'static str,
    pub trash: &'static str,
    pub trash_tooltip: &'static str,
    pub trash_note: &'static str,
    pub file_in_archive: &'static str,
    pub saved_lossless: &'static str,
    pub save_confirm_details_kept: &'static str,
    pub save_confirm_details_removed: &'static str,
    pub save_confirm_details_lost: &'static str,
    pub save_confirm_lossless: &'static str,
    pub photo_details: &'static str,
    pub details_kept: &'static str,
    pub details_removed: &'static str,
    pub details_tooltip: &'static str,
    pub save_confirm_irreversible: &'static str,
    pub save_confirm_atomic: &'static str,
    pub save_confirm_transparency: &'static str,
    pub save_confirm_warning_gif: &'static str,
    pub save_confirm_webp: &'static str,
    pub save_confirm_gif: &'static str,
    pub save_confirm_one_frame: &'static str,
    pub save_confirm_quality: &'static str,
    pub save_confirm_replace: &'static str,
    pub save_confirm_replace_tooltip: &'static str,

    pub prefetch: &'static str,
    pub loading: &'static str,
    pub queued: &'static str,
    pub no_previews: &'static str,
    pub image_viewer: &'static str,
    pub book: &'static str,
    pub gif: &'static str,
    pub playing: &'static str,
    pub paused: &'static str,
    pub finished: &'static str,
    pub page: &'static str,
    pub pages: &'static str,
    pub pixel_read_only: &'static str,
    pub idle_read_only: &'static str,
    pub name_separator: &'static str,

    pub error_title: &'static str,
    pub no_images: &'static str,
    pub archive_changed: &'static str,
    pub could_not_open: &'static str,
    pub showing_last: &'static str,
    pub settings_warning: &'static str,
    pub settings_saved: &'static str,
    pub progress_warning: &'static str,
    pub progress_save_failed: &'static str,
    pub copied_image: &'static str,
    pub copied_selected_page: &'static str,
    pub applying_saving: &'static str,
    pub reading_mode_saving: &'static str,
    pub previews_showing: &'static str,
    pub previews_hiding: &'static str,
    pub saving_before_close: &'static str,
    pub save_failed: &'static str,
    pub close_again: &'static str,
    pub open_picker_title: &'static str,
    pub copy_failed_prefix: &'static str,
    pub dialog_failed_prefix: &'static str,
    pub quit: &'static str,

    pub collage: &'static str,
    pub collage_tooltip: &'static str,
    pub collage_layout_tooltip: &'static str,
    pub collage_columns: &'static str,
    pub collage_rows: &'static str,
    pub collage_rows_tooltip: &'static str,
    pub collage_gap: &'static str,
    pub collage_background_tooltip: &'static str,
    pub collage_shape_tooltip: &'static str,
    pub collage_size_tooltip: &'static str,
    pub collage_fill: &'static str,
    pub collage_fit: &'static str,
    pub collage_fit_tooltip: &'static str,
    pub collage_choose: &'static str,
    pub collage_choose_tooltip: &'static str,
    pub collage_clear: &'static str,
    pub collage_clear_tooltip: &'static str,
    pub collage_rotate_tooltip: &'static str,
    pub collage_save_tooltip: &'static str,
    pub collage_exit_tooltip: &'static str,
    pub collage_cell_hint: &'static str,
    pub collage_hint: &'static str,
    pub collage_empty: &'static str,
    pub collage_target_is_source: &'static str,
    pub collage_add_failed_prefix: &'static str,
    pub collage_keep: &'static str,
    pub collage_keep_tooltip: &'static str,
    pub collage_open_failed_prefix: &'static str,
    pub frames_tooltip: &'static str,
    pub frames_play_tooltip: &'static str,
    pub frames_delete: &'static str,
    pub frames_delete_tooltip: &'static str,
    pub frames_earlier: &'static str,
    pub frames_later: &'static str,
    pub frames_move_tooltip: &'static str,
    pub frames_all: &'static str,
    pub frames_all_tooltip: &'static str,
    pub frames_delay: &'static str,
    pub frames_delay_tooltip: &'static str,
    pub frames_add: &'static str,
    pub frames_add_tooltip: &'static str,
    pub frames_rest: &'static str,
    pub frames_rest_tooltip: &'static str,
    pub frames_size_tooltip: &'static str,
    pub frames_forever: &'static str,
    pub frames_once: &'static str,
    pub frames_loop_tooltip: &'static str,
    pub frames_save_tooltip: &'static str,
    pub frames_exit_tooltip: &'static str,
    pub frames_hint: &'static str,
    pub frames_empty: &'static str,
    pub frames_only_gif: &'static str,
    pub frames_target_is_source: &'static str,
    pub frames_too_many: &'static str,
}

pub static EN: Catalog = Catalog {
    ui_language: Language::English,

    open: "Open",
    open_tooltip: "Open image or archive · Ctrl/Cmd+O",
    fullscreen: "Full screen",
    fullscreen_tooltip: "Toggle full screen · F11",
    settings: "Settings",
    settings_tooltip: "Settings · Ctrl/Cmd+,",
    previews_show: "Show previews",
    previews_hide: "Hide previews",
    previews_tooltip: "Show or hide the preview strip · saved automatically",

    open_image: "Open an image or archive",
    drop_hint: "Drop a file here, or choose Open above.",
    formats: "PNG · JPEG · WebP · AVIF · GIF · BMP · ICO · TIFF · CBZ · ZIP",
    opening_image: "Opening image…",
    reading_file: "Reading the file",
    rotating: "Rotating…",

    settings_title: "Settings",
    settings_desc: "Reading and previews. Changes apply together.",
    before: "Before",
    after: "After",
    memory: "Prefetch memory (MiB)",
    preview_strip: "Preview strip",
    shown: "Shown",
    hidden: "Hidden",
    preview_tooltip: "Toggle the bottom preview strip",
    reading_mode: "Reading mode",
    single_image: "Single image",
    book_rtl: "Book · right to left",
    reading_tooltip: "Switch between one image and right-to-left spreads",
    wide_pages: "Wide pages",
    auto_wide_auto: "Auto",
    auto_wide_off: "Off",
    auto_wide_tooltip: "Automatically show wide pages alone in Book mode",
    wide_auto: "Wide: Auto",
    wide_single: "Wide: Single",
    wide_spread: "Wide: Spread",
    wide_tooltip: "Toggle wide page · W",
    book_next_spread: "Book: next spread",
    right_arrow: "Right arrow",
    left_arrow: "Left arrow",
    arrow_tooltip: "Choose which arrow advances to the next spread",
    language: "Language",
    automatic: "Automatic",
    settings_help: "Tab moves · Arrow keys adjust · Esc cancels",
    restore_defaults: "Restore defaults",
    restore_tooltip: "Reset all settings in the draft",
    apply: "Apply",
    apply_tooltip: "Save and apply",
    cancel: "Cancel",
    cancel_tooltip: "Discard changes",
    dismiss: "Dismiss",
    dismiss_tooltip: "Hide this message",
    increase: "Increase by",
    decrease: "Decrease by",

    prev: "Prev",
    prev_tooltip: "Previous image · Page Up",
    next: "Next",
    next_tooltip: "Next image · Page Down",
    zoom_out_tooltip: "Zoom out · -",
    zoom_in_tooltip: "Zoom in · +",
    fit: "Fit",
    fit_tooltip: "Fit to window · 1 / 9",
    actual: "1:1",
    actual_tooltip: "Actual size · 0 · one image pixel per display pixel",
    pause: "Pause",
    replay: "Replay",
    play: "Play",
    playback_tooltip: "Pause, resume, or replay the animation · P",
    rotate_right: "Rotate R",
    rotate_right_tooltip: "Rotate clockwise · Ctrl/Cmd+R",
    rotate_left: "Rotate L",
    rotate_left_tooltip: "Rotate counterclockwise · Ctrl/Cmd+L",

    editing: "Editing",
    editing_unsaved: "Editing · unsaved",
    edit_unsupported_format: "Editing supports PNG, JPEG, WebP, BMP, and GIF. AVIF and pictures inside archives can only be saved as a copy. TIFF and ICO stay read-only.",
    edit_frame_prefix: "Frame ",
    edit_frame_tooltip: "Show another frame; edits apply to all frames",
    edit_source_mismatch: "The selected file does not match the displayed image; reopen it before editing.",
    edit_failed_prefix: "Could not edit: ",
    edit_empty: "The image has no pixels to edit.",
    edit_too_large: "Image too large to edit: ",
    edit_too_many_ops: "Edit history is full (16 steps); save or undo before adding more.",
    crop_empty: "The crop selection contains no pixels.",
    edit_discarded: "Edits discarded; the file was not changed.",
    crop: "Crop",
    crop_tooltip: "Select a crop area · C",
    crop_hint: "Drag to select · drag inside to move · double-click to reset · Enter applies · Esc cancels",
    crop_zoom_hint: "Zoom in for pixel-accurate cropping.",
    crop_aspect_tooltip: "Crop aspect ratio",
    crop_apply: "Apply crop",
    crop_apply_tooltip: "Apply the crop · Enter",
    crop_cancel: "Cancel crop",
    crop_cancel_tooltip: "Discard this crop selection · Esc",
    aspect_free: "Free",
    aspect_square: "1:1",
    aspect_four_three: "4:3",
    aspect_three_two: "3:2",
    aspect_sixteen_nine: "16:9",
    aspect_original: "Original",
    flip_h: "Flip H",
    flip_h_tooltip: "Mirror horizontally · X",
    flip_v: "Flip V",
    flip_v_tooltip: "Mirror vertically · Y",
    undo: "Undo",
    undo_tooltip: "Undo the last edit · Ctrl/Cmd+Z",
    save: "Save",
    save_tooltip: "Overwrite the original after confirmation · Ctrl/Cmd+S",
    save_as: "Save As…",
    save_as_tooltip: "Write a copy · Ctrl/Cmd+Shift+S",
    edit_exit: "Exit",
    edit_exit_tooltip: "Leave editing; edits are discarded",
    edit_rotate_tooltip: "Rotate the image · Ctrl/Cmd+R / L",
    saving_image: "Saving image…",
    save_blocked_closing: "The window is closing; the image was not saved.",
    archive_cannot_overwrite: "Files inside archives cannot be overwritten. Use Save As.",
    saved: "Saved.",
    saved_as_prefix: "Saved as ",
    reopen_folder: " · reopen the folder to see the new file.",
    export_failed_prefix: "Save failed: ",
    unknown_save_format_prefix: "Unknown save format for ",
    save_confirm_format_prefix: "Format: ",
    folder_order: "Sort folders by",
    folder_order_tooltip: "Order of the pictures in a folder; archives always go by name",
    order_by_name: "Name",
    order_newest: "Newest first",
    order_oldest: "Oldest first",
    order_largest: "Largest first",
    order_smallest: "Smallest first",
    format_cannot_overwrite: "Oxeye cannot write this format. Use Save As.",
    rename: "Rename",
    rename_tooltip: "Rename this file (F2)",
    rename_bad_name: "This name cannot be used for a file.",
    rename_bad_extension: "Keep a picture extension such as .jpg or .png.",
    renamed_to_prefix: "Renamed to ",
    trash: "Trash",
    trash_tooltip: "Move this file to the trash (Delete)",
    trash_note: "You can restore it from the system trash.",
    file_in_archive: "Files inside an archive cannot be renamed or removed.",
    saved_lossless: " Without quality loss.",
    save_confirm_details_kept: "Photo details (EXIF, XMP) and the color profile are kept. Embedded previews are removed.",
    save_confirm_details_removed: "Photo details (EXIF, XMP) are removed, as chosen in Settings.",
    save_confirm_details_lost: "This format cannot hold photo details (EXIF, XMP); they will be lost.",
    save_confirm_lossless: "The JPEG is rearranged without encoding it again, so its quality stays exactly the same.",
    photo_details: "Photo details when saving",
    details_kept: "Keep",
    details_removed: "Remove",
    details_tooltip: "Camera data, date, and location (EXIF, XMP)",
    save_confirm_irreversible: "Once saved, an overwrite cannot be undone in Oxeye.",
    save_confirm_atomic: "Writes a temporary file, then swaps it in for the target.",
    save_confirm_transparency: "This JPEG has transparency; alpha will be lost.",
    save_confirm_warning_gif: "Comments and other metadata are not kept. Frames, timing, and looping are.",
    save_confirm_webp: "WebP is written lossless; the file may get larger.",
    save_confirm_gif: "GIF stores up to 255 colors per frame: frames with more are reduced, and partial transparency becomes on or off.",
    save_confirm_one_frame: "Only the frame shown is saved; choose .gif to keep the animation.",
    save_confirm_quality: "JPEG quality",
    save_confirm_replace: "Replace",
    save_confirm_replace_tooltip: "Replace the file on disk",

    prefetch: "Prefetch",
    loading: "loading…",
    queued: "queued",
    no_previews: "No previews",
    image_viewer: "Image viewer",
    book: "Book",
    gif: "GIF",
    playing: "Playing",
    paused: "Paused",
    finished: "Finished",
    page: "page",
    pages: "pages",
    pixel_read_only: "px",
    idle_read_only: "Files stay unchanged until you save.",
    name_separator: " + ",

    error_title: "Could not open this image or archive",
    no_images: "No supported images found.",
    archive_changed: "Archive changed; reopen it to continue.",
    could_not_open: "Could not open",
    showing_last: "showing last image",
    settings_warning: "Could not load settings; using defaults.",
    settings_saved: "Settings saved.",
    progress_warning: "Could not load reading progress; starting fresh.",
    progress_save_failed: "Reading progress not saved:",
    copied_image: "Copied image",
    copied_selected_page: "Copied selected page (spread too large to combine)",
    applying_saving: "Applied · saving settings…",
    reading_mode_saving: "Reading mode changed · saving…",
    previews_showing: "Showing previews · saving…",
    previews_hiding: "Hiding previews · saving…",
    saving_before_close: "Saving settings before closing…",
    save_failed: "Applied, but not saved:",
    close_again: "Close again to exit without saving.",
    open_picker_title: "Open image or archive",
    copy_failed_prefix: "Could not copy: ",
    dialog_failed_prefix: "Could not open the file dialog: ",
    quit: "Quit Oxeye",

    collage: "Collage",
    collage_tooltip: "Arrange several images in one picture · G",
    collage_layout_tooltip: "Use this layout",
    collage_columns: "Columns",
    collage_rows: "Rows here",
    collage_rows_tooltip: "Cells in the selected cell’s column",
    collage_gap: "Gap",
    collage_background_tooltip: "Background color",
    collage_shape_tooltip: "Change the picture’s proportions",
    collage_size_tooltip: "Change the output size (longer side)",
    collage_fill: "Fill",
    collage_fit: "Fit whole",
    collage_fit_tooltip: "Fill the cell or show the whole image · Space",
    collage_choose: "Choose file…",
    collage_choose_tooltip: "Put a file into the selected cell · Ctrl/Cmd+O",
    collage_clear: "Clear cell",
    collage_clear_tooltip: "Remove the image from the selected cell · Delete",
    collage_rotate_tooltip: "Rotate the selected cell · Ctrl/Cmd+R / L",
    collage_save_tooltip: "Write the collage to a new file · Ctrl/Cmd+S",
    collage_exit_tooltip: "Back to viewing; the arrangement is kept until you quit · Esc",
    collage_cell_hint: "Click a preview, drop a file, or double-click the cell",
    collage_hint: "Drag to move · scroll to zoom · double-click to reset · arrow keys select",
    collage_empty: "Add at least one image first.",
    collage_target_is_source: "That file is used in the collage. Choose another name.",
    collage_add_failed_prefix: "Could not add the image: ",
    collage_keep: "Save arrangement…",
    collage_keep_tooltip: "Write an .oxeye-collage file that Oxeye can open again; it names the images but does not contain them",
    collage_open_failed_prefix: "Could not open the collage: ",
    frames_tooltip: "Rearrange GIF frames, or make a GIF from images · A",
    frames_play_tooltip: "Play the selection, or everything · Space",
    frames_delete: "Delete",
    frames_delete_tooltip: "Delete the selected frames · Delete",
    frames_earlier: "Earlier",
    frames_later: "Later",
    frames_move_tooltip: "Move the selected frames · Ctrl/Cmd+Left / Right",
    frames_all: "Select all",
    frames_all_tooltip: "Select all frames · Ctrl/Cmd+A",
    frames_delay: "Duration",
    frames_delay_tooltip: "How long the selected frames stay · - / +",
    frames_add: "Add files…",
    frames_add_tooltip: "Add images or GIFs after the selection · Ctrl/Cmd+O",
    frames_rest: "Add following",
    frames_rest_tooltip: "Add every image that follows in this folder",
    frames_size_tooltip: "Change the size of the GIF",
    frames_forever: "Repeats forever",
    frames_once: "Plays once",
    frames_loop_tooltip: "Change how often the GIF plays",
    frames_save_tooltip: "Write a new GIF · Ctrl/Cmd+S",
    frames_exit_tooltip: "Back to viewing · Esc",
    frames_hint: "Click a preview below to add it · Shift+click or Shift+arrows select several",
    frames_empty: "Add at least one image.",
    frames_only_gif: "Frames can only be saved as .gif.",
    frames_target_is_source: "That file is one of the images used here. Choose another name.",
    frames_too_many: "Too many frames to keep in memory; the rest was not added.",
};

pub static ZH: Catalog = Catalog {
    ui_language: Language::SimplifiedChinese,

    open: "打开",
    open_tooltip: "打开图片或压缩包 · Ctrl/Cmd+O",
    fullscreen: "全屏",
    fullscreen_tooltip: "切换全屏 · F11",
    settings: "设置",
    settings_tooltip: "设置 · Ctrl/Cmd+,",
    previews_show: "显示预览",
    previews_hide: "隐藏预览",
    previews_tooltip: "显示或隐藏预览栏 · 自动保存",

    open_image: "打开图片或压缩包",
    drop_hint: "可将文件拖到此处，或点击上方“打开”。",
    formats: "PNG · JPEG · WebP · AVIF · GIF · BMP · ICO · TIFF · CBZ · ZIP",
    opening_image: "正在打开图片…",
    reading_file: "正在读取文件",
    rotating: "正在旋转…",

    settings_title: "设置",
    settings_desc: "阅读方式与预览。更改会一起应用。",
    before: "之前",
    after: "之后",
    memory: "预取内存（MiB）",
    preview_strip: "预览栏",
    shown: "显示",
    hidden: "隐藏",
    preview_tooltip: "切换底部预览栏",
    reading_mode: "阅读模式",
    single_image: "单图",
    book_rtl: "漫画 · 从右到左",
    reading_tooltip: "在单图与从右到左的双页漫画之间切换",
    wide_pages: "宽页",
    auto_wide_auto: "自动",
    auto_wide_off: "关闭",
    auto_wide_tooltip: "在漫画模式中自动单独显示宽页",
    wide_auto: "宽页：自动",
    wide_single: "宽页：单页",
    wide_spread: "宽页：双页",
    wide_tooltip: "切换宽页显示方式 · W",
    book_next_spread: "漫画：下一跨页",
    right_arrow: "右方向键",
    left_arrow: "左方向键",
    arrow_tooltip: "选择用哪个方向键进入下一跨页",
    language: "语言",
    automatic: "自动（跟随系统）",
    settings_help: "Tab 移动 · 方向键调整 · Esc 取消",
    restore_defaults: "恢复默认值",
    restore_tooltip: "在草稿中重置所有设置",
    apply: "应用",
    apply_tooltip: "保存并应用",
    cancel: "取消",
    cancel_tooltip: "放弃更改",
    dismiss: "关闭",
    dismiss_tooltip: "隐藏此消息",
    increase: "增加",
    decrease: "减少",

    prev: "上一张",
    prev_tooltip: "上一张图片 · Page Up",
    next: "下一张",
    next_tooltip: "下一张图片 · Page Down",
    zoom_out_tooltip: "缩小 · -",
    zoom_in_tooltip: "放大 · +",
    fit: "适应",
    fit_tooltip: "适应窗口 · 1 / 9",
    actual: "1:1",
    actual_tooltip: "实际大小 · 0 · 一个图像像素对应一个显示像素",
    pause: "暂停",
    replay: "重播",
    play: "播放",
    playback_tooltip: "暂停、继续或重播动画 · P",
    rotate_right: "右转",
    rotate_right_tooltip: "顺时针旋转 · Ctrl/Cmd+R",
    rotate_left: "左转",
    rotate_left_tooltip: "逆时针旋转 · Ctrl/Cmd+L",

    editing: "编辑中",
    editing_unsaved: "编辑中 · 未保存",
    edit_unsupported_format: "可编辑 PNG、JPEG、WebP、BMP 和 GIF。AVIF 和压缩包内的图片只能另存为副本。TIFF 和 ICO 保持只读。",
    edit_frame_prefix: "第 ",
    edit_frame_tooltip: "查看其他帧；编辑会应用到所有帧",
    edit_source_mismatch: "所选文件与当前显示的图片不一致，请重新打开后再编辑。",
    edit_failed_prefix: "无法编辑：",
    edit_empty: "这张图片没有可编辑的像素。",
    edit_too_large: "图片过大，无法编辑：",
    edit_too_many_ops: "编辑历史上限（16 步），请先保存或撤销。",
    crop_empty: "裁剪区域不包含任何像素。",
    edit_discarded: "已丢弃编辑，文件未被修改。",
    crop: "裁剪",
    crop_tooltip: "选择裁剪区域 · C",
    crop_hint: "拖动选择 · 框内拖动移动 · 双击复位 · Enter 应用 · Esc 取消",
    crop_zoom_hint: "放大后可精确到像素。",
    crop_aspect_tooltip: "裁剪比例",
    crop_apply: "应用裁剪",
    crop_apply_tooltip: "应用裁剪 · Enter",
    crop_cancel: "取消裁剪",
    crop_cancel_tooltip: "放弃本次裁剪 · Esc",
    aspect_free: "自由",
    aspect_square: "1:1",
    aspect_four_three: "4:3",
    aspect_three_two: "3:2",
    aspect_sixteen_nine: "16:9",
    aspect_original: "原图",
    flip_h: "水平翻转",
    flip_h_tooltip: "水平镜像 · X",
    flip_v: "垂直翻转",
    flip_v_tooltip: "垂直镜像 · Y",
    undo: "撤销",
    undo_tooltip: "撤销上一步编辑 · Ctrl/Cmd+Z",
    save: "保存",
    save_tooltip: "确认后覆盖原文件 · Ctrl/Cmd+S",
    save_as: "另存为…",
    save_as_tooltip: "写出副本 · Ctrl/Cmd+Shift+S",
    edit_exit: "退出",
    edit_exit_tooltip: "退出编辑；未保存的修改会被丢弃",
    edit_rotate_tooltip: "旋转图片 · Ctrl/Cmd+R / L",
    saving_image: "正在保存图片…",
    save_blocked_closing: "窗口正在关闭，图片未保存。",
    archive_cannot_overwrite: "压缩包内文件不能覆盖，请使用另存为。",
    saved: "已保存。",
    saved_as_prefix: "已另存为 ",
    reopen_folder: " · 重新打开文件夹可见新文件。",
    export_failed_prefix: "保存失败：",
    unknown_save_format_prefix: "无法识别的保存格式：",
    save_confirm_format_prefix: "格式：",
    folder_order: "文件夹排序",
    folder_order_tooltip: "文件夹内图片的顺序；压缩包始终按名称排序",
    order_by_name: "名称",
    order_newest: "最新优先",
    order_oldest: "最旧优先",
    order_largest: "最大优先",
    order_smallest: "最小优先",
    format_cannot_overwrite: "Oxeye 无法写入此格式，请使用另存为。",
    rename: "重命名",
    rename_tooltip: "重命名此文件（F2）",
    rename_bad_name: "该名称不能用作文件名。",
    rename_bad_extension: "请保留图片扩展名，例如 .jpg 或 .png。",
    renamed_to_prefix: "已重命名为 ",
    trash: "移到回收站",
    trash_tooltip: "将此文件移到回收站（Delete）",
    trash_note: "可以从系统回收站恢复。",
    file_in_archive: "压缩包内的文件不能重命名或移除。",
    saved_lossless: " 画质无损。",
    save_confirm_details_kept: "保留照片信息（EXIF、XMP）和色彩配置，并移除内嵌预览图。",
    save_confirm_details_removed: "按设置移除照片信息（EXIF、XMP）。",
    save_confirm_details_lost: "该格式无法保存照片信息（EXIF、XMP），这些信息会丢失。",
    save_confirm_lossless: "直接重排 JPEG 数据，不重新编码，画质完全不变。",
    photo_details: "保存时的照片信息",
    details_kept: "保留",
    details_removed: "移除",
    details_tooltip: "相机参数、日期和位置（EXIF、XMP）",
    save_confirm_irreversible: "覆盖保存后无法在 Oxeye 中撤销。",
    save_confirm_atomic: "先写入临时文件，再原子替换目标。",
    save_confirm_transparency: "该 JPEG 含透明通道，保存后透明信息会丢失。",
    save_confirm_warning_gif: "不保留注释等元数据；帧、时长和循环方式会保留。",
    save_confirm_webp: "WebP 使用无损编码，文件可能变大。",
    save_confirm_gif: "GIF 每帧最多 255 种颜色：超出的帧会减色，半透明会变为全透明或不透明。",
    save_confirm_one_frame: "只保存当前显示的这一帧；要保留动画请选择 .gif。",
    save_confirm_quality: "JPEG 质量",
    save_confirm_replace: "替换",
    save_confirm_replace_tooltip: "替换磁盘上的文件",

    prefetch: "预取",
    loading: "正在加载…",
    queued: "排队",
    no_previews: "没有预览",
    image_viewer: "图片查看器",
    book: "漫画",
    gif: "GIF",
    playing: "播放中",
    paused: "已暂停",
    finished: "已结束",
    page: "页",
    pages: "页",
    pixel_read_only: "像素",
    idle_read_only: "在你保存之前，文件不会被修改。",
    name_separator: " + ",

    error_title: "无法打开此图片或压缩包",
    no_images: "未找到支持的图片。",
    archive_changed: "压缩包已更改，请重新打开后继续。",
    could_not_open: "无法打开",
    showing_last: "正在显示上一张",
    settings_warning: "无法加载设置，已使用默认值。",
    settings_saved: "设置已保存。",
    progress_warning: "无法加载阅读进度，已从头开始。",
    progress_save_failed: "阅读进度未能保存：",
    copied_image: "已复制图片",
    copied_selected_page: "已复制所选页面（跨页过大，无法合并）",
    applying_saving: "已应用 · 正在保存设置…",
    reading_mode_saving: "阅读模式已更改 · 正在保存…",
    previews_showing: "正在显示预览 · 保存中…",
    previews_hiding: "正在隐藏预览 · 保存中…",
    saving_before_close: "关闭前正在保存设置…",
    save_failed: "已应用，但未能保存：",
    close_again: "再次关闭即可不保存退出。",
    open_picker_title: "打开图片或压缩包",
    copy_failed_prefix: "无法复制：",
    dialog_failed_prefix: "无法打开文件对话框：",
    quit: "退出 Oxeye",

    collage: "拼图",
    collage_tooltip: "把多张图片拼成一张 · G",
    collage_layout_tooltip: "使用此布局",
    collage_columns: "列数",
    collage_rows: "本列行数",
    collage_rows_tooltip: "所选格子所在列的格数",
    collage_gap: "间距",
    collage_background_tooltip: "背景颜色",
    collage_shape_tooltip: "切换画面比例",
    collage_size_tooltip: "切换输出尺寸（长边）",
    collage_fill: "填满",
    collage_fit: "完整显示",
    collage_fit_tooltip: "填满格子或完整显示图片 · 空格",
    collage_choose: "选择文件…",
    collage_choose_tooltip: "把文件放入所选格子 · Ctrl/Cmd+O",
    collage_clear: "清空格子",
    collage_clear_tooltip: "移除所选格子中的图片 · Delete",
    collage_rotate_tooltip: "旋转所选格子 · Ctrl/Cmd+R / L",
    collage_save_tooltip: "将拼图写入新文件 · Ctrl/Cmd+S",
    collage_exit_tooltip: "返回看图；退出程序前会保留当前排列 · Esc",
    collage_cell_hint: "点击预览图、拖入文件或双击格子",
    collage_hint: "拖动移动 · 滚轮缩放 · 双击复位 · 方向键选择",
    collage_empty: "请先添加至少一张图片。",
    collage_target_is_source: "该文件正用于拼图，请换一个文件名。",
    collage_add_failed_prefix: "无法添加图片：",
    collage_keep: "保存排列…",
    collage_keep_tooltip: "写入 .oxeye-collage 文件，以后可用 Oxeye 重新打开；其中只记录图片路径，不包含图片",
    collage_open_failed_prefix: "无法打开拼图：",
    frames_tooltip: "整理 GIF 的帧，或用图片制作 GIF · A",
    frames_play_tooltip: "播放所选帧，未多选时播放全部 · 空格",
    frames_delete: "删除",
    frames_delete_tooltip: "删除所选帧 · Delete",
    frames_earlier: "前移",
    frames_later: "后移",
    frames_move_tooltip: "移动所选帧 · Ctrl/Cmd+左 / 右",
    frames_all: "全选",
    frames_all_tooltip: "选择所有帧 · Ctrl/Cmd+A",
    frames_delay: "时长",
    frames_delay_tooltip: "所选帧的停留时间 · - / +",
    frames_add: "添加文件…",
    frames_add_tooltip: "在所选帧之后添加图片或 GIF · Ctrl/Cmd+O",
    frames_rest: "添加后续图片",
    frames_rest_tooltip: "添加此文件夹中后面的所有图片",
    frames_size_tooltip: "更改 GIF 的尺寸",
    frames_forever: "无限循环",
    frames_once: "播放一次",
    frames_loop_tooltip: "更改 GIF 的播放次数",
    frames_save_tooltip: "写入新的 GIF · Ctrl/Cmd+S",
    frames_exit_tooltip: "返回看图 · Esc",
    frames_hint: "点击下方预览图即可添加 · Shift+点击或 Shift+方向键可多选",
    frames_empty: "请至少添加一张图片。",
    frames_only_gif: "帧只能保存为 .gif。",
    frames_target_is_source: "该文件正用于此处，请换一个文件名。",
    frames_too_many: "帧太多，内存放不下；其余图片未添加。",
};

pub static JA: Catalog = Catalog {
    ui_language: Language::Japanese,

    open: "開く",
    open_tooltip: "画像またはアーカイブを開く・Ctrl/Cmd+O",
    fullscreen: "全画面",
    fullscreen_tooltip: "全画面を切り替え・F11",
    settings: "設定",
    settings_tooltip: "設定・Ctrl/Cmd+,",
    previews_show: "プレビューを表示",
    previews_hide: "プレビューを隠す",
    previews_tooltip: "下部のプレビュー欄を表示または非表示・自動保存",

    open_image: "画像またはアーカイブを開く",
    drop_hint: "ここにファイルをドロップするか、上の「開く」を選んでください。",
    formats: "PNG · JPEG · WebP · AVIF · GIF · BMP · ICO · TIFF · CBZ · ZIP",
    opening_image: "画像を開いています…",
    reading_file: "ファイルを読み込み中",
    rotating: "回転しています…",

    settings_title: "設定",
    settings_desc: "表示方法とプレビュー。変更はまとめて適用されます。",
    before: "前",
    after: "後",
    memory: "先読みメモリ（MiB）",
    preview_strip: "プレビュー欄",
    shown: "表示",
    hidden: "非表示",
    preview_tooltip: "下部のプレビュー欄を切り替え",
    reading_mode: "表示モード",
    single_image: "単一画像",
    book_rtl: "ブック・右から左",
    reading_tooltip: "単一画像と右開きの見開きを切り替え",
    wide_pages: "横長のページ",
    auto_wide_auto: "自動",
    auto_wide_off: "オフ",
    auto_wide_tooltip: "ブックモードで横長のページを自動で単独表示",
    wide_auto: "横長：自動",
    wide_single: "横長：単独",
    wide_spread: "横長：見開き",
    wide_tooltip: "横長ページの表示を切り替え・W",
    book_next_spread: "ブック：次の見開き",
    right_arrow: "右矢印",
    left_arrow: "左矢印",
    arrow_tooltip: "次の見開きに進む矢印を選択",
    language: "言語",
    automatic: "自動（システム）",
    settings_help: "Tab で移動・矢印キーで調整・Esc でキャンセル",
    restore_defaults: "既定値に戻す",
    restore_tooltip: "下書き内のすべての設定をリセット",
    apply: "適用",
    apply_tooltip: "保存して適用",
    cancel: "キャンセル",
    cancel_tooltip: "変更を破棄",
    dismiss: "閉じる",
    dismiss_tooltip: "このメッセージを隠す",
    increase: "増やす",
    decrease: "減らす",

    prev: "前へ",
    prev_tooltip: "前の画像・Page Up",
    next: "次へ",
    next_tooltip: "次の画像・Page Down",
    zoom_out_tooltip: "縮小・-",
    zoom_in_tooltip: "拡大・+",
    fit: "合わせる",
    fit_tooltip: "ウィンドウに合わせる・1 / 9",
    actual: "1:1",
    actual_tooltip: "実際のサイズ・0・画像1ピクセルを表示1ピクセルで表示",
    pause: "一時停止",
    replay: "再生し直す",
    play: "再生",
    playback_tooltip: "アニメーションを一時停止、再開、または再生し直す・P",
    rotate_right: "右回転",
    rotate_right_tooltip: "時計回りに回転・Ctrl/Cmd+R",
    rotate_left: "左回転",
    rotate_left_tooltip: "反時計回りに回転・Ctrl/Cmd+L",

    editing: "編集中",
    editing_unsaved: "編集中・未保存",
    edit_unsupported_format: "編集できるのは PNG、JPEG、WebP、BMP、GIF です。AVIF と書庫内の画像は別名保存のみ可能です。TIFF と ICO は読み取り専用です。",
    edit_frame_prefix: "フレーム ",
    edit_frame_tooltip: "別のフレームを表示します。編集は全フレームに適用されます",
    edit_source_mismatch: "選択中のファイルと表示中の画像が一致しません。開き直してから編集してください。",
    edit_failed_prefix: "編集できません：",
    edit_empty: "編集できるピクセルがありません。",
    edit_too_large: "画像が大きすぎて編集できません：",
    edit_too_many_ops: "編集履歴が上限（16 手）です。保存か取り消しをしてください。",
    crop_empty: "切り抜き範囲にピクセルがありません。",
    edit_discarded: "編集を破棄しました。ファイルは変更されていません。",
    crop: "切り抜き",
    crop_tooltip: "切り抜き範囲を選択・C",
    crop_hint: "ドラッグで選択・内側をドラッグで移動・ダブルクリックで初期化・Enter で適用・Esc で取消",
    crop_zoom_hint: "拡大するとピクセル単位で切り抜けます。",
    crop_aspect_tooltip: "切り抜きの縦横比",
    crop_apply: "切り抜きを適用",
    crop_apply_tooltip: "切り抜きを適用・Enter",
    crop_cancel: "切り抜きを取消",
    crop_cancel_tooltip: "この切り抜きを破棄・Esc",
    aspect_free: "自由",
    aspect_square: "1:1",
    aspect_four_three: "4:3",
    aspect_three_two: "3:2",
    aspect_sixteen_nine: "16:9",
    aspect_original: "元画像",
    flip_h: "左右反転",
    flip_h_tooltip: "左右に鏡像・X",
    flip_v: "上下反転",
    flip_v_tooltip: "上下に鏡像・Y",
    undo: "取り消す",
    undo_tooltip: "直前の編集を取り消す・Ctrl/Cmd+Z",
    save: "保存",
    save_tooltip: "確認のうえ元ファイルを上書き・Ctrl/Cmd+S",
    save_as: "名前を付けて保存…",
    save_as_tooltip: "コピーを書き出す・Ctrl/Cmd+Shift+S",
    edit_exit: "終了",
    edit_exit_tooltip: "編集を終了し、変更を破棄",
    edit_rotate_tooltip: "画像を回転・Ctrl/Cmd+R / L",
    saving_image: "画像を保存中…",
    save_blocked_closing: "ウィンドウを閉じているため、画像は保存されませんでした。",
    archive_cannot_overwrite: "書庫内のファイルは上書きできません。名前を付けて保存してください。",
    saved: "保存しました。",
    saved_as_prefix: "別名で保存しました：",
    reopen_folder: "・フォルダーを開き直すと新しいファイルが表示されます。",
    export_failed_prefix: "保存に失敗しました：",
    unknown_save_format_prefix: "保存形式を判別できません：",
    save_confirm_format_prefix: "形式：",
    folder_order: "フォルダーの並び順",
    folder_order_tooltip: "フォルダー内の画像の順序。書庫は常に名前順です",
    order_by_name: "名前",
    order_newest: "新しい順",
    order_oldest: "古い順",
    order_largest: "大きい順",
    order_smallest: "小さい順",
    format_cannot_overwrite: "この形式には書き込めません。名前を付けて保存してください。",
    rename: "名前を変更",
    rename_tooltip: "このファイルの名前を変更（F2）",
    rename_bad_name: "この名前はファイル名に使えません。",
    rename_bad_extension: ".jpg や .png など画像の拡張子を残してください。",
    renamed_to_prefix: "新しい名前：",
    trash: "ごみ箱へ",
    trash_tooltip: "このファイルをごみ箱に移動（Delete）",
    trash_note: "システムのごみ箱から元に戻せます。",
    file_in_archive: "書庫内のファイルは名前の変更や削除ができません。",
    saved_lossless: " 画質の劣化はありません。",
    save_confirm_details_kept: "撮影情報（EXIF、XMP）とカラープロファイルを保持し、埋め込みプレビューは削除します。",
    save_confirm_details_removed: "設定に従って撮影情報（EXIF、XMP）を削除します。",
    save_confirm_details_lost: "この形式には撮影情報（EXIF、XMP）を保存できないため、失われます。",
    save_confirm_lossless: "JPEG を再エンコードせずに並べ替えるため、画質はまったく変わりません。",
    photo_details: "保存時の撮影情報",
    details_kept: "保持",
    details_removed: "削除",
    details_tooltip: "カメラ情報、日時、位置（EXIF、XMP）",
    save_confirm_irreversible: "上書き保存は Oxeye 内では取り消せません。",
    save_confirm_atomic: "一時ファイルに書き出してから、対象と置き換えます。",
    save_confirm_transparency: "この JPEG には透明度があり、保存すると失われます。",
    save_confirm_warning_gif: "コメントなどのメタデータは保持されません。フレーム、表示時間、ループは保持されます。",
    save_confirm_webp: "WebP は可逆圧縮で書き出すため、ファイルが大きくなる場合があります。",
    save_confirm_gif: "GIF は 1 フレームにつき最大 255 色です。超えるフレームは減色され、半透明は透明か不透明になります。",
    save_confirm_one_frame: "表示中のフレームだけを保存します。アニメーションを残すには .gif を選んでください。",
    save_confirm_quality: "JPEG 品質",
    save_confirm_replace: "置き換える",
    save_confirm_replace_tooltip: "ディスク上のファイルを置き換える",

    prefetch: "先読み",
    loading: "読み込み中…",
    queued: "待機",
    no_previews: "プレビューなし",
    image_viewer: "画像ビューア",
    book: "ブック",
    gif: "GIF",
    playing: "再生中",
    paused: "一時停止中",
    finished: "終了",
    page: "ページ",
    pages: "ページ",
    pixel_read_only: "px",
    idle_read_only: "保存するまでファイルは変更されません。",
    name_separator: " + ",

    error_title: "この画像またはアーカイブを開けませんでした",
    no_images: "対応する画像が見つかりません。",
    archive_changed: "アーカイブが変更されました。開き直してください。",
    could_not_open: "を開けません",
    showing_last: "前の画像を表示中",
    settings_warning: "設定を読み込めないため、既定値を使用します。",
    settings_saved: "設定を保存しました。",
    progress_warning: "読書の進捗を読み込めないため、最初から表示します。",
    progress_save_failed: "読書の進捗を保存できませんでした：",
    copied_image: "画像をコピーしました",
    copied_selected_page: "選択したページをコピーしました（見開きが大きすぎるため結合できません）",
    applying_saving: "適用しました・設定を保存中…",
    reading_mode_saving: "表示モードを変更しました・保存中…",
    previews_showing: "プレビューを表示・保存中…",
    previews_hiding: "プレビューを非表示・保存中…",
    saving_before_close: "終了前に設定を保存しています…",
    save_failed: "適用しましたが保存できませんでした：",
    close_again: "もう一度閉じると保存せず終了します。",
    open_picker_title: "画像またはアーカイブを開く",
    copy_failed_prefix: "コピーできませんでした：",
    dialog_failed_prefix: "ファイルダイアログを開けませんでした：",
    quit: "Oxeye を終了",

    collage: "コラージュ",
    collage_tooltip: "複数の画像を1枚に並べます · G",
    collage_layout_tooltip: "このレイアウトを使います",
    collage_columns: "列数",
    collage_rows: "この列の行数",
    collage_rows_tooltip: "選択中のセルがある列のセル数",
    collage_gap: "間隔",
    collage_background_tooltip: "背景色",
    collage_shape_tooltip: "画像の縦横比を切り替えます",
    collage_size_tooltip: "出力サイズ（長辺）を切り替えます",
    collage_fill: "全体を埋める",
    collage_fit: "全体を表示",
    collage_fit_tooltip: "セルを埋めるか画像全体を表示します · Space",
    collage_choose: "ファイルを選択…",
    collage_choose_tooltip: "選択中のセルにファイルを入れます · Ctrl/Cmd+O",
    collage_clear: "セルを空にする",
    collage_clear_tooltip: "選択中のセルから画像を外します · Delete",
    collage_rotate_tooltip: "選択中のセルを回転します · Ctrl/Cmd+R / L",
    collage_save_tooltip: "コラージュを新しいファイルに保存します · Ctrl/Cmd+S",
    collage_exit_tooltip: "表示に戻ります。配置は終了するまで残ります · Esc",
    collage_cell_hint: "プレビューをクリック、ファイルをドロップ、またはセルをダブルクリック",
    collage_hint: "ドラッグで移動 · スクロールで拡大 · ダブルクリックで戻す · 矢印キーで選択",
    collage_empty: "先に画像を1枚以上追加してください。",
    collage_target_is_source: "そのファイルはコラージュで使われています。別の名前を選んでください。",
    collage_add_failed_prefix: "画像を追加できませんでした：",
    collage_keep: "配置を保存…",
    collage_keep_tooltip: "Oxeye で開き直せる .oxeye-collage ファイルを書き込みます。画像の場所だけを記録し、画像自体は含みません",
    collage_open_failed_prefix: "コラージュを開けませんでした：",
    frames_tooltip: "GIF のフレームを整理、または画像から GIF を作成 · A",
    frames_play_tooltip: "選択範囲を再生。1 枚だけ選択中は全体 · Space",
    frames_delete: "削除",
    frames_delete_tooltip: "選択したフレームを削除 · Delete",
    frames_earlier: "前へ",
    frames_later: "後へ",
    frames_move_tooltip: "選択したフレームを移動 · Ctrl/Cmd+左 / 右",
    frames_all: "すべて選択",
    frames_all_tooltip: "すべてのフレームを選択 · Ctrl/Cmd+A",
    frames_delay: "表示時間",
    frames_delay_tooltip: "選択したフレームの表示時間 · - / +",
    frames_add: "ファイルを追加…",
    frames_add_tooltip: "選択範囲の後に画像や GIF を追加 · Ctrl/Cmd+O",
    frames_rest: "以降を追加",
    frames_rest_tooltip: "このフォルダーの以降の画像をすべて追加",
    frames_size_tooltip: "GIF の大きさを変更",
    frames_forever: "無限に繰り返す",
    frames_once: "1 回だけ再生",
    frames_loop_tooltip: "GIF の再生回数を変更",
    frames_save_tooltip: "新しい GIF に保存 · Ctrl/Cmd+S",
    frames_exit_tooltip: "表示に戻る · Esc",
    frames_hint: "下のプレビューをクリックして追加 · Shift+クリックまたは Shift+矢印キーで複数選択",
    frames_empty: "画像を1枚以上追加してください。",
    frames_only_gif: "フレームは .gif でのみ保存できます。",
    frames_target_is_source: "そのファイルはここで使われています。別の名前を選んでください。",
    frames_too_many: "フレームが多すぎてメモリに収まりません。残りは追加していません。",
};

/// `Automatic` is resolved before this is called; mapping it to English keeps
/// the catalog total even if a caller forgets.
pub fn catalog(language: Language) -> &'static Catalog {
    match language {
        Language::English | Language::Automatic => &EN,
        Language::SimplifiedChinese => &ZH,
        Language::Japanese => &JA,
    }
}

impl Catalog {
    pub fn wide_label(&self, mode: PageOverride) -> &'static str {
        match mode {
            PageOverride::Auto => self.wide_auto,
            PageOverride::Single => self.wide_single,
            PageOverride::Spread => self.wide_spread,
        }
    }

    pub fn dimensions(&self, width: u32, height: u32) -> String {
        format!("{width} × {height} {}", self.pixel_read_only)
    }

    pub fn edit_oversize(&self, width: u32, height: u32) -> String {
        format!("{}{width} × {height}", self.edit_too_large)
    }

    pub fn edit_failed(&self, error: &str) -> String {
        format!("{}{error}", self.edit_failed_prefix)
    }

    pub fn could_not_add(&self, error: &str) -> String {
        format!("{}{error}", self.collage_add_failed_prefix)
    }

    pub fn edit_frame(&self, frame: usize, count: usize) -> String {
        let suffix = match self.ui_language {
            Language::SimplifiedChinese => " 帧",
            _ => "",
        };
        format!("{}{frame} / {count}{suffix}", self.edit_frame_prefix)
    }

    pub fn save_confirm_format(&self, format: &str) -> String {
        format!("{}{format}", self.save_confirm_format_prefix)
    }

    /// First line of the confirmation: the name that will be written or replaced.
    pub fn save_confirm_heading(&self, name: &str, overwrite: bool) -> String {
        match (self.ui_language, overwrite) {
            (Language::SimplifiedChinese, true) => format!("将覆盖 {name}"),
            (Language::SimplifiedChinese, false) => format!("另存为 {name}"),
            (Language::Japanese, true) => format!("{name} を置き換えます"),
            (Language::Japanese, false) => format!("{name} として保存します"),
            (_, true) => format!("Replace {name}"),
            (_, false) => format!("Save a copy as {name}"),
        }
    }

    pub fn order_name(&self, order: FolderOrder) -> &'static str {
        match order {
            FolderOrder::Name => self.order_by_name,
            FolderOrder::Newest => self.order_newest,
            FolderOrder::Oldest => self.order_oldest,
            FolderOrder::Largest => self.order_largest,
            FolderOrder::Smallest => self.order_smallest,
        }
    }

    pub fn rename_title(&self, name: &str) -> String {
        match self.ui_language {
            Language::SimplifiedChinese => format!("重命名 {name}"),
            Language::Japanese => format!("{name} の名前を変更"),
            _ => format!("Rename {name}"),
        }
    }

    pub fn rename_exists(&self, name: &str) -> String {
        match self.ui_language {
            Language::SimplifiedChinese => format!("{name} 已存在。"),
            Language::Japanese => format!("{name} はすでにあります。"),
            _ => format!("{name} already exists."),
        }
    }

    pub fn collage_open_failed(&self, detail: &str) -> String {
        format!("{}{detail}", self.collage_open_failed_prefix)
    }

    pub fn renamed_to(&self, path: &str) -> String {
        format!("{}{path}", self.renamed_to_prefix)
    }

    pub fn trash_title(&self, name: &str) -> String {
        match self.ui_language {
            Language::SimplifiedChinese => format!("将 {name} 移到回收站？"),
            Language::Japanese => format!("{name} をごみ箱に移動しますか？"),
            _ => format!("Move {name} to the trash?"),
        }
    }

    pub fn moved_to_trash(&self, name: &str) -> String {
        match self.ui_language {
            Language::SimplifiedChinese => format!("已将 {name} 移到回收站。"),
            Language::Japanese => format!("{name} をごみ箱に移動しました。"),
            _ => format!("Moved {name} to the trash."),
        }
    }

    pub fn file_failed(&self, name: &str, trash: bool, detail: &str) -> String {
        match (self.ui_language, trash) {
            (Language::SimplifiedChinese, true) => format!("无法将 {name} 移到回收站：{detail}"),
            (Language::SimplifiedChinese, false) => format!("无法重命名 {name}：{detail}"),
            (Language::Japanese, true) => format!("{name} をごみ箱に移動できません：{detail}"),
            (Language::Japanese, false) => format!("{name} の名前を変更できません：{detail}"),
            (_, true) => format!("Cannot move {name} to the trash: {detail}"),
            (_, false) => format!("Cannot rename {name}: {detail}"),
        }
    }

    pub fn saved_as(&self, path: &str) -> String {
        format!("{}{path}", self.saved_as_prefix)
    }

    pub fn export_failed(&self, error: &str) -> String {
        format!("{}{error}", self.export_failed_prefix)
    }

    pub fn unknown_save_format(&self, name: &str) -> String {
        format!("{}{name}", self.unknown_save_format_prefix)
    }

    pub fn book_pages(&self, pages: usize) -> String {
        match self.ui_language {
            Language::Japanese => format!(" · {}・{}ページ", self.book, pages),
            Language::SimplifiedChinese => format!(" · {} · {} 页", self.book, pages),
            _ => format!(
                " · {} · {} {}",
                self.book,
                pages,
                if pages == 1 { self.page } else { self.pages }
            ),
        }
    }

    pub fn book_gif(&self, counters: &str, state: &str) -> String {
        match self.ui_language {
            Language::Japanese => format!(" · {} {}・{}", self.gif, counters, state),
            _ => format!(" · {} {} · {}", self.gif, counters, state),
        }
    }

    pub fn single_gif(&self, frame: usize, total: usize, state: &str) -> String {
        match self.ui_language {
            Language::Japanese => format!(" · {} {frame}/{total}・{state}", self.gif),
            _ => format!(" · {} {frame}/{total} · {state}", self.gif),
        }
    }

    pub fn prefetch_stats(
        &self,
        entries: usize,
        mebibytes: f64,
        loading: bool,
        queued: usize,
    ) -> String {
        match self.ui_language {
            Language::SimplifiedChinese => format!(
                "{}：{entries} · {mebibytes:.1} MiB{}{}",
                self.prefetch,
                if loading {
                    format!(" · {}", self.loading)
                } else {
                    String::new()
                },
                if queued > 0 {
                    format!(" · {} {queued}", self.queued)
                } else {
                    String::new()
                }
            ),
            Language::Japanese => format!(
                "{}: {entries}・{mebibytes:.1} MiB{}{}",
                self.prefetch,
                if loading {
                    format!("・{}", self.loading)
                } else {
                    String::new()
                },
                if queued > 0 {
                    format!("・{queued} {}", self.queued)
                } else {
                    String::new()
                }
            ),
            _ => format!(
                "{}: {entries} · {mebibytes:.1} MiB{}{}",
                self.prefetch,
                if loading {
                    format!(" · {}", self.loading)
                } else {
                    String::new()
                },
                if queued > 0 {
                    format!(" · {queued} {}", self.queued)
                } else {
                    String::new()
                }
            ),
        }
    }

    pub fn could_not_open(&self, name: &str, showing_last: bool) -> String {
        match self.ui_language {
            Language::Japanese => {
                let mut text = format!("{name}{}", self.could_not_open);
                if showing_last {
                    text.push('・');
                    text.push_str(self.showing_last);
                }
                text
            }
            Language::SimplifiedChinese => {
                let mut text = format!("{}{name}", self.could_not_open);
                if showing_last {
                    text.push_str(" · ");
                    text.push_str(self.showing_last);
                }
                text
            }
            _ => {
                let mut text = format!("{} {name}", self.could_not_open);
                if showing_last {
                    text.push_str(" · ");
                    text.push_str(self.showing_last);
                }
                text
            }
        }
    }

    pub fn opening_file(&self, name: &str) -> String {
        match self.ui_language {
            Language::Japanese => format!("{name} を開いています…"),
            Language::SimplifiedChinese => format!("正在打开 {name}…"),
            _ => format!("Opening {name}…"),
        }
    }

    pub fn settings_warning(&self, detail: &str) -> String {
        format!("{}\n{detail}", self.settings_warning)
    }

    pub fn progress_warning(&self, detail: &str) -> String {
        format!("{}\n{detail}", self.progress_warning)
    }

    pub fn progress_save_failed(&self, detail: &str) -> String {
        if self.ui_language == Language::English {
            format!("{} {detail}", self.progress_save_failed)
        } else {
            format!("{}{detail}", self.progress_save_failed)
        }
    }

    pub fn open_failed(&self, name: &str, detail: &str) -> String {
        format!("{}\n{detail}", self.could_not_open(name, false))
    }

    pub fn save_failed(&self, detail: &str, closing: bool) -> String {
        let mut text = if self.ui_language == Language::English {
            format!("{} {detail}", self.save_failed)
        } else {
            format!("{}{detail}", self.save_failed)
        };
        if closing {
            text.push('\n');
            text.push_str(self.close_again);
        }
        text
    }

    pub fn image_names(&self, names: &[String]) -> String {
        names.join(self.name_separator)
    }

    pub fn change_step(&self, step: u64, increase: bool) -> String {
        match self.ui_language {
            Language::Japanese => format!(
                "{step} {}",
                if increase {
                    self.increase
                } else {
                    self.decrease
                }
            ),
            Language::SimplifiedChinese => format!(
                "{} {step}",
                if increase {
                    self.increase
                } else {
                    self.decrease
                }
            ),
            _ => format!(
                "{} {step}",
                if increase {
                    self.increase
                } else {
                    self.decrease
                }
            ),
        }
    }

    pub fn language_name(&self, language: Language) -> &'static str {
        match language {
            Language::Automatic => self.automatic,
            Language::English => "English",
            Language::SimplifiedChinese => "简体中文",
            Language::Japanese => "日本語",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(catalog: &Catalog) -> Vec<(&'static str, &'static str)> {
        vec![
            ("open", catalog.open),
            ("open_tooltip", catalog.open_tooltip),
            ("fullscreen", catalog.fullscreen),
            ("fullscreen_tooltip", catalog.fullscreen_tooltip),
            ("settings", catalog.settings),
            ("settings_tooltip", catalog.settings_tooltip),
            ("previews_show", catalog.previews_show),
            ("previews_hide", catalog.previews_hide),
            ("previews_tooltip", catalog.previews_tooltip),
            ("open_image", catalog.open_image),
            ("drop_hint", catalog.drop_hint),
            ("formats", catalog.formats),
            ("opening_image", catalog.opening_image),
            ("reading_file", catalog.reading_file),
            ("rotating", catalog.rotating),
            ("settings_title", catalog.settings_title),
            ("settings_desc", catalog.settings_desc),
            ("before", catalog.before),
            ("after", catalog.after),
            ("memory", catalog.memory),
            ("preview_strip", catalog.preview_strip),
            ("shown", catalog.shown),
            ("hidden", catalog.hidden),
            ("preview_tooltip", catalog.preview_tooltip),
            ("reading_mode", catalog.reading_mode),
            ("single_image", catalog.single_image),
            ("book_rtl", catalog.book_rtl),
            ("reading_tooltip", catalog.reading_tooltip),
            ("wide_pages", catalog.wide_pages),
            ("auto_wide_auto", catalog.auto_wide_auto),
            ("auto_wide_off", catalog.auto_wide_off),
            ("auto_wide_tooltip", catalog.auto_wide_tooltip),
            ("wide_auto", catalog.wide_auto),
            ("wide_single", catalog.wide_single),
            ("wide_spread", catalog.wide_spread),
            ("wide_tooltip", catalog.wide_tooltip),
            ("book_next_spread", catalog.book_next_spread),
            ("right_arrow", catalog.right_arrow),
            ("left_arrow", catalog.left_arrow),
            ("arrow_tooltip", catalog.arrow_tooltip),
            ("language", catalog.language),
            ("automatic", catalog.automatic),
            ("settings_help", catalog.settings_help),
            ("restore_defaults", catalog.restore_defaults),
            ("restore_tooltip", catalog.restore_tooltip),
            ("apply", catalog.apply),
            ("apply_tooltip", catalog.apply_tooltip),
            ("cancel", catalog.cancel),
            ("cancel_tooltip", catalog.cancel_tooltip),
            ("dismiss", catalog.dismiss),
            ("dismiss_tooltip", catalog.dismiss_tooltip),
            ("increase", catalog.increase),
            ("decrease", catalog.decrease),
            ("prev", catalog.prev),
            ("prev_tooltip", catalog.prev_tooltip),
            ("next", catalog.next),
            ("next_tooltip", catalog.next_tooltip),
            ("zoom_out_tooltip", catalog.zoom_out_tooltip),
            ("zoom_in_tooltip", catalog.zoom_in_tooltip),
            ("fit", catalog.fit),
            ("fit_tooltip", catalog.fit_tooltip),
            ("actual", catalog.actual),
            ("actual_tooltip", catalog.actual_tooltip),
            ("pause", catalog.pause),
            ("replay", catalog.replay),
            ("play", catalog.play),
            ("playback_tooltip", catalog.playback_tooltip),
            ("rotate_right", catalog.rotate_right),
            ("rotate_right_tooltip", catalog.rotate_right_tooltip),
            ("rotate_left", catalog.rotate_left),
            ("rotate_left_tooltip", catalog.rotate_left_tooltip),
            ("editing", catalog.editing),
            ("editing_unsaved", catalog.editing_unsaved),
            ("edit_unsupported_format", catalog.edit_unsupported_format),
            ("edit_frame_prefix", catalog.edit_frame_prefix),
            ("edit_frame_tooltip", catalog.edit_frame_tooltip),
            ("save_confirm_warning_gif", catalog.save_confirm_warning_gif),
            ("save_confirm_gif", catalog.save_confirm_gif),
            ("save_confirm_one_frame", catalog.save_confirm_one_frame),
            ("copy_failed_prefix", catalog.copy_failed_prefix),
            ("dialog_failed_prefix", catalog.dialog_failed_prefix),
            ("quit", catalog.quit),
            ("collage", catalog.collage),
            ("collage_tooltip", catalog.collage_tooltip),
            ("collage_layout_tooltip", catalog.collage_layout_tooltip),
            ("collage_columns", catalog.collage_columns),
            ("collage_rows", catalog.collage_rows),
            ("collage_rows_tooltip", catalog.collage_rows_tooltip),
            ("collage_gap", catalog.collage_gap),
            (
                "collage_background_tooltip",
                catalog.collage_background_tooltip,
            ),
            ("collage_shape_tooltip", catalog.collage_shape_tooltip),
            ("collage_size_tooltip", catalog.collage_size_tooltip),
            ("collage_fill", catalog.collage_fill),
            ("collage_fit", catalog.collage_fit),
            ("collage_fit_tooltip", catalog.collage_fit_tooltip),
            ("collage_choose", catalog.collage_choose),
            ("collage_choose_tooltip", catalog.collage_choose_tooltip),
            ("collage_clear", catalog.collage_clear),
            ("collage_clear_tooltip", catalog.collage_clear_tooltip),
            ("collage_rotate_tooltip", catalog.collage_rotate_tooltip),
            ("collage_save_tooltip", catalog.collage_save_tooltip),
            ("collage_exit_tooltip", catalog.collage_exit_tooltip),
            ("collage_cell_hint", catalog.collage_cell_hint),
            ("collage_hint", catalog.collage_hint),
            ("collage_empty", catalog.collage_empty),
            ("collage_target_is_source", catalog.collage_target_is_source),
            (
                "collage_add_failed_prefix",
                catalog.collage_add_failed_prefix,
            ),
            ("collage_keep", catalog.collage_keep),
            ("collage_keep_tooltip", catalog.collage_keep_tooltip),
            (
                "collage_open_failed_prefix",
                catalog.collage_open_failed_prefix,
            ),
            ("frames_tooltip", catalog.frames_tooltip),
            ("frames_play_tooltip", catalog.frames_play_tooltip),
            ("frames_delete", catalog.frames_delete),
            ("frames_delete_tooltip", catalog.frames_delete_tooltip),
            ("frames_earlier", catalog.frames_earlier),
            ("frames_later", catalog.frames_later),
            ("frames_move_tooltip", catalog.frames_move_tooltip),
            ("frames_all", catalog.frames_all),
            ("frames_all_tooltip", catalog.frames_all_tooltip),
            ("frames_delay", catalog.frames_delay),
            ("frames_delay_tooltip", catalog.frames_delay_tooltip),
            ("frames_add", catalog.frames_add),
            ("frames_add_tooltip", catalog.frames_add_tooltip),
            ("frames_rest", catalog.frames_rest),
            ("frames_rest_tooltip", catalog.frames_rest_tooltip),
            ("frames_size_tooltip", catalog.frames_size_tooltip),
            ("frames_forever", catalog.frames_forever),
            ("frames_once", catalog.frames_once),
            ("frames_loop_tooltip", catalog.frames_loop_tooltip),
            ("frames_save_tooltip", catalog.frames_save_tooltip),
            ("frames_exit_tooltip", catalog.frames_exit_tooltip),
            ("frames_hint", catalog.frames_hint),
            ("frames_empty", catalog.frames_empty),
            ("frames_only_gif", catalog.frames_only_gif),
            ("frames_target_is_source", catalog.frames_target_is_source),
            ("frames_too_many", catalog.frames_too_many),
            ("edit_source_mismatch", catalog.edit_source_mismatch),
            ("edit_failed_prefix", catalog.edit_failed_prefix),
            ("edit_empty", catalog.edit_empty),
            ("edit_too_large", catalog.edit_too_large),
            ("edit_too_many_ops", catalog.edit_too_many_ops),
            ("crop_empty", catalog.crop_empty),
            ("edit_discarded", catalog.edit_discarded),
            ("crop", catalog.crop),
            ("crop_tooltip", catalog.crop_tooltip),
            ("crop_hint", catalog.crop_hint),
            ("crop_zoom_hint", catalog.crop_zoom_hint),
            ("crop_aspect_tooltip", catalog.crop_aspect_tooltip),
            ("crop_apply", catalog.crop_apply),
            ("crop_apply_tooltip", catalog.crop_apply_tooltip),
            ("crop_cancel", catalog.crop_cancel),
            ("crop_cancel_tooltip", catalog.crop_cancel_tooltip),
            ("aspect_free", catalog.aspect_free),
            ("aspect_square", catalog.aspect_square),
            ("aspect_four_three", catalog.aspect_four_three),
            ("aspect_three_two", catalog.aspect_three_two),
            ("aspect_sixteen_nine", catalog.aspect_sixteen_nine),
            ("aspect_original", catalog.aspect_original),
            ("flip_h", catalog.flip_h),
            ("flip_h_tooltip", catalog.flip_h_tooltip),
            ("flip_v", catalog.flip_v),
            ("flip_v_tooltip", catalog.flip_v_tooltip),
            ("undo", catalog.undo),
            ("undo_tooltip", catalog.undo_tooltip),
            ("save", catalog.save),
            ("save_tooltip", catalog.save_tooltip),
            ("save_as", catalog.save_as),
            ("save_as_tooltip", catalog.save_as_tooltip),
            ("edit_exit", catalog.edit_exit),
            ("edit_exit_tooltip", catalog.edit_exit_tooltip),
            ("edit_rotate_tooltip", catalog.edit_rotate_tooltip),
            ("saving_image", catalog.saving_image),
            ("save_blocked_closing", catalog.save_blocked_closing),
            ("archive_cannot_overwrite", catalog.archive_cannot_overwrite),
            ("saved", catalog.saved),
            ("saved_as_prefix", catalog.saved_as_prefix),
            ("reopen_folder", catalog.reopen_folder),
            ("export_failed_prefix", catalog.export_failed_prefix),
            (
                "unknown_save_format_prefix",
                catalog.unknown_save_format_prefix,
            ),
            (
                "save_confirm_format_prefix",
                catalog.save_confirm_format_prefix,
            ),
            ("folder_order", catalog.folder_order),
            ("folder_order_tooltip", catalog.folder_order_tooltip),
            ("order_by_name", catalog.order_by_name),
            ("order_newest", catalog.order_newest),
            ("order_oldest", catalog.order_oldest),
            ("order_largest", catalog.order_largest),
            ("order_smallest", catalog.order_smallest),
            ("format_cannot_overwrite", catalog.format_cannot_overwrite),
            ("rename", catalog.rename),
            ("rename_tooltip", catalog.rename_tooltip),
            ("rename_bad_name", catalog.rename_bad_name),
            ("rename_bad_extension", catalog.rename_bad_extension),
            ("renamed_to_prefix", catalog.renamed_to_prefix),
            ("trash", catalog.trash),
            ("trash_tooltip", catalog.trash_tooltip),
            ("trash_note", catalog.trash_note),
            ("file_in_archive", catalog.file_in_archive),
            ("saved_lossless", catalog.saved_lossless),
            (
                "save_confirm_details_kept",
                catalog.save_confirm_details_kept,
            ),
            (
                "save_confirm_details_removed",
                catalog.save_confirm_details_removed,
            ),
            (
                "save_confirm_details_lost",
                catalog.save_confirm_details_lost,
            ),
            ("save_confirm_lossless", catalog.save_confirm_lossless),
            ("photo_details", catalog.photo_details),
            ("details_kept", catalog.details_kept),
            ("details_removed", catalog.details_removed),
            ("details_tooltip", catalog.details_tooltip),
            (
                "save_confirm_irreversible",
                catalog.save_confirm_irreversible,
            ),
            ("save_confirm_atomic", catalog.save_confirm_atomic),
            (
                "save_confirm_transparency",
                catalog.save_confirm_transparency,
            ),
            ("save_confirm_webp", catalog.save_confirm_webp),
            ("save_confirm_quality", catalog.save_confirm_quality),
            ("save_confirm_replace", catalog.save_confirm_replace),
            (
                "save_confirm_replace_tooltip",
                catalog.save_confirm_replace_tooltip,
            ),
            ("prefetch", catalog.prefetch),
            ("loading", catalog.loading),
            ("queued", catalog.queued),
            ("no_previews", catalog.no_previews),
            ("image_viewer", catalog.image_viewer),
            ("book", catalog.book),
            ("gif", catalog.gif),
            ("playing", catalog.playing),
            ("paused", catalog.paused),
            ("finished", catalog.finished),
            ("page", catalog.page),
            ("pages", catalog.pages),
            ("pixel_read_only", catalog.pixel_read_only),
            ("idle_read_only", catalog.idle_read_only),
            ("name_separator", catalog.name_separator),
            ("error_title", catalog.error_title),
            ("no_images", catalog.no_images),
            ("archive_changed", catalog.archive_changed),
            ("could_not_open", catalog.could_not_open),
            ("showing_last", catalog.showing_last),
            ("settings_warning", catalog.settings_warning),
            ("settings_saved", catalog.settings_saved),
            ("progress_warning", catalog.progress_warning),
            ("progress_save_failed", catalog.progress_save_failed),
            ("copied_image", catalog.copied_image),
            ("copied_selected_page", catalog.copied_selected_page),
            ("applying_saving", catalog.applying_saving),
            ("reading_mode_saving", catalog.reading_mode_saving),
            ("previews_showing", catalog.previews_showing),
            ("previews_hiding", catalog.previews_hiding),
            ("saving_before_close", catalog.saving_before_close),
            ("save_failed", catalog.save_failed),
            ("close_again", catalog.close_again),
            ("open_picker_title", catalog.open_picker_title),
        ]
    }

    #[test]
    fn every_catalog_field_is_non_empty() {
        for catalog in [&EN, &ZH, &JA] {
            assert_eq!(fields(catalog).len(), 247, "catalog field list is stale");
            for (name, value) in fields(catalog) {
                assert!(!value.trim().is_empty(), "{name} is empty");
            }
        }
        assert_eq!(catalog(Language::Automatic).ui_language, Language::English);
    }

    #[test]
    fn dynamic_messages_keep_language_order_and_include_values() {
        for (catalog, marker) in [
            (&EN, "Could not open"),
            (&ZH, "无法打开"),
            (&JA, "を開けません"),
        ] {
            let text = catalog.could_not_open("photo.png", true);
            assert!(text.contains(marker));
            assert_eq!(catalog.wide_label(PageOverride::Auto), catalog.wide_auto);
            assert_eq!(
                catalog.wide_label(PageOverride::Single),
                catalog.wide_single
            );
            assert_eq!(
                catalog.wide_label(PageOverride::Spread),
                catalog.wide_spread
            );
            assert!(catalog.wide_tooltip.contains('W'));
            assert_ne!(catalog.wide_auto, catalog.wide_single);
            assert_ne!(catalog.wide_single, catalog.wide_spread);
            assert!(text.contains("photo.png"));
            assert!(catalog.dimensions(640, 480).contains("640 × 480"));
            assert!(catalog.book_pages(2).contains('2'));
            assert!(
                catalog
                    .book_gif("1/2 + 2/3", catalog.playing)
                    .contains("1/2 + 2/3")
            );
            assert!(catalog.single_gif(2, 9, catalog.paused).contains("2/9"));
            let stats = catalog.prefetch_stats(4, 12.5, true, 2);
            assert!(stats.contains('4') && stats.contains("12.5") && stats.contains('2'));
            assert!(catalog.opening_file("scan.jpg").contains("scan.jpg"));
            assert!(
                catalog
                    .settings_warning("raw detail")
                    .contains("raw detail")
            );
            assert!(
                catalog
                    .progress_warning("raw detail")
                    .contains("raw detail")
            );
            assert!(
                catalog
                    .progress_save_failed("raw error")
                    .contains("raw error")
            );
            assert!(catalog.save_failed("raw error", true).contains("raw error"));
        }
        assert_ne!(
            EN.could_not_open("x.png", false),
            ZH.could_not_open("x.png", false)
        );
        assert_ne!(
            EN.prefetch_stats(4, 12.5, true, 2),
            JA.prefetch_stats(4, 12.5, true, 2)
        );
        assert_ne!(EN.dimensions(10, 20), ZH.dimensions(10, 20));
        assert_ne!(EN.open_failed("x", "detail"), JA.open_failed("x", "detail"));
        assert!(EN.settings_warning("raw detail").contains('\n'));
        assert!(EN.save_failed("raw error", true).contains('\n'));
        assert_eq!(EN.language_name(Language::SimplifiedChinese), "简体中文");
        assert_eq!(JA.language_name(Language::Japanese), "日本語");
        assert_eq!(ZH.language_name(Language::Automatic), ZH.automatic);
    }

    #[test]
    fn save_confirm_heading_names_the_target_in_every_language() {
        for catalog in [&EN, &ZH, &JA] {
            let overwrite = catalog.save_confirm_heading("photo.jpg", true);
            let copy = catalog.save_confirm_heading("photo.jpg", false);
            assert!(overwrite.contains("photo.jpg"), "{overwrite}");
            assert!(copy.contains("photo.jpg"), "{copy}");
            assert_ne!(overwrite, copy);
        }
        // Chinese prefixes the verb, Japanese suffixes it.
        assert!(ZH.save_confirm_heading("a.png", true).starts_with("将覆盖"));
        assert!(
            JA.save_confirm_heading("a.png", true)
                .ends_with("置き換えます")
        );
        assert!(
            EN.save_confirm_heading("a.png", true)
                .starts_with("Replace")
        );
        assert_ne!(
            EN.save_confirm_heading("a.png", true),
            ZH.save_confirm_heading("a.png", true)
        );
    }
}
