//! Tells which programs have sent a notification. Only the sender is read, never what it says.
//!
//! Windows has an event for this, but only for programs from its store. So a thread waits until
//! Windows writes down in the registry that a program has sent something. Nothing runs until then.

use super::shell::init_com;
use crate::engine::{MSG_NEWS, Notify};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::UI::Notifications::Management::{UserNotificationListener, UserNotificationListenerAccessStatus};
use windows::UI::Notifications::NotificationKinds;
use windows::Win32::Foundation::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::*;
use windows::core::{Result, w};

#[derive(Clone, PartialEq, Debug)]
pub struct Note {
    pub id: u32,
    /// Id and name of the program that sent it.
    pub app: String,
    pub name: String,
}

impl Note {
    pub fn is_from(&self, key: &str, name: &str) -> bool {
        // What a phone passes on carries the names of its apps, which are not the ones in the bar.
        let phone = self.app.contains("!YourPhoneNotifications");
        self.app.eq_ignore_ascii_case(key) || (!phone && !name.is_empty() && self.name.to_lowercase() == name.to_lowercase())
    }
}

/// An event that both sides may use; closed when the last one lets go.
struct Event(HANDLE);
// SAFETY: event handles may be used from any thread.
unsafe impl Send for Event {}
unsafe impl Sync for Event {}
impl Event {
    /// With `stays` it keeps its state, otherwise it ends one wait.
    fn new(stays: bool) -> Option<Event> {
        // SAFETY: an unnamed event of our own.
        unsafe { CreateEventW(None, stays, false, None) }.ok().map(Event)
    }
    fn set(&self) {
        // SAFETY: the handle is open as long as `self`.
        unsafe {
            let _ = SetEvent(self.0);
        }
    }
}
impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: our own handle.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

pub struct Notes {
    found: Arc<Mutex<Option<Vec<Note>>>>,
    /// Ends the thread, and makes it look again.
    stop: Arc<Event>,
    again: Arc<Event>,
}

impl Notes {
    /// Sends `MSG_NEWS` whenever [`Notes::take`] has something new.
    pub fn start(notify: Notify) -> Option<Notes> {
        let (stop, again) = (Arc::new(Event::new(true)?), Arc::new(Event::new(false)?));
        let found = Arc::new(Mutex::new(None));
        let (out, end, look) = (found.clone(), stop.clone(), again.clone());
        std::thread::spawn(move || {
            init_com();
            watch(&end, &look, |list| {
                *out.lock().unwrap() = Some(list);
                notify.send(MSG_NEWS);
            })
        });
        Some(Notes { found, stop, again })
    }
    /// Looks whether notifications are gone, which Windows does not tell.
    pub fn look_again(&self) {
        self.again.set();
    }
    /// Everything in the notification centre, if it changed since the last call.
    pub fn take(&self) -> Option<Vec<Note>> {
        self.found.lock().unwrap().take()
    }
}
impl Drop for Notes {
    fn drop(&mut self) {
        self.stop.set();
    }
}

fn list(l: &UserNotificationListener) -> Result<Vec<Note>> {
    let all = l.GetNotificationsAsync(NotificationKinds::Toast)?.join()?;
    let note = |n: windows::UI::Notifications::UserNotification| {
        let app = n.AppInfo()?;
        let name = app.DisplayInfo().and_then(|d| d.DisplayName()).unwrap_or_default();
        Ok::<_, windows::core::Error>(Note { id: n.Id()?, app: app.AppUserModelId()?.to_string_lossy(), name: name.to_string_lossy() })
    };
    Ok((&all).into_iter().filter_map(|n| note(n).ok()).collect())
}

