#![cfg(target_os = "macos")]
#![allow(deprecated, unexpected_cfgs)]

#[macro_use]
extern crate objc;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::CStr;
use std::os::raw::c_char;
use std::ptr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use cocoa::appkit::{
    NSApp, NSApplication, NSApplicationActivationOptions, NSApplicationActivationPolicy,
    NSBackingStoreType, NSBezelStyle, NSButton, NSColor, NSEvent, NSEventModifierFlags, NSImage,
    NSImageView, NSMainMenuWindowLevel, NSMenu, NSMenuItem, NSScreen, NSStatusBar, NSStatusItem,
    NSTextField, NSVariableStatusItemLength, NSView, NSVisualEffectBlendingMode,
    NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView, NSWindow,
    NSWindowCollectionBehavior, NSWindowStyleMask, NSWindowTitleVisibility,
};
use cocoa::base::{id, nil, BOOL, NO, YES};
use cocoa::foundation::{
    NSAutoreleasePool, NSInteger, NSPoint, NSRect, NSSize, NSString, NSUInteger,
};
use objc::declare::ClassDecl;
use objc::runtime::{Class, Object, Sel};
use rusqlite::{Connection, OptionalExtension};

use pastelite_core::{
    AppState, FrontmostAppSnapshot, HistoryCaptureResult, HistoryEntryViewModel, HistoryImageInfo,
    HistoryQuery, HotkeyModifier, HotkeySpec, LaunchAgentAutoStart, MacPasteActionDispatcher,
    PasteLiteCore, SettingsUpdate, APP_BUNDLE_ID,
};

mod native_hotkey;

const APP_NAME: &str = "PasteLite";
const STATUS_TITLE: &str = "PL";
const QUICK_PASTE_WIDTH: f64 = 480.0;
const QUICK_PASTE_HEIGHT: f64 = 420.0;
const SETTINGS_WIDTH: f64 = 430.0;
const SETTINGS_HEIGHT: f64 = 290.0;
const HOTKEY_RECORD_PROMPT: &str = "Press Shortcut";
const NS_ALERT_SECOND_BUTTON_RETURN: NSInteger = 1001;
const HISTORY_CELL_IDENTIFIER: &str = "history-cell";
const HISTORY_IMAGE_VIEW_TAG: NSInteger = 1101;
const HISTORY_TITLE_LABEL_TAG: NSInteger = 1102;
const HISTORY_DETAIL_LABEL_TAG: NSInteger = 1103;

static mut APP_CONTROLLER_PTR: usize = 0;
static CLIPBOARD_MONITOR_SKIP_CHANGES: AtomicUsize = AtomicUsize::new(0);

