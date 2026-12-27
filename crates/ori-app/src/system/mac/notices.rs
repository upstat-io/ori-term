//! The notification centre of macOS. It takes them only from an app in a bundle, and only
//! once the person has allowed it, for which it asks at the first one. If they refuse, that is
//! that: an icon that jumps instead is what people turn off first.

use crate::system::Notified as News;
use block2::{DynBlock, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, DefinedClass, define_class, msg_send};
use objc2_foundation::{NSArray, NSBundle, NSError, NSSet, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotification, UNNotificationAction, UNNotificationActionOptions, UNNotificationCategory, UNNotificationCategoryOptions, UNNotificationDefaultActionIdentifier,
    UNNotificationDismissActionIdentifier, UNNotificationPresentationOptions, UNNotificationRequest, UNNotificationResponse, UNNotificationSound, UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};
use ori_vt::terminal::Notice;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Leave {
    #[default]
    Unasked,
    Asked,
    Given,
    Refused,
}

#[derive(Default)]
struct Shared {
    leave: Leave,
    /// Those on show with their buttons, of which the system wants all at once.
    shown: BTreeMap<u64, Vec<String>>,
    /// What came before the person answered.
    waiting: BTreeMap<u64, Notice>,
}

struct Desk {
    shared: Mutex<Shared>,
    tell: Box<dyn Fn(News) + Send + Sync>,
}

impl Desk {
    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn gone(&self, key: u64) {
        let mut shared = self.lock();
        shared.waiting.remove(&key);
        if shared.shown.remove(&key).is_some() {
            drop(shared);
            (self.tell)(News::Ended { key });
        }
    }

    fn answered(self: &Arc<Self>, allowed: bool) {
        let mut shared = self.lock();
        shared.leave = if allowed { Leave::Given } else { Leave::Refused };
        let waiting = std::mem::take(&mut shared.waiting);
        drop(shared);
        for (key, notice) in waiting {
            if allowed { self.post(key, &notice) } else { self.gone(key) }
        }
    }

    fn post(self: &Arc<Self>, key: u64, notice: &Notice) {
        let center = UNUserNotificationCenter::currentNotificationCenter();
        let categories: Vec<_> = self.lock().shown.iter().map(|(key, buttons)| category(*key, buttons)).collect();
        center.setNotificationCategories(&NSSet::from_retained_slice(&categories));
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str(&notice.title));
        content.setBody(&NSString::from_str(&notice.body));
        content.setCategoryIdentifier(&name(key));
        if notice.sound != "silent" {
            content.setSound(Some(&UNNotificationSound::defaultSound()));
        }
        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(&name(key), &content, None);
        let desk = self.clone();
        let done = RcBlock::new(move |error: *mut NSError| {
            if !error.is_null() {
                desk.gone(key);
            }
        });
        center.addNotificationRequest_withCompletionHandler(&request, Some(&done));
    }
}

/// One of an app that has ended must not be taken for one of ours.
fn name(key: u64) -> Retained<NSString> {
    NSString::from_str(&format!("{}-{key}", std::process::id()))
}

fn key(name: &NSString) -> Option<u64> {
    name.to_string().strip_prefix(&format!("{}-", std::process::id()))?.parse().ok()
}

fn category(key: u64, buttons: &[String]) -> Retained<UNNotificationCategory> {
    let action = |(n, title): (usize, &String)| {
        let name = NSString::from_str(&(n + 1).to_string());
        UNNotificationAction::actionWithIdentifier_title_options(&name, &NSString::from_str(title), UNNotificationActionOptions::Foreground)
    };
    let actions: Vec<_> = buttons.iter().enumerate().map(action).collect();
    // Without the option nobody hears that one was put away.
    UNNotificationCategory::categoryWithIdentifier_actions_intentIdentifiers_options(&name(key), &NSArray::from_retained_slice(&actions), &NSArray::new(), UNNotificationCategoryOptions::CustomDismissAction)
}

