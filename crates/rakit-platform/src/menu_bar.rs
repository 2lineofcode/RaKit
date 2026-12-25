//! AppKit status item and native context menu.
use async_channel::Sender;
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, rc::Retained,
    runtime::AnyObject, sel,
};
use objc2_app_kit::{
    NSAccessibility, NSApplication, NSApplicationActivationPolicy,
    NSAttributedStringNSStringDrawing, NSCellImagePosition, NSColor, NSEvent, NSEventMask,
    NSEventType, NSFont, NSFontAttributeName, NSForegroundColorAttributeName, NSImage,
    NSKernAttributeName, NSMenu, NSMenuItem, NSScreen, NSStatusBar, NSStatusBarButton,
    NSStatusItem, NSStringDrawing, NSVariableStatusItemLength,
};
use objc2_foundation::{
    NSAttributedString, NSData, NSDictionary, NSMutableAttributedString, NSNumber, NSObject,
    NSPoint, NSPointInRect, NSRange, NSString,
};

#[derive(Clone, Copy, Debug)]
pub struct Anchor {
    pub center: f64,
    pub bottom: f64,
    pub left: f64,
    pub right: f64,
}

#[derive(Clone, Copy)]
pub enum Event {
    Toggle(Anchor),
    Context,
    Blurred(std::time::Instant),
    Open,
    Workspace(usize),
    Quit,
    Refresh,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Sender<Event>]
    struct Target;

    impl Target {
        #[unsafe(method(statusClicked:))]
        fn status_clicked(&self, button: &NSStatusBarButton) {
            let app = NSApplication::sharedApplication(self.mtm());
            let event = if app.currentEvent().is_some_and(|event| event.r#type() == NSEventType::RightMouseUp) {
                Event::Context
            } else {
                let Some(anchor) = anchor(button, self.mtm()) else { return };
                Event::Toggle(anchor)
            };
            let _ = self.ivars().try_send(event);
        }

        #[unsafe(method(openRaKit:))]
        fn open(&self, _sender: &NSMenuItem) {
            let _ = self.ivars().try_send(Event::Open);
        }

        #[unsafe(method(quitRaKit:))]
        fn quit(&self, _sender: &NSMenuItem) {
            let _ = self.ivars().try_send(Event::Quit);
        }
    }
);

fn anchor(button: &NSStatusBarButton, mtm: MainThreadMarker) -> Option<Anchor> {
    // AppKit can leave the status window's screen unset even while the item is visible.
    let screens = NSScreen::screens(mtm);
    // RaKit hangs the panel from the status window, which spans the menu bar's height.
    let rect = button.window().map(|window| {
        let mut rect = window.convertRectToScreen(button.convertRect_toView(button.bounds(), None));
        let frame = window.frame();
        rect.origin.y = frame.origin.y;
        rect.size.height = frame.size.height;
        rect
    });
    let hit = |point: NSPoint| {
        screens
            .iter()
            .find(|screen| NSPointInRect(point, screen.frame()))
    };
    if let Some(rect) = rect {
        let center = NSPoint::new(
            rect.origin.x + rect.size.width / 2.,
            rect.origin.y + rect.size.height / 2.,
        );
        if let Some(screen) = hit(center) {
            let visible = screen.visibleFrame();
            if center.y >= visible.origin.y + visible.size.height {
                return Some(Anchor {
                    center: center.x,
                    bottom: rect.origin.y,
                    left: visible.origin.x,
                    right: visible.origin.x + visible.size.width,
                });
            }
        }
    }
    let mouse = NSEvent::mouseLocation();
    let screen = hit(mouse).or_else(|| NSScreen::mainScreen(mtm))?;
    let visible = screen.visibleFrame();
    Some(Anchor {
        center: mouse.x,
        bottom: visible.origin.y + visible.size.height,
        left: visible.origin.x,
        right: visible.origin.x + visible.size.width,
    })
}