fn main() {
    if let Err(error) = run() {
        eprintln!("{error:?}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    unsafe {
        let _pool = NSAutoreleasePool::new(nil);
        let app = NSApp();
        app.setActivationPolicy_(
            NSApplicationActivationPolicy::NSApplicationActivationPolicyAccessory,
        );
        app.finishLaunching();

        let app_controller = Box::new(AppController::bootstrap(app)?);
        let controller_ptr = Box::into_raw(app_controller);
        APP_CONTROLLER_PTR = controller_ptr as usize;

        controller().finish_launch()?;
        app.run();
    }

    Ok(())
}

struct AppController {
    app: id,
    core: PasteLiteCore,
    autostart: LaunchAgentAutoStart,
    paste_dispatcher: MacPasteActionDispatcher,
    hotkey_manager: native_hotkey::NativeHotkeyManager,
    target: id,
    _table_data_source: id,
    quick_paste_panel: id,
    quick_paste_search_field: id,
    quick_paste_table: id,
    settings_panel: id,
    hotkey_record_button: id,
    history_limit_field: id,
    _history_limit_apply_button: id,
    launch_toggle_button: id,
    clear_history_button: id,
    frontmost_app: id,
    app_state: AppState,
    preview_connection: Connection,
    thumbnail_cache: RefCell<HashMap<String, usize>>,
    is_recording_hotkey: bool,
}

impl AppController {
    unsafe fn bootstrap(app: id) -> Result<Self> {
        let core = PasteLiteCore::open_default().context("failed to open PasteLite core")?;
        let current_exe =
            std::env::current_exe().context("failed to resolve current executable")?;
        let autostart = LaunchAgentAutoStart::new(APP_NAME, current_exe);
        let app_state = core.load_app_state_with_autostart(HistoryQuery::default(), &autostart)?;
        let preview_connection = open_preview_connection(core.paths().db_path.as_path())
            .context("failed to open preview db connection")?;

        let target = make_action_target();
        let table_data_source = make_table_data_source();

        let quick_paste_panel = build_quick_paste_panel(target, table_data_source)?;
        let quick_paste_search_field = quick_paste_search_field(quick_paste_panel)?;
        let quick_paste_table = quick_paste_table(quick_paste_panel)?;

        let (
            settings_panel,
            hotkey_record_button,
            history_limit_field,
            history_limit_apply_button,
            launch_toggle_button,
            clear_history_button,
        ) = build_settings_panel(target)?;

        let mut hotkey_manager = native_hotkey::NativeHotkeyManager::new()
            .context("failed to create native hotkey manager")?;
        hotkey_manager
            .register(&app_state.resolved_hotkey.clone(), || unsafe {
                if let Err(error) = controller().toggle_quick_paste_panel() {
                    eprintln!("{error:?}");
                }
            })
            .context("failed to register global hotkey")?;

        Ok(Self {
            app,
            core,
            autostart,
            paste_dispatcher: MacPasteActionDispatcher::new(70),
            hotkey_manager,
            target,
            _table_data_source: table_data_source,
            quick_paste_panel,
            quick_paste_search_field,
            quick_paste_table,
            settings_panel,
            hotkey_record_button,
            history_limit_field,
            _history_limit_apply_button: history_limit_apply_button,
            launch_toggle_button,
            clear_history_button,
            frontmost_app: nil,
            app_state,
            preview_connection,
            thumbnail_cache: RefCell::new(HashMap::new()),
            is_recording_hotkey: false,
        })
    }

    unsafe fn finish_launch(&mut self) -> Result<()> {
        self.build_status_item()?;
        self.sync_settings_controls();
        self.refresh_history_table(None)?;
        self.start_clipboard_monitor()?;
        Ok(())
    }

    unsafe fn build_status_item(&mut self) -> Result<()> {
        let status_item =
            NSStatusBar::systemStatusBar(nil).statusItemWithLength_(NSVariableStatusItemLength);
        let button = status_item.button();
        let title = NSString::alloc(nil).init_str(STATUS_TITLE);
        let _: () = msg_send![button, setTitle: title];
        let _: () = msg_send![button, setToolTip: NSString::alloc(nil).init_str(APP_NAME)];

        let menu = NSMenu::new(nil).autorelease();
        let _: () = msg_send![menu, setAutoenablesItems: NO];

        add_menu_item(menu, "Quick Paste", sel!(openQuickPaste:), self.target);
        add_menu_item(menu, "Settings", sel!(openSettings:), self.target);
        let separator: id = NSMenuItem::separatorItem(nil);
        menu.addItem_(separator);
        add_menu_item(menu, "Quit", sel!(quitApp:), self.target);

        status_item.setMenu_(menu);
        Ok(())
    }

    unsafe fn toggle_quick_paste_panel(&mut self) -> Result<()> {
        if self.is_quick_paste_panel_presented() {
            self.hide_quick_paste_panel();
            return Ok(());
        }

        self.show_quick_paste_panel()
    }

    unsafe fn show_quick_paste_panel(&mut self) -> Result<()> {
        self.capture_frontmost_app();
        if self.is_quick_paste_panel_ordered() {
            let _: () = msg_send![self.quick_paste_panel, orderOut: nil];
        }

        let search_field = self.quick_paste_search_field;
        let _: () = msg_send![search_field, setStringValue: NSString::alloc(nil).init_str("")];
        self.refresh_history_table(Some(String::new()))?;
        self.position_quick_paste_panel();
        self.app.activateIgnoringOtherApps_(YES);
        let _: () = msg_send![self.quick_paste_panel, orderFrontRegardless];
        let _: () = msg_send![self.quick_paste_panel, makeKeyAndOrderFront: nil];
        let _: BOOL = msg_send![self.quick_paste_panel, makeFirstResponder: search_field];
        let _: () = msg_send![search_field, selectText: nil];
        select_row(self.quick_paste_table, 0);

        Ok(())
    }

    unsafe fn is_quick_paste_panel_ordered(&self) -> bool {
        let is_visible: BOOL = msg_send![self.quick_paste_panel, isVisible];
        is_visible == YES
    }

    unsafe fn is_quick_paste_panel_presented(&self) -> bool {
        if !self.is_quick_paste_panel_ordered() {
            return false;
        }

        let is_active: BOOL = msg_send![self.app, isActive];
        let is_key: BOOL = msg_send![self.quick_paste_panel, isKeyWindow];
        let is_main: BOOL = msg_send![self.quick_paste_panel, isMainWindow];
        is_active == YES && (is_key == YES || is_main == YES)
    }

    unsafe fn open_settings_panel(&mut self) {
        self.cancel_hotkey_recording();
        let _: () = msg_send![self.settings_panel, center];
        let _: () = msg_send![self.settings_panel, makeKeyAndOrderFront: nil];
        self.app.activateIgnoringOtherApps_(YES);
    }

    unsafe fn hide_quick_paste_panel(&mut self) {
        let _: () = msg_send![self.quick_paste_panel, orderOut: nil];
    }

    unsafe fn refresh_history_table(&mut self, search_text: Option<String>) -> Result<()> {
        if let Some(search_text) = search_text {
            self.app_state.history_query.search_text = if search_text.trim().is_empty() {
                None
            } else {
                Some(search_text)
            };
            self.app_state.history_query.offset = 0;
            self.app_state.history_query.limit =
                self.app_state.settings.history_max_items.max(1) as usize;
        }

        self.app_state.refresh_history(&self.core)?;
        self.prune_thumbnail_cache();
        let _: () = msg_send![self.quick_paste_table, reloadData];
        if !self.app_state.history_items.is_empty() {
            select_row(self.quick_paste_table, 0);
        }
        Ok(())
    }

    unsafe fn quick_paste_row_activated(&mut self) -> Result<()> {
        let clicked_row: NSInteger = msg_send![self.quick_paste_table, clickedRow];
        if clicked_row < 0 {
            return Ok(());
        }

        self.paste_history_at_index(clicked_row as usize)
    }

    unsafe fn paste_selected_row(&mut self) -> Result<()> {
        let selected_row: NSInteger = msg_send![self.quick_paste_table, selectedRow];
        if selected_row < 0 {
            return Ok(());
        }
        self.paste_history_at_index(selected_row as usize)
    }

    unsafe fn move_selection(&mut self, delta: isize) {
        let len = self.app_state.history_items.len();
        if len == 0 {
            return;
        }

        let current: NSInteger = msg_send![self.quick_paste_table, selectedRow];
        let next_index = if current < 0 {
            0
        } else {
            (current as isize + delta).clamp(0, (len - 1) as isize) as usize
        };
        select_row(self.quick_paste_table, next_index);
        let _: () = msg_send![self.quick_paste_table, scrollRowToVisible: next_index as NSInteger];
    }

    unsafe fn paste_history_at_index(&mut self, index: usize) -> Result<()> {
        let entry = self
            .app_state
            .history_items
            .get(index)
            .cloned()
            .ok_or_else(|| anyhow!("history index out of range"))?;

        if !macos_accessibility_client::accessibility::application_is_trusted_with_prompt() {
            show_alert(
                "Accessibility Permission Required",
                "PasteLite needs Accessibility permission to trigger automatic paste.",
            );
            return Ok(());
        }

        self.hide_quick_paste_panel();
        self.activate_frontmost_app();
        note_self_clipboard_write();

        match entry.image {
            Some(HistoryImageInfo { full_res_path, .. }) => {
                self.core
                    .paste_image_file(&self.paste_dispatcher, full_res_path.clone())
                    .with_context(|| {
                        format!("failed to paste image `{}`", full_res_path.display())
                    })?;
            }
            None => {
                let text = entry
                    .value
                    .clone()
                    .or(entry.title.clone())
                    .unwrap_or_default();
                self.core.paste_text(&self.paste_dispatcher, text)?;
            }
        }

        Ok(())
    }

    unsafe fn search_changed(&mut self) -> Result<()> {
        let search = text_value(self.quick_paste_search_field);
        self.refresh_history_table(Some(search))
    }

    unsafe fn sync_settings_controls(&mut self) {
        let hotkey_title = self.app_state.settings.quick_paste_hotkey.display_macos();
        let _: () = msg_send![
          self.hotkey_record_button,
          setTitle: NSString::alloc(nil).init_str(&hotkey_title)
        ];

        let limit_text = self.app_state.settings.history_max_items.to_string();
        let _: () = msg_send![
          self.history_limit_field,
          setStringValue: NSString::alloc(nil).init_str(&limit_text)
        ];

        let state = if self.app_state.settings.launch_at_login {
            1
        } else {
            0
        };
        let _: () = msg_send![self.launch_toggle_button, setState: state];
        let _: () = msg_send![
          self.clear_history_button,
          setToolTip: NSString::alloc(nil).init_str("Deletes all saved clipboard items and cached images.")
        ];
    }

    unsafe fn save_history_limit(&mut self) -> Result<()> {
        let raw_value = text_value(self.history_limit_field);
        let parsed = raw_value.trim().parse::<i32>().unwrap_or(100).clamp(1, 300);

        let settings = self.core.update_settings_with_autostart(
            SettingsUpdate {
                history_max_items: Some(parsed),
                ..SettingsUpdate::default()
            },
            &self.autostart,
        )?;
        self.app_state.apply_settings(settings);
        self.refresh_history_table(None)?;
        self.sync_settings_controls();
        Ok(())
    }

    unsafe fn toggle_launch_at_login(&mut self) -> Result<()> {
        let enabled: NSInteger = msg_send![self.launch_toggle_button, state];
        let should_enable = enabled != 0;

        let settings = self.core.update_settings_with_autostart(
            SettingsUpdate {
                launch_at_login: Some(should_enable),
                ..SettingsUpdate::default()
            },
            &self.autostart,
        )?;
        self.app_state.apply_settings(settings);
        self.sync_settings_controls();
        Ok(())
    }

    unsafe fn clear_all_history(&mut self) -> Result<()> {
        if !confirm_destructive_action(
            "Clear All History?",
            "This deletes every saved clipboard item and cached image. Your shortcut, history limit, and launch-at-login settings stay unchanged.",
            "Clear History",
        ) {
            return Ok(());
        }

        let report = self.core.clear_history()?;
        let _: () = msg_send![
          self.quick_paste_search_field,
          setStringValue: NSString::alloc(nil).init_str("")
        ];
        self.refresh_history_table(Some(String::new()))?;
        self.sync_settings_controls();

        if report.deleted_count == 0 && report.deleted_image_file_count == 0 {
            show_alert("Nothing to Clear", "PasteLite history is already empty.");
        }

        Ok(())
    }

    unsafe fn start_hotkey_recording(&mut self) {
        self.is_recording_hotkey = true;
        let _: () = msg_send![
          self.hotkey_record_button,
          setTitle: NSString::alloc(nil).init_str(HOTKEY_RECORD_PROMPT)
        ];
        let content_view = self.settings_panel.contentView();
        let _: BOOL = msg_send![self.settings_panel, makeFirstResponder: content_view];
    }

    unsafe fn cancel_hotkey_recording(&mut self) {
        self.is_recording_hotkey = false;
        self.sync_settings_controls();
    }

    unsafe fn handle_settings_key_down(&mut self, event: id) -> BOOL {
        if !self.is_recording_hotkey {
            return NO;
        }

        let key_code: u16 = msg_send![event, keyCode];
        if key_code == 53 {
            self.cancel_hotkey_recording();
            return YES;
        }

        match hotkey_spec_from_event(event) {
            Some(spec) if !spec.modifiers.is_empty() => {
                if let Err(error) = self.rebind_hotkey(spec) {
                    show_alert("Shortcut Update Failed", &error.to_string());
                }
                YES
            }
            _ => {
                show_alert(
                    "Invalid Shortcut",
                    "Use at least one modifier key together with a supported key.",
                );
                self.cancel_hotkey_recording();
                YES
            }
        }
    }

    unsafe fn rebind_hotkey(&mut self, spec: HotkeySpec) -> Result<()> {
        self.hotkey_manager
            .register(&spec.clone(), || unsafe {
                if let Err(error) = controller().toggle_quick_paste_panel() {
                    eprintln!("{error:?}");
                }
            })
            .context("failed to register updated global hotkey")?;

        let settings = self.core.update_settings_with_autostart(
            SettingsUpdate {
                quick_paste_hotkey: Some(spec),
                ..SettingsUpdate::default()
            },
            &self.autostart,
        )?;
        self.app_state.apply_settings(settings);
        self.is_recording_hotkey = false;
        self.sync_settings_controls();
        Ok(())
    }

    unsafe fn capture_frontmost_app(&mut self) {
        if self.frontmost_app != nil {
            let _: () = msg_send![self.frontmost_app, release];
            self.frontmost_app = nil;
        }

        let workspace: id = msg_send![class!(NSWorkspace), sharedWorkspace];
        let frontmost: id = msg_send![workspace, frontmostApplication];
        if frontmost == nil {
            self.app_state.set_frontmost_app(None);
            return;
        }

        let _: () = msg_send![frontmost, retain];
        self.frontmost_app = frontmost;

        let bundle_id: id = msg_send![frontmost, bundleIdentifier];
        let app_name: id = msg_send![frontmost, localizedName];
        self.app_state.set_frontmost_app(Some(FrontmostAppSnapshot {
            bundle_id: nsstring_to_string(bundle_id),
            app_name: nsstring_to_string(app_name),
        }));
    }

    unsafe fn activate_frontmost_app(&self) {
        if self.frontmost_app != nil {
            let _: BOOL = msg_send![
              self.frontmost_app,
              activateWithOptions: NSApplicationActivationOptions::NSApplicationActivateIgnoringOtherApps
            ];
        }
    }

    unsafe fn position_quick_paste_panel(&self) {
        let mouse = NSEvent::mouseLocation(nil);
        let screen = screen_for_point(mouse).unwrap_or_else(|| NSScreen::mainScreen(nil));
        let visible = screen.visibleFrame();
        let offset = 32.0;

        let mut origin_x = mouse.x + offset;
        if origin_x + QUICK_PASTE_WIDTH > visible.origin.x + visible.size.width {
            origin_x = mouse.x - QUICK_PASTE_WIDTH - offset;
        }
        if origin_x < visible.origin.x {
            origin_x = visible.origin.x + 12.0;
        }

        let mut origin_y = mouse.y - QUICK_PASTE_HEIGHT - offset;
        if origin_y < visible.origin.y {
            origin_y = mouse.y + offset;
        }
        if origin_y + QUICK_PASTE_HEIGHT > visible.origin.y + visible.size.height {
            origin_y = visible.origin.y + visible.size.height - QUICK_PASTE_HEIGHT - 12.0;
        }

        let top_left = NSPoint::new(origin_x, origin_y + QUICK_PASTE_HEIGHT);
        self.quick_paste_panel.setFrameTopLeftPoint_(top_left);
    }

    unsafe fn handle_clipboard_history_changed(&mut self) {
        if self.is_quick_paste_panel_presented() {
            if let Err(error) = self.refresh_history_table(None) {
                eprintln!("{error:?}");
            }
        }
    }

    unsafe fn prune_thumbnail_cache(&mut self) {
        let active_ids: HashSet<&str> = self
            .app_state
            .history_items
            .iter()
            .map(|entry| entry.history_id.as_str())
            .collect();

        self.thumbnail_cache
            .borrow_mut()
            .retain(|history_id, image_ptr| {
                let keep = active_ids.contains(history_id.as_str());
                if !keep {
                    let image = *image_ptr as id;
                    if image != nil {
                        let _: () = msg_send![image, release];
                    }
                }
                keep
            });
    }

    unsafe fn cached_thumbnail_image_for_entry(&self, entry: &HistoryEntryViewModel) -> id {
        let Some(image_info) = entry.image.as_ref() else {
            return nil;
        };

        if !image_info.full_res_path.exists() {
            if let Some(image_ptr) = self.thumbnail_cache.borrow_mut().remove(&entry.history_id) {
                let image = image_ptr as id;
                if image != nil {
                    let _: () = msg_send![image, release];
                }
            }
            return nil;
        }

        if let Some(image_ptr) = self.thumbnail_cache.borrow().get(&entry.history_id) {
            return *image_ptr as id;
        }

        let (image, should_cache) =
            match load_history_preview_png(&self.preview_connection, &entry.history_id) {
                Ok(Some(preview_png)) if !preview_png.is_empty() => {
                    (ns_image_from_png_bytes(&preview_png), true)
                }
                Ok(_) => (
                    autoreleased_ns_image_from_file(&image_info.full_res_path),
                    false,
                ),
                Err(error) => {
                    eprintln!(
                        "failed to load preview for history item {}: {error:?}",
                        entry.history_id
                    );
                    return nil;
                }
            };

        if should_cache && image != nil {
            self.thumbnail_cache
                .borrow_mut()
                .insert(entry.history_id.clone(), image as usize);
        }
        image
    }

    unsafe fn history_cell_view(&self, table_view: id, entry: &HistoryEntryViewModel) -> id {
        let identifier = autoreleased_nsstring(HISTORY_CELL_IDENTIFIER);
        let reused: id = msg_send![table_view, makeViewWithIdentifier: identifier owner: nil];
        let cell = if reused == nil {
            make_history_cell_view(table_view, identifier)
        } else {
            reused
        };

        let thumbnail_image = self.cached_thumbnail_image_for_entry(entry);
        configure_history_cell(cell, table_view, entry, thumbnail_image);
        cell
    }

    unsafe fn start_clipboard_monitor(&self) -> Result<()> {
        let core = self.core.clone();
        let target_ptr = self.target as usize;

        thread::Builder::new()
            .name("pastelite-clipboard-monitor".to_string())
            .spawn(move || {
                let mut last_change_count = unsafe { current_pasteboard_change_count() };

                loop {
                    thread::sleep(Duration::from_millis(240));

                    unsafe {
                        let _pool = NSAutoreleasePool::new(nil);
                        let current_change_count = current_pasteboard_change_count();
                        if current_change_count <= last_change_count {
                            continue;
                        }

                        let change_delta = (current_change_count - last_change_count) as usize;
                        last_change_count = current_change_count;

                        if should_skip_clipboard_capture(change_delta) {
                            continue;
                        }

                        let copied_from_app = current_frontmost_application_name();
                        match core.capture_current_clipboard(copied_from_app) {
                            Ok(HistoryCaptureResult::Ignored) => {}
                            Ok(
                                HistoryCaptureResult::Inserted { .. }
                                | HistoryCaptureResult::Updated { .. },
                            ) => {
                                notify_main_thread_history_changed(target_ptr);
                            }
                            Err(error) => eprintln!("clipboard monitor error: {error:?}"),
                        }
                    }
                }
            })
            .context("failed to start clipboard monitor")?;

        Ok(())
    }
}

unsafe fn controller<'a>() -> &'a mut AppController {
    &mut *(APP_CONTROLLER_PTR as *mut AppController)
}

unsafe fn maybe_controller<'a>() -> Option<&'a mut AppController> {
    if APP_CONTROLLER_PTR == 0 {
        None
    } else {
        Some(&mut *(APP_CONTROLLER_PTR as *mut AppController))
    }
}

unsafe fn add_menu_item(menu: id, title: &str, action: Sel, target: id) {
    let item = NSMenuItem::alloc(nil).initWithTitle_action_keyEquivalent_(
        NSString::alloc(nil).init_str(title),
        action,
        NSString::alloc(nil).init_str(""),
    );
    NSMenuItem::setTarget_(item, target);
    menu.addItem_(item);
}

unsafe fn build_quick_paste_panel(target: id, table_data_source: id) -> Result<id> {
    let panel_class = make_panel_class();
    let panel: id = msg_send![panel_class, alloc];
    let panel: id = msg_send![
      panel,
      initWithContentRect: NSRect::new(NSPoint::new(200., 200.), NSSize::new(QUICK_PASTE_WIDTH, QUICK_PASTE_HEIGHT))
      styleMask: NSWindowStyleMask::NSTitledWindowMask | NSWindowStyleMask::NSFullSizeContentViewWindowMask
      backing: NSBackingStoreType::NSBackingStoreBuffered
      defer: NO
    ];
    let _: () = msg_send![panel, setFloatingPanel: YES];
    let _: () = msg_send![panel, setHidesOnDeactivate: YES];
    panel.setCollectionBehavior_(
        NSWindowCollectionBehavior::NSWindowCollectionBehaviorMoveToActiveSpace,
    );
    panel.setTitleVisibility_(NSWindowTitleVisibility::NSWindowTitleHidden);
    panel.setTitlebarAppearsTransparent_(YES);
    panel.setMovableByWindowBackground_(YES);
    panel.setOpaque_(NO);
    panel.setBackgroundColor_(NSColor::clearColor(nil));
    panel.setHasShadow_(YES);
    panel.setLevel_(NSMainMenuWindowLevel as NSInteger);

    let content = NSVisualEffectView::initWithFrame_(
        NSVisualEffectView::alloc(nil),
        NSRect::new(
            NSPoint::new(0., 0.),
            NSSize::new(QUICK_PASTE_WIDTH, QUICK_PASTE_HEIGHT),
        ),
    );
    content.setMaterial_(NSVisualEffectMaterial::HudWindow);
    content.setState_(NSVisualEffectState::Active);
    content.setBlendingMode_(NSVisualEffectBlendingMode::BehindWindow);
    content.setWantsLayer(YES);
    panel.setContentView_(content);

    let search: id = msg_send![class!(NSSearchField), alloc];
    let search: id = msg_send![
      search,
      initWithFrame: NSRect::new(NSPoint::new(18., QUICK_PASTE_HEIGHT - 58.), NSSize::new(QUICK_PASTE_WIDTH - 36., 30.))
    ];
    let _: () = msg_send![search, setPlaceholderString: NSString::alloc(nil).init_str("Search clipboard history")];
    let _: () = msg_send![search, setTarget: target];
    let _: () = msg_send![search, setAction: sel!(searchFieldDidChange:)];
    let _: () = msg_send![search, setDelegate: target];
    let _: () = msg_send![search, setSendsSearchStringImmediately: YES];
    content.addSubview_(search);

    let scroll_view: id = msg_send![class!(NSScrollView), alloc];
    let scroll_view: id = msg_send![
      scroll_view,
      initWithFrame: NSRect::new(NSPoint::new(12., 12.), NSSize::new(QUICK_PASTE_WIDTH - 24., QUICK_PASTE_HEIGHT - 84.))
    ];
    let _: () = msg_send![scroll_view, setHasVerticalScroller: YES];
    let _: () = msg_send![scroll_view, setBorderType: 0usize];
    let _: () = msg_send![scroll_view, setDrawsBackground: NO];

    let table: id = msg_send![class!(NSTableView), alloc];
    let table: id = msg_send![
      table,
      initWithFrame: NSRect::new(NSPoint::new(0., 0.), NSSize::new(QUICK_PASTE_WIDTH - 24., QUICK_PASTE_HEIGHT - 84.))
    ];
    let column: id = msg_send![class!(NSTableColumn), alloc];
    let column: id =
        msg_send![column, initWithIdentifier: NSString::alloc(nil).init_str("history")];
    let _: () = msg_send![column, setWidth: QUICK_PASTE_WIDTH - 24.];
    let _: () = msg_send![table, addTableColumn: column];
    let _: () = msg_send![table, setHeaderView: nil];
    let _: () = msg_send![table, setDataSource: table_data_source];
    let _: () = msg_send![table, setDelegate: table_data_source];
    let _: () = msg_send![table, setTarget: target];
    let _: () = msg_send![table, setAction: sel!(historyRowActivated:)];
    let _: () = msg_send![table, setUsesAlternatingRowBackgroundColors: NO];
    let _: () = msg_send![table, setRowHeight: 56.0];
    let _: () = msg_send![table, setFocusRingType: 1usize];
    let _: () = msg_send![table, setBackgroundColor: NSColor::clearColor(nil)];

    let _: () = msg_send![scroll_view, setDocumentView: table];
    content.addSubview_(scroll_view);

    Ok(panel)
}

unsafe fn build_settings_panel(target: id) -> Result<(id, id, id, id, id, id)> {
    let panel_class = make_panel_class();
    let panel: id = msg_send![panel_class, alloc];
    let panel: id = msg_send![
      panel,
      initWithContentRect: NSRect::new(NSPoint::new(320., 320.), NSSize::new(SETTINGS_WIDTH, SETTINGS_HEIGHT))
      styleMask: NSWindowStyleMask::NSTitledWindowMask | NSWindowStyleMask::NSClosableWindowMask
      backing: NSBackingStoreType::NSBackingStoreBuffered
      defer: NO
    ];
    NSWindow::setTitle_(panel, NSString::alloc(nil).init_str("Settings"));
    panel.setReleasedWhenClosed_(NO);
    panel.setHidesOnDeactivate_(NO);

    let content = NSVisualEffectView::initWithFrame_(
        NSVisualEffectView::alloc(nil),
        NSRect::new(
            NSPoint::new(0., 0.),
            NSSize::new(SETTINGS_WIDTH, SETTINGS_HEIGHT),
        ),
    );
    content.setMaterial_(NSVisualEffectMaterial::Popover);
    content.setState_(NSVisualEffectState::Active);
    content.setBlendingMode_(NSVisualEffectBlendingMode::BehindWindow);
    content.setWantsLayer(YES);
    panel.setContentView_(content);

    let hotkey_label = make_label(
        NSRect::new(
            NSPoint::new(24., SETTINGS_HEIGHT - 56.),
            NSSize::new(180., 18.),
        ),
        "Quick Paste Shortcut",
        false,
    );
    content.addSubview_(hotkey_label);

    let hotkey_button = NSButton::initWithFrame_(
        NSButton::alloc(nil),
        NSRect::new(
            NSPoint::new(230., SETTINGS_HEIGHT - 64.),
            NSSize::new(170., 30.),
        ),
    );
    hotkey_button.setBezelStyle_(NSBezelStyle::NSRoundedBezelStyle);
    NSButton::setTarget_(hotkey_button, target);
    hotkey_button.setAction_(sel!(startHotkeyRecording:));
    content.addSubview_(hotkey_button);

    let history_label = make_label(
        NSRect::new(
            NSPoint::new(24., SETTINGS_HEIGHT - 102.),
            NSSize::new(180., 18.),
        ),
        "Recent Items To Show",
        false,
    );
    content.addSubview_(history_label);

    let history_field = NSTextField::initWithFrame_(
        NSTextField::alloc(nil),
        NSRect::new(
            NSPoint::new(230., SETTINGS_HEIGHT - 108.),
            NSSize::new(90., 24.),
        ),
    );
    let _: () = msg_send![history_field, setTarget: target];
    let _: () = msg_send![history_field, setAction: sel!(historyLimitSubmitted:)];
    content.addSubview_(history_field);

    let history_apply_button = NSButton::initWithFrame_(
        NSButton::alloc(nil),
        NSRect::new(
            NSPoint::new(330., SETTINGS_HEIGHT - 110.),
            NSSize::new(70., 28.),
        ),
    );
    NSButton::setTitle_(history_apply_button, NSString::alloc(nil).init_str("Apply"));
    NSButton::setTarget_(history_apply_button, target);
    history_apply_button.setAction_(sel!(historyLimitSubmitted:));
    content.addSubview_(history_apply_button);

    let launch_button = NSButton::initWithFrame_(
        NSButton::alloc(nil),
        NSRect::new(
            NSPoint::new(24., SETTINGS_HEIGHT - 154.),
            NSSize::new(220., 24.),
        ),
    );
    let _: () = msg_send![launch_button, setButtonType: 3usize];
    let _: () =
        msg_send![launch_button, setTitle: NSString::alloc(nil).init_str("Launch at login")];
    let _: () = msg_send![launch_button, setTarget: target];
    let _: () = msg_send![launch_button, setAction: sel!(launchAtLoginChanged:)];
    content.addSubview_(launch_button);

    let history_hint = make_label(
        NSRect::new(NSPoint::new(24., 86.), NSSize::new(236., 34.)),
        "Delete every saved clipboard item and image cache. Settings stay unchanged.",
        true,
    );
    content.addSubview_(history_hint);

    let clear_history_button = NSButton::initWithFrame_(
        NSButton::alloc(nil),
        NSRect::new(NSPoint::new(268., 86.), NSSize::new(138., 30.)),
    );
    clear_history_button.setBezelStyle_(NSBezelStyle::NSRoundedBezelStyle);
    NSButton::setTitle_(
        clear_history_button,
        NSString::alloc(nil).init_str("Clear All History…"),
    );
    NSButton::setTarget_(clear_history_button, target);
    clear_history_button.setAction_(sel!(clearAllHistory:));
    let system_red: id = msg_send![class!(NSColor), systemRedColor];
    let _: () = msg_send![clear_history_button, setContentTintColor: system_red];
    content.addSubview_(clear_history_button);

    let hint = make_label(
        NSRect::new(NSPoint::new(24., 20.), NSSize::new(380., 34.)),
        "Quick Paste stays minimal: shortcut, visible history count, launch at login, and a destructive history reset.",
        true,
    );
    content.addSubview_(hint);

    Ok((
        panel,
        hotkey_button,
        history_field,
        history_apply_button,
        launch_button,
        clear_history_button,
    ))
}

unsafe fn quick_paste_search_field(panel: id) -> Result<id> {
    let content = panel.contentView();
    let subviews: id = msg_send![content, subviews];
    let search = object_at_index(subviews, 0);
    if search == nil {
        Err(anyhow!("quick paste search field not found"))
    } else {
        Ok(search)
    }
}

unsafe fn quick_paste_table(panel: id) -> Result<id> {
    let content = panel.contentView();
    let subviews: id = msg_send![content, subviews];
    let scroll_view = object_at_index(subviews, 1);
    if scroll_view == nil {
        return Err(anyhow!("quick paste scroll view not found"));
    }

    let table: id = msg_send![scroll_view, documentView];
    if table == nil {
        Err(anyhow!("quick paste table not found"))
    } else {
        Ok(table)
    }
}

unsafe fn object_at_index(array: id, index: usize) -> id {
    let count: NSUInteger = msg_send![array, count];
    if index as NSUInteger >= count {
        nil
    } else {
        msg_send![array, objectAtIndex: index as NSUInteger]
    }
}

unsafe fn make_label(frame: NSRect, text: &str, secondary: bool) -> id {
    let label = NSTextField::initWithFrame_(NSTextField::alloc(nil), frame);
    label.setStringValue_(autoreleased_nsstring(text));
    label.setEditable_(NO);
    let _: () = msg_send![label, setBezeled: NO];
    let _: () = msg_send![label, setBordered: NO];
    let _: () = msg_send![label, setDrawsBackground: NO];
    let _: () = msg_send![label, setSelectable: NO];
    let _: () = msg_send![label, setUsesSingleLineMode: NO];
    let color: id = if secondary {
        msg_send![class!(NSColor), secondaryLabelColor]
    } else {
        msg_send![class!(NSColor), labelColor]
    };
    let _: () = msg_send![label, setTextColor: color];
    label
}

unsafe fn select_row(table: id, row: usize) {
    let count: NSInteger = msg_send![table, numberOfRows];
    if count <= 0 {
        return;
    }
    let bounded = row.min(count as usize - 1);
    let index_set: id = msg_send![class!(NSIndexSet), indexSetWithIndex: bounded as NSUInteger];
    let _: () = msg_send![table, selectRowIndexes: index_set byExtendingSelection: NO];
}

unsafe fn show_alert(title: &str, body: &str) {
    let alert: id = msg_send![class!(NSAlert), alloc];
    let alert: id = msg_send![alert, init];
    let _: () = msg_send![alert, setMessageText: NSString::alloc(nil).init_str(title)];
    let _: () = msg_send![alert, setInformativeText: NSString::alloc(nil).init_str(body)];
    let _: () = msg_send![alert, addButtonWithTitle: NSString::alloc(nil).init_str("OK")];
    let _: NSInteger = msg_send![alert, runModal];
}

unsafe fn confirm_destructive_action(title: &str, body: &str, confirm_title: &str) -> bool {
    let alert: id = msg_send![class!(NSAlert), alloc];
    let alert: id = msg_send![alert, init];
    let _: () = msg_send![alert, setMessageText: NSString::alloc(nil).init_str(title)];
    let _: () = msg_send![alert, setInformativeText: NSString::alloc(nil).init_str(body)];
    let _: () = msg_send![alert, setAlertStyle: 2usize];
    let _: () = msg_send![alert, addButtonWithTitle: NSString::alloc(nil).init_str("Cancel")];
    let _: () = msg_send![
      alert,
      addButtonWithTitle: NSString::alloc(nil).init_str(confirm_title)
    ];
    let response: NSInteger = msg_send![alert, runModal];
    response == NS_ALERT_SECOND_BUTTON_RETURN
}

unsafe fn screen_for_point(point: NSPoint) -> Option<id> {
    let screens = NSScreen::screens(nil);
    let count: NSUInteger = msg_send![screens, count];
    for index in 0..count {
        let screen: id = msg_send![screens, objectAtIndex: index];
        let frame = screen.visibleFrame();
        if point.x >= frame.origin.x
            && point.x <= frame.origin.x + frame.size.width
            && point.y >= frame.origin.y
            && point.y <= frame.origin.y + frame.size.height
        {
            return Some(screen);
        }
    }
    None
}

unsafe fn text_value(control: id) -> String {
    let value: id = msg_send![control, stringValue];
    nsstring_to_string(value).unwrap_or_default()
}

unsafe fn nsstring_to_string(value: id) -> Option<String> {
    if value == nil {
        return None;
    }
    let c_str: *const c_char = msg_send![value, UTF8String];
    if c_str.is_null() {
        None
    } else {
        Some(CStr::from_ptr(c_str).to_string_lossy().into_owned())
    }
}

unsafe fn autoreleased_nsstring(text: &str) -> id {
    NSString::alloc(nil).init_str(text).autorelease()
}

fn note_self_clipboard_write() {
    CLIPBOARD_MONITOR_SKIP_CHANGES.fetch_add(1, Ordering::AcqRel);
}

fn should_skip_clipboard_capture(change_delta: usize) -> bool {
    let mut pending = CLIPBOARD_MONITOR_SKIP_CHANGES.load(Ordering::Acquire);

    loop {
        if pending == 0 {
            return false;
        }

        let consumed = pending.min(change_delta);
        match CLIPBOARD_MONITOR_SKIP_CHANGES.compare_exchange(
            pending,
            pending - consumed,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => return consumed == change_delta,
            Err(actual) => pending = actual,
        }
    }
}

unsafe fn current_pasteboard_change_count() -> NSInteger {
    let pasteboard: id = msg_send![class!(NSPasteboard), generalPasteboard];
    if pasteboard == nil {
        0
    } else {
        msg_send![pasteboard, changeCount]
    }
}

unsafe fn current_frontmost_application_name() -> Option<String> {
    let workspace: id = msg_send![class!(NSWorkspace), sharedWorkspace];
    let frontmost: id = msg_send![workspace, frontmostApplication];
    if frontmost == nil {
        return None;
    }

    let bundle_id: id = msg_send![frontmost, bundleIdentifier];
    if nsstring_to_string(bundle_id).as_deref() == Some(APP_BUNDLE_ID) {
        return None;
    }

    let app_name: id = msg_send![frontmost, localizedName];
    nsstring_to_string(app_name)
}

unsafe fn notify_main_thread_history_changed(target_ptr: usize) {
    if target_ptr == 0 {
        return;
    }

    let target = target_ptr as id;
    let _: () = msg_send![
      target,
      performSelectorOnMainThread: sel!(clipboardHistoryChanged:)
      withObject: nil
      waitUntilDone: NO
    ];
}

unsafe fn make_action_target() -> id {
    static mut CLASS: *const Class = ptr::null();
    static ONCE: std::sync::Once = std::sync::Once::new();

    ONCE.call_once(|| {
        let superclass = class!(NSObject);
        let mut decl = ClassDecl::new("PasteLiteActionTarget", superclass).unwrap();
        decl.add_method(
            sel!(openQuickPaste:),
            open_quick_paste as extern "C" fn(&Object, Sel, id),
        );
        decl.add_method(
            sel!(openSettings:),
            open_settings as extern "C" fn(&Object, Sel, id),
        );
        decl.add_method(sel!(quitApp:), quit_app as extern "C" fn(&Object, Sel, id));
        decl.add_method(
            sel!(searchFieldDidChange:),
            search_field_did_change as extern "C" fn(&Object, Sel, id),
        );
        decl.add_method(
            sel!(historyRowActivated:),
            history_row_activated as extern "C" fn(&Object, Sel, id),
        );
        decl.add_method(
            sel!(historyLimitSubmitted:),
            history_limit_submitted as extern "C" fn(&Object, Sel, id),
        );
        decl.add_method(
            sel!(launchAtLoginChanged:),
            launch_at_login_changed as extern "C" fn(&Object, Sel, id),
        );
        decl.add_method(
            sel!(startHotkeyRecording:),
            start_hotkey_recording as extern "C" fn(&Object, Sel, id),
        );
        decl.add_method(
            sel!(clearAllHistory:),
            clear_all_history as extern "C" fn(&Object, Sel, id),
        );
        decl.add_method(
            sel!(clipboardHistoryChanged:),
            clipboard_history_changed as extern "C" fn(&Object, Sel, id),
        );
        decl.add_method(
            sel!(control:textView:doCommandBySelector:),
            control_do_command as extern "C" fn(&Object, Sel, id, id, Sel) -> BOOL,
        );
        CLASS = decl.register();
    });

    let target: id = msg_send![CLASS, new];
    target
}

unsafe fn make_table_data_source() -> id {
    static mut CLASS: *const Class = ptr::null();
    static ONCE: std::sync::Once = std::sync::Once::new();

    ONCE.call_once(|| {
        let superclass = class!(NSObject);
        let mut decl = ClassDecl::new("PasteLiteTableDataSource", superclass).unwrap();
        decl.add_method(
            sel!(numberOfRowsInTableView:),
            table_number_of_rows as extern "C" fn(&Object, Sel, id) -> NSInteger,
        );
        decl.add_method(
            sel!(tableView:viewForTableColumn:row:),
            table_view_for_row as extern "C" fn(&Object, Sel, id, id, NSInteger) -> id,
        );
        CLASS = decl.register();
    });

    let data_source: id = msg_send![CLASS, new];
    data_source
}

unsafe fn make_panel_class() -> *const Class {
    static mut CLASS: *const Class = ptr::null();
    static ONCE: std::sync::Once = std::sync::Once::new();

    ONCE.call_once(|| {
        let superclass = class!(NSPanel);
        let mut decl = ClassDecl::new("PasteLitePanel", superclass).unwrap();
        decl.add_method(
            sel!(canBecomeKeyWindow),
            can_become_key_window as extern "C" fn(&Object, Sel) -> BOOL,
        );
        decl.add_method(
            sel!(canBecomeMainWindow),
            can_become_main_window as extern "C" fn(&Object, Sel) -> BOOL,
        );
        decl.add_method(
            sel!(keyDown:),
            panel_key_down as extern "C" fn(&Object, Sel, id),
        );
        CLASS = decl.register();
    });

    CLASS
}

extern "C" fn open_quick_paste(_: &Object, _: Sel, _: id) {
    unsafe {
        if let Err(error) = controller().toggle_quick_paste_panel() {
            show_alert("Quick Paste Failed", &error.to_string());
        }
    }
}

extern "C" fn open_settings(_: &Object, _: Sel, _: id) {
    unsafe {
        controller().open_settings_panel();
    }
}

extern "C" fn quit_app(_: &Object, _: Sel, _: id) {
    unsafe {
        let app = NSApp();
        let _: () = msg_send![app, terminate: nil];
    }
}

extern "C" fn search_field_did_change(_: &Object, _: Sel, _: id) {
    unsafe {
        if let Err(error) = controller().search_changed() {
            show_alert("Search Failed", &error.to_string());
        }
    }
}

extern "C" fn history_row_activated(_: &Object, _: Sel, _: id) {
    unsafe {
        if let Err(error) = controller().quick_paste_row_activated() {
            show_alert("Paste Failed", &error.to_string());
        }
    }
}

extern "C" fn history_limit_submitted(_: &Object, _: Sel, _: id) {
    unsafe {
        if let Err(error) = controller().save_history_limit() {
            show_alert("Update Failed", &error.to_string());
        }
    }
}

extern "C" fn launch_at_login_changed(_: &Object, _: Sel, _: id) {
    unsafe {
        if let Err(error) = controller().toggle_launch_at_login() {
            show_alert("Update Failed", &error.to_string());
        }
    }
}

extern "C" fn start_hotkey_recording(_: &Object, _: Sel, _: id) {
    unsafe {
        controller().start_hotkey_recording();
    }
}

extern "C" fn clear_all_history(_: &Object, _: Sel, _: id) {
    unsafe {
        if let Err(error) = controller().clear_all_history() {
            show_alert("Clear History Failed", &error.to_string());
        }
    }
}

extern "C" fn clipboard_history_changed(_: &Object, _: Sel, _: id) {
    unsafe {
        controller().handle_clipboard_history_changed();
    }
}

extern "C" fn control_do_command(_: &Object, _: Sel, _: id, _: id, command: Sel) -> BOOL {
    unsafe {
        if command == sel!(moveUp:) {
            controller().move_selection(-1);
            YES
        } else if command == sel!(moveDown:) {
            controller().move_selection(1);
            YES
        } else if command == sel!(insertNewline:) {
            if let Err(error) = controller().paste_selected_row() {
                show_alert("Paste Failed", &error.to_string());
            }
            YES
        } else if command == sel!(cancelOperation:) {
            controller().hide_quick_paste_panel();
            YES
        } else {
            NO
        }
    }
}

extern "C" fn table_number_of_rows(_: &Object, _: Sel, _: id) -> NSInteger {
    unsafe {
        maybe_controller()
            .map(|controller| controller.app_state.history_items.len() as NSInteger)
            .unwrap_or(0)
    }
}

extern "C" fn table_view_for_row(_: &Object, _: Sel, table_view: id, _: id, row: NSInteger) -> id {
    unsafe {
        let Some(controller) = maybe_controller() else {
            return nil;
        };

        let entry = match controller.app_state.history_items.get(row as usize) {
            Some(entry) => entry,
            None => return nil,
        };

        controller.history_cell_view(table_view, &entry)
    }
}

extern "C" fn can_become_key_window(_: &Object, _: Sel) -> BOOL {
    YES
}

extern "C" fn can_become_main_window(_: &Object, _: Sel) -> BOOL {
    YES
}

extern "C" fn panel_key_down(this: &Object, _: Sel, event: id) {
    unsafe {
        let panel_id = this as *const Object as id;
        if panel_id == controller().settings_panel
            && controller().handle_settings_key_down(event) == YES
        {
            return;
        }

        let _: () = msg_send![super(this, class!(NSPanel)), keyDown: event];
    }
}

unsafe fn make_history_cell_view(table_view: id, identifier: id) -> id {
    let bounds: NSRect = msg_send![table_view, bounds];
    let cell_width = bounds.size.width.max(200.0);

    let container = NSView::initWithFrame_(
        NSView::alloc(nil),
        NSRect::new(NSPoint::new(0., 0.), NSSize::new(cell_width, 56.0)),
    );
    let _: () = msg_send![container, setIdentifier: identifier];

    let image_view = NSImageView::initWithFrame_(
        NSImageView::alloc(nil),
        NSRect::new(NSPoint::new(12., 10.), NSSize::new(36., 36.)),
    );
    let _: () = msg_send![image_view, setTag: HISTORY_IMAGE_VIEW_TAG];
    let _: () = msg_send![image_view, setHidden: YES];
    container.addSubview_(image_view);

    let title = make_label(
        NSRect::new(NSPoint::new(60., 30.), NSSize::new(cell_width - 76.0, 16.0)),
        "",
        false,
    );
    let _: () = msg_send![title, setTag: HISTORY_TITLE_LABEL_TAG];
    let _: () = msg_send![title, setUsesSingleLineMode: YES];
    let _: () = msg_send![title, setLineBreakMode: 4usize];
    container.addSubview_(title);

    let detail = make_label(
        NSRect::new(NSPoint::new(60., 10.), NSSize::new(cell_width - 76.0, 14.0)),
        "",
        true,
    );
    let _: () = msg_send![detail, setTag: HISTORY_DETAIL_LABEL_TAG];
    let _: () = msg_send![detail, setUsesSingleLineMode: YES];
    let _: () = msg_send![detail, setLineBreakMode: 4usize];
    container.addSubview_(detail);

    container
}

unsafe fn configure_history_cell(
    container: id,
    table_view: id,
    entry: &HistoryEntryViewModel,
    thumbnail_image: id,
) {
    let bounds: NSRect = msg_send![table_view, bounds];
    let cell_width = bounds.size.width.max(200.0);
    let _: () = msg_send![
      container,
      setFrame: NSRect::new(NSPoint::new(0., 0.), NSSize::new(cell_width, 56.0))
    ];

    let image_view: id = msg_send![container, viewWithTag: HISTORY_IMAGE_VIEW_TAG];
    let title: id = msg_send![container, viewWithTag: HISTORY_TITLE_LABEL_TAG];
    let detail: id = msg_send![container, viewWithTag: HISTORY_DETAIL_LABEL_TAG];
    let shows_thumbnail = entry.image.is_some() && thumbnail_image != nil;
    let inset_left = if shows_thumbnail { 60.0 } else { 16.0 };
    let title_text = entry
        .title
        .clone()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| entry.value_preview.clone());
    let detail_text = history_detail_text(entry);

    if image_view != nil {
        if shows_thumbnail {
            NSImageView::setImage_(image_view, thumbnail_image);
            let _: () = msg_send![image_view, setHidden: NO];
        } else {
            NSImageView::setImage_(image_view, nil);
            let _: () = msg_send![image_view, setHidden: YES];
        }
    }

    if title != nil {
        let _: () = msg_send![
          title,
          setFrame: NSRect::new(
            NSPoint::new(inset_left, 30.),
            NSSize::new(cell_width - inset_left - 16.0, 16.0)
          )
        ];
        let _: () = msg_send![title, setStringValue: autoreleased_nsstring(&title_text)];
    }

    if detail != nil {
        let _: () = msg_send![
          detail,
          setFrame: NSRect::new(
            NSPoint::new(inset_left, 10.),
            NSSize::new(cell_width - inset_left - 16.0, 14.0)
          )
        ];
        let _: () = msg_send![detail, setStringValue: autoreleased_nsstring(&detail_text)];
    }
}

