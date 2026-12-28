//! The notifications of Windows. Showing one can take long, so a thread does that, which
//! begins with the first and sleeps between them. The system knows us by a name in the
//! registry of the person, without which it shows nothing.

use super::identity::NAME;
use crate::system::Notified as News;
use ori_vt::terminal::Notice;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::{DateTime, IReference, PropertyValue, TypedEventHandler};
use windows::UI::Notifications::{ToastActivatedEventArgs, ToastDismissalReason, ToastDismissedEventArgs, ToastNotification, ToastNotificationManager, ToastNotifier};
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows::core::{HSTRING, Interface, Result};
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW};

/// The system refuses more buttons.
const BUTTONS: usize = 5;

/// None takes one back.
type Asked = Option<Notice>;

#[derive(Default)]
struct Shared {
    /// What is still to be done. Of one that changes quickly only the last is shown.
    asked: BTreeMap<u64, Asked>,
    /// Which showing of each is the one that counts.
    showing: HashMap<u64, u64>,
    showings: u64,
    over: bool,
}

struct Desk {
    shared: Mutex<Shared>,
    news: Condvar,
    tell: Box<dyn Fn(News) + Send + Sync>,
}

impl Desk {
    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// One has gone, unless another took its place meanwhile.
    fn gone(&self, key: u64, showing: u64) {
        let mut shared = self.lock();
        if shared.showing.get(&key) == Some(&showing) {
            shared.showing.remove(&key);
            drop(shared);
            (self.tell)(News::Ended { key });
        }
    }
}

pub struct Service {
    desk: Arc<Desk>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Service {
    pub fn new(tell: impl Fn(News) + Send + Sync + 'static) -> Self {
        Self { desk: Arc::new(Desk { shared: Mutex::default(), news: Condvar::new(), tell: Box::new(tell) }), thread: None }
    }

    /// Shows one, in place of what has the same key.
    pub fn show(&mut self, key: u64, notice: Notice) {
        if self.thread.is_none() {
            let desk = self.desk.clone();
            self.thread = std::thread::Builder::new().name("notices".into()).spawn(move || serve(&desk)).ok();
        }
        let mut shared = self.desk.lock();
        if self.thread.is_some() {
            shared.asked.insert(key, Some(notice));
            self.desk.news.notify_one();
        } else {
            drop(shared);
            (self.desk.tell)(News::Ended { key });
        }
    }

    pub fn close(&mut self, key: u64) {
        self.desk.lock().asked.insert(key, None);
        self.desk.news.notify_one();
    }
}

impl Drop for Service {
    /// Those that are left would lead nowhere.
    fn drop(&mut self) {
        self.desk.lock().over = true;
        self.desk.news.notify_one();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn serve(desk: &Arc<Desk>) {
    let group = HSTRING::from(std::process::id().to_string());
    let name = HSTRING::from(NAME);
    let notifier = register().and_then(|()| ToastNotificationManager::CreateToastNotifierWithId(&name));
    // They tell of a click only while they are held.
    let mut held: HashMap<u64, ToastNotification> = HashMap::new();
    let mut shared = desk.lock();
    while !shared.over {
        held.retain(|key, _| shared.showing.contains_key(key));
        let Some((key, asked)) = shared.asked.pop_first() else {
            shared = desk.news.wait(shared).unwrap_or_else(PoisonError::into_inner);
            continue;
        };
        let shown = asked.is_some();
        shared.showings += 1;
        let showing = shared.showings;
        shared.showing.insert(key, showing);
        drop(shared);
        let toast = asked.and_then(|notice| show(notifier.as_ref().ok()?, desk, &group, key, showing, &notice).ok());
        match toast {
            Some(toast) => {
                held.insert(key, toast);
            }
            None => {
                if !shown && let Ok(history) = ToastNotificationManager::History() {
                    let _ = history.RemoveGroupedTagWithId(&HSTRING::from(key.to_string()), &group, &name);
                }
                desk.gone(key, showing);
            }
        }
        shared = desk.lock();
    }
    if !held.is_empty() && let Ok(history) = ToastNotificationManager::History() {
        let _ = history.RemoveGroupWithId(&group, &name);
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Whether our installer put this program where it is, and took itself away since. The program
/// itself stays there for as long as it runs.
fn is_removed(app: &Path, local: &Path) -> bool {
    app.parent().is_some_and(|folder| folder == local.join(r"Programs\Ori Term") && !folder.join("ori-setup.exe").exists())
}

/// Once the app was removed nothing is shown any more: we and the system would write of it in the
/// registry, and nobody would take that back.
fn may_show() -> Result<()> {
    match (std::env::current_exe(), std::env::var_os("LOCALAPPDATA")) {
        (Ok(app), Some(local)) if is_removed(&app, Path::new(&local)) => Err(windows::core::Error::from_hresult(windows::core::HRESULT::from_win32(ERROR_FILE_NOT_FOUND))),
        _ => Ok(()),
    }
}

/// Tells the system what we are called, which it shows above each.
fn register() -> Result<()> {
    may_show()?;
    let (key, entry, name) = (wide(&format!("Software\\Classes\\AppUserModelId\\{NAME}")), wide("DisplayName"), wide(env!("ORI_NAME")));
    // SAFETY: all three end with a zero, and the size is that of the last.
    let result = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), entry.as_ptr(), REG_SZ, name.as_ptr().cast(), (name.len() * 2) as u32) };
    if result == ERROR_SUCCESS { Ok(()) } else { Err(windows::core::Error::from_hresult(windows::core::HRESULT::from_win32(result))) }
}

fn show(notifier: &ToastNotifier, desk: &Arc<Desk>, group: &HSTRING, key: u64, showing: u64, notice: &Notice) -> Result<ToastNotification> {
    may_show()?;
    let document = XmlDocument::new()?;
    document.LoadXml(&HSTRING::from(told(notice)))?;
    let toast = ToastNotification::CreateToastNotification(&document)?;
    toast.SetTag(&HSTRING::from(key.to_string()))?;
    toast.SetGroup(group)?;
    if let Some(ms) = notice.stays.filter(|ms| *ms > 0) {
        // SAFETY: it only gives the time.
        let now = unsafe { GetSystemTimeAsFileTime() };
        let now = (i64::from(now.dwHighDateTime) << 32) | i64::from(now.dwLowDateTime);
        let end = PropertyValue::CreateDateTime(DateTime { UniversalTime: now + i64::from(ms) * 10_000 })?;
        toast.SetExpirationTime(&end.cast::<IReference<DateTime>>()?)?;
    }
    let on = desk.clone();
    toast.Activated(&TypedEventHandler::new(move |_, given: windows::core::Ref<'_, windows::core::IInspectable>| {
        let words = given.ok()?.cast::<ToastActivatedEventArgs>()?.Arguments()?.to_string();
        (on.tell)(News::Clicked { key, button: words.parse().ok(), token: None });
        // It leaves the list as well, and says no more of that.
        on.gone(key, showing);
        Ok(())
    }))?;
    let on = desk.clone();
    toast.Dismissed(&TypedEventHandler::new(move |_, given: windows::core::Ref<'_, ToastDismissedEventArgs>| {
        // One whose time is over waits in the list, where it can still be clicked.
        if given.ok()?.Reason()? != ToastDismissalReason::TimedOut {
            on.gone(key, showing);
        }
        Ok(())
    }))?;
    let on = desk.clone();
    toast.Failed(&TypedEventHandler::new(move |_, _| {
        on.gone(key, showing);
        Ok(())
    }))?;
    notifier.Show(&toast)?;
    Ok(toast)
}