define_class!(
    // SAFETY: an object of the root class with nothing to keep in order.
    #[unsafe(super(NSObject))]
    #[name = "OriNotices"]
    #[ivars = Arc<Desk>]
    struct Hearer;

    unsafe impl NSObjectProtocol for Hearer {}

    unsafe impl UNUserNotificationCenterDelegate for Hearer {
        /// Whether one shows while we are in front has been decided before.
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(&self, _: &UNUserNotificationCenter, _: &UNNotification, done: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>) {
            done.call((UNNotificationPresentationOptions::Banner | UNNotificationPresentationOptions::List | UNNotificationPresentationOptions::Sound,));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(&self, _: &UNUserNotificationCenter, response: &UNNotificationResponse, done: &DynBlock<dyn Fn()>) {
            let action = response.actionIdentifier();
            if let Some(key) = key(&response.notification().request().identifier()) {
                let desk = self.ivars();
                // SAFETY: both are names that the system defines for good.
                let (whole, away) = unsafe { (UNNotificationDefaultActionIdentifier, UNNotificationDismissActionIdentifier) };
                if *action != *away {
                    let button = if *action == *whole { None } else { action.to_string().parse().ok() };
                    (desk.tell)(News::Clicked { key, button, token: None });
                }
                desk.gone(key);
            }
            done.call(());
        }
    }
);

pub struct Service {
    desk: Arc<Desk>,
    /// The centre does not keep it.
    hearer: Option<Retained<Hearer>>,
}

impl Service {
    pub fn new(tell: impl Fn(News) + Send + Sync + 'static) -> Self {
        Self { desk: Arc::new(Desk { shared: Mutex::default(), tell: Box::new(tell) }), hearer: None }
    }

    /// Shows one, in place of what has the same key.
    pub fn show(&mut self, key: u64, notice: Notice) {
        // Asking for the centre without a bundle ends the program.
        let bundled = self.hearer.is_some() || NSBundle::mainBundle().bundleIdentifier().is_some();
        let mut shared = self.desk.lock();
        if !bundled || shared.leave == Leave::Refused {
            drop(shared);
            (self.desk.tell)(News::Ended { key });
            return;
        }
        shared.shown.insert(key, notice.buttons.clone());
        if shared.leave == Leave::Given {
            drop(shared);
            self.desk.post(key, &notice);
            return;
        }
        shared.waiting.insert(key, notice);
        if shared.leave == Leave::Unasked {
            shared.leave = Leave::Asked;
            drop(shared);
            self.ask();
        }
    }

    fn ask(&mut self) {
        let center = UNUserNotificationCenter::currentNotificationCenter();
        let hearer = Hearer::alloc().set_ivars(self.desk.clone());
        // SAFETY: the root class is begun this way.
        let hearer: Retained<Hearer> = unsafe { msg_send![super(hearer), init] };
        center.setDelegate(Some(ProtocolObject::from_ref(&*hearer)));
        self.hearer = Some(hearer);
        let desk = self.desk.clone();
        let done = RcBlock::new(move |allowed: Bool, _: *mut NSError| desk.answered(allowed.as_bool()));
        center.requestAuthorizationWithOptions_completionHandler(UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound, &done);
    }

    pub fn close(&mut self, key: u64) {
        if self.hearer.is_some() {
            take_back(&[name(key)]);
        }
        self.desk.gone(key);
    }
}

impl Drop for Service {
    /// Those that are left would lead nowhere.
    fn drop(&mut self) {
        let left: Vec<_> = self.desk.lock().shown.keys().map(|key| name(*key)).collect();
        if self.hearer.is_some() && !left.is_empty() {
            take_back(&left);
        }
    }
}

fn take_back(names: &[Retained<NSString>]) {
    let names = NSArray::from_retained_slice(names);
    let center = UNUserNotificationCenter::currentNotificationCenter();
    center.removePendingNotificationRequestsWithIdentifiers(&names);
    center.removeDeliveredNotificationsWithIdentifiers(&names);
}
