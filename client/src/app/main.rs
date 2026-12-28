//! The floating window: a thin shell of AppKit around [`desksteer::session`].
//!
//! Everything that can be decided without a window is decided in the library: what the window shows
//! ([`desksteer::panel`]), what a press or a text does ([`desksteer::session`]), where things go on the screen
//! ([`desksteer::screen`]). This file draws the view it is given, turns what the person does into inputs, and keeps
//! one timer for the session's deadline. All of it runs on the main thread; the task runs on the session's worker.
//!
//! Voice is the same in small: what speech becomes is decided in [`desksteer::voice`]; the microphone and the
//! system's recogniser are in [`audio`], and this file carries what the one says to the other.
//!
//! The window is a small panel that floats above other windows on every desktop and does not make its app the active
//! one: the app the task works in stays in front. It takes the keys only when its text field is clicked.
//!
//! The set-up page is an ordinary window below it. Its "Model" form is decided in [`desksteer::setup`]: the fields
//! are made once and keep what is typed into them, and this file hands over what they hold whenever something is
//! pressed. A key that is typed there goes to the system's keychain ([`keychain`]). What the app itself is allowed
//! on the desktop, which is what counts when the Driver is the one inside the app, is asked in [`permit`].

mod audio;
mod hotkey;
mod keychain;
mod permit;
mod tap;

use std::cell::RefCell;
use std::collections::VecDeque;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{define_class, msg_send, sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSButton, NSColor, NSControlStateValueOff, NSControlStateValueOn, NSEvent, NSEventModifierFlags,
    NSEventType, NSFloatingWindowLevel, NSFont, NSFontWeightRegular, NSImage, NSLineBreakMode, NSMenu, NSMenuItem, NSPanel, NSPopUpButton, NSResponder, NSScreen,
    NSSecureTextField, NSStatusWindowLevel, NSTextAlignment, NSTextField, NSView, NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView, NSWindow,
    NSWindowCollectionBehavior, NSWindowDelegate, NSWindowStyleMask, NSWorkspace,
};
use objc2_foundation::{NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRect, NSRunLoop, NSRunLoopCommonModes, NSSize, NSString, NSTimer, NSURL};

use desksteer::driver::Kind;
use desksteer::panel::{words, Corner, Input, Mode, Ms, Press, Speed};
use desksteer::screen::{
    display_of, drop_place, from_driver, is_the_persons, panel_place, point_from_top, pointer_place, setup_page, setup_place, Happened, Rect, Side, SETUP_FOOT_H, SETUP_INTRO_H,
    SETUP_W,
};
use desksteer::session::{Allowed, Env, Pane, Session, SetupRow, View};
use desksteer::settings::Shortcut;
use desksteer::setup::{self, Choice, FormView, Typed};
use desksteer::voice::{Audio, Event, Heard, Out, Scene, Voice};

/// The window's size, and the space around what is in it.
const SIZE: (f64, f64) = (480.0, 150.0);
const PAD: f64 = 14.0;
/// The window put away: a pill.
const PILL: (f64, f64) = (132.0, 28.0);
const BUTTON_W: f64 = 88.0;
/// The set-up page: the space at its sides, and in the "Model" form the width of the names and where the fields
/// begin.
const SIDE: f64 = 20.0;
const NAME_W: f64 = 84.0;
const FIELD_X: f64 = 110.0;
const FIELD_W: f64 = 300.0;
/// In the "Model" form: the height of the checkbox for relaxed limits with the two lines under it.
const RELAXED_H: f64 = 48.0;
/// The small window's top line: how wide the title is, and the mark between it and the menu.
const TITLE_W: f64 = 190.0;
/// Signs of the person's activity are passed on at most this often.
const ACTIVITY_EVERY: Ms = 40;
/// After the window was moved, how soon it is looked at again to see whether it was let go.
const DROP_CHECK: Ms = 120;
/// The speeds, in the order of the menu; a menu item's tag is its place here plus one.
const SPEEDS: [Speed; 3] = [Speed::Deliberate, Speed::Balanced, Speed::Fast];
const TAG_HIDE: isize = 9;
const TAG_SETUP: isize = 10;
const TAG_QUIT: isize = 11;
/// The languages voice can be told to listen for in the menu: the menu item's tag, its words, the language tag that
/// goes into the settings file. Any other language is written into the file by hand.
const VOICE_LANGUAGES: [(isize, &str, &str); 2] = [(12, words::VOICE_ENGLISH, "en-US"), (13, words::VOICE_CHINESE, "zh-CN")];
/// Whether voice begins while the person is still speaking.
const TAG_EARLY: isize = 14;

