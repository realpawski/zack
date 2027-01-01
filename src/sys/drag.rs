//! Dragging files out of Zack, and noticing when somebody drags files to the edge of the screen.

use super::shell::dropped_files;
use crate::engine::Notify;
use crate::text::wide;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::*;
use windows::core::{PCWSTR, Ref, Result, implement};

fn data_of(path: &str) -> Result<IDataObject> {
    let p = wide(path);
    // SAFETY: the item list is freed after use.
    unsafe {
        let mut pidl = std::ptr::null_mut();
        SHParseDisplayName(PCWSTR(p.as_ptr()), None, &mut pidl, 0, None)?;
        let list = [pidl as *const ITEMIDLIST];
        let data = SHCreateShellItemArrayFromIDLists(&list).and_then(|a| a.BindToHandler(None, &BHID_DataObject));
        CoTaskMemFree(Some(pidl as *const _));
        data
    }
}

/// Lets the user drag a file somewhere. Returns once the button is released.
/// Offers copies and links only, so nothing disappears from where it was.
pub fn drag_out(path: &str) {
    if let Ok(d) = data_of(path) {
        // SAFETY: Windows runs its own message loop in here.
        unsafe {
            let _ = SHDoDragDrop(None, &d, None::<&IDropSource>, DROPEFFECT_COPY | DROPEFFECT_LINK);
        }
    }
}

const HDROP_FORMAT: FORMATETC =
    FORMATETC { cfFormat: 15, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };

/// What was dropped right on the edge.
pub type Dropped = Arc<Mutex<Vec<String>>>;

#[implement(IDropTarget)]
struct Edge {
    notify: Notify,
    entered: u32,
    dropped: Dropped,
    files: AtomicBool,
}

fn has_files(d: &Ref<IDataObject>) -> bool {
    // SAFETY: the format lives until the call returns.
    d.as_ref().is_some_and(|d| unsafe { d.QueryGetData(&HDROP_FORMAT) }.is_ok())
}
/// A copy is what other programs expect least harm from: they keep their file.
fn allow(effect: *mut DROPEFFECT, yes: bool) {
    // SAFETY: OLE passes a valid pointer.
    unsafe {
        *effect = match *effect {
            e if yes && e.contains(DROPEFFECT_COPY) => DROPEFFECT_COPY,
            e if yes && e.contains(DROPEFFECT_LINK) => DROPEFFECT_LINK,
            _ => DROPEFFECT_NONE,
        }
    };
}

impl IDropTarget_Impl for Edge_Impl {
    fn DragEnter(&self, data: Ref<IDataObject>, _: MODIFIERKEYS_FLAGS, _: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        let yes = has_files(&data);
        self.files.store(yes, Relaxed);
        allow(effect, yes);
        if yes {
            self.notify.send(self.entered);
        }
        Ok(())
    }
    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, _: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        allow(effect, self.files.load(Relaxed));
        Ok(())
    }
    fn DragLeave(&self) -> Result<()> {
        Ok(())
    }
    fn Drop(&self, data: Ref<IDataObject>, _: MODIFIERKEYS_FLAGS, _: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        allow(effect, has_files(&data));
        if let Some(d) = data.as_ref() {
            // SAFETY: the medium is released after its paths were copied.
            unsafe {
                let mut m = d.GetData(&HDROP_FORMAT)?;
                self.dropped.lock().unwrap().extend(dropped_files(HDROP(m.u.hGlobal.0)));
                ReleaseStgMedium(&mut m);
            }
            self.notify.send(self.entered);
        }
        Ok(())
    }
}

/// Sends `entered` when files are dragged over a window, and again when they are dropped on it.
pub fn watch(hwnd: HWND, notify: Notify, entered: u32, dropped: Dropped) {
    let target: IDropTarget = Edge { notify, entered, dropped, files: AtomicBool::new(false) }.into();
    // SAFETY: Windows keeps a reference until `unwatch`.
    unsafe {
        let _ = RegisterDragDrop(hwnd, &target);
    }
}
pub fn unwatch(hwnd: HWND) {
    // SAFETY: matches `watch`.
    unsafe {
        let _ = RevokeDragDrop(hwnd);
    }
}

/// Needed once on the window thread before any of this works.
pub fn init() {
    // SAFETY: COM is already initialised for this thread in the same mode.
    unsafe {
        let _ = OleInitialize(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Ole::IDropTarget;

    #[test]
    fn files_on_the_edge() {
        init();
        let file = std::env::current_exe().unwrap().to_string_lossy().into_owned();
        let dropped = Dropped::default();
        let target: IDropTarget =
            Edge { notify: Notify::new(HWND::default()), entered: 0, dropped: dropped.clone(), files: AtomicBool::new(false) }.into();
        let with = |d: Option<&IDataObject>, offer| unsafe {
            let mut e = offer;
            target.DragEnter(d, MODIFIERKEYS_FLAGS(1), POINTL::default(), &mut e).unwrap();
            let mut over = offer;
            target.DragOver(MODIFIERKEYS_FLAGS(1), POINTL::default(), &mut over).unwrap();
            assert_eq!(e, over);
            e
        };
        let d = data_of(&file).unwrap();
        assert_eq!(with(Some(&d), DROPEFFECT_COPY | DROPEFFECT_MOVE), DROPEFFECT_COPY);
        assert_eq!(with(Some(&d), DROPEFFECT_LINK), DROPEFFECT_LINK);
        assert_eq!(with(Some(&d), DROPEFFECT_MOVE), DROPEFFECT_NONE);
        let mut e = DROPEFFECT_COPY;
        unsafe { target.Drop(&d, MODIFIERKEYS_FLAGS(0), POINTL::default(), &mut e) }.unwrap();
        assert_eq!(*dropped.lock().unwrap(), [file]);
    }
}