fn history_detail_text(entry: &HistoryEntryViewModel) -> String {
    let kind = if entry.image.is_some() {
        "Image"
    } else {
        "Text"
    };
    let source = entry
        .copied_from_app
        .clone()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "Clipboard".to_string());
    format!("{kind}  {source}")
}

unsafe fn hotkey_spec_from_event(event: id) -> Option<HotkeySpec> {
    let key_code: u16 = msg_send![event, keyCode];
    let key = key_from_key_code(key_code)?;
    let flags = NSEvent::modifierFlags(event);
    let mut modifiers = Vec::new();

    if flags.contains(NSEventModifierFlags::NSCommandKeyMask) {
        modifiers.push(HotkeyModifier::Command);
    }
    if flags.contains(NSEventModifierFlags::NSAlternateKeyMask) {
        modifiers.push(HotkeyModifier::Option);
    }
    if flags.contains(NSEventModifierFlags::NSControlKeyMask) {
        modifiers.push(HotkeyModifier::Control);
    }
    if flags.contains(NSEventModifierFlags::NSShiftKeyMask) {
        modifiers.push(HotkeyModifier::Shift);
    }

    Some(HotkeySpec { modifiers, key })
}

fn key_from_key_code(key_code: u16) -> Option<String> {
    let key = match key_code {
        0 => "A",
        1 => "S",
        2 => "D",
        3 => "F",
        4 => "H",
        5 => "G",
        6 => "Z",
        7 => "X",
        8 => "C",
        9 => "V",
        11 => "B",
        12 => "Q",
        13 => "W",
        14 => "E",
        15 => "R",
        16 => "Y",
        17 => "T",
        18 => "1",
        19 => "2",
        20 => "3",
        21 => "4",
        22 => "6",
        23 => "5",
        24 => "=",
        25 => "9",
        26 => "7",
        27 => "-",
        28 => "8",
        29 => "0",
        30 => "]",
        31 => "O",
        32 => "U",
        33 => "[",
        34 => "I",
        35 => "P",
        36 => "Return",
        37 => "L",
        38 => "J",
        39 => "'",
        40 => "K",
        41 => ";",
        42 => "\\",
        43 => ",",
        44 => "/",
        45 => "N",
        46 => "M",
        47 => ".",
        48 => "Tab",
        49 => "Space",
        50 => "`",
        53 => "Escape",
        122 => "F1",
        120 => "F2",
        99 => "F3",
        118 => "F4",
        96 => "F5",
        97 => "F6",
        98 => "F7",
        100 => "F8",
        101 => "F9",
        109 => "F10",
        103 => "F11",
        111 => "F12",
        _ => return None,
    };

    Some(key.to_string())
}

