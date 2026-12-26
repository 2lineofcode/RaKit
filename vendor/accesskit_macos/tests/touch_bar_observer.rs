use std::{ffi::c_void, ptr};

use accesskit::{ActionHandler, ActionRequest, ActivationHandler, TreeUpdate};
use accesskit_macos::SubclassingAdapter;
use objc2::{msg_send, runtime::AnyObject};
use objc2_app_kit::NSView;
use objc2_foundation::{MainThreadMarker, NSObject, NSRect, NSString};

struct Handler;

impl ActivationHandler for Handler {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        None
    }
}

impl ActionHandler for Handler {
    fn do_action(&mut self, _: ActionRequest) {}
}

fn main() {
    let mtm = MainThreadMarker::new().unwrap();
    let view = unsafe { NSView::initWithFrame(mtm.alloc(), NSRect::ZERO) };
    let observer = NSObject::new();
    let key = NSString::from_str("nextResponder");
    let context = ptr::null_mut::<c_void>();
    let adapter = unsafe {
        SubclassingAdapter::new(
            (&*view as *const NSView).cast_mut().cast(),
            Handler,
            Handler,
        )
    };
    let object: &AnyObject = &view;
    let adapter_class = object.class();

    unsafe {
        let _: () = msg_send![&*view, addObserver: &*observer, forKeyPath: &*key, options: 0usize, context: context];
    }
    let observed_class = object.class();
    assert!(!ptr::eq(observed_class, adapter_class));
    drop(adapter);
    assert!(ptr::eq(object.class(), observed_class));
    unsafe {
        let _: *mut AnyObject = msg_send![&*view, accessibilityChildren];
        let _: () =
            msg_send![&*view, removeObserver: &*observer, forKeyPath: &*key, context: context];
    }
    assert!(ptr::eq(object.class(), adapter_class));
}
