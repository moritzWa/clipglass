use std::cell::{Cell, RefCell};
use std::collections::{HashSet, VecDeque};
use std::rc::Rc;
use std::time::{Duration, Instant};

use block2::RcBlock;
use global_hotkey::{GlobalHotKeyEvent, HotKeyState};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAccessibility,
    NSApplication, NSApplicationActivationOptions, NSApplicationActivationPolicy,
    NSBackingStoreType, NSButton, NSControlTextEditingDelegate, NSEvent, NSEventMask,
    NSGlassEffectView, NSImage, NSImageView, NSPasteboard, NSPasteboardTypeFileURL,
    NSPasteboardTypePNG, NSPasteboardTypeString, NSPasteboardTypeTIFF, NSPopUpButton,
    NSRunningApplication, NSScreen, NSScrollView, NSTableColumn, NSTableView,
    NSTableViewDataSource, NSTableViewDelegate, NSTextField, NSTextView, NSView, NSWindow,
    NSWindowDelegate, NSWindowStyleMask, NSWorkspace,
};
use objc2_foundation::NSURL;
use objc2_foundation::{
    NSIndexSet, NSInteger, NSPoint, NSRect, NSSize, NSString, NSTimer, ns_string,
};
use objc2_quick_look_ui::{QLPreviewView, QLPreviewViewStyle};

use crate::design::{self, rect};
use crate::paste;
use crate::store::{self, Hit, Store};

struct Ivars {
    shortcuts: Rc<RefCell<crate::shortcuts::Service>>,
    settings: RefCell<Option<Retained<crate::settings::SettingsWindow>>>,
    status_item: RefCell<Option<Retained<objc2_app_kit::NSStatusItem>>>,
    store: RefCell<Store>,
    rows: RefCell<Vec<Hit>>,
    recent: RefCell<Vec<Hit>>,
    thumbnails: RefCell<crate::thumbnails::Thumbnails>,
    grid_images: RefCell<crate::thumbnails::Thumbnails>,
    grid: RefCell<Option<Retained<NSView>>>,
    grid_cells: RefCell<Vec<Retained<NSButton>>>,
    grid_caption: RefCell<Option<Retained<NSTextField>>>,
    grid_limit: Cell<usize>,
    grid_navigation: Cell<bool>,
    grid_scroll: Cell<f64>,
    grid_scroll_at: Cell<Instant>,
    link_images: RefCell<crate::thumbnails::Thumbnails>,
    links: crate::links::Worker,
    browser_source: crate::browser_source::Worker,
    has_origin: Cell<bool>,
    link_card: RefCell<Option<crate::link_card::LinkCard>>,
    app_icons: RefCell<crate::app_icons::AppIcons>,
    marked: RefCell<HashSet<String>>,
    paste_queue: RefCell<VecDeque<store::Preview>>,
    current_paste_ids: RefCell<Vec<String>>,
    paste_timer: RefCell<Option<Retained<NSTimer>>>,
    pasting: Cell<bool>,
    following_newest: Cell<bool>,
    query: RefCell<String>,
    search: RefCell<Option<Retained<NSTextField>>>,
    preview_title: RefCell<Option<Retained<NSTextField>>>,
    surface: RefCell<Option<Retained<NSView>>>,
    glass: RefCell<Option<Retained<NSGlassEffectView>>>,
    filter: RefCell<Option<Retained<NSPopUpButton>>>,
    divider: RefCell<Option<Retained<NSView>>>,
    info: RefCell<
        Vec<(
            Retained<NSView>,
            Retained<NSTextField>,
            Retained<NSTextField>,
        )>,
    >,
    filter_index: Cell<isize>,
    table: RefCell<Option<Retained<NSTableView>>>,
    text: RefCell<Option<Retained<NSTextView>>>,
    image: RefCell<Option<Retained<NSImageView>>>,
    zoom_image: RefCell<Option<Retained<NSImageView>>>,
    image_zoom: RefCell<Option<Retained<crate::image_zoom::ImageZoom>>>,
    zoom_buttons: RefCell<Vec<Retained<NSButton>>>,
    zoom_status: RefCell<Option<Retained<NSTextField>>>,
    document: RefCell<Option<Retained<QLPreviewView>>>,
    preview_kind: Cell<u8>,
    video: RefCell<Option<Retained<crate::video::VideoPreview>>>,
    meta: RefCell<Option<Retained<NSTextField>>>,
    list_scroll: RefCell<Option<Retained<NSScrollView>>>,
    fade_state: Cell<(i32, i32)>,
    text_scroll: RefCell<Option<Retained<NSScrollView>>>,
    capture: RefCell<crate::clipboard::Capture>,
    ignore_change: Cell<isize>,
    prev_pid: Cell<i32>,
    previewing: Cell<bool>,
    ocr: crate::ocr::Worker,
    ocr_pending: RefCell<HashSet<String>>,
    ocr_scan_at: Cell<Instant>,
}

define_class!(
    #[unsafe(super(NSWindow))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    struct ClipPanel;

    unsafe impl NSObjectProtocol for ClipPanel {}
    unsafe impl NSControlTextEditingDelegate for ClipPanel {}

    unsafe impl NSWindowDelegate for ClipPanel {
        #[unsafe(method(windowShouldClose:))]
        fn should_close(&self, _: &NSWindow) -> bool {
            self.hide_panel();
            false
        }
        #[unsafe(method(windowDidResignKey:))]
        fn resigned(&self, _: &objc2_foundation::NSNotification) {
            self.hide_panel();
        }
        #[unsafe(method(windowDidResize:))]
        fn resized(&self, _: &objc2_foundation::NSNotification) {
            self.layout();
        }
    }

    unsafe impl NSTableViewDataSource for ClipPanel {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn number_of_rows(&self, _: &NSTableView) -> NSInteger {
            self.ivars().rows.borrow().len() as NSInteger
        }
    }

    unsafe impl NSTableViewDelegate for ClipPanel {
        #[unsafe(method_id(tableView:viewForTableColumn:row:))]
        fn view_for(
            &self,
            _: &NSTableView,
            _: Option<&NSTableColumn>,
            row: NSInteger,
        ) -> Option<Retained<NSView>> {
            let hit = self
                .ivars()
                .rows
                .borrow()
                .get(row as usize)
                .cloned();
            hit.map(|hit| {
                let link = if hit.kind == "link" { self.ivars().store.borrow().link(&hit.id) } else { None };
                let (title, matches) = if let Some(excerpt) = hit.excerpt.as_deref() {
                    store::excerpt_spans(excerpt)
                } else {
                    (link.as_ref().filter(|m| !m.title.is_empty()).map(|m| m.title.clone()).unwrap_or_else(|| self.ivars().store.borrow().list_title(&hit)), Vec::new())
                };
                let thumbnail = if hit.kind == "image" || hit.kind == "file" {
                    let path = self.ivars().store.borrow().thumbnail_path(&hit.id);
                    path.and_then(|path| self.ivars().thumbnails.borrow_mut().get(&path))
                } else if let Some(link) = link.as_ref() {
                    if link.icon_path.is_empty() { None } else { self.ivars().thumbnails.borrow_mut().get(std::path::Path::new(&link.icon_path)) }
                } else {
                    self.ivars().app_icons.borrow_mut().path(&hit.source, &hit.source_path).and_then(|p| self.ivars().thumbnails.borrow_mut().get(&p))
                };
                design::cell(&title, &matches, &hit.kind, thumbnail.as_deref(), self.ivars().marked.borrow().contains(&hit.id), self.mtm())
            })
        }

        #[unsafe(method_id(tableView:rowViewForRow:))]
        fn row_view(&self, _: &NSTableView, _: NSInteger) -> Option<Retained<objc2_app_kit::NSTableRowView>> {
            Some(unsafe { Retained::cast_unchecked(design::ClipRow::new(self.mtm())) })
        }

        #[unsafe(method(tableViewSelectionDidChange:))]
        fn selection_changed(&self, _: &objc2_foundation::NSNotification) {
            self.show_selected();
        }
    }

    impl ClipPanel {
        #[unsafe(method(showSettings:))]
        fn settings_action(&self, _: &AnyObject) { self.show_settings(); }

        #[unsafe(method(showHistory:))]
        fn history_action(&self, _: &AnyObject) {
            self.set_filter(0);
            if !self.isVisible() { self.show_panel(); }
        }

        #[unsafe(method(showImages:))]
        fn images_action(&self, _: &AnyObject) {
            self.set_filter(3);
            if !self.isKeyWindow() { self.show_panel(); }
            self.focus_search();
        }
        #[unsafe(method(imageClicked:))]
        fn image_clicked(&self, sender: &NSButton) {
            self.select_row(sender.tag());
            if NSApplication::sharedApplication(self.mtm()).currentEvent().is_some_and(|e| e.clickCount() == 2) {
                self.paste_selected();
            } else { self.focus_grid(); }
        }
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key(&self) -> bool { true }

        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main(&self) -> bool { true }

        #[unsafe(method(filterChanged:))]
        fn filter_changed(&self, sender: &NSPopUpButton) {
            self.set_filter(sender.indexOfSelectedItem());
        }
        #[unsafe(method(zoomImageIn:))]
        fn zoom_in(&self, _: &AnyObject) { if let Some(zoom) = self.ivars().image_zoom.borrow().as_ref() { zoom.zoom_center(1.5); } }
        #[unsafe(method(zoomImageOut:))]
        fn zoom_out(&self, _: &AnyObject) { if let Some(zoom) = self.ivars().image_zoom.borrow().as_ref() { zoom.zoom_center(1.0 / 1.5); } }
        #[unsafe(method(fitImage:))]
        fn fit_image(&self, _: &AnyObject) { if let Some(zoom) = self.ivars().image_zoom.borrow().as_ref() { zoom.fit(); } }
        #[unsafe(method(tick:))]
        fn tick(&self, _: &NSTimer) {
            self.poll_hotkey();
            self.poll_query();
            self.poll_pasteboard();
            self.poll_ocr();
            self.poll_thumbnails();
            self.poll_links();
            self.poll_browser_source();
            self.update_list_fade();
            if self.isVisible() {
                if let Some(video) = self.ivars().video.borrow().as_ref() { video.update(); }
            }
            if self.ivars().previewing.get() {
                if let (Some(zoom), Some(label)) = (self.ivars().image_zoom.borrow().as_ref(), self.ivars().zoom_status.borrow().as_ref()) {
                    label.setStringValue(&NSString::from_str(&format!("{:.0}%", zoom.magnification() * 100.0)));
                }
            }
        }

        #[unsafe(method(pasteNow:))]
        fn paste_now(&self, _: &NSTimer) { self.deliver_paste(); }
        #[unsafe(method(pasteNext:))]
        fn paste_next(&self, _: &NSTimer) { self.advance_paste(); }
    }
);

