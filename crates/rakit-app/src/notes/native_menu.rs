use gpui::{Pixels, Point, SharedString, Window};
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained, sel,
};
use objc2_app_kit::{NSMenu, NSMenuItem, NSView};
use objc2_foundation::{NSObject, NSPoint, NSString};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::cell::Cell;

pub(super) enum Item {
    Separator,
    Action(SharedString, bool, usize),
    Submenu(SharedString, bool, Vec<Item>),
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = Cell<Option<usize>>]
    struct NotesMenuTarget;

    impl NotesMenuTarget {
        #[unsafe(method(selectNoteMenuItem:))]
        fn select_item(&self, item: &NSMenuItem) {
            self.ivars().set(usize::try_from(item.tag()).ok());
        }
    }
);

pub(super) fn view(window: &Window) -> Option<Retained<NSView>> {
    let RawWindowHandle::AppKit(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw()
    else {
        return None;
    };
    // SAFETY: GPUI provides a live NSView on the main thread.
    unsafe { Retained::retain(handle.ns_view.cast::<NSView>().as_ptr()) }
}

fn build(items: &[Item], target: &NotesMenuTarget) -> Retained<NSMenu> {
    let mtm = target.mtm();
    let empty = NSString::from_str("");
    let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &empty);
    menu.setAutoenablesItems(false);
    for item in items {
        let (label, enabled, action) = match item {
            Item::Separator => {
                menu.addItem(&NSMenuItem::separatorItem(mtm));
                continue;
            }
            Item::Action(label, enabled, _) => (label, *enabled, Some(sel!(selectNoteMenuItem:))),
            Item::Submenu(label, enabled, _) => (label, *enabled, None),
        };
        // SAFETY: the target is retained throughout menu tracking and receives NSMenuItem.
        let native = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str(label),
                action,
                &empty,
            )
        };
        match item {
            Item::Action(_, _, index) => {
                native.setTag(*index as isize);
                // SAFETY: target outlives the menu.
                unsafe { native.setTarget(Some(target.as_ref())) };
            }
            Item::Submenu(_, _, items) => native.setSubmenu(Some(&build(items, target))),
            Item::Separator => unreachable!(),
        }
        native.setEnabled(enabled);
        menu.addItem(&native);
    }
    menu
}

pub(super) fn popup(view: &NSView, position: Point<Pixels>, items: &[Item]) -> Option<usize> {
    let mtm = MainThreadMarker::new()?;
    let window = view.window()?;
    if !window.isKeyWindow() {
        return None;
    }
    let target = NotesMenuTarget::alloc(mtm).set_ivars(Cell::new(None));
    // SAFETY: NSObject's initializer is used with initialized Rust ivars.
    let target: Retained<NotesMenuTarget> = unsafe { msg_send![super(target), init] };
    let menu = build(items, &target);
    let x = f64::from(f32::from(position.x));
    let y = f64::from(f32::from(position.y));
    let y = if view.isFlipped() {
        y
    } else {
        view.bounds().size.height - y
    };
    menu.popUpMenuPositioningItem_atLocation_inView(None, NSPoint::new(x, y), Some(view));
    target.ivars().get()
}