unsafe fn ns_image_from_png_bytes(png_bytes: &[u8]) -> id {
    if png_bytes.is_empty() {
        return nil;
    }

    let data: id = msg_send![class!(NSData), alloc];
    let data: id = msg_send![
      data,
      initWithBytes: png_bytes.as_ptr()
      length: png_bytes.len() as NSUInteger
    ];
    if data == nil {
        return nil;
    }

    let image: id = msg_send![class!(NSImage), alloc];
    let image: id = msg_send![image, initWithData: data];
    let _: () = msg_send![data, release];
    image
}

unsafe fn autoreleased_ns_image_from_file(path: &std::path::Path) -> id {
    if !path.exists() {
        return nil;
    }

    NSImage::alloc(nil)
        .initByReferencingFile_(autoreleased_nsstring(&path.to_string_lossy()))
        .autorelease()
}

fn open_preview_connection(path: &std::path::Path) -> Result<Connection> {
    let connection = Connection::open(path)?;
    connection.busy_timeout(std::time::Duration::from_secs(3))?;
    Ok(connection)
}

fn load_history_preview_png(connection: &Connection, history_id: &str) -> Result<Option<Vec<u8>>> {
    connection
        .query_row(
            "
    SELECT image_data_low_res
    FROM clipboard_history
    WHERE history_id = ?1 AND COALESCE(is_image, 0) = 1
    ",
            [history_id],
            |row| row.get::<_, Option<Vec<u8>>>(0),
        )
        .optional()
        .map(|value| value.flatten())
        .map_err(Into::into)
}