/// As text and never as markup, whatever a program puts there.
fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' | '\t' => out.push(c),
            // The reader refuses the whole for one of these.
            c if c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}') => {}
            c => out.push(c),
        }
    }
    out
}

fn told(notice: &Notice) -> String {
    let mut out = String::from(if notice.stays == Some(0) { "<toast launch=\"show\" duration=\"long\">" } else { "<toast launch=\"show\">" });
    let _ = write!(out, "<visual><binding template=\"ToastGeneric\"><text>{}</text>", escaped(&notice.title));
    if !notice.body.is_empty() {
        let _ = write!(out, "<text>{}</text>", escaped(&notice.body));
    }
    out.push_str("</binding></visual>");
    if !notice.buttons.is_empty() {
        out.push_str("<actions>");
        for (n, button) in notice.buttons.iter().take(BUTTONS).enumerate() {
            let _ = write!(out, "<action content=\"{}\" arguments=\"{}\"/>", escaped(button), n + 1);
        }
        out.push_str("</actions>");
    }
    out.push_str(if notice.sound == "silent" { "<audio silent=\"true\"/></toast>" } else { "</toast>" });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_copy_whose_installer_is_gone_counts_as_removed() {
        let local = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../.local/test/notices-{}", std::process::id()));
        let folder = local.join(r"Programs\Ori Term");
        std::fs::create_dir_all(&folder).unwrap();
        let app = folder.join("ori-term.exe");
        assert!(is_removed(&app, &local));
        // One that somebody unpacked elsewhere never had an installer.
        assert!(!is_removed(&local.join("ori-term.exe"), &local));
        std::fs::write(folder.join("ori-setup.exe"), "").unwrap();
        assert!(!is_removed(&app, &local));
        std::fs::remove_dir_all(local).unwrap();
    }

    #[test]
    fn nothing_that_a_program_says_is_markup() {
        let bad = "</text><image src=\"http://x/y.png\"/><text>\u{1}\u{ffff}&amp;";
        let notice = Notice { buttons: vec!["\" arguments=\"9".into(), "b".into(), "c".into(), "d".into(), "e".into(), "f".into()], ..Notice::new(bad, bad) };
        let said = told(&notice);
        assert!(!said.contains("<image") && !said.contains('\u{1}') && said.contains("&amp;amp;"), "{said}");
        assert_eq!((said.matches("<action ").count(), said.matches("<text>").count()), (BUTTONS, 2));
        let document = XmlDocument::new().unwrap();
        document.LoadXml(&HSTRING::from(said)).unwrap();
        assert_eq!(document.GetElementsByTagName(&HSTRING::from("action")).unwrap().Length().unwrap(), BUTTONS as u32);
    }
}
