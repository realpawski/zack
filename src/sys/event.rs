//! An event both sides of a thread may use; closed when the last one lets go.

use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Threading::*;

pub struct Event(HANDLE);
// SAFETY: event handles may be used from any thread.
unsafe impl Send for Event {}
unsafe impl Sync for Event {}

impl Event {
    /// With `stays` it keeps its state, otherwise it ends one wait.
    pub fn new(stays: bool) -> Option<Event> {
        // SAFETY: an unnamed event of our own.
        unsafe { CreateEventW(None, stays, false, None) }.ok().map(Event)
    }
    pub fn set(&self) {
        // SAFETY: the handle is open as long as `self`.
        unsafe {
            let _ = SetEvent(self.0);
        }
    }
    pub fn handle(&self) -> HANDLE {
        self.0
    }
    /// Waits until one of them is set and returns its place, or `None` when the time is over.
    pub fn first(list: &[&Event], ms: u32) -> Option<usize> {
        let h: Vec<HANDLE> = list.iter().map(|e| e.0).collect();
        // SAFETY: all handles are open.
        let r = unsafe { WaitForMultipleObjects(&h, false, ms) };
        let i = r.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
        (i < h.len()).then_some(i)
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