fn watch(stop: &Event, again: &Event, mut tell: impl FnMut(Vec<Note>)) {
    let Ok(l) = UserNotificationListener::Current() else { return };
    // The user can forbid this in the privacy settings of Windows.
    if l.GetAccessStatus() != Ok(UserNotificationListenerAccessStatus::Allowed) {
        return;
    }
    let Some(news) = Event::new(false) else { return };
    let path = w!(r"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings");
    let mut key = HKEY::default();
    // SAFETY: constant path and valid out pointer; the key is closed at the end.
    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, path, None, KEY_NOTIFY, &mut key).is_err() {
            return;
        }
        let ask = || RegNotifyChangeKeyValue(key, true, REG_NOTIFY_CHANGE_LAST_SET | REG_NOTIFY_CHANGE_NAME, Some(news.0), true);
        let mut last = None;
        let mut wait = INFINITE;
        while ask().is_ok() {
            if let Ok(now) = list(&l)
                && last.as_ref() != Some(&now)
            {
                last = Some(now.clone());
                tell(now);
            }
            let woken = WaitForMultipleObjects(&[stop.0, news.0, again.0], false, wait);
            // Some programs take their notification back once it was on screen, so look a second time.
            wait = if woken.0 == WAIT_OBJECT_0.0 + 1 { SECOND_LOOK } else { INFINITE };
            // Several changes belong to one notification.
            if woken == WAIT_OBJECT_0 || woken == WAIT_FAILED || WaitForSingleObject(stop.0, 120) == WAIT_OBJECT_0 {
                break;
            }
        }
        let _ = RegCloseKey(key);
    }
}
const SECOND_LOOK: u32 = 9000;

/// A notification that goes away sooner than this was closed by its own program, not by the user.
const BRIEF: Duration = Duration::from_secs(12);

struct Call {
    note: Note,
    at: Instant,
    gone: bool,
}

/// The notifications that came in since the user last looked at the program.
#[derive(Default)]
pub struct Calls {
    /// What is in the notification centre, `None` until the first look.
    known: Option<Vec<u32>>,
    open: Vec<Call>,
}

impl Calls {
    /// Returns what is new. What was there before Zack started does not count.
    pub fn update(&mut self, list: Vec<Note>, now: Instant) -> Vec<Note> {
        let ids: Vec<u32> = list.iter().map(|n| n.id).collect();
        let before = self.known.replace(ids.clone());
        self.open.retain_mut(|c| {
            if !c.gone && !ids.contains(&c.note.id) {
                c.gone = now.duration_since(c.at) < BRIEF;
                return c.gone;
            }
            true
        });
        let Some(before) = before else { return vec![] };
        let new: Vec<Note> = list.into_iter().filter(|n| !before.contains(&n.id)).collect();
        self.open.extend(new.iter().map(|n| Call { note: n.clone(), at: now, gone: false }));
        new
    }
    pub fn count(&self, of: impl Fn(&Note) -> bool) -> usize {
        self.open.iter().filter(|c| of(&c.note)).count()
    }
    /// The user has seen these.
    pub fn seen(&mut self, of: impl Fn(&Note) -> bool) {
        self.open.retain(|c| !of(&c.note));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn note(id: u32, app: &str, name: &str) -> Note {
        Note { id, app: app.into(), name: name.into() }
    }
    #[test]
    fn counts_what_came_in_since_the_last_look() {
        let (mut c, t) = (Calls::default(), Instant::now());
        let (a, b, d) = (note(1, "Claude!x", "Claude"), note(2, "Claude!x", "Claude"), note(3, "com.discord", "Discord"));
        let claude = |n: &Note| n.is_from("claude!X", "");
        assert!(c.update(vec![a.clone()], t).is_empty());
        assert_eq!(c.update(vec![a.clone(), b.clone(), d.clone()], t), [b.clone(), d.clone()]);
        assert_eq!((c.count(claude), c.count(|n| n.is_from(r"c:\discord.exe", "discord"))), (1, 1));
        // Discord takes its message back at once; the user clears the other one much later.
        c.update(vec![a.clone(), b.clone()], t + Duration::from_secs(5));
        c.update(vec![a.clone()], t + Duration::from_secs(60));
        assert_eq!((c.count(claude), c.count(|_| true)), (0, 1));
        c.seen(|n| n.name == "Discord");
        assert_eq!(c.count(|_| true), 0);
    }
    #[test]
    fn a_phone_is_not_the_program_in_the_bar() {
        let n = note(1, "Microsoft.YourPhone_8!YourPhoneNotifications_com.discord", "Discord");
        assert!(!n.is_from(r"c:\discord.exe", "Discord"));
    }
}