pub struct Status {
    bar: Retained<NSStatusBar>,
    item: Retained<NSStatusItem>,
    button: Retained<NSStatusBarButton>,
    image: Retained<NSImage>,
    target: Retained<Target>,
}

impl Status {
    pub fn new(sender: Sender<Event>, mtm: MainThreadMarker) -> Option<Self> {
        let image = NSImage::initWithData(
            NSImage::alloc(),
            &NSData::with_bytes(include_bytes!("tray-template.png")),
        )?;
        image.setTemplate(true);
        image.setSize(objc2_foundation::NSSize::new(18., 18.));
        let bar = NSStatusBar::systemStatusBar();
        let item = bar.statusItemWithLength(NSVariableStatusItemLength);
        let Some(button) = item.button(mtm) else {
            bar.removeStatusItem(&item);
            return None;
        };
        let target = Target::alloc(mtm).set_ivars(sender);
        // SAFETY: The subclass has initialized ivars and the selectors below have AppKit action signatures.
        let target: Retained<Target> = unsafe { objc2::msg_send![super(target), init] };
        unsafe {
            button.setTarget(Some(&target));
            button.setAction(Some(sel!(statusClicked:)));
        }
        button.sendActionOn(NSEventMask::LeftMouseUp | NSEventMask::RightMouseUp);
        button.setImagePosition(NSCellImagePosition::ImageLeading);
        Some(Self {
            bar,
            item,
            button,
            image,
            target,
        })
    }

    pub fn context_menu(&self, open: &str, quit: &str) {
        let mtm = self.target.mtm();
        let menu = NSMenu::new(mtm);
        for (title, action) in [(open, sel!(openRaKit:)), (quit, sel!(quitRaKit:))] {
            if menu.numberOfItems() > 0 {
                menu.addItem(&NSMenuItem::separatorItem(mtm));
            }
            // SAFETY: Both selectors accept an NSMenuItem and the target outlives the menu.
            unsafe {
                let row = NSMenuItem::initWithTitle_action_keyEquivalent(
                    NSMenuItem::alloc(mtm),
                    &NSString::from_str(title),
                    Some(action),
                    &NSString::new(),
                );
                row.setTarget(Some(&self.target));
                menu.addItem(&row);
            }
        }
        // Lending the menu to the status item lets AppKit hang it below the menu bar.
        self.item.setMenu(Some(&menu));
        // SAFETY: The button belongs to this status item and takes no sender.
        unsafe { self.button.performClick(None) };
        self.item.setMenu(None);
    }