impl ClipPanel {
    fn mtm(&self) -> MainThreadMarker {
        MainThreadMarker::new().expect("main thread")
    }

    fn new(
        mtm: MainThreadMarker,
        store: Store,
        shortcuts: Rc<RefCell<crate::shortcuts::Service>>,
    ) -> Retained<Self> {
        let recent = store.recent(200);
        let rows = recent.clone();
        let frame = rect(0.0, 0.0, design::WIDTH, design::HEIGHT);
        let style = NSWindowStyleMask::Borderless;
        let this = mtm.alloc().set_ivars(Ivars {
            shortcuts,
            settings: RefCell::new(None),
            status_item: RefCell::new(None),
            store: RefCell::new(store),
            rows: RefCell::new(rows),
            recent: RefCell::new(recent),
            thumbnails: RefCell::new(crate::thumbnails::Thumbnails::new()),
            grid_images: RefCell::new(crate::thumbnails::Thumbnails::with_size(384, 90)),
            grid: RefCell::new(None),
            grid_cells: RefCell::new(Vec::new()),
            grid_caption: RefCell::new(None),
            grid_limit: Cell::new(crate::image_grid::PAGE * 2),
            grid_navigation: Cell::new(false),
            grid_scroll: Cell::new(0.0),
            grid_scroll_at: Cell::new(Instant::now()),
            link_images: RefCell::new(crate::thumbnails::Thumbnails::with_size(1000, 6)),
            links: crate::links::Worker::new(store::data_dir()),
            browser_source: crate::browser_source::Worker::new(),
            has_origin: Cell::new(false),
            link_card: RefCell::new(None),
            app_icons: RefCell::new(crate::app_icons::AppIcons::new(store::data_dir().join("link-cache"))),
            marked: RefCell::new(HashSet::new()),
            paste_queue: RefCell::new(VecDeque::new()),
            current_paste_ids: RefCell::new(Vec::new()),
            paste_timer: RefCell::new(None),
            pasting: Cell::new(false),
            following_newest: Cell::new(true),
            query: RefCell::new(String::new()),
            search: RefCell::new(None),
            preview_title: RefCell::new(None),
            surface: RefCell::new(None),
            glass: RefCell::new(None),
            filter: RefCell::new(None),
            divider: RefCell::new(None),
            info: RefCell::new(Vec::new()),
            filter_index: Cell::new(0),
            table: RefCell::new(None),
            text: RefCell::new(None),
            image: RefCell::new(None),
            zoom_image: RefCell::new(None),
            image_zoom: RefCell::new(None),
            zoom_buttons: RefCell::new(Vec::new()),
            zoom_status: RefCell::new(None),
            document: RefCell::new(None),
            preview_kind: Cell::new(0),
            video: RefCell::new(None),
            meta: RefCell::new(None),
            list_scroll: RefCell::new(None),
            fade_state: Cell::new((-1, -1)),
            text_scroll: RefCell::new(None),
            capture: RefCell::new(crate::clipboard::Capture::new(0)),
            ignore_change: Cell::new(-1),
            prev_pid: Cell::new(0),
            previewing: Cell::new(false),
            ocr: crate::ocr::Worker::new(),
            ocr_pending: RefCell::new(HashSet::new()),
            ocr_scan_at: Cell::new(Instant::now()),
        });
        let this: Retained<Self> = unsafe {
            msg_send![
                super(this),
                initWithContentRect: frame,
                styleMask: style,
                backing: NSBackingStoreType::Buffered,
                defer: false,
            ]
        };
        this.setTitle(ns_string!("Clip"));
        this.setOpaque(false);
        this.setBackgroundColor(Some(&objc2_app_kit::NSColor::clearColor()));
        this.setHasShadow(true);
        unsafe {
            this.setReleasedWhenClosed(false);
        }
        this.setMovableByWindowBackground(true);
        for button in [
            objc2_app_kit::NSWindowButton::CloseButton,
            objc2_app_kit::NSWindowButton::MiniaturizeButton,
            objc2_app_kit::NSWindowButton::ZoomButton,
        ] {
            if let Some(view) = this.standardWindowButton(button) {
                view.setHidden(true);
            }
        }
        this.setLevel(objc2_app_kit::NSFloatingWindowLevel + 1);
        this.build_views(mtm);
        this.setDelegate(Some(ProtocolObject::from_ref(&*this)));
        let pb = NSPasteboard::generalPasteboard();
        *this.ivars().capture.borrow_mut() = crate::clipboard::Capture::new(pb.changeCount());
        this
    }

    fn build_views(&self, mtm: MainThreadMarker) {
        let glass = design::glass(
            rect(0.0, 0.0, design::WIDTH, design::HEIGHT),
            design::RADIUS,
            mtm,
        );
        // The window backing must follow the glass silhouette, not its square bounds.
        design::rounded(
            &glass,
            design::RADIUS,
            &objc2_app_kit::NSColor::clearColor(),
        );
        let content: Retained<NSView> =
            unsafe { Retained::cast_unchecked(design::PanelSurface::new(glass.bounds(), mtm)) };
        glass.setContentView(Some(&content));
        self.setContentView(Some(&glass));
        *self.ivars().glass.borrow_mut() = Some(glass);
        *self.ivars().surface.borrow_mut() = Some(content.clone());
        let search =
            NSTextField::initWithFrame(NSTextField::alloc(mtm), rect(0.0, 0.0, 10.0, 10.0));
        search.setPlaceholderString(Some(ns_string!("Type to filter entries…")));
        search.setFont(Some(&objc2_app_kit::NSFont::systemFontOfSize(19.0)));
        search.setBezeled(false);
        search.setBordered(false);
        search.setDrawsBackground(false);
        search.setFocusRingType(objc2_app_kit::NSFocusRingType::None);
        content.addSubview(&search);
        let preview_title = design::label("Preview", 19.0, mtm);
        preview_title.setHidden(true);
        content.addSubview(&preview_title);
        *self.ivars().preview_title.borrow_mut() = Some(preview_title);
        let filter = NSPopUpButton::initWithFrame_pullsDown(
            NSPopUpButton::alloc(mtm),
            rect(0.0, 0.0, 110.0, 28.0),
            false,
        );
        filter.setBordered(false);
        filter.setFont(Some(&objc2_app_kit::NSFont::systemFontOfSize(14.0)));
        for title in ["All Types", "Text", "Links", "Images", "Files"] {
            filter.addItemWithTitle(&NSString::from_str(title));
        }
        unsafe {
            filter.setTarget(Some(self));
            filter.setAction(Some(objc2::sel!(filterChanged:)));
        }
        content.addSubview(&filter);
        let divider = NSView::initWithFrame(NSView::alloc(mtm), rect(0.0, 0.0, 0.5, 10.0));
        design::rounded(
            &divider,
            0.0,
            &objc2_app_kit::NSColor::labelColor().colorWithAlphaComponent(0.055),
        );
        content.addSubview(&divider);

        let table = NSTableView::initWithFrame(
            NSTableView::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(10.0, 10.0)),
        );
        let column =
            NSTableColumn::initWithIdentifier(NSTableColumn::alloc(mtm), ns_string!("main"));
        table.addTableColumn(&column);
        table.setHeaderView(None);
        table.setRowHeight(design::ROW);
        table.setIntercellSpacing(NSSize::new(0.0, 0.0));
        table.setBackgroundColor(&objc2_app_kit::NSColor::clearColor());
        table.setStyle(objc2_app_kit::NSTableViewStyle::Plain);
        table.setFocusRingType(objc2_app_kit::NSFocusRingType::None);
        unsafe {
            let src = ProtocolObject::from_ref(self);
            table.setDataSource(Some(src));
            table.setDelegate(Some(ProtocolObject::from_ref(self)));
        }
        let list_scroll = design::scroll(&table, mtm);
        // Keep selection marks unobstructed. Wheel/trackpad and keyboard
        // scrolling work without a visible scroller.
        list_scroll.setHasVerticalScroller(false);
        content.addSubview(&list_scroll);

