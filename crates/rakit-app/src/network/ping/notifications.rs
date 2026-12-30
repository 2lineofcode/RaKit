use super::*;

#[cfg(target_os = "linux")]
pub(super) fn deliver_alert(event: Alert, host: &str) -> Result<(), String> {
    let title = match event {
        Alert::NoReply => t("Ping: No reply"),
        Alert::Recovered => t("Ping: Recovered"),
    };
    let mut command = std::process::Command::new("/usr/bin/notify-send");
    command.args(["--", title, host]);
    let output = rakit_core::process_wait::run_prepared(
        command,
        &std::sync::atomic::AtomicBool::new(false),
        Duration::from_secs(3),
    )?;
    if output.success {
        Ok(())
    } else {
        Err("Unable to send notification.".into())
    }
}

#[cfg(target_os = "macos")]
#[allow(deprecated)]
pub(super) fn deliver_alert(event: Alert, host: &str) -> Result<(), String> {
    use objc2_foundation::{NSBundle, NSString, NSUserNotification, NSUserNotificationCenter};
    objc2::rc::autoreleasepool(|_| {
        if NSBundle::mainBundle().bundleIdentifier().is_none() {
            return Err(t("Ping notifications require a macOS app bundle.").into());
        }
        let (title, message) = match event {
            Alert::NoReply => (t("Ping: No reply"), t("{0} has stopped replying to Ping.")),
            Alert::Recovered => (t("Ping: Recovered"), t("{0} is replying to Ping again.")),
        };
        let notification = NSUserNotification::new();
        notification.setTitle(Some(&NSString::from_str(title)));
        notification.setInformativeText(Some(&NSString::from_str(&message.replace("{0}", host))));
        NSUserNotificationCenter::defaultUserNotificationCenter()
            .deliverNotification(&notification);
        Ok(())
    })
}