    pub fn update(
        &self,
        icon: bool,
        dev: bool,
        font_size: Option<u64>,
        metrics: &[Metric<'_>],
        description: &str,
    ) {
        self.button.setImage(icon.then_some(&*self.image));
        let font = NSFont::menuBarFontOfSize(font_size.unwrap_or(0) as f64);
        let digits = NSFont::monospacedDigitSystemFontOfSize_weight(font.pointSize(), 0.);
        let unit_font = NSFont::menuBarFontOfSize(font.pointSize() - 2.);
        // SAFETY: Attributes match the value types defined by AppKit. All ranges are UTF-16.
        let styled = unsafe {
            let attrs =
                NSDictionary::<NSString, AnyObject>::from_slices(&[NSFontAttributeName], &[&font]);
            let styled = NSMutableAttributedString::initWithString_attributes(
                NSMutableAttributedString::alloc(),
                &NSString::from_str(if dev { "·" } else { "" }),
                Some(&attrs),
            );
            for metric in metrics {
                if styled.length() > 0 {
                    let separator = NSAttributedString::initWithString_attributes(
                        NSAttributedString::alloc(),
                        &NSString::from_str("  "),
                        Some(&attrs),
                    );
                    styled.appendAttributedString(&separator);
                }
                let start = styled.length();
                let text = NSAttributedString::initWithString_attributes(
                    NSAttributedString::alloc(),
                    &NSString::from_str(metric.text),
                    Some(&attrs),
                );
                styled.appendAttributedString(&text);
                let range = NSRange::new(start, text.length());
                if let Some(dot) = metric.dot {
                    let color = match dot {
                        Dot::Green => NSColor::systemGreenColor(),
                        Dot::Orange => NSColor::systemOrangeColor(),
                        Dot::Red => NSColor::systemRedColor(),
                        Dot::Gray => NSColor::systemGrayColor(),
                    };
                    styled.addAttribute_value_range(NSForegroundColorAttributeName, &color, range);
                } else {
                    styled.addAttribute_value_range(NSFontAttributeName, &digits, range);
                    if let Some((number, unit)) = metric.text.split_once('\u{2009}') {
                        let start = start + number.encode_utf16().count() + 1;
                        styled.addAttribute_value_range(
                            NSFontAttributeName,
                            &unit_font,
                            NSRange::new(start, unit.encode_utf16().count()),
                        );
                    }
                    pad_metric(
                        &styled,
                        range,
                        metric.width,
                        metric.units,
                        &digits,
                        &unit_font,
                    );
                }
            }
            styled
        };
        self.button.setAttributedTitle(&styled);
        let description = NSString::from_str(description);
        self.button.setAccessibilityLabel(Some(&description));
        self.button.setToolTip(Some(&description));
        self.item.setLength(if !icon && styled.length() > 0 {
            styled.size().width.ceil()
        } else {
            NSVariableStatusItemLength
        });
    }
}

impl Drop for Status {
    fn drop(&mut self) {
        self.bar.removeStatusItem(&self.item);
    }
}

#[derive(Clone, Copy)]
pub enum Dot {
    Green,
    Orange,
    Red,
    Gray,
}

pub struct Metric<'a> {
    pub text: &'a str,
    pub dot: Option<Dot>,
    pub width: &'a str,
    pub units: &'a [&'a str],
}

pub fn dock_visible(visible: bool, mtm: MainThreadMarker) -> bool {
    NSApplication::sharedApplication(mtm).setActivationPolicy(if visible {
        NSApplicationActivationPolicy::Regular
    } else {
        NSApplicationActivationPolicy::Accessory
    })
}

fn pad_metric(
    title: &NSMutableAttributedString,
    range: NSRange,
    integer: &str,
    units: &[&str],
    digits: &NSFont,
    unit_font: &NSFont,
) {
    // SAFETY: The measured strings use an NSFont attribute, and the spacer uses an NSNumber kern.
    unsafe {
        let digit_attrs =
            NSDictionary::<NSString, AnyObject>::from_slices(&[NSFontAttributeName], &[digits]);
        let unit_attrs =
            NSDictionary::<NSString, AnyObject>::from_slices(&[NSFontAttributeName], &[unit_font]);
        let measure = |text: &str, attrs: &NSDictionary<NSString, AnyObject>| {
            NSString::from_str(text)
                .sizeWithAttributes(Some(attrs))
                .width
        };
        let digits_width = measure(&format!("{integer}.8\u{2009}"), &digit_attrs)
            .max(measure(&format!("{integer},8\u{2009}"), &digit_attrs));
        let unit_width = units
            .iter()
            .map(|unit| measure(unit, &unit_attrs))
            .fold(0., f64::max);
        let padding =
            digits_width + unit_width - title.attributedSubstringFromRange(range).size().width;
        if padding > 0. {
            let space = "\u{00a0}";
            let kern = NSNumber::numberWithDouble(padding - measure(space, &digit_attrs));
            let attrs = NSDictionary::<NSString, AnyObject>::from_slices(
                &[NSFontAttributeName, NSKernAttributeName],
                &[digits, &kern],
            );
            let spacer = NSAttributedString::initWithString_attributes(
                NSAttributedString::alloc(),
                &NSString::from_str("\u{00a0}\u{200b}"),
                Some(&attrs),
            );
            title.insertAttributedString_atIndex(&spacer, range.location + range.length);
        }
    }
}
