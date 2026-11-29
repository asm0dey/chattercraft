//! macOS pieces: the Dock badge, and the `mmauth://` sign-in link, which macOS hands to the
//! running app as an Apple event (not as a program argument as on Linux).
use objc2::rc::Retained;
use objc2::runtime::NSObject;
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::NSApplication;
use objc2_foundation::{NSAppleEventDescriptor, NSAppleEventManager, NSString};

/// Four-character Apple event codes: 'GURL' (get URL) and '----' (the direct object).
const GURL: u32 = u32::from_be_bytes(*b"GURL");
const DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ChattercraftUrlHandler"]
    struct UrlHandler;

    impl UrlHandler {
        #[unsafe(method(handleGetURLEvent:withReplyEvent:))]
        fn handle_get_url(&self, event: &NSAppleEventDescriptor, _reply: &NSAppleEventDescriptor) {
            let url = event.paramDescriptorForKeyword(DIRECT_OBJECT).and_then(|d| d.stringValue());
            if let Some(url) = url {
                // hand it to the sign-in that is waiting, as a second copy does on Linux
                let _ = crate::sso::forward(&url.to_string());
            }
        }
    }
);

/// Receive `mmauth://` links while the app runs (registered by the bundle's Info.plist).
pub fn install_url_handler() {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let handler: Retained<UrlHandler> = unsafe { msg_send![UrlHandler::alloc(mtm), init] };
    let manager = NSAppleEventManager::sharedAppleEventManager();
    unsafe {
        manager.setEventHandler_andSelector_forEventClass_andEventID(AsRef::<objc2::runtime::AnyObject>::as_ref(&*handler), sel!(handleGetURLEvent:withReplyEvent:), GURL, GURL);
    }
    // the event manager doesn't keep its handler alive
    std::mem::forget(handler);
}

/// The number on the Dock icon; empty hides it.
pub fn set_dock_badge(text: &str) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let tile = NSApplication::sharedApplication(mtm).dockTile();
    let label = (!text.is_empty()).then(|| NSString::from_str(text));
    tile.setBadgeLabel(label.as_deref());
}