thread_local! {
    /// The app's state. Only the main thread has one.
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Do something with the app's state. Nothing is done when there is none (the app is quitting) or when it is in use
/// further up the stack (the system called back while the app was calling the system).
fn with_app(f: impl FnOnce(&mut App)) {
    APP.with(|cell| {
        if let Ok(mut app) = cell.try_borrow_mut() {
            if let Some(app) = app.as_mut() {
                f(app);
            }
        }
    });
}

fn ns(text: &str) -> Retained<NSString> {
    NSString::from_str(text)
}

fn frame(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

fn rect(r: NSRect) -> Rect {
    Rect { x: r.origin.x, y: r.origin.y, w: r.size.width, h: r.size.height }
}

/// The tag of the control or menu item that sent an action.
fn tag_of(sender: &AnyObject) -> isize {
    // SAFETY: every sender of the actions below is a control or a menu item, and both answer `tag` with an integer
    unsafe { msg_send![sender, tag] }
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and the class has no state of its own and no `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DesksteerController"]
    struct Controller;

    impl Controller {
        #[unsafe(method(tick:))]
        fn tick(&self, _timer: &NSTimer) {
            with_app(App::tick);
        }

        #[unsafe(method(submit:))]
        fn submit(&self, _sender: &AnyObject) {
            with_app(App::submit);
        }

        #[unsafe(method(press:))]
        fn press(&self, sender: &AnyObject) {
            let tag = tag_of(sender);
            with_app(|app| app.press(tag));
        }

        #[unsafe(method(choose:))]
        fn choose(&self, sender: &AnyObject) {
            match tag_of(sender) {
                TAG_QUIT => quit(),
                TAG_HIDE => with_app(|app| app.intent(Input::Close)),
                TAG_SETUP => with_app(App::show_setup),
                TAG_EARLY => with_app(App::choose_early),
                tag => with_app(|app| {
                    if let Some((_, _, language)) = VOICE_LANGUAGES.iter().find(|(t, _, _)| *t == tag) {
                        app.choose_language(language);
                    } else if let Some(speed) = usize::try_from(tag - 1).ok().and_then(|i| SPEEDS.get(i)) {
                        app.intent(Input::Speed(*speed));
                    }
                }),
            }
        }

        #[unsafe(method(voice:))]
        fn voice(&self, _sender: &AnyObject) {
            with_app(|app| app.intent(Input::ToggleVoiceTyping));
        }

        #[unsafe(method(expand:))]
        fn expand(&self, _sender: &AnyObject) {
            with_app(|app| app.intent(Input::ToggleWindow));
        }

        #[unsafe(method(openPane:))]
        fn open_pane(&self, sender: &AnyObject) {
            let tag = tag_of(sender);
            with_app(|app| app.open_pane(tag));
        }

        #[unsafe(method(checkAgain:))]
        fn check_again(&self, _sender: &AnyObject) {
            with_app(App::check_again);
        }

        #[unsafe(method(allow:))]
        fn allow(&self, sender: &AnyObject) {
            let tag = tag_of(sender);
            with_app(|app| app.allow(tag));
        }

        #[unsafe(method(chooseModel:))]
        fn choose_model(&self, _sender: &AnyObject) {
            with_app(App::choose_model);
        }

        #[unsafe(method(fieldLeft:))]
        fn field_left(&self, _sender: &AnyObject) {
            with_app(|app| app.form_input(setup::Input::Left));
        }

        #[unsafe(method(saveModel:))]
        fn save_model(&self, _sender: &AnyObject) {
            with_app(|app| app.form_input(setup::Input::Save));
        }

        #[unsafe(method(testModel:))]
        fn test_model(&self, _sender: &AnyObject) {
            with_app(|app| app.form_input(setup::Input::Test));
        }

        #[unsafe(method(forgetKey:))]
        fn forget_key(&self, _sender: &AnyObject) {
            with_app(|app| app.form_input(setup::Input::Forget));
        }
    }

    unsafe impl NSObjectProtocol for Controller {}

    unsafe impl NSWindowDelegate for Controller {
        #[unsafe(method(windowDidMove:))]
        fn window_did_move(&self, _notification: &NSNotification) {
            with_app(App::moved);
        }
    }
);

impl Controller {
    fn new(mtm: MainThreadMarker) -> Retained<Controller> {
        let this = Controller::alloc(mtm).set_ivars(());
        // SAFETY: NSObject's `init` takes no arguments and returns the object
        unsafe { msg_send![super(this), init] }
    }
}

define_class!(
    // SAFETY: NSPanel may be subclassed; the two methods below are meant to be overridden, and `sendEvent:` passes on
    // to the superclass everything it does not take. The class has no state of its own and no `Drop`.
    #[unsafe(super(NSPanel, NSWindow, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DesksteerPanel"]
    struct PanelWindow;

    impl PanelWindow {
        /// A window without a title bar takes the keys only if it says so.
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key_window(&self) -> bool {
            true
        }

        /// Esc and Command-D are the window's own, while it has the keys.
        #[unsafe(method(sendEvent:))]
        fn send_event(&self, event: &NSEvent) {
            if event.r#type() == NSEventType::KeyDown {
                let command = event.modifierFlags().contains(NSEventModifierFlags::Command);
                match (event.keyCode(), command) {
                    (53, false) => return with_app(App::esc),
                    (2, true) => return with_app(|app| app.intent(Input::ToggleVoiceTyping)),
                    _ => {}
                }
            }
            // SAFETY: the superclass's own method, with the event it was meant for
            let _: () = unsafe { msg_send![super(self), sendEvent: event] };
        }
    }

    unsafe impl NSObjectProtocol for PanelWindow {}
);

impl PanelWindow {
    fn new(mtm: MainThreadMarker, size: (f64, f64)) -> Retained<PanelWindow> {
        let this = PanelWindow::alloc(mtm).set_ivars(());
        // SAFETY: NSPanel's designated initialiser, with its own types of arguments
        unsafe { msg_send![super(this), initWithContentRect: frame(0.0, 0.0, size.0, size.1), styleMask: FLOATING, backing: NSBackingStoreType::Buffered, defer: false] }
    }
}

/// A small panel without a title bar that does not make the app active.
const FLOATING: NSWindowStyleMask = NSWindowStyleMask(NSWindowStyleMask::Borderless.0 | NSWindowStyleMask::NonactivatingPanel.0);

/// What both panels are: floating above other windows, on every desktop, taking the keys only when asked to.
fn dress(panel: &NSPanel) {
    panel.setFloatingPanel(true);
    panel.setLevel(NSFloatingWindowLevel);
    panel.setCollectionBehavior(NSWindowCollectionBehavior::CanJoinAllSpaces | NSWindowCollectionBehavior::FullScreenAuxiliary | NSWindowCollectionBehavior::IgnoresCycle);
    panel.setHidesOnDeactivate(false);
    panel.setBecomesKeyOnlyIfNeeded(true);
    panel.setOpaque(false);
    panel.setBackgroundColor(Some(&NSColor::clearColor()));
    panel.setHasShadow(true);
}

/// A view of the system's own window material with round corners, as a window's content.
fn material(mtm: MainThreadMarker, size: (f64, f64), radius: f64) -> Retained<NSVisualEffectView> {
    let view = NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), frame(0.0, 0.0, size.0, size.1));
    view.setMaterial(NSVisualEffectMaterial::Popover);
    view.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
    view.setState(NSVisualEffectState::Active);
    view.setWantsLayer(true);
    // SAFETY: a view that wants a layer has one; a layer takes a corner radius (a float of the system's size) and a
    // flag that clips what is in it
    unsafe {
        let layer: Option<Retained<AnyObject>> = msg_send![&*view, layer];
        if let Some(layer) = layer {
            let _: () = msg_send![&*layer, setCornerRadius: radius];
            let _: () = msg_send![&*layer, setMasksToBounds: true];
        }
    }
    view
}

/// A line of text that is not edited.
fn label(mtm: MainThreadMarker, at: NSRect, font: &NSFont, secondary: bool, lines: isize) -> Retained<NSTextField> {
    let label = if lines == 1 { NSTextField::labelWithString(&ns(""), mtm) } else { NSTextField::wrappingLabelWithString(&ns(""), mtm) };
    label.setFrame(at);
    label.setFont(Some(font));
    label.setSelectable(false);
    label.setMaximumNumberOfLines(lines);
    label.setLineBreakMode(if lines == 1 { NSLineBreakMode::ByTruncatingTail } else { NSLineBreakMode::ByWordWrapping });
    if secondary {
        label.setTextColor(Some(&NSColor::secondaryLabelColor()));
    }
    label
}

fn button(mtm: MainThreadMarker, title: &str, target: &Controller, action: objc2::runtime::Sel, tag: isize, at: NSRect) -> Retained<NSButton> {
    let target: &AnyObject = target;
    // SAFETY: the target is the controller, which lives as long as the app and has a method for every action used
    let button = unsafe { NSButton::buttonWithTitle_target_action(&ns(title), Some(target), Some(action), mtm) };
    button.setFrame(at);
    button.setTag(tag);
    button
}

/// The displays, the main one (the one places are counted from) first.
fn displays(mtm: MainThreadMarker) -> Vec<Rect> {
    let screens = NSScreen::screens(mtm);
    (0..screens.count()).map(|i| rect(screens.objectAtIndex(i).frame())).collect()
}

/// A field of the "Model" form that text is typed into. Leaving it (or Return) tells the form what it holds.
fn entry(field: &NSTextField, controller: &Controller, at: NSRect) {
    field.setFrame(at);
    field.setFont(Some(&NSFont::systemFontOfSize(NSFont::systemFontSize())));
    let target: &AnyObject = controller;
    // SAFETY: the controller lives as long as the app and has a `fieldLeft:` method
    unsafe {
        field.setTarget(Some(target));
        field.setAction(Some(sel!(fieldLeft:)));
    }
    if let Some(cell) = field.cell() {
        cell.setScrollable(true);
        cell.setWraps(false);
    }
}

/// The set-up page. What does not change is made once: the introduction and the "Model" form, whose fields keep
/// what the person types. The lines about permissions and the foot are made again whenever one of them changes.
struct SetupPage {
    window: Retained<NSWindow>,
    content: Retained<NSView>,
    lines: Option<Retained<NSView>>,
    /// what the lines and the foot show
    rows: Vec<SetupRow>,
    foot: String,
    choice: Retained<NSPopUpButton>,
    address: Retained<NSTextField>,
    model: Retained<NSTextField>,
    key: Retained<NSSecureTextField>,
    key_note: Retained<NSTextField>,
    /// the checkbox "Relaxed limits": part of the form, written with Save
    relaxed: Retained<NSButton>,
    says: Retained<NSTextField>,
    forget: Retained<NSButton>,
    test: Retained<NSButton>,
    /// what the form shows
    form: Option<FormView>,
}

impl SetupPage {
    /// The window with everything that does not change, for `rows` lines about permissions.
    fn new(mtm: MainThreadMarker, controller: &Controller, rows: usize) -> SetupPage {
        let page = setup_page(rows);
        let (w, h) = (SETUP_W, page.h);
        let style = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable;
        // SAFETY: as for the pointer's window
        let window = unsafe { NSWindow::initWithContentRect_styleMask_backing_defer(NSWindow::alloc(mtm), frame(0.0, 0.0, w, h), style, NSBackingStoreType::Buffered, false) };
        unsafe { window.setReleasedWhenClosed(false) };
        window.setTitle(&ns(words::SETUP_TITLE));
        let content = NSView::initWithFrame(NSView::alloc(mtm), frame(0.0, 0.0, w, h));
        let plain = NSFont::systemFontOfSize(NSFont::systemFontSize());
        let small = NSFont::systemFontOfSize(NSFont::smallSystemFontSize());
        let text = |at: NSRect, font: &NSFont, secondary: bool, lines: isize, words: &str| {
            let label = label(mtm, at, font, secondary, lines);
            label.setStringValue(&ns(words));
            content.addSubview(&label);
            label
        };
        text(frame(SIDE, page.intro_y, w - 2.0 * SIDE, SETUP_INTRO_H), &plain, false, 2, words::SETUP_INTRO);
        // the form, from its top line down: whose model; the address and the name; the key; a line about the key;
        // the switch for relaxed limits with its line; what came of the last press, next to the two buttons
        let y = page.form_y + RELAXED_H;
        text(frame(SIDE, y + 126.0, NAME_W, 18.0), &NSFont::boldSystemFontOfSize(NSFont::systemFontSize()), false, 1, words::MODEL);
        let choice = NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), frame(FIELD_X - 2.0, y + 122.0, 240.0, 26.0), false);
        for choice_of in [Choice::Hosted, Choice::Own] {
            choice.addItemWithTitle(&ns(choice_of.label()));
        }
        let target: &AnyObject = controller;
        // SAFETY: the controller lives as long as the app and has a `chooseModel:` method
        unsafe {
            choice.setTarget(Some(target));
            choice.setAction(Some(sel!(chooseModel:)));
        }
        let second = FIELD_X + FIELD_W + 14.0;
        text(frame(SIDE, y + 94.0, NAME_W, 18.0), &plain, false, 1, words::ADDRESS);
        let address = NSTextField::textFieldWithString(&ns(""), mtm);
        entry(&address, controller, frame(FIELD_X, y + 92.0, FIELD_W, 22.0));
        text(frame(second, y + 94.0, NAME_W, 18.0), &plain, false, 1, words::MODEL_NAME);
        let model = NSTextField::textFieldWithString(&ns(""), mtm);
        entry(&model, controller, frame(second + NAME_W + 4.0, y + 92.0, w - SIDE - second - NAME_W - 4.0, 22.0));
        text(frame(SIDE, y + 64.0, NAME_W, 18.0), &plain, false, 1, words::KEY);
        // what is typed here shows as dots; it has no action: the key leaves the field only with Save or Test
        let key = NSSecureTextField::initWithFrame(NSSecureTextField::alloc(mtm), frame(FIELD_X, y + 62.0, FIELD_W, 22.0));
        key.setFont(Some(&plain));
        if let Some(cell) = key.cell() {
            cell.setScrollable(true);
            cell.setWraps(false);
        }
        let forget = button(mtm, words::FORGET_KEY, controller, sel!(forgetKey:), 0, frame(second - 4.0, y + 59.0, 110.0, 28.0));
        let key_note = text(frame(FIELD_X, y + 44.0, w - SIDE - FIELD_X, 16.0), &small, true, 1, "");
        // from here down the heights count from the form's lower edge again
        let y = page.form_y;
        // SAFETY: as for the pop-up button; a tick counts like a field that was left
        let relaxed = unsafe { NSButton::checkboxWithTitle_target_action(&ns(words::RELAXED), Some(target), Some(sel!(fieldLeft:)), mtm) };
        relaxed.setFrame(frame(SIDE - 2.0, y + 73.0, 300.0, 18.0));
        relaxed.setFont(Some(&plain));
        text(frame(SIDE, y + 44.0, w - 2.0 * SIDE, 28.0), &small, true, 2, words::RELAXED_NOTE);
        let (button_w, gap) = (90.0, 8.0);
        let says = text(frame(SIDE, y, w - 2.0 * SIDE - 2.0 * (button_w + gap), 42.0), &small, true, 3, "");
        let test = button(mtm, words::TEST, controller, sel!(testModel:), 0, frame(w - SIDE - 2.0 * button_w - gap, y + 6.0, button_w, 28.0));
        let save = button(mtm, words::SAVE, controller, sel!(saveModel:), 0, frame(w - SIDE - button_w, y + 6.0, button_w, 28.0));
        for view in [&**choice as &NSView, &address, &model, &key, &forget, &relaxed, &test, &save] {
            content.addSubview(view);
        }
        window.setContentView(Some(&content));
        SetupPage { window, content, lines: None, rows: Vec::new(), foot: String::new(), choice, address, model, key, key_note, relaxed, says, forget, test, form: None }
    }

    /// What the three fields hold, and whether the checkbox is ticked. A field that is being typed into gives what
    /// is in it so far.
    fn typed(&self) -> Typed {
        Typed {
            endpoint: self.address.stringValue().to_string(),
            model: self.model.stringValue().to_string(),
            key: self.key.stringValue().to_string(),
            relaxed: self.relaxed.state() == NSControlStateValueOn,
        }
    }

    /// Draw the form's view. Nothing is touched when it is what is drawn already.
    fn draw_form(&mut self, view: FormView) {
        if self.form.as_ref() == Some(&view) {
            return;
        }
        self.choice.selectItemAtIndex(if view.choice == Choice::Hosted { 0 } else { 1 });
        for field in [&self.address, &self.model] {
            field.setEditable(view.editable);
            field.setSelectable(true);
            let colour = if view.editable { NSColor::labelColor() } else { NSColor::secondaryLabelColor() };
            field.setTextColor(Some(&colour));
        }
        self.key.setEnabled(view.key_editable);
        self.key.setPlaceholderString(Some(&ns(view.key_placeholder)));
        self.key_note.setStringValue(&ns(&view.key_note));
        self.forget.setEnabled(view.forget);
        self.test.setEnabled(!view.testing);
        self.says.setStringValue(&ns(&view.says));
        let colour = if view.wrong { NSColor::systemRedColor() } else { NSColor::secondaryLabelColor() };
        self.says.setTextColor(Some(&colour));
        // the whole sentence, should it be longer than its place
        self.says.setToolTip((!view.says.is_empty()).then(|| ns(&view.says)).as_deref());
        self.form = Some(view);
    }

    /// Make the lines about permissions and the foot.
    fn draw_lines(&mut self, mtm: MainThreadMarker, controller: &Controller, rows: Vec<SetupRow>, foot: String) {
        let (page, w) = (setup_page(rows.len()), SETUP_W);
        let lines = NSView::initWithFrame(NSView::alloc(mtm), frame(0.0, 0.0, w, page.row_y(0, rows.len().max(1)) + desksteer::screen::SETUP_ROW_H));
        let plain = NSFont::systemFontOfSize(NSFont::systemFontSize());
        let bold = NSFont::boldSystemFontOfSize(NSFont::systemFontSize());
        let small = NSFont::systemFontOfSize(NSFont::smallSystemFontSize());
        let text = |at: NSRect, font: &NSFont, secondary: bool, lines_of: isize, words: &str| {
            let label = label(mtm, at, font, secondary, lines_of);
            label.setStringValue(&ns(words));
            lines.addSubview(&label);
        };
        for (i, row) in rows.iter().enumerate() {
            let y = page.row_y(i, rows.len());
            // the name and the state on one line, the note below them; the buttons at the right, and the note ends
            // before them
            let (open_w, allow_w, gap) = (170.0, 84.0, 8.0);
            let mut left = w - SIDE;
            if row.pane.is_some() {
                left -= open_w;
                lines.addSubview(&button(mtm, words::OPEN_SETTINGS, controller, sel!(openPane:), i as isize, frame(left, y + 14.0, open_w, 28.0)));
            }
            if row.allow {
                left -= gap + allow_w;
                lines.addSubview(&button(mtm, words::ALLOW, controller, sel!(allow:), i as isize, frame(left, y + 14.0, allow_w, 28.0)));
            }
            text(frame(SIDE, y + 36.0, 150.0, 18.0), &bold, false, 1, row.name);
            text(frame(SIDE + 160.0, y + 36.0, 140.0, 18.0), &plain, !row.open, 1, &row.state);
            text(frame(SIDE, y + 4.0, left - 16.0 - SIDE, 30.0), &small, true, 2, &row.note);
        }
        text(frame(SIDE, page.foot_y, w - 2.0 * SIDE - 140.0, SETUP_FOOT_H - 8.0), &small, true, 2, &foot);
        lines.addSubview(&button(mtm, words::CHECK_AGAIN, controller, sel!(checkAgain:), 0, frame(w - SIDE - 130.0, page.foot_y + 4.0, 130.0, 28.0)));
        if let Some(old) = self.lines.replace(lines) {
            old.removeFromSuperview();
        }
        if let Some(lines) = &self.lines {
            self.content.addSubview(lines);
        }
        (self.rows, self.foot) = (rows, foot);
    }
}

struct App {
    mtm: MainThreadMarker,
    session: Session,
    controller: Retained<Controller>,
    panel: Retained<PanelWindow>,
    title: Retained<NSTextField>,
    /// "Relaxed limits", between the title and the menu, while they are
    mark: Retained<NSTextField>,
    note: Retained<NSTextField>,
    detail: Retained<NSTextField>,
    field: Retained<NSTextField>,
    mic: Retained<NSButton>,
    menu: Retained<NSPopUpButton>,
    buttons: [Retained<NSButton>; 2],
    pill: Retained<NSPanel>,
    pill_button: Retained<NSButton>,
    pointer: Retained<NSWindow>,
    pointer_label: Retained<NSTextField>,
    setup: Option<SetupPage>,
    timer: Option<Retained<NSTimer>>,
    /// what is drawn
    shown: Option<desksteer::panel::View>,
    /// where the window was last put: its place of three, and whether as the window (or as the pill)
    placed: Option<(Corner, bool)>,
    /// the corner the app put the window at
    put_at: Option<(f64, f64)>,
    /// the window was moved and may still be held
    moving: bool,
    tap: Option<tap::Tap>,
    shortcut: Shortcut,
    shortcut_taken: bool,
    last_activity: Ms,
    /// what speech becomes, and the microphone with the recogniser
    voice: Voice,
    ear: audio::Ear,
    /// the language voice listens for, as the settings had it when the two above were made
    language: Option<String>,
    /// the voice module was told that the microphone is switched on
    voice_on: bool,
    /// what the empty text field says
    placeholder: String,
    /// what voice has the line above the text field say, in place of the window's own words ("": nothing)
    hint: String,
    /// the person sent the text field's words with Return: voice is told at its next look
    taken: bool,
    /// the person lets the app use the microphone, and speech recognition (`None` each: not asked yet)
    may_hear: (Option<bool>, Option<bool>),
    /// the system's question about watching the mouse and the keys was put to the person
    asked_to_watch: bool,
}

impl App {
    fn build(mtm: MainThreadMarker, session: Session) -> App {
        let controller = Controller::new(mtm);
        let (w, h) = SIZE;
        let panel = PanelWindow::new(mtm, SIZE);
        dress(&panel);
        panel.setMovableByWindowBackground(true);
        panel.setDelegate(Some(ProtocolObject::from_ref(&*controller)));
        let content = material(mtm, SIZE, 12.0);
        let small = NSFont::systemFontOfSize(NSFont::smallSystemFontSize());
        let title = label(mtm, frame(PAD, h - PAD - 18.0, TITLE_W, 18.0), &NSFont::boldSystemFontOfSize(NSFont::systemFontSize()), false, 1);
        // the mark for relaxed limits: small, in the colour of a caution, right up to the menu; empty most of the time
        let mark = label(mtm, frame(PAD + TITLE_W + 8.0, h - PAD - 18.0, w - 2.0 * PAD - 110.0 - TITLE_W - 16.0, 16.0), &small, false, 1);
        mark.setAlignment(NSTextAlignment::Right);
        mark.setTextColor(Some(&NSColor::systemOrangeColor()));
        mark.setToolTip(Some(&ns(words::RELAXED_NOTE)));
        let note = label(mtm, frame(PAD, 62.0, w - 2.0 * PAD, 52.0), &NSFont::systemFontOfSize(NSFont::systemFontSize()), false, 3);
        // SAFETY: the weight is a constant of the system
        let mono = NSFont::monospacedSystemFontOfSize_weight(NSFont::smallSystemFontSize(), unsafe { NSFontWeightRegular });
        let detail = label(mtm, frame(PAD, 44.0, w - 2.0 * PAD, 16.0), &mono, true, 1);
        let field = NSTextField::textFieldWithString(&ns(""), mtm);
        field.setFont(Some(&NSFont::systemFontOfSize(NSFont::systemFontSize())));
        let target: &AnyObject = &controller;
        // SAFETY: the controller lives as long as the app and has a `submit:` method
        unsafe {
            field.setTarget(Some(target));
            field.setAction(Some(sel!(submit:)));
        }
        if let Some(cell) = field.cell() {
            cell.setSendsActionOnEndEditing(false); // Return sends the text; leaving the field does not
            cell.setScrollable(true);
            cell.setWraps(false);
        }
        // the microphone: voice on or off
        let mic = button(mtm, words::VOICE, &controller, sel!(voice:), 0, frame(0.0, 0.0, 32.0, 24.0));
        if let Some(image) = NSImage::imageWithSystemSymbolName_accessibilityDescription(&ns("mic"), Some(&ns(words::VOICE))) {
            mic.setImage(Some(&image));
            mic.setTitle(&ns(""));
        }
        mic.setToolTip(Some(&ns(words::VOICE_TIP)));
        let buttons = [0, 1].map(|i| button(mtm, "", &controller, sel!(press:), i, frame(0.0, 0.0, BUTTON_W, 28.0)));
        // the menu: the speed, putting the window away, the set-up page, quit. Its first item is what the closed
        // menu shows.
        let menu = NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), frame(w - PAD - 110.0, h - PAD - 22.0, 110.0, 24.0), true);
        menu.setFont(Some(&small));
        let mut entries = vec![(words::SPEED, 0)];
        entries.extend(SPEEDS.iter().enumerate().map(|(i, speed)| (speed.label(), i as isize + 1)));
        entries.extend(VOICE_LANGUAGES.iter().map(|(tag, text, _)| (*text, *tag)));
        entries.push((words::VOICE_EARLY, TAG_EARLY));
        entries.extend([(words::HIDE, TAG_HIDE), (words::SHOW_SETUP, TAG_SETUP), (words::QUIT, TAG_QUIT)]);
        for (i, (text, tag)) in entries.iter().enumerate() {
            menu.addItemWithTitle(&ns(text));
            if let Some(item) = menu.itemAtIndex(i as isize) {
                item.setTag(*tag);
                // SAFETY: as for the buttons
                unsafe {
                    item.setTarget(Some(target));
                    item.setAction(Some(sel!(choose:)));
                }
            }
        }
        for view in [&**title as &NSView, &mark, &note, &detail, &field, &mic, &menu, &buttons[0], &buttons[1]] {
            content.addSubview(view);
        }
        panel.setContentView(Some(&content));

        let pill = NSPanel::initWithContentRect_styleMask_backing_defer(NSPanel::alloc(mtm), frame(0.0, 0.0, PILL.0, PILL.1), FLOATING, NSBackingStoreType::Buffered, false);
        dress(&pill);
        let pill_content = material(mtm, PILL, PILL.1 / 2.0);
        let pill_button = button(mtm, "", &controller, sel!(expand:), 0, frame(0.0, 0.0, PILL.0, PILL.1));
        pill_button.setBordered(false);
        pill_button.setFont(Some(&small));
        pill_content.addSubview(&pill_button);
        pill.setContentView(Some(&pill_content));

        // the pointer: above everything normal, see-through, and nothing can be clicked on it
        let style = NSWindowStyleMask::Borderless;
        // SAFETY: NSWindow's designated initialiser on a window that was just allocated
        let pointer = unsafe { NSWindow::initWithContentRect_styleMask_backing_defer(NSWindow::alloc(mtm), frame(0.0, 0.0, 240.0, 30.0), style, NSBackingStoreType::Buffered, false) };
        // SAFETY: the window is kept by the app, not by its own closing
        unsafe { pointer.setReleasedWhenClosed(false) };
        pointer.setLevel(NSStatusWindowLevel);
        pointer.setCollectionBehavior(NSWindowCollectionBehavior::CanJoinAllSpaces | NSWindowCollectionBehavior::Stationary | NSWindowCollectionBehavior::IgnoresCycle);
        pointer.setIgnoresMouseEvents(true);
        pointer.setOpaque(false);
        pointer.setBackgroundColor(Some(&NSColor::clearColor()));
        pointer.setHasShadow(true);
        let pointer_content = material(mtm, (240.0, 30.0), 8.0);
        pointer_content.setAutoresizingMask(objc2_app_kit::NSAutoresizingMaskOptions::ViewWidthSizable | objc2_app_kit::NSAutoresizingMaskOptions::ViewHeightSizable);
        let pointer_label = label(mtm, frame(10.0, 6.0, 220.0, 18.0), &NSFont::boldSystemFontOfSize(NSFont::systemFontSize()), false, 1);
        pointer_content.addSubview(&pointer_label);
        pointer.setContentView(Some(&pointer_content));

        let shortcut = session.settings().as_ref().map(|s| s.shortcut.clone()).unwrap_or_default();
        let language = session.settings().as_ref().ok().and_then(|s| s.voice_language.clone());
        let (voice, ear) = (Voice::new(language.as_deref()), audio::Ear::new(language.clone(), session.epoch()));
        App {
            mtm,
            session,
            controller,
            panel,
            title,
            mark,
            note,
            detail,
            field,
            mic,
            menu,
            buttons,
            pill,
            pill_button,
            pointer,
            pointer_label,
            setup: None,
            timer: None,
            shown: None,
            placed: None,
            put_at: None,
            moving: false,
            tap: None,
            shortcut,
            shortcut_taken: false,
            last_activity: 0,
            voice,
            ear,
            language,
            voice_on: false,
            placeholder: String::new(),
            hint: String::new(),
            taken: false,
            may_hear: (None, None),
            asked_to_watch: false,
        }
    }

    /// The first things after the windows exist: the shortcut, the watch on the mouse and the keys, the first
    /// drawing, and the set-up page if something is to be set.
    fn launch(&mut self) {
        self.shortcut_taken = hotkey::register(self.shortcut.key_code(), self.shortcut.hot_key_modifiers(), || with_app(|app| app.intent(Input::ToggleWindow)));
        self.watch();
        self.follow_language(); // the menu shows the language voice listens for
        self.look();
        // with the Driver inside the app, the two permissions of the desktop are the app's own to be given
        let own_missing = self.session.driver() == Kind::Embedded && permit::state() != (Some(true), Some(true));
        if self.session.settings().is_err() || self.tap.is_none() || !self.shortcut_taken || own_missing {
            self.show_setup();
        }
    }

    /// Watch the mouse and the keys if the person allows it.
    fn watch(&mut self) {
        if self.tap.is_none() {
            self.tap = tap::start(|key, x, y, source_pid| with_app(|app| app.input_seen(key, x, y, source_pid)));
            self.session.tells_input_apart(self.tap.is_some());
        }
    }

    fn intent(&mut self, input: Input) {
        let view = self.session.intent(self.session.now(), input);
        self.render(view);
        self.listen();
        self.schedule();
    }

    /// What the view means for voice: what it shows, and whether the microphone is switched on.
    fn of_view(&mut self, at: Ms) -> Vec<(Ms, Event)> {
        let Some(view) = &self.shown else { return Vec::new() };
        let mut events = vec![(at, Event::Scene(Scene::of(view)))];
        let on = view.mode == Mode::Voice;
        if on != self.voice_on {
            self.voice_on = on;
            events.push((at, if on { Event::Unmute } else { Event::Mute }));
        }
        events
    }

    fn heard(&mut self) -> Vec<(Ms, Event)> {
        self.ear.poll().into_iter().map(|(at, take, heard)| (at, Event::Heard { take, heard })).collect()
    }

    /// Voice: what was heard, what the view shows now, and time go to the voice module; what comes back is done, in
    /// its order. Nothing that was heard is kept or written here.
    fn listen(&mut self) {
        let now = self.session.now();
        let mut queue: VecDeque<(Ms, Event)> = self.heard().into();
        if std::mem::take(&mut self.taken) {
            queue.push_front((now, Event::Taken));
        }
        queue.extend(self.session.steps().into_iter().map(|(n, ok)| (now, Event::EarlyDone { n, ok })));
        queue.extend(self.of_view(now));
        queue.push_back((now, Event::Tick));
        let mut settled = false;
        while let Some((at, event)) = queue.pop_front() {
            // a permission may have been given or refused: anything but words is a reason to look
            settled |= matches!(&event, Event::Heard { heard, .. } if !matches!(heard, Heard::Partial(_)));
            for out in self.voice.step(at, event) {
                match out {
                    Out::Audio(Audio::Start { take }) => {
                        self.ear.start(take);
                        queue.extend(self.heard()); // what it says at once (that it cannot, or that the system asks)
                    }
                    Out::Audio(Audio::Stop) => self.ear.stop(),
                    Out::Field(text) => self.field.setStringValue(&ns(&text)),
                    Out::Ready => self.session.ready(),
                    Out::Early { n, step } => {
                        self.session.early(n, step);
                        // one that could not even be asked for is over at once
                        queue.extend(self.session.steps().into_iter().map(|(n, ok)| (now, Event::EarlyDone { n, ok })));
                    }
                    Out::Ahead(words) => self.session.ahead(words),
                    Out::Send => {
                        // the words that waited in the field, as the person left them: what Return does
                        if let Some(text) = self.take_field() {
                            let at = self.session.now();
                            let view = self.session.intent(at, Input::Submit(text));
                            self.render(view);
                            queue.extend(self.of_view(at));
                        }
                    }
                    Out::Intent(input) => {
                        let at = self.session.now();
                        let view = self.session.intent(at, input);
                        self.render(view);
                        queue.extend(self.of_view(at));
                    }
                }
            }
        }
        if let Some(view) = &self.shown {
            let voice = self.voice.shown();
            let says = if view.mode == Mode::Voice { voice.note } else { view.placeholder };
            if self.placeholder != says {
                self.placeholder = says.to_string();
                self.field.setPlaceholderString(Some(&ns(says)));
            }
            // while heard words wait in the field, the line above says how to send them
            let hint = if view.mode == Mode::Voice { voice.hint } else { String::new() };
            if self.hint != hint {
                self.note.setStringValue(&ns(if hint.is_empty() { &view.note } else { &hint }));
                self.hint = hint;
            }
        }
        if settled && self.setup.as_ref().is_some_and(|page| page.window.isVisible()) {
            self.may_hear = (audio::microphone_allowed(), audio::speech_allowed());
            self.fill_setup();
        }
    }

    /// What the app itself is allowed, as far as it knows without asking.
    fn allowed(&self) -> Allowed {
        Allowed { watching: Some(self.tap.is_some()), microphone: self.may_hear.0, speech: self.may_hear.1 }
    }

    /// Take in what the task reported, and let time pass.
    fn look(&mut self) {
        let view = self.session.poll(self.session.now());
        self.render(view);
        if self.setup.as_ref().is_some_and(|page| page.window.isVisible()) {
            self.fill_setup();
        }
        self.listen();
        self.schedule();
    }

    fn tick(&mut self) {
        self.timer = None;
        if self.moving && NSEvent::pressedMouseButtons() == 0 {
            self.moving = false;
            self.dropped();
        }
        self.look();
    }

    /// One timer, for whatever is due first.
    fn schedule(&mut self) {
        if let Some(timer) = self.timer.take() {
            timer.invalidate();
        }
        let now = self.session.now();
        let dues = [self.session.deadline(), self.moving.then_some(now + DROP_CHECK), self.voice.deadline(), self.ear.busy().then_some(now + audio::EVERY)];
        let Some(due) = dues.into_iter().flatten().min() else { return };
        let wait = due.saturating_sub(now).max(1) as f64 / 1000.0;
        let target: &AnyObject = &self.controller;
        // SAFETY: the controller lives as long as the app and has a `tick:` method that takes the timer; the mode is
        // a constant of the system. The timer also runs while a menu is open or the window is dragged.
        unsafe {
            let timer = NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(wait, target, sel!(tick:), None, false);
            NSRunLoop::currentRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes);
            self.timer = Some(timer);
        }
    }

    /// Return in the text field.
    fn submit(&mut self) {
        if let Some(text) = self.take_field() {
            self.taken = true;
            self.intent(Input::Submit(text));
        }
    }

    /// What the text field holds, taken out of it to be sent (`None`: it holds nothing).
    fn take_field(&mut self) -> Option<String> {
        let text = self.field.stringValue().to_string();
        if text.trim().is_empty() {
            return None;
        }
        self.field.setStringValue(&ns(""));
        // the keys go back to the app the task works in: the window lets go of them and stays in sight
        self.panel.makeFirstResponder(None);
        self.panel.orderOut(None);
        self.panel.orderFrontRegardless();
        Some(text)
    }

    /// A language for voice was chosen in the menu: it goes into the settings file, and voice begins again with it.
    fn choose_language(&mut self, language: &str) {
        match self.session.set_voice_language(self.session.now(), language) {
            Ok(view) => {
                self.render(view);
                self.follow_language();
                self.listen();
                self.fill_setup();
                self.schedule();
            }
            // the file is as it was; the line above the field says why, until the window says something else
            Err(why) => self.note.setStringValue(&ns(&why)),
        }
    }

    /// "Voice: begin while I speak" was chosen in the menu: on when it was off, and off when it was on.
    fn choose_early(&mut self) {
        let early = self.session.settings().as_ref().is_ok_and(|s| s.voice_early);
        match self.session.set_voice_early(self.session.now(), !early) {
            Ok(view) => {
                self.render(view);
                self.follow_language();
                self.listen();
                self.fill_setup();
                self.schedule();
            }
            Err(why) => self.note.setStringValue(&ns(&why)),
        }
    }

    /// Another language to listen for in the settings: voice begins again with it. The menu shows which one it is.
    fn follow_language(&mut self) {
        let language = self.session.settings().as_ref().ok().and_then(|s| s.voice_language.clone());
        if language != self.language {
            self.ear = audio::Ear::new(language.clone(), self.session.epoch());
            (self.voice, self.voice_on, self.language) = (Voice::new(language.as_deref()), false, language);
        }
        let early = self.session.settings().as_ref().is_ok_and(|s| s.voice_early);
        self.voice.set_early(early);
        if let Some(item) = self.menu.itemAtIndex(self.menu.indexOfItemWithTag(TAG_EARLY)) {
            item.setState(if early { NSControlStateValueOn } else { NSControlStateValueOff });
        }
        for (tag, _, tagged) in VOICE_LANGUAGES {
            let index = self.menu.indexOfItemWithTag(tag);
            if let Some(item) = self.menu.itemAtIndex(index) {
                item.setState(if self.language.as_deref() == Some(tagged) { NSControlStateValueOn } else { NSControlStateValueOff });
            }
        }
    }

    fn esc(&mut self) {
        let field_has_text = !self.field.stringValue().to_string().is_empty();
        self.intent(Input::Esc { field_has_text });
    }

    /// One of the two buttons at the bottom.
    fn press(&mut self, tag: isize) {
        let press = self.shown.as_ref().and_then(|view| view.buttons.get(usize::try_from(tag).ok()?)).filter(|b| b.enabled).map(|b| b.press);
        let input = match press {
            Some(Press::Stop) => Input::Stop,
            Some(Press::Approve) => Input::Approve,
            Some(Press::Dismiss) => Input::Dismiss,
            Some(Press::Continue) => Input::Continue,
            Some(Press::Skip) => Input::Skip,
            None => return,
        };
        self.intent(input);
    }

    /// The window was moved: by the person (it may still be held) or by the app itself.
    fn moved(&mut self) {
        self.moving = true;
        self.schedule();
    }

    /// The window was let go: it snaps to the nearest of its three places on the display it is on.
    fn dropped(&mut self) {
        let window = rect(self.panel.frame());
        if self.put_at.is_some_and(|(x, y)| (x - window.x).abs() < 1.0 && (y - window.y).abs() < 1.0) {
            return; // it is where the app put it: the app moved it, not the person
        }
        let Some(display) = display_of(window, &displays(self.mtm)) else { return };
        let (x, screen_w) = drop_place(window, display);
        self.placed = None;
        self.shown = None;
        self.intent(Input::Drag { x, screen_w });
    }

    /// An input event somewhere on the desktop.
    fn input_seen(&mut self, key: bool, x: f64, y: f64, source_pid: i64) {
        if !self.shown.as_ref().is_some_and(|view| view.busy) {
            return; // nothing runs that could be paused
        }
        let now = self.session.now();
        if now < self.last_activity + ACTIVITY_EVERY {
            return;
        }
        let main_h = displays(self.mtm).first().map_or(0.0, |d| d.h);
        let what = if key {
            Happened::Key
        } else {
            let (x, y) = point_from_top(x, y, main_h);
            Happened::Mouse { x, y }
        };
        let mut own = Vec::new();
        let mut own_has_keys = self.panel.isKeyWindow();
        for window in [Some(&**self.panel as &NSWindow), Some(&**self.pill), self.setup.as_ref().map(|page| &*page.window)].into_iter().flatten() {
            if window.isVisible() {
                own.push(rect(window.frame()));
            }
            own_has_keys |= window.isKeyWindow();
        }
        if is_the_persons(what, source_pid, &own, own_has_keys) {
            self.last_activity = now;
            self.intent(Input::Activity);
        }
    }

    /// Draw the view. Nothing is touched when it is what is drawn already.
    fn render(&mut self, view: View) {
        if let Some(text) = &view.draft {
            self.field.setStringValue(&ns(text));
        }
        let view = view.panel;
        if self.shown.as_ref() == Some(&view) {
            return;
        }
        // the display the window is on (as the window or as the pill), without its menu bar and Dock; else the main one
        let home: &NSWindow = if self.pill.isVisible() { &self.pill } else { &self.panel };
        let visible = home.screen().or_else(|| NSScreen::screens(self.mtm).firstObject()).map(|s| rect(s.visibleFrame()));
        if view.visible {
            self.pill.orderOut(None);
            self.title.setStringValue(&ns(&view.title));
            self.mark.setStringValue(&ns(view.mark));
            self.note.setStringValue(&ns(if self.hint.is_empty() { &view.note } else { &self.hint }));
            self.detail.setStringValue(&ns(view.detail.as_deref().unwrap_or("")));
            // what the empty field says is set where voice is looked at: it depends on what is heard as well
            self.mic.setState(if view.mode == Mode::Voice { NSControlStateValueOn } else { NSControlStateValueOff });
            if let Some(first) = self.menu.itemAtIndex(0) {
                first.setTitle(&ns(view.speed.label()));
            }
            for (i, speed) in SPEEDS.iter().enumerate() {
                if let Some(item) = self.menu.itemAtIndex(i as isize + 1) {
                    item.setState(if *speed == view.speed { NSControlStateValueOn } else { NSControlStateValueOff });
                }
            }
            // the bottom row: the text field, the microphone, then the buttons of this moment at the right
            let shown = view.buttons.len().min(2);
            let mut right = SIZE.0 - PAD;
            for (i, button) in self.buttons.iter().enumerate() {
                // the last button of the view is the one at the right edge
                match view.buttons.get(i) {
                    Some(b) if i < shown => {
                        let x = SIZE.0 - PAD - (shown - i) as f64 * BUTTON_W - (shown - 1 - i) as f64 * 8.0;
                        button.setFrame(frame(x, 10.0, BUTTON_W, 28.0));
                        button.setTitle(&ns(b.label));
                        button.setEnabled(b.enabled);
                        button.setHidden(false);
                        right = right.min(x - 8.0);
                    }
                    _ => button.setHidden(true),
                }
            }
            self.mic.setFrame(frame(right - 32.0, 12.0, 32.0, 24.0));
            self.field.setFrame(frame(PAD, 12.0, right - 32.0 - 8.0 - PAD, 24.0));
            if self.placed != Some((view.corner, true)) {
                if let Some(visible) = visible {
                    let (x, y) = panel_place(view.corner, SIZE, visible);
                    self.put_at = Some((x, y));
                    self.panel.setFrameOrigin(NSPoint::new(x, y));
                    self.placed = Some((view.corner, true));
                }
            }
            if !self.panel.isVisible() {
                self.panel.orderFrontRegardless();
            }
        } else {
            // put away: a pill where the window was, with the state in one word
            self.panel.orderOut(None);
            self.pill_button.setTitle(&ns(&view.title));
            if self.placed != Some((view.corner, false)) {
                if let Some(visible) = visible {
                    let (x, y) = panel_place(view.corner, PILL, visible);
                    self.pill.setFrameOrigin(NSPoint::new(x, y));
                    self.placed = Some((view.corner, false));
                }
            }
            self.pill.orderFrontRegardless();
        }
        match &view.pointer {
            Some(pointer) => {
                let all = displays(self.mtm);
                let target = from_driver(pointer.frame, all.first().map_or(0.0, |d| d.h));
                // measured with an arrow in it, placed, then worded for the side it is on
                self.pointer_label.setStringValue(&ns(&format!("\u{2190} {}", pointer.note)));
                self.pointer_label.sizeToFit();
                let text = self.pointer_label.frame().size;
                let size = (text.width + 20.0, text.height + 12.0);
                let ((x, y), side) = pointer_place(target, size, &all);
                let words = match side {
                    Side::Right => format!("\u{2190} {}", pointer.note),
                    Side::Left => format!("{} \u{2192}", pointer.note),
                    Side::Below => format!("\u{2191} {}", pointer.note),
                    Side::Above => format!("\u{2193} {}", pointer.note),
                };
                self.pointer_label.setStringValue(&ns(&words));
                self.pointer_label.setFrame(frame(10.0, 6.0, text.width, text.height));
                self.pointer.setFrame_display(frame(x, y, size.0, size.1), true);
                self.pointer.orderFrontRegardless();
            }
            None => self.pointer.orderOut(None),
        }
        self.shown = Some(view);
    }

    /// The set-up page: made when it is first asked for. Each time it opens it shows what is set and what is allowed
    /// at that moment, and it is put where the small window does not lie over it.
    fn show_setup(&mut self) {
        if self.setup.is_none() {
            let rows = self.session.setup(self.allowed()).len();
            self.setup = Some(SetupPage::new(self.mtm, &self.controller, rows));
        }
        let showing = self.setup.as_ref().is_some_and(|page| page.window.isVisible());
        if !showing {
            // what was typed and not saved went with the window
            self.session.open_form();
            self.session.check_permissions();
        }
        self.may_hear = (audio::microphone_allowed(), audio::speech_allowed());
        self.fill_setup();
        // the small window (or the pill), and the display it is on without its menu bar and Dock; else the main one
        let home: &NSWindow = if self.pill.isVisible() { &self.pill } else { &self.panel };
        let visible = home.screen().or_else(|| NSScreen::screens(self.mtm).firstObject()).map(|s| rect(s.visibleFrame()));
        let over = home.isVisible().then(|| rect(home.frame()));
        if let Some(page) = &self.setup {
            if let Some(visible) = visible.filter(|_| !showing) {
                let size = page.window.frame().size;
                let (x, y) = setup_place((size.width, size.height), visible, over);
                page.window.setFrameOrigin(NSPoint::new(x, y));
            }
            // an ordinary window of an app without a Dock icon comes to the front only if the app is made active
            #[allow(deprecated)]
            NSApplication::sharedApplication(self.mtm).activateIgnoringOtherApps(true);
            page.window.makeKeyAndOrderFront(None);
        }
        self.schedule(); // what a Driver says about its permissions comes with a later look
    }

    /// Bring the set-up page up to date: the form's fields where the form changed them, what else the form shows,
    /// and the lines about permissions. Only what changed is touched, so what the person is typing stays.
    fn fill_setup(&mut self) {
        if self.setup.is_none() {
            return;
        }
        let rows = self.session.setup(self.allowed());
        let keys = self.shortcut.label();
        let foot = if self.shortcut_taken { words::shortcut(&keys) } else { words::shortcut_taken(&keys) };
        let (form, fill) = (self.session.form(), self.session.form_fill());
        let Some(page) = self.setup.as_mut() else { return };
        if let Some(fill) = fill {
            if let Some((endpoint, model)) = &fill.fields {
                page.address.setStringValue(&ns(endpoint));
                page.model.setStringValue(&ns(model));
            }
            if fill.clear_key {
                page.key.setStringValue(&ns(""));
            }
            if let Some(relaxed) = fill.relaxed {
                page.relaxed.setState(if relaxed { NSControlStateValueOn } else { NSControlStateValueOff });
            }
        }
        page.draw_form(form);
        if page.lines.is_none() || page.rows != rows || page.foot != foot {
            page.draw_lines(self.mtm, &self.controller, rows, foot);
        }
    }

    /// Something was pressed or left in the "Model" form: the form is told, with what its fields hold.
    fn form_input(&mut self, make: impl FnOnce(Typed) -> setup::Input) {
        let Some(typed) = self.setup.as_ref().map(SetupPage::typed) else { return };
        let view = self.session.form_intent(self.session.now(), make(typed));
        self.render(view);
        self.fill_setup();
        self.schedule(); // the answer to a test comes with a later look
    }

    /// The pop-up of the "Model" form.
    fn choose_model(&mut self) {
        let choice = match self.setup.as_ref().map(|page| page.choice.indexOfSelectedItem()) {
            Some(0) => Choice::Hosted,
            Some(_) => Choice::Own,
            None => return,
        };
        self.form_input(|typed| setup::Input::Choose(choice, typed));
    }

    /// "Allow" on a line of the set-up page: the system puts its own question to the person. This is the only
    /// place that asks for Accessibility or Screen Recording, and it is reached only by that press.
    fn allow(&mut self, tag: isize) {
        let row = self.setup.as_ref().and_then(|page| page.rows.get(usize::try_from(tag).ok()?)).filter(|row| row.allow);
        match row.and_then(|row| row.pane) {
            Some(Pane::Accessibility) => drop(permit::ask_accessibility()),
            Some(Pane::ScreenRecording) => drop(permit::ask_screen_recording()),
            _ => return,
        }
        self.session.check_permissions();
        self.fill_setup();
        self.schedule();
    }

    /// The button of a line of the set-up page: the page of System Settings where the person can change it. For
    /// watching the mouse and the keys, the first press lets the system put its own question to the person, once;
    /// every press after that opens the page.
    fn open_pane(&mut self, tag: isize) {
        let pane = self.setup.as_ref().and_then(|page| page.rows.get(usize::try_from(tag).ok()?)).and_then(|row| row.pane);
        if pane == Some(Pane::InputMonitoring) && !self.asked_to_watch && !tap::allowed() {
            self.asked_to_watch = true;
            if tap::ask() {
                self.watch();
                self.fill_setup();
            }
            return;
        }
        if let Some(url) = pane.and_then(|pane| NSURL::URLWithString(&ns(pane.url()))) {
            NSWorkspace::sharedWorkspace().openURL(&url);
        }
    }

    /// Look at everything again: the settings file, the watch on the mouse and the keys, and the two permissions of
    /// the desktop (the app's own, or through the Driver, which this starts, the Driver's).
    fn check_again(&mut self) {
        let view = self.session.reload(self.session.now());
        self.render(view);
        self.watch();
        self.session.check_permissions();
        self.follow_language();
        self.may_hear = (audio::microphone_allowed(), audio::speech_allowed());
        self.listen();
        self.fill_setup();
        self.schedule();
    }
}

/// Stop the task, close the Driver, and leave.
fn quit() {
    let app = APP.with(|cell| cell.try_borrow_mut().ok().and_then(|mut app| app.take()));
    let Some(app) = app else { return };
    let mtm = app.mtm;
    drop(app); // the session stops its task and waits for its worker
    NSApplication::sharedApplication(mtm).terminate(None);
}

/// A main menu with the four commands of the text system. It is never seen (the app has no menu bar); it is there
/// because Command-X, C, V and A reach a text field only through a menu that has them: without it a key could not
/// be pasted into the set-up page.
fn edit_menu(mtm: MainThreadMarker) -> Retained<NSMenu> {
    let bar = NSMenu::initWithTitle(NSMenu::alloc(mtm), &ns(""));
    let edit = NSMenu::initWithTitle(NSMenu::alloc(mtm), &ns(words::EDIT));
    for (title, action, key) in [(words::CUT, sel!(cut:), "x"), (words::COPY, sel!(copy:), "c"), (words::PASTE, sel!(paste:), "v"), (words::SELECT_ALL, sel!(selectAll:), "a")] {
        // SAFETY: the actions are the text system's own; without a target they go to the field that has the keys
        let item = unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &ns(title), Some(action), &ns(key)) };
        edit.addItem(&item);
    }
    let holder = NSMenuItem::new(mtm);
    holder.setSubmenu(Some(&edit));
    bar.addItem(&holder);
    bar
}

fn main() {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(mtm);
    // no Dock icon, no menu bar of its own: the window is all there is
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    app.setMainMenu(Some(&edit_menu(mtm)));
    // keys go to the system's keychain, and what the app itself is allowed is the system's to say
    let env = Env { keys: Box::new(keychain::Keychain), may: Box::new(permit::state), ..Env::of_this_machine() };
    let state = App::build(mtm, Session::new(env));
    APP.with(|cell| *cell.borrow_mut() = Some(state));
    with_app(App::launch);
    app.run();
}