        let text = NSTextView::initWithFrame(
            NSTextView::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(10.0, 10.0)),
        );
        text.setEditable(false);
        text.setSelectable(true);
        text.setRichText(false);
        text.setDrawsBackground(false);
        text.setTextColor(Some(&objc2_app_kit::NSColor::labelColor()));
        text.setTextContainerInset(NSSize::new(6.0, 6.0));
        text.setFont(Some(
            &objc2_app_kit::NSFont::monospacedSystemFontOfSize_weight(14.0, unsafe {
                objc2_app_kit::NSFontWeightRegular
            }),
        ));
        let text_scroll = design::scroll(&text, mtm);
        content.addSubview(&text_scroll);

        let image = NSImageView::initWithFrame(
            NSImageView::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(10.0, 10.0)),
        );
        image.setImageScaling(objc2_app_kit::NSImageScaling::ScaleProportionallyUpOrDown);
        content.addSubview(&image);
        let zoom_image =
            NSImageView::initWithFrame(NSImageView::alloc(mtm), rect(0.0, 0.0, 100.0, 100.0));
        zoom_image.setImageScaling(objc2_app_kit::NSImageScaling::ScaleProportionallyUpOrDown);
        let image_zoom = crate::image_zoom::ImageZoom::new(mtm);
        image_zoom.setDocumentView(Some(&zoom_image));
        image_zoom.setHidden(true);
        content.addSubview(&image_zoom);
        let mut zoom_buttons = Vec::new();
        for (title, action) in [
            ("−", objc2::sel!(zoomImageOut:)),
            ("Fit", objc2::sel!(fitImage:)),
            ("+", objc2::sel!(zoomImageIn:)),
        ] {
            let button = NSButton::initWithFrame(NSButton::alloc(mtm), rect(0.0, 0.0, 40.0, 30.0));
            button.setTitle(&NSString::from_str(title));
            button.setBordered(false);
            button.setFont(Some(&objc2_app_kit::NSFont::systemFontOfSize(15.0)));
            unsafe {
                button.setTarget(Some(self));
                button.setAction(Some(action));
            }
            button.setHidden(true);
            content.addSubview(&button);
            zoom_buttons.push(button);
        }
        let zoom_status = design::label("100%", 12.0, mtm);
        zoom_status.setAlignment(objc2_app_kit::NSTextAlignment::Center);
        zoom_status.setHidden(true);
        content.addSubview(&zoom_status);
        *self.ivars().zoom_buttons.borrow_mut() = zoom_buttons;
        *self.ivars().zoom_status.borrow_mut() = Some(zoom_status);
        *self.ivars().image_zoom.borrow_mut() = Some(image_zoom);
        *self.ivars().zoom_image.borrow_mut() = Some(zoom_image);

        let document = unsafe {
            let view = QLPreviewView::initWithFrame_style(
                QLPreviewView::alloc(mtm),
                NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(10.0, 10.0)),
                QLPreviewViewStyle::Compact,
            );
            if let Some(view) = &view {
                view.setAutostarts(false);
                view.setHidden(true);
                content.addSubview(view);
            }
            view
        };

        let meta = design::label("Information", 12.0, mtm);
        meta.setTextColor(Some(&objc2_app_kit::NSColor::secondaryLabelColor()));
        content.addSubview(&meta);

        let mut info = Vec::new();
        for index in 0..7 {
            let row = NSView::initWithFrame(NSView::alloc(mtm), rect(0.0, 0.0, 10.0, 28.0));
            if index % 2 == 0 {
                design::rounded(
                    &row,
                    8.0,
                    &objc2_app_kit::NSColor::labelColor().colorWithAlphaComponent(0.035),
                );
            }
            let key = design::label("", 12.0, mtm);
            key.setTextColor(Some(&objc2_app_kit::NSColor::secondaryLabelColor()));
            let value = design::label("", 12.0, mtm);
            value.setAlignment(objc2_app_kit::NSTextAlignment::Right);
            value.setSelectable(true);
            row.addSubview(&key);
            row.addSubview(&value);
            content.addSubview(&row);
            info.push((row, key, value));
        }
        *self.ivars().info.borrow_mut() = info;
        *self.ivars().filter.borrow_mut() = Some(filter);
        *self.ivars().divider.borrow_mut() = Some(divider);

        *self.ivars().search.borrow_mut() = Some(search);
        *self.ivars().table.borrow_mut() = Some(table);
        *self.ivars().text.borrow_mut() = Some(text);
        *self.ivars().image.borrow_mut() = Some(image);
        *self.ivars().document.borrow_mut() = document;
        let card = crate::link_card::LinkCard::new(mtm);
        content.addSubview(&card.view);
        *self.ivars().link_card.borrow_mut() = Some(card);
        let video = crate::video::VideoPreview::new(mtm);
        content.addSubview(&video);
        *self.ivars().video.borrow_mut() = Some(video);
        *self.ivars().meta.borrow_mut() = Some(meta);
        *self.ivars().list_scroll.borrow_mut() = Some(list_scroll);
        *self.ivars().text_scroll.borrow_mut() = Some(text_scroll);
        let grid = NSView::initWithFrame(NSView::alloc(mtm), rect(0.0, 0.0, 10.0, 10.0));
        grid.setHidden(true);
        let mut cells = Vec::new();
        for _ in 0..crate::image_grid::PAGE {
            let cell = NSButton::initWithFrame(NSButton::alloc(mtm), rect(0.0, 0.0, 10.0, 10.0));
            cell.setTitle(ns_string!(""));
            cell.setBordered(false);
            cell.setImagePosition(objc2_app_kit::NSCellImagePosition::ImageOnly);
            cell.setImageScaling(objc2_app_kit::NSImageScaling::ScaleProportionallyUpOrDown);
            cell.setFocusRingType(objc2_app_kit::NSFocusRingType::None);
            unsafe {
                cell.setTarget(Some(self));
                cell.setAction(Some(objc2::sel!(imageClicked:)));
            }
            grid.addSubview(&cell);
            cells.push(cell);
        }
        let caption = design::label("", 12.0, mtm);
        caption.setTextColor(Some(&objc2_app_kit::NSColor::secondaryLabelColor()));
        grid.addSubview(&caption);
        content.addSubview(&grid);
        *self.ivars().grid.borrow_mut() = Some(grid);
        *self.ivars().grid_cells.borrow_mut() = cells;
        *self.ivars().grid_caption.borrow_mut() = Some(caption);
        self.layout();
        self.select_row(0);
    }

    fn layout(&self) {
        let bounds = self.contentView().expect("content").bounds();
        let w = bounds.size.width;
        let h = bounds.size.height;
        let expanded = self.ivars().previewing.get();
        let grid_mode = self.is_image_grid() && !expanded;
        if let Some(grid) = self.ivars().grid.borrow().as_ref() { grid.setHidden(!grid_mode); }
        if grid_mode {
            self.layout_grid(w, h);
            return;
        }
        let info_count = if self.ivars().has_origin.get() { 7usize } else { 5usize };
        let zooming_image = expanded && self.ivars().preview_kind.get() == 1;
        if let Some(zoom) = self.ivars().image_zoom.borrow().as_ref() {
            zoom.setHidden(!zooming_image);
        }
        if let Some(image) = self.ivars().image.borrow().as_ref() {
            image.setHidden(self.ivars().preview_kind.get() != 1 || zooming_image);
        }
        for (i, button) in self.ivars().zoom_buttons.borrow().iter().enumerate() {
            button.setHidden(!zooming_image);
            button.setFrame(rect(w / 2.0 - 92.0 + i as f64 * 42.0, 11.0, 40.0, 30.0));
        }
        if let Some(label) = self.ivars().zoom_status.borrow().as_ref() {
            label.setHidden(!zooming_image);
            label.setFrame(rect(w / 2.0 + 38.0, 17.0, 54.0, 18.0));
        }
        let has_selection = !self.ivars().rows.borrow().is_empty();
        if let Some(search) = self.ivars().search.borrow().as_ref() {
            search.setHidden(expanded);
        }
        if let Some(title) = self.ivars().preview_title.borrow().as_ref() {
            title.setHidden(!expanded);
            title.setFrame(rect(16.0, h - 44.0, w - 32.0, 28.0));
        }
        if let Some(filter) = self.ivars().filter.borrow().as_ref() {
            filter.setHidden(expanded);
        }
        if let Some(list) = self.ivars().list_scroll.borrow().as_ref() {
            list.setHidden(expanded);
        }
        if let Some(divider) = self.ivars().divider.borrow().as_ref() {
            divider.setHidden(expanded);
        }
        if let Some(meta) = self.ivars().meta.borrow().as_ref() {
            meta.setHidden(expanded || !has_selection);
        }
        for (i, (row, _, _)) in self.ivars().info.borrow().iter().enumerate() {
            row.setHidden(expanded || !has_selection || i >= info_count);
        }
        if let Some(text) = self.ivars().text_scroll.borrow().as_ref() {
            text.setHidden(
                matches!(self.ivars().preview_kind.get(), 2 | 3 | 4)
                    || (expanded && self.ivars().preview_kind.get() == 1),
            );
        }
        let pad = 16.0;
        let meta_h = 24.0 + info_count as f64 * 28.0;
        let list_w = design::LIST_WIDTH;
        if let Some(filter) = self.ivars().filter.borrow().as_ref() {
            filter.setFrame(rect(w - 130.0, h - 43.0, 114.0, 28.0));
        }
        if let Some(divider) = self.ivars().divider.borrow().as_ref() {
            divider.setFrame(rect(
                list_w,
                design::FOOTER,
                0.5,
                h - design::HEADER - design::FOOTER,
            ));
        }
        if let Some(search) = self.ivars().search.borrow().as_ref() {
            search.setFrame(rect(16.0, h - 44.0, w - 158.0, 28.0));
        }
        let body_top = h - design::HEADER - 8.0;
        let body_h = body_top - design::FOOTER;
        if let Some(list) = self.ivars().list_scroll.borrow().as_ref() {
            list.setFrame(NSRect::new(
                NSPoint::new(8.0, design::FOOTER),
                NSSize::new(list_w - 16.0, body_h),
            ));
            self.ivars().fade_state.set((-1, -1));
        }
        let preview_x = list_w + pad;
        let preview_w = (w - preview_x - pad).max(40.0);
        if let Some(meta) = self.ivars().meta.borrow().as_ref() {
            meta.setFrame(NSRect::new(
                NSPoint::new(preview_x, design::FOOTER + meta_h - 18.0),
                NSSize::new(preview_w, 18.0),
            ));
        }
        for (i, (row, key, value)) in self.ivars().info.borrow().iter().enumerate() {
            row.setFrame(rect(
                preview_x,
                design::FOOTER + info_count.saturating_sub(i + 1) as f64 * 28.0,
                preview_w,
                28.0,
            ));
            key.setFrame(rect(10.0, 6.0, 105.0, 17.0));
            value.setFrame(rect(120.0, 6.0, preview_w - 130.0, 17.0));
        }
        let preview_h = (h - design::HEADER - design::FOOTER - meta_h - 14.0).max(40.0);
        let image_fraction = if self.ivars().preview_kind.get() == 1 {
            0.75
        } else {
            0.0
        };
        if let Some(image) = self.ivars().image.borrow().as_ref() {
            image.setFrame(NSRect::new(
                NSPoint::new(
                    preview_x,
                    design::FOOTER + meta_h + 6.0 + preview_h * (1.0 - image_fraction),
                ),
                NSSize::new(preview_w, preview_h * image_fraction),
            ));
        }
        if let Some(text) = self.ivars().text_scroll.borrow().as_ref() {
            text.setFrame(NSRect::new(
                NSPoint::new(preview_x, design::FOOTER + meta_h + 6.0),
                NSSize::new(preview_w, preview_h * (1.0 - image_fraction)),
            ));
        }
        if let Some(document) = self.ivars().document.borrow().as_ref() {
            document.setFrame(NSRect::new(
                NSPoint::new(preview_x, design::FOOTER + meta_h + 6.0),
                NSSize::new(preview_w, preview_h),
            ));
        }
        if let Some(card) = self.ivars().link_card.borrow().as_ref() {
            card.view.setHidden(self.ivars().preview_kind.get() != 4);
            let frame = if expanded { design::expanded_preview_frame(w, h) } else { rect(preview_x, design::FOOTER + meta_h + 6.0, preview_w, preview_h) };
            card.layout(frame);
        }
        if let Some(video) = self.ivars().video.borrow().as_ref() {
            video.setHidden(self.ivars().preview_kind.get() != 3);
            let frame = if expanded { design::expanded_preview_frame(w, h) } else {
                rect(preview_x, design::FOOTER + meta_h + 6.0, preview_w, preview_h)
            };
            video.layout_video(frame, expanded);
        }
        if expanded {
            let frame = design::expanded_preview_frame(w, h);
            if let Some(image) = self.ivars().image.borrow().as_ref() {
                image.setFrame(frame);
            }
            if let Some(zoom) = self.ivars().image_zoom.borrow().as_ref() {
                zoom.setFrame(frame);
                if let Some(image) = self.ivars().zoom_image.borrow().as_ref() {
                    zoom.resize_document(image);
                }
            }
            if let Some(document) = self.ivars().document.borrow().as_ref() {
                document.setFrame(frame);
            }
            if let Some(text) = self.ivars().text_scroll.borrow().as_ref() {
                text.setFrame(frame);
            }
        }
    }

    fn is_image_grid(&self) -> bool { self.ivars().filter_index.get() == 3 }

    fn selected_grid_row(&self) -> usize {
        self.ivars().table.borrow().as_ref().map(|t| t.selectedRow().max(0) as usize).unwrap_or(0)
    }

    fn layout_grid(&self, w: f64, h: f64) {
        if let Some(search) = self.ivars().search.borrow().as_ref() {
            search.setHidden(false);
            search.setFrame(rect(16.0, h - 44.0, w - 158.0, 28.0));
        }
        if let Some(filter) = self.ivars().filter.borrow().as_ref() {
            filter.setHidden(false);
            filter.setFrame(rect(w - 130.0, h - 43.0, 114.0, 28.0));
        }
        for view in [self.ivars().list_scroll.borrow().as_deref().map(|v| &**v), self.ivars().text_scroll.borrow().as_deref().map(|v| &**v)] {
            if let Some(view) = view { view.setHidden(true); }
        }
        if let Some(v) = self.ivars().divider.borrow().as_ref() { v.setHidden(true); }
        if let Some(v) = self.ivars().image.borrow().as_ref() { v.setHidden(true); }
        if let Some(v) = self.ivars().image_zoom.borrow().as_ref() { v.setHidden(true); }
        if let Some(v) = self.ivars().document.borrow().as_ref() { v.setHidden(true); }
        if let Some(v) = self.ivars().link_card.borrow().as_ref() { v.view.setHidden(true); }
        if let Some(v) = self.ivars().video.borrow().as_ref() { v.pause(); v.setHidden(true); }
        if let Some(v) = self.ivars().meta.borrow().as_ref() { v.setHidden(true); }
        if let Some(v) = self.ivars().preview_title.borrow().as_ref() { v.setHidden(true); }
        if let Some(v) = self.ivars().zoom_status.borrow().as_ref() { v.setHidden(true); }
        for v in self.ivars().zoom_buttons.borrow().iter() { v.setHidden(true); }
        for (v, _, _) in self.ivars().info.borrow().iter() { v.setHidden(true); }
        let height = (h - design::HEADER - 24.0).max(60.0);
        let width = (w - 32.0).max(60.0);
        if let Some(grid) = self.ivars().grid.borrow().as_ref() { grid.setFrame(rect(16.0, 12.0, width, height)); }
        let cell_w = (width - 5.0 * 8.0) / crate::image_grid::COLUMNS as f64;
        let cell_h = (height - 24.0 - 4.0 * 8.0) / crate::image_grid::ROWS as f64;
        for (slot, cell) in self.ivars().grid_cells.borrow().iter().enumerate() {
            let (column, row) = crate::image_grid::position(slot);
            cell.setFrame(rect(column as f64 * (cell_w + 8.0), height - (row + 1) as f64 * cell_h - row as f64 * 8.0, cell_w, cell_h));
        }
        if let Some(caption) = self.ivars().grid_caption.borrow().as_ref() { caption.setFrame(rect(0.0, 0.0, width, 18.0)); }
        self.render_grid();
    }

    fn render_grid(&self) {
        use crate::image_grid::{PAGE, page_start};
        let selected = self.selected_grid_row();
        let start = page_start(selected);
        let rows = self.ivars().rows.borrow();
        let marked = self.ivars().marked.borrow();
        let store = self.ivars().store.borrow();
        let mut images = self.ivars().grid_images.borrow_mut();
        for (slot, cell) in self.ivars().grid_cells.borrow().iter().enumerate() {
            let index = start + slot;
            let Some(hit) = rows.get(index) else { cell.setHidden(true); cell.setImage(None); continue; };
            cell.setHidden(false);
            cell.setTag(index as isize);
            let thumbnail = store.thumbnail_path(&hit.id).and_then(|p| images.get(&p));
            cell.setImage(thumbnail.as_deref());
            // Keep missing/deleted images selectable with a clear placeholder.
            if thumbnail.is_none() { cell.setImage(design::symbol("photo").as_deref()); }
            cell.setToolTip(Some(&NSString::from_str(&hit.title)));
            cell.setAccessibilityLabel(Some(&NSString::from_str(&format!("Image {}: {}", index + 1, hit.title))));
            let active = selected == index;
            cell.setAccessibilityHelp(Some(if active { ns_string!("Selected image") } else { ns_string!("Return pastes this image") }));
            let color = if active { objc2_app_kit::NSColor::controlAccentColor().colorWithAlphaComponent(0.16) }
                else { objc2_app_kit::NSColor::labelColor().colorWithAlphaComponent(0.035) };
            // Panel radius 26 minus the 16-point inset gives tile radius 10.
            design::rounded(cell, design::RADIUS - 16.0, &color);
            if let Some(layer) = cell.layer() {
                layer.setBorderWidth(if active || marked.contains(&hit.id) { 2.0 } else { 0.0 });
                let border = if marked.contains(&hit.id) { objc2_app_kit::NSColor::systemGreenColor() } else { objc2_app_kit::NSColor::controlAccentColor() };
                layer.setBorderColor(Some(&border.CGColor()));
            }
        }
        if let Some(caption) = self.ivars().grid_caption.borrow().as_ref() {
            let query = self.ivars().query.borrow().clone();
            let (text, spans) = match rows.get(selected.min(rows.len().saturating_sub(1))) {
                None => crate::image_grid::caption(&query, 0, 0, "", None),
                Some(hit) => crate::image_grid::caption(&query, start, (start + PAGE).min(rows.len()), &crate::image_grid::details(&hit.title, &hit.source, store.thumbnail_path(&hit.id).is_none()), hit.excerpt.as_deref()),
            };
            if spans.is_empty() {
                caption.setStringValue(&NSString::from_str(&text));
            } else {
                let attributed = objc2_foundation::NSMutableAttributedString::initWithString(objc2_foundation::NSMutableAttributedString::alloc(), &NSString::from_str(&text));
                let length = text.encode_utf16().count();
                unsafe {
                    attributed.addAttribute_value_range(objc2_app_kit::NSFontAttributeName, &objc2_app_kit::NSFont::systemFontOfSize(12.0), objc2_foundation::NSRange::new(0, length));
                    attributed.addAttribute_value_range(objc2_app_kit::NSForegroundColorAttributeName, &objc2_app_kit::NSColor::secondaryLabelColor(), objc2_foundation::NSRange::new(0, length));
                    for (s, l) in spans {
                        attributed.addAttribute_value_range(objc2_app_kit::NSFontAttributeName, &objc2_app_kit::NSFont::boldSystemFontOfSize(12.0), objc2_foundation::NSRange::new(s, l));
                    }
                }
                caption.setAttributedStringValue(&attributed);
            }
            caption.setToolTip(Some(&NSString::from_str(&text)));
        }
    }

    fn ensure_grid_row(&self, index: usize) {
        let count = self.ivars().rows.borrow().len();
        if index >= count && count >= self.ivars().grid_limit.get() {
            self.ivars().grid_limit.set(index + crate::image_grid::PAGE + 1);
            self.reload_results(true);
        }
    }

    fn focus_grid(&self) {
        self.ivars().grid_navigation.set(true);
        // The list is hidden in grid mode, so it cannot own the field editor.
        self.makeFirstResponder(None);
    }

    fn move_grid_page(&self, next: bool) {
        let start = crate::image_grid::page_start(self.selected_grid_row());
        let target = if next { start + crate::image_grid::PAGE } else { start.saturating_sub(crate::image_grid::PAGE) };
        self.ensure_grid_row(target);
        if target < self.ivars().rows.borrow().len() { self.select_row(target as isize); }
        self.focus_grid();
    }

    fn handle_grid_scroll(&self, event: &NSEvent) -> bool {
        if !self.isVisible() || !self.is_image_grid() || self.ivars().previewing.get() { return false; }
        let y = event.locationInWindow().y;
        if y > self.contentView().expect("content").bounds().size.height - design::HEADER { return false; }
        if !event.momentumPhase().is_empty() { return true; }
        if self.ivars().grid_scroll_at.get().elapsed() < Duration::from_millis(220) { return true; }
        let delta = event.scrollingDeltaY() * if event.hasPreciseScrollingDeltas() { 1.0 } else { 40.0 };
        let accumulated = self.ivars().grid_scroll.get() + delta;
        if accumulated.abs() >= 40.0 {
            self.ivars().grid_scroll.set(0.0);
            self.ivars().grid_scroll_at.set(Instant::now());
            self.move_grid_page(accumulated < 0.0);
        } else { self.ivars().grid_scroll.set(accumulated); }
        true
    }

    fn show_panel(&self) {
        self.cancel_paste();
        self.ivars().following_newest.set(true);
        self.ivars().previewing.set(false);
        self.refresh_results();
        if let Some(app) = NSWorkspace::sharedWorkspace()
            .frontmostApplication()
            .filter(|app| {
                app.processIdentifier()
                    != NSRunningApplication::currentApplication().processIdentifier()
            })
        {
            self.ivars().prev_pid.set(app.processIdentifier());
        }
        if let Some(screen) = NSScreen::mainScreen(self.mtm()) {
            let vis = screen.visibleFrame();
            let size = design::panel_window_size(vis.size);
            self.setFrame_display(
                NSRect::new(
                    NSPoint::new(
                        vis.origin.x + (vis.size.width - size.width) / 2.0,
                        vis.origin.y + (vis.size.height - size.height) / 2.0,
                    ),
                    size,
                ),
                true,
            );
        }
        self.layout();
        self.makeKeyAndOrderFront(None);
        if self.ivars().preview_kind.get() == 3 {
            if let Some(video) = self.ivars().video.borrow().as_ref() { video.play(); }
        }
        self.refresh_thumbnail_rows();
        NSApplication::sharedApplication(self.mtm()).activateIgnoringOtherApps(true);
        if let Some(table) = self.ivars().table.borrow().as_ref() {
            self.makeFirstResponder(Some(table));
        }
    }

    fn resize_for_preview(&self, expanded: bool) {
        if let Some(screen) = self.screen().or_else(|| NSScreen::mainScreen(self.mtm())) {
            let visible = screen.visibleFrame();
            let size = if expanded {
                design::preview_window_size(visible.size)
            } else {
                design::panel_window_size(visible.size)
            };
            self.setFrame_display(
                rect(
                    visible.origin.x + (visible.size.width - size.width) / 2.0,
                    visible.origin.y + (visible.size.height - size.height) / 2.0,
                    size.width,
                    size.height,
                ),
                true,
            );
        }
    }

    fn hide_panel(&self) {
        self.orderOut(None);
        if let Some(video) = self.ivars().video.borrow().as_ref() { video.pause(); }
        // End field editing before resetting, so its editor cannot restore a
        // stale query on the next open. Preview navigation never comes here.
        self.makeFirstResponder(None);
        if let Some(search) = self.ivars().search.borrow().as_ref() {
            search.setStringValue(ns_string!(""));
        }
        self.ivars().query.borrow_mut().clear();
        self.refresh_results();
    }

    fn poll_hotkey(&self) {
        while let Ok(event) = GlobalHotKeyEvent::receiver().try_recv() {
            let (history, images, active) = {
                let shortcuts = self.ivars().shortcuts.borrow();
                (
                    shortcuts.history_id(),
                    shortcuts.images_id(),
                    shortcuts.accepts(event.id),
                )
            };
            if !active {
                continue;
            }
            if event.state == HotKeyState::Pressed {
                if event.id == images {
                    self.set_filter(3);
                    if !self.isKeyWindow() {
                        self.show_panel();
                    }
                    self.focus_search();
                    continue;
                }
                if event.id != history {
                    continue;
                }
                if self.isVisible() && self.ivars().filter_index.get() == 0 {
                    self.hide_panel();
                } else {
                    self.set_filter(0);
                    if !self.isKeyWindow() { self.show_panel(); }
                    self.focus_search();
                }
            }
        }
    }

    fn set_filter(&self, index: isize) {
        if index != self.ivars().filter_index.get() {
            self.ivars().following_newest.set(false);
        }
        self.ivars().grid_navigation.set(false);
        self.ivars().grid_limit.set(crate::image_grid::PAGE * 2);
        self.ivars().grid_scroll.set(0.0);
        self.ivars().filter_index.set(index);
        if let Some(search) = self.ivars().search.borrow().as_ref() {
            search.setPlaceholderString(Some(if index == 3 { ns_string!("Search text inside images") } else { ns_string!("Type to filter entries…") }));
        }
        if let Some(filter) = self.ivars().filter.borrow().as_ref() {
            filter.selectItemAtIndex(index);
        }
        self.refresh_results();
    }

    fn show_settings(&self) {
        if let Some(app) = NSWorkspace::sharedWorkspace()
            .frontmostApplication()
            .filter(|app| {
                app.processIdentifier()
                    != NSRunningApplication::currentApplication().processIdentifier()
            })
        {
            self.ivars().prev_pid.set(app.processIdentifier());
        }
        self.cancel_paste();
        if self.isVisible() {
            self.hide_panel();
        }
        let existing = self.ivars().settings.borrow().clone();
        let settings = existing.unwrap_or_else(|| {
            let window = crate::settings::SettingsWindow::new(
                self.mtm(),
                self.ivars().shortcuts.clone(),
                self.ivars()
                    .status_item
                    .borrow()
                    .as_ref()
                    .expect("menu-bar item initialized")
                    .clone(),
            );
            *self.ivars().settings.borrow_mut() = Some(window.clone());
            window
        });
        settings.show();
    }

    fn poll_query(&self) {
        let Some(search) = self.ivars().search.borrow().clone() else {
            return;
        };
        let text = search.stringValue().to_string();
        if text == *self.ivars().query.borrow() {
            return;
        }
        *self.ivars().query.borrow_mut() = text.clone();
        self.ivars().following_newest.set(false);
        self.refresh_results();
    }

    fn refresh_results(&self) { self.reload_results(false); }

    fn reload_results(&self, keep: bool) {
        let selected = if keep { self.ivars().table.borrow().as_ref().and_then(|t| self.ivars().rows.borrow().get(t.selectedRow() as usize).map(|h| h.id.clone())) } else { None };
        let origin = self.ivars().list_scroll.borrow().as_ref().map(|s| s.contentView().bounds().origin);
        let text = self.ivars().query.borrow().clone();
        let kind = match self.ivars().filter_index.get() {
            1 => Some("text"),
            2 => Some("link"),
            3 => Some("image"),
            4 => Some("file"),
            _ => None,
        };
        let hits = if kind.is_some() {
            self.ivars().store.borrow().filtered(&text, if self.is_image_grid() { self.ivars().grid_limit.get() } else { 200 }, kind)
        } else if text.trim().is_empty() {
            self.ivars().recent.borrow().clone()
        } else {
            self.ivars().store.borrow().search(&text, 80)
        };
        let row = selected.as_ref().and_then(|id| hits.iter().position(|h| &h.id == id)).unwrap_or(0) as isize;
        *self.ivars().rows.borrow_mut() = hits;
        if let Some(table) = self.ivars().table.borrow().as_ref() {
            table.reloadData();
        }
        self.select_row(row);
        self.layout();
        if keep {
            if let (Some(origin), Some(scroll)) = (origin, self.ivars().list_scroll.borrow().as_ref()) {
                scroll.contentView().scrollToPoint(origin); scroll.reflectScrolledClipView(&scroll.contentView());
            }
        }
    }

    fn poll_ocr(&self) {
        let mut updated = false;
        while let Ok(result) = self.ivars().ocr.results.try_recv() {
            self.ivars().ocr_pending.borrow_mut().remove(&result.id);
            if let Err(error) = self.ivars().store.borrow_mut().finish_ocr(&result) {
                eprintln!("clip: could not save OCR result: {error}");
            } else {
                updated = true;
            }
        }
        if updated {
            self.show_selected();
            if !self.ivars().query.borrow().is_empty() {
                self.reload_results(true);
            }
        }
        let now = Instant::now();
        if now < self.ivars().ocr_scan_at.get() {
            return;
        }
        self.ivars().ocr_scan_at.set(now + Duration::from_secs(1));
        let jobs = match self.ivars().store.borrow().pending_ocr() {
            Ok(jobs) => jobs,
            Err(error) => {
                eprintln!("clip: could not read OCR queue: {error}");
                return;
            }
        };
        for job in jobs {
            if self.ivars().ocr_pending.borrow().contains(&job.id) {
                continue;
            }
            let id = job.id.clone();
            if self.ivars().ocr.submit(job).is_ok() {
                self.ivars().ocr_pending.borrow_mut().insert(id);
            }
        }
    }

    fn poll_browser_source(&self) {
        let mut updated = false;
        while let Ok(result) = self.ivars().browser_source.results.try_recv() {
            if !crate::settings::browser_capture_enabled()
                || result.captured_at.elapsed() > Duration::from_millis(1500)
                || NSPasteboard::generalPasteboard().changeCount() != result.change { continue; }
            match self.ivars().store.borrow().finish_origin(&result.entry_id, &result.token, &result.url, &result.title) {
                Ok(true) => updated = true,
                Ok(false) => (),
                Err(error) => eprintln!("clip: could not save source-page metadata: {error}"),
            }
        }
        if updated && self.isVisible() { self.reload_results(true); }
    }

    fn poll_links(&self) {
        let mut changed = false;
        while self.ivars().links.results.try_recv().is_ok() { changed = true; }
        if changed {
            *self.ivars().recent.borrow_mut() = self.ivars().store.borrow().recent(200);
            if self.isVisible() { self.reload_results(true); }
        }
    }

    fn poll_thumbnails(&self) {
        let grid_changed = self.ivars().grid_images.borrow_mut().poll();
        if grid_changed && self.isVisible() && self.is_image_grid() && !self.ivars().previewing.get() { self.render_grid(); }
        let changed = self.ivars().thumbnails.borrow_mut().poll() | self.ivars().app_icons.borrow_mut().poll();
        let hero_changed = self.ivars().link_images.borrow_mut().poll();
        if hero_changed && self.isVisible() && self.ivars().preview_kind.get() == 4 { self.show_selected(); }
        if changed && self.isVisible() && !self.ivars().previewing.get() {
            self.refresh_thumbnail_rows();
        }
    }

    fn refresh_thumbnail_rows(&self) {
        if self.is_image_grid() && !self.ivars().previewing.get() { self.render_grid(); return; }
        let Some(table) = self.ivars().table.borrow().clone() else {
            return;
        };
        let selected = table.selectedRow();
        let rows = table.rowsInRect(table.visibleRect());
        if rows.length > 0 {
            table.reloadDataForRowIndexes_columnIndexes(
                &NSIndexSet::indexSetWithIndexesInRange(rows),
                &NSIndexSet::indexSetWithIndex(0),
            );
            if selected >= 0 {
                self.select_row(selected);
            }
        }
    }

    fn select_row(&self, row: isize) {
        let Some(table) = self.ivars().table.borrow().clone() else {
            return;
        };
        let n = self.ivars().rows.borrow().len() as isize;
        if n == 0 || row < 0 || row >= n {
            self.show_selected();
            return;
        }
        let indexes = NSIndexSet::indexSetWithIndex(row as usize);
        table.selectRowIndexes_byExtendingSelection(&indexes, false);
        table.scrollRowToVisible(row);
        self.show_selected();
    }

    fn show_selected(&self) {
        if self.is_image_grid() && !self.ivars().previewing.get() { self.render_grid(); return; }
        let row = self
            .ivars()
            .table
            .borrow()
            .as_ref()
            .map(|t| t.selectedRow())
            .unwrap_or(-1);
        let id = self
            .ivars()
            .rows
            .borrow()
            .get(row as usize)
            .map(|h| h.id.clone());
        let Some(id) = id else {
            self.ivars().has_origin.set(false);
            if let Some(video) = self.ivars().video.borrow().as_ref() { video.load(None, false); }
            if let Some(text) = self.ivars().text.borrow().as_ref() {
                text.setString(ns_string!("No matching entries"));
            }
            if let Some(image) = self.ivars().image.borrow().as_ref() {
                image.setImage(None);
                image.setHidden(true);
            }
            if let Some(document) = self.ivars().document.borrow().as_ref() {
                document.setHidden(true);
            }
            if let Some(scroll) = self.ivars().text_scroll.borrow().as_ref() {
                scroll.setHidden(false);
            }
            for (row, key, value) in self.ivars().info.borrow().iter() {
                row.setHidden(true);
                key.setStringValue(ns_string!(""));
                value.setStringValue(ns_string!(""));
            }
            if let Some(meta) = self.ivars().meta.borrow().as_ref() {
                meta.setHidden(true);
            }
            self.ivars().preview_kind.set(0);
            self.layout();
            return;
        };
        let Some(preview) = self.ivars().store.borrow().preview(&id) else {
            return;
        };
        if let Some(meta) = self.ivars().meta.borrow().as_ref() {
            meta.setHidden(false);
        }
        for (row, _, _) in self.ivars().info.borrow().iter() {
            row.setHidden(false);
        }
        self.ivars().has_origin.set(!preview.source_url.is_empty());
        let link = if preview.kind == "link" { self.ivars().store.borrow().link(&id) } else { None };
        if let Some(link) = link.as_ref() {
            self.ivars().links.prioritize(&id, &link.url);
            let image = if link.image_path.is_empty() { None } else { self.ivars().link_images.borrow_mut().get(std::path::Path::new(&link.image_path)) };
            if let Some(card) = self.ivars().link_card.borrow_mut().as_mut() { card.set(link, image.as_deref()); }
        }
        let is_video = preview.file_path.as_ref().is_some_and(|p| p.exists() && crate::video::is_video(p));
        if let Some(video) = self.ivars().video.borrow().as_ref() {
            video.load(preview.file_path.as_deref().filter(|_| is_video), self.isVisible());
        }
        let is_document = !is_video && preview.image_path.is_none()
            && preview.file_path.as_ref().is_some_and(|p| p.exists())
            && self.ivars().document.borrow().is_some();
        self.ivars().preview_kind.set(if link.is_some() {
            4
        } else if is_video {
            3
        } else if is_document {
            2
        } else if preview.image_path.is_some() {
            1
        } else {
            0
        });
        if let Some(document) = self.ivars().document.borrow().as_ref() {
            if let Some(path) = preview.file_path.as_ref().filter(|_| is_document) {
                let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
                unsafe {
                    document.setPreviewItem(Some(ProtocolObject::from_ref(&*url)));
                }
            }
            document.setHidden(!is_document);
        }
        if let Some(scroll) = self.ivars().text_scroll.borrow().as_ref() {
            scroll.setHidden(is_document || is_video || link.is_some());
        }
        self.layout();
        if let Some(text) = self.ivars().text.borrow().as_ref() {
            text.setString(&NSString::from_str(&preview.text));
        }
        if let Some(image) = self.ivars().image.borrow().as_ref() {
            let path = preview.image_path.clone().or(preview.file_path.clone());
            if let Some(path) = path.filter(|_| !is_document && !is_video && link.is_none()) {
                if preview.image_path.is_some() {
                    image.setImage(
                        NSImage::initWithContentsOfFile(
                            NSImage::alloc(),
                            &NSString::from_str(&path.display().to_string()),
                        )
                        .as_deref(),
                    );
                } else {
                    image.setImage(Some(
                        &NSWorkspace::sharedWorkspace()
                            .iconForFile(&NSString::from_str(&path.display().to_string())),
                    ));
                }
                image.setHidden(self.ivars().previewing.get());
            } else {
                image.setImage(None);
                image.setHidden(true);
            }
        }
        let mut values = vec![("Source", preview.source.clone())];
        if !preview.source_url.is_empty() {
            values.push(("Page", preview.source_title.clone()));
            values.push(("Page URL", preview.source_url.clone()));
        }
        values.extend([
            ("Type", preview.kind.clone()),
            ("Copied", store::format_when(&preview.created_at)),
            ("Characters", preview.text.chars().count().to_string()),
            (
                "Size",
                preview
                    .bytes
                    .map(|n| format!("{n} bytes"))
                    .unwrap_or_else(|| format!("{} bytes", preview.text.len())),
            ),
        ]);
        for ((_, key, value), (name, data)) in self.ivars().info.borrow().iter().zip(values) {
            key.setStringValue(&NSString::from_str(name));
            value.setStringValue(&NSString::from_str(&data));
            value.setToolTip(Some(&NSString::from_str(&data)));
        }
    }

    fn move_selection(&self, delta: isize) {
        self.ivars().following_newest.set(false);
        let current = self
            .ivars()
            .table
            .borrow()
            .as_ref()
            .map(|t| t.selectedRow())
            .unwrap_or(0);
        let next = (current + delta).max(0);
        if self.is_image_grid() { self.ensure_grid_row(next as usize); }
        self.select_row(next);
    }

    fn focus_preview(&self) {
        self.ivars().following_newest.set(false);
        if self.ivars().previewing.get() || self.ivars().rows.borrow().is_empty() {
            return;
        }
        if let Some(table) = self.ivars().table.borrow().as_ref() {
            if let Some(hit) = self.ivars().rows.borrow().get(table.selectedRow() as usize) {
                if let Some(title) = self.ivars().preview_title.borrow().as_ref() {
                    title.setStringValue(&NSString::from_str(&hit.title.replace('\n', " ")));
                }
            }
        }
        self.ivars().previewing.set(true);
        if self.is_image_grid() { self.show_selected(); }
        if let (Some(zoom), Some(image), Some(large_image)) = (
            self.ivars().image_zoom.borrow().as_ref(),
            self.ivars().image.borrow().as_ref(),
            self.ivars().zoom_image.borrow().as_ref(),
        ) {
            large_image.setImage(image.image().as_deref());
            zoom.fit();
        }
        self.resize_for_preview(true);
        self.layout();
        if matches!(self.ivars().preview_kind.get(), 1 | 3 | 4) {
            self.makeFirstResponder(None);
            return;
        }
        if self.ivars().preview_kind.get() == 2 {
            if let Some(document) = self.ivars().document.borrow().as_ref() {
                self.makeFirstResponder(Some(document));
            }
            return;
        }
        if let Some(text) = self.ivars().text.borrow().as_ref() {
            self.makeFirstResponder(Some(text));
        }
    }

    fn focus_search(&self) {
        self.ivars().grid_navigation.set(false);
        self.ivars().previewing.set(false);
        self.resize_for_preview(false);
        self.layout();
        self.makeKeyAndOrderFront(None);
        NSApplication::sharedApplication(self.mtm()).activate();
        if let Some(search) = self.ivars().search.borrow().as_ref() {
            self.makeFirstResponder(Some(search));
        }
    }

    fn list_is_focused(&self) -> bool {
        if self.is_image_grid() { return self.ivars().grid_navigation.get(); }
        self.ivars().table.borrow().as_ref().is_some_and(|table| {
            self.firstResponder().is_some_and(|responder| {
                Retained::as_ptr(&responder).cast::<AnyObject>()
                    == Retained::as_ptr(table).cast::<AnyObject>()
            })
        })
    }

    fn toggle_mark(&self) {
        self.ivars().following_newest.set(false);
        let row = self
            .ivars()
            .table
            .borrow()
            .as_ref()
            .map(|t| t.selectedRow())
            .unwrap_or(-1);
        let id = self
            .ivars()
            .rows
            .borrow()
            .get(row as usize)
            .map(|hit| hit.id.clone());
        if let Some(id) = id {
            {
                let mut marked = self.ivars().marked.borrow_mut();
                if !marked.remove(&id) {
                    marked.insert(id);
                }
            }
            self.reload_marks();
        }
    }

    fn reload_marks(&self) {
        if self.is_image_grid() && !self.ivars().previewing.get() { self.render_grid(); return; }
        if let Some(table) = self.ivars().table.borrow().as_ref() {
            let row = table.selectedRow();
            table.reloadData();
            if row >= 0 {
                table.selectRowIndexes_byExtendingSelection(
                    &NSIndexSet::indexSetWithIndex(row as usize),
                    false,
                );
            }
        }
    }

    // The list dissolves at an edge only while more rows lie beyond it.
    fn update_list_fade(&self) {
        const FADE: f64 = 36.0;
        let list = self.ivars().list_scroll.borrow();
        let Some(list) = list.as_ref() else {
            return;
        };
        if list.isHidden() {
            return;
        }
        let clip = list.contentView();
        let visible = clip.bounds();
        let Some(document) = list.documentView() else {
            return;
        };
        let content_h = document.frame().size.height;
        let top = visible.origin.y.clamp(0.0, FADE);
        let bottom = (content_h - visible.origin.y - visible.size.height).clamp(0.0, FADE);
        let state = (top.round() as i32, bottom.round() as i32);
        if state == self.ivars().fade_state.get() {
            return;
        }
        self.ivars().fade_state.set(state);
        design::edge_fade(list, list.frame().size, top, bottom);
    }

    fn paste_selected(&self) {
        if self.ivars().pasting.get() {
            return;
        }
        // A copy may land between the last timer tick and Return.
        self.poll_query();
        self.poll_pasteboard();
        let row = self
            .ivars()
            .table
            .borrow()
            .as_ref()
            .map(|t| t.selectedRow())
            .unwrap_or(-1);
        let id = self
            .ivars()
            .rows
            .borrow()
            .get(row as usize)
            .map(|h| h.id.clone());
        let mut ids = self.ivars().marked.borrow().clone();
        if ids.is_empty() {
            if let Some(id) = id {
                ids.insert(id);
            }
        }
        let previews = match self.ivars().store.borrow().selected_previews(&ids) {
            Ok(previews) => previews,
            Err(error) => {
                eprintln!("clip: cannot paste selection: {error}");
                return;
            }
        };
        let mut plan = crate::selection::paste_plan(previews);
        let Some(first) = plan.pop_front() else {
            return;
        };
        if !self.write_preview(&first) {
            return;
        }
        *self.ivars().paste_queue.borrow_mut() = plan;
        self.ivars().pasting.set(true);
        self.ivars().marked.borrow_mut().clear();
        self.reload_marks();
        let pid = self.ivars().prev_pid.get();
        self.hide_panel();
        if let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid) {
            app.activateWithOptions(NSApplicationActivationOptions::ActivateIgnoringOtherApps);
        }
        self.schedule_paste(0.08, objc2::sel!(pasteNow:));
    }

    fn write_preview(&self, preview: &store::Preview) -> bool {
        let pb = NSPasteboard::generalPasteboard();
        if let Some(path) = preview.image_path.as_ref() {
            if let Ok(bytes) = std::fs::read(path) {
                let data = objc2_foundation::NSData::from_vec(bytes);
                let data_type = if path
                    .extension()
                    .is_some_and(|ext| ext == "tiff" || ext == "tif")
                {
                    unsafe { NSPasteboardTypeTIFF }
                } else {
                    unsafe { NSPasteboardTypePNG }
                };
                pb.clearContents();
                if !pb.setData_forType(Some(&data), data_type) {
                    return false;
                }
                if let Some(file) = preview.file_path.as_ref().filter(|p| p.exists()) {
                    let url = NSURL::fileURLWithPath(&NSString::from_str(&file.to_string_lossy()));
                    if let Some(url_string) = url.absoluteString() {
                        pb.setString_forType(&url_string, unsafe { NSPasteboardTypeFileURL });
                    }
                }
            } else {
                eprintln!("clip: selected image is unavailable");
                return false;
            }
        } else if let Some(path) = preview.file_path.as_ref() {
            if !path.exists() {
                eprintln!("clip: selected file is unavailable");
                return false;
            }
            let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
            let Some(url_string) = url.absoluteString() else {
                return false;
            };
            pb.clearContents();
            if !pb.setString_forType(&url_string, unsafe { NSPasteboardTypeFileURL }) {
                return false;
            }
        } else {
            pb.clearContents();
            if !pb.setString_forType(&NSString::from_str(&preview.text), unsafe {
                NSPasteboardTypeString
            }) {
                return false;
            }
        }
        self.ivars().ignore_change.set(pb.changeCount());
        *self.ivars().current_paste_ids.borrow_mut() = preview.entry_ids.clone();
        true
    }

    fn schedule_paste(&self, delay: f64, selector: objc2::runtime::Sel) {
        if let Some(timer) = self.ivars().paste_timer.borrow_mut().take() {
            timer.invalidate();
        }
        let timer = unsafe {
            NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(
                delay, self, selector, None, false,
            )
        };
        *self.ivars().paste_timer.borrow_mut() = Some(timer);
    }

    fn cancel_paste(&self) {
        self.ivars().pasting.set(false);
        self.ivars().current_paste_ids.borrow_mut().clear();
        self.ivars().paste_queue.borrow_mut().clear();
        if let Some(timer) = self.ivars().paste_timer.borrow_mut().take() {
            timer.invalidate();
        }
    }

    fn paste_target_unchanged(&self) -> bool {
        self.ivars().pasting.get()
            && NSWorkspace::sharedWorkspace()
                .frontmostApplication()
                .is_some_and(|app| app.processIdentifier() == self.ivars().prev_pid.get())
            && NSPasteboard::generalPasteboard().changeCount() == self.ivars().ignore_change.get()
    }

    fn deliver_paste(&self) {
        if !self.paste_target_unchanged() {
            self.cancel_paste();
            return;
        }
        if !paste::accessibility_trusted() {
            paste::post_paste();
            self.cancel_paste();
            return;
        }
        if paste::post_paste() {
            if let Err(error) = self.ivars().store.borrow().record_paste(&self.ivars().current_paste_ids.borrow()) {
                eprintln!("clip: could not update paste recency: {error}");
            }
            *self.ivars().recent.borrow_mut() = self.ivars().store.borrow().recent(200);
        }
        if self.ivars().paste_queue.borrow().is_empty() {
            self.cancel_paste();
        } else {
            // Mixed/media selections require distinct native paste operations.
            self.schedule_paste(0.25, objc2::sel!(pasteNext:));
        }
    }

    fn advance_paste(&self) {
        if !self.paste_target_unchanged() {
            self.cancel_paste();
            return;
        }
        let next = self.ivars().paste_queue.borrow_mut().pop_front();
        if let Some(preview) = next {
            if self.write_preview(&preview) {
                self.schedule_paste(0.05, objc2::sel!(pasteNow:));
            } else {
                self.cancel_paste();
            }
        } else {
            self.cancel_paste();
        }
    }

    fn poll_pasteboard(&self) {
        let pb = NSPasteboard::generalPasteboard();
        let count = pb.changeCount();
        if count == self.ivars().ignore_change.get() {
            return;
        }
        let (source, bundle, app_path, browser_context) = front_app();
        if matches!(
            bundle.as_str(),
            "com.apple.keychainaccess" | "com.apple.Passwords" | "com.apple.passwordmanager"
        ) {
            return;
        }
        let source = if source.is_empty() {
            None
        } else {
            Some(source)
        };
        let mut capture = self.ivars().capture.borrow_mut();
        if !capture.begin(count, source.clone()) {
            return;
        }
        if capture.source_path.is_none() && capture.source == source { capture.source_path = app_path; }
        if capture.browser_context.is_none() && capture.source == source { capture.browser_context = browser_context; }
        let payload = capture.read(&pb);
        // A provider can replace the clipboard while rendering promised data.
        if pb.changeCount() != count {
            return;
        }
        let source = capture.source.clone();
        let source_path = capture.source_path.clone().unwrap_or_default();
        let browser_context = capture.browser_context.clone();
        let captured_at = capture.captured_at;
        drop(capture);
        let mut captured = false;
        if let Some(text) = payload.text {
            self.ivars()
                .store
                .borrow_mut()
                .insert_text(&text, source.as_deref());
            let identity = self.ivars().store.borrow().record_text_source(&text, source.as_deref().unwrap_or(""), &source_path);
            if crate::settings::browser_capture_enabled() {
                if let (Some((entry_id, token)), Some(context), Some(captured_at)) = (identity, browser_context, captured_at) {
                    self.ivars().browser_source.submit(crate::browser_source::Job { entry_id, token, change: count, context, captured_at });
                }
            }
            captured = true;
        }
        let file_path = payload
            .file_url
            .map(|file| percent_decode(file.trim_start_matches("file://")));
        let file_path = file_path.as_deref().map(std::path::Path::new);
        if let Some((bytes, ext)) = payload.image {
            self.ivars().store.borrow_mut().insert_image_with_file(
                &bytes,
                ext,
                file_path,
                source.as_deref(),
            );
            captured = true;
        } else if let Some(path) = file_path {
            self.ivars()
                .store
                .borrow_mut()
                .insert_file(path, source.as_deref());
            captured = true;
        }
        if !captured {
            return;
        }
        // A duplicate also changes its recency.
        {
            let recent = self.ivars().store.borrow().recent(200);
            *self.ivars().recent.borrow_mut() = recent;
            // The untouched latest-clip view follows copies (including OCR).
            // Keep deliberate browsing/search/preview snapshots stable.
            if !self.isVisible() || (
                self.ivars().following_newest.get()
                    && self.ivars().filter_index.get() == 0
                    && self.ivars().query.borrow().trim().is_empty()
                    && !self.ivars().previewing.get()
                    && self.ivars().marked.borrow().is_empty()
                    && !self.ivars().pasting.get()
            ) { self.refresh_results(); }
        }
    }

    fn handle_key(&self, event: &NSEvent) -> bool {
        if !self.isVisible() {
            return false;
        }
        let plain = !event.modifierFlags().intersects(
            objc2_app_kit::NSEventModifierFlags::Command
                | objc2_app_kit::NSEventModifierFlags::Control
                | objc2_app_kit::NSEventModifierFlags::Option,
        );
        if matches!(event.keyCode(), 115 | 116 | 119 | 121) {
            self.ivars().following_newest.set(false);
        }
        if plain && self.is_image_grid() && !self.ivars().previewing.get() {
            match event.keyCode() {
                123 | 124 => {
                    let current = self.selected_grid_row();
                    let right = event.keyCode() == 124;
                    if right { self.ensure_grid_row(current + crate::image_grid::ROWS); }
                    let next = crate::image_grid::horizontal(current, right, self.ivars().rows.borrow().len());
                    self.select_row(next as isize);
                    self.focus_grid();
                    return true;
                }
                116 | 121 => { self.move_grid_page(event.keyCode() == 121); return true; }
                49 if self.list_is_focused() => { self.focus_preview(); return true; }
                _ => (),
            }
        }
        if plain && !self.ivars().previewing.get() && self.list_is_focused() {
            if let Some(chars) = event.charactersIgnoringModifiers() {
                let chars = chars.to_string();
                if chars.eq_ignore_ascii_case("x") {
                    if !event.isARepeat() {
                        self.toggle_mark();
                    }
                    return true;
                }
                if chars
                    .chars()
                    .any(|c| !c.is_control() && !(0xf700..=0xf8ff).contains(&(c as u32)))
                {
                    self.focus_search();
                    return false;
                }
            }
        }
        if plain && event.keyCode() == 49 && self.ivars().previewing.get() && self.ivars().preview_kind.get() == 3 {
            if !event.isARepeat() {
                if let Some(video) = self.ivars().video.borrow().as_ref() { video.toggle(); }
            }
            return true;
        }
        match event.keyCode() {
            53 => {
                if self.ivars().previewing.get() {
                    self.focus_search();
                } else {
                    if !self.ivars().marked.borrow().is_empty() {
                        self.ivars().marked.borrow_mut().clear();
                        self.reload_marks();
                    } else {
                        self.hide_panel();
                    }
                }
                true
            }
            36 | 76 => {
                self.paste_selected();
                true
            }
            124 => {
                self.focus_preview();
                true
            }
            123 => {
                self.focus_search();
                true
            }
            125 => {
                if self.ivars().previewing.get() {
                    return false;
                }
                self.move_selection(1);
                if self.is_image_grid() { self.focus_grid(); return true; }
                if let Some(table) = self.ivars().table.borrow().as_ref() {
                    self.makeFirstResponder(Some(table));
                }
                true
            }
            126 => {
                if self.ivars().previewing.get() {
                    return false;
                }
                self.move_selection(-1);
                if self.is_image_grid() { self.focus_grid(); return true; }
                if let Some(table) = self.ivars().table.borrow().as_ref() {
                    self.makeFirstResponder(Some(table));
                }
                true
            }
            _ => false,
        }
    }
}

fn front_app() -> (String, String, Option<String>, Option<crate::browser_source::Context>) {
    let Some(app) = NSWorkspace::sharedWorkspace().frontmostApplication() else {
        return (String::new(), String::new(), None, None);
    };
    let name = app
        .localizedName()
        .map(|s| s.to_string())
        .unwrap_or_default();
    let bundle = app
        .bundleIdentifier()
        .map(|s| s.to_string())
        .unwrap_or_default();
    let path = app.bundleURL().and_then(|u| u.path()).map(|s| s.to_string());
    let context = if crate::browser_source::supports(&bundle) {
        app.launchDate().map(|date| crate::browser_source::Context { pid: app.processIdentifier(), bundle: bundle.clone(), launched: date.timeIntervalSince1970() })
    } else { None };
    (name, bundle, path, context)
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(v) = u8::from_str_radix(&input[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn run() {
    let mtm = MainThreadMarker::new().expect("main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    let main_menu = objc2_app_kit::NSMenu::new(mtm);
    let app_item = objc2_app_kit::NSMenuItem::new(mtm);
    let app_menu = objc2_app_kit::NSMenu::new(mtm);
    let settings_item = unsafe {
        app_menu.addItemWithTitle_action_keyEquivalent(
            ns_string!("Settings…"),
            Some(objc2::sel!(showSettings:)),
            ns_string!(","),
        )
    };
    unsafe {
        app_menu.addItemWithTitle_action_keyEquivalent(
            ns_string!("Quit Clipglass"),
            Some(objc2::sel!(terminate:)),
            ns_string!("q"),
        );
    }
    app_item.setSubmenu(Some(&app_menu));
    main_menu.addItem(&app_item);
    let edit_item = objc2_app_kit::NSMenuItem::new(mtm);
    edit_item.setTitle(ns_string!("Edit"));
    let edit_menu =
        objc2_app_kit::NSMenu::initWithTitle(objc2_app_kit::NSMenu::alloc(mtm), ns_string!("Edit"));
    for (title, action, key) in [
        ("Cut", objc2::sel!(cut:), "x"),
        ("Copy", objc2::sel!(copy:), "c"),
        ("Paste", objc2::sel!(paste:), "v"),
        ("Select All", objc2::sel!(selectAll:), "a"),
    ] {
        // A nil target routes these standard actions through the responder chain.
        unsafe {
            edit_menu.addItemWithTitle_action_keyEquivalent(
                &NSString::from_str(title),
                Some(action),
                &NSString::from_str(key),
            );
        }
    }
    edit_item.setSubmenu(Some(&edit_menu));
    main_menu.addItem(&edit_item);
    app.setMainMenu(Some(&main_menu));

    let data_dir = store::data_dir();
    let existing_install = data_dir.join("history.db").exists();
    let initial = if existing_install {
        crate::shortcuts::Config::legacy(paste::keycode_for_char('.').unwrap_or(47))
    } else {
        crate::shortcuts::Config::defaults(paste::keycode_for_char('v').unwrap_or(9))
    };
    let shortcuts = Rc::new(RefCell::new(
        crate::shortcuts::Service::open(data_dir.join("shortcuts.conf"), initial).unwrap_or_else(
            |error| {
                eprintln!("clip: shortcut initialization failed: {error}");
                std::process::exit(1);
            },
        ),
    ));
    let store = Store::open().unwrap_or_else(|e| {
        eprintln!("clip: {e}");
        std::process::exit(1);
    });
    let panel = ClipPanel::new(mtm, store, shortcuts.clone());
    unsafe {
        settings_item.setTarget(Some(&panel));
    }
    // Keep Settings discoverable even when a global shortcut is unavailable.
    let status = objc2_app_kit::NSStatusBar::systemStatusBar()
        .statusItemWithLength(objc2_app_kit::NSVariableStatusItemLength);
    if let Some(button) = status.button(mtm) {
        if let Some(image) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            ns_string!("doc.on.clipboard"),
            Some(ns_string!("Clipglass")),
        ) {
            image.setTemplate(true);
            button.setImage(Some(&image));
        } else {
            button.setTitle(ns_string!("Clipglass"));
        }
        button.setToolTip(Some(ns_string!("Clipglass")));
    }
    let status_menu = objc2_app_kit::NSMenu::new(mtm);
    for (title, selector, key) in [
        ("Open Clipboard History", objc2::sel!(showHistory:), ""),
        ("Open Images", objc2::sel!(showImages:), ""),
        ("Settings…", objc2::sel!(showSettings:), ","),
    ] {
        let item = unsafe {
            status_menu.addItemWithTitle_action_keyEquivalent(
                &NSString::from_str(title),
                Some(selector),
                &NSString::from_str(key),
            )
        };
        unsafe {
            item.setTarget(Some(&panel));
        }
    }
    unsafe {
        status_menu.addItemWithTitle_action_keyEquivalent(
            ns_string!("Quit Clipglass"),
            Some(objc2::sel!(terminate:)),
            ns_string!("q"),
        );
    }
    status.setMenu(Some(&status_menu));
    status.setVisible(crate::settings::menu_bar_icon_visible());
    eprintln!("clip: menu-bar icon visible: {}", status.isVisible());
    *panel.ivars().status_item.borrow_mut() = Some(status);
    if let Some(error) = shortcuts.borrow().issue.as_ref() {
        eprintln!("clip: {error}");
    }
    eprintln!(
        "clip: shortcuts loaded; paste keycode {}",
        paste::paste_keycode()
    );
    eprintln!(
        "clip: Accessibility trusted: {}",
        paste::accessibility_trusted()
    );

    let panel_for_keys = panel.clone();
    let block = RcBlock::new(move |event: std::ptr::NonNull<NSEvent>| -> *mut NSEvent {
        let event_ref = unsafe { event.as_ref() };
        if event_ref.r#type() == objc2_app_kit::NSEventType::LeftMouseDown {
            if event_ref.window(panel_for_keys.mtm()).is_some_and(|window| window.windowNumber() == panel_for_keys.windowNumber()) {
                panel_for_keys.ivars().following_newest.set(false);
            }
            return event.as_ptr();
        }
        if event_ref.r#type() == objc2_app_kit::NSEventType::ScrollWheel {
            if event_ref.window(panel_for_keys.mtm()).is_some_and(|window| window.windowNumber() == panel_for_keys.windowNumber()) {
                panel_for_keys.ivars().following_newest.set(false);
            }
            return if panel_for_keys.handle_grid_scroll(event_ref) { std::ptr::null_mut() } else { event.as_ptr() };
        }
        let settings = panel_for_keys.ivars().settings.borrow().clone();
        if settings
            .as_ref()
            .is_some_and(|window| window.handle_key(event_ref))
        {
            return std::ptr::null_mut();
        }
        if crate::settings::is_settings_key(event_ref) {
            panel_for_keys.show_settings();
            return std::ptr::null_mut();
        }
        if panel_for_keys.handle_key(event_ref) {
            std::ptr::null_mut()
        } else {
            event.as_ptr()
        }
    });
    let block: &'static RcBlock<dyn Fn(std::ptr::NonNull<NSEvent>) -> *mut NSEvent> =
        Box::leak(Box::new(block));
    unsafe {
        NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown | NSEventMask::ScrollWheel | NSEventMask::LeftMouseDown, block);
    }

    unsafe {
        let _timer = NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(
            0.05,
            &panel,
            objc2::sel!(tick:),
            None,
            true,
        );
        std::mem::forget(_timer);
    }

    if !existing_install || std::env::args().any(|arg| arg == "--show") {
        panel.show_panel();
    }
    app.run();
}
