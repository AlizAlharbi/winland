//! The file shelf: drop files on the island, drag them out somewhere else later.
//! Only paths are kept, files are never copied or moved.

use crate::event::{Drag, Ev, post};
use std::path::PathBuf;
use windows::Win32::Foundation::{HWND, POINTL};
use windows::Win32::System::Com::*;
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::*;
use windows::core::{Ref, Result, implement};

#[implement(IDropTarget)]
struct Target {
    ok: std::cell::Cell<bool>,
}

fn files(d: &IDataObject) -> Vec<PathBuf> {
    let f = FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    unsafe {
        let Ok(mut m) = d.GetData(&f) else { return vec![] };
        let h = HDROP(m.u.hGlobal.0);
        let n = DragQueryFileW(h, u32::MAX, None);
        let v = (0..n)
            .map(|i| {
                let mut b = vec![0u16; DragQueryFileW(h, i, None) as usize + 1];
                let n = DragQueryFileW(h, i, Some(&mut b));
                PathBuf::from(String::from_utf16_lossy(&b[..n as usize]))
            })
            .collect();
        ReleaseStgMedium(&mut m);
        v
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, d: Ref<IDataObject>, _: MODIFIERKEYS_FLAGS, _: &POINTL, fx: *mut DROPEFFECT) -> Result<()> {
        self.ok.set(d.as_ref().is_some_and(|d| !files(d).is_empty()));
        if self.ok.get() {
            post(Ev::Drag(Drag::Enter));
        }
        self.DragOver(MODIFIERKEYS_FLAGS(0), &POINTL::default(), fx)
    }
    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, _: &POINTL, fx: *mut DROPEFFECT) -> Result<()> {
        // "Link" tells the source that its files stay where they are.
        unsafe {
            *fx = if !self.ok.get() {
                DROPEFFECT_NONE
            } else if (*fx & DROPEFFECT_LINK) != DROPEFFECT_NONE {
                DROPEFFECT_LINK
            } else {
                DROPEFFECT_COPY
            }
        };
        Ok(())
    }
    fn DragLeave(&self) -> Result<()> {
        if self.ok.replace(false) {
            post(Ev::Drag(Drag::Leave));
        }
        Ok(())
    }
    fn Drop(&self, d: Ref<IDataObject>, k: MODIFIERKEYS_FLAGS, p: &POINTL, fx: *mut DROPEFFECT) -> Result<()> {
        let v = d.as_ref().map(files).unwrap_or_default();
        self.DragOver(k, p, fx)?;
        self.ok.set(false);
        post(Ev::Drag(Drag::Drop(v)));
        Ok(())
    }
}

pub fn accept(hwnd: HWND) {
    let t: IDropTarget = Target { ok: Default::default() }.into();
    unsafe {
        let _ = RegisterDragDrop(hwnd, &t);
    }
}

/// Lets the user drag these files out. Returns when the mouse is released.
pub fn drag_out(hwnd: HWND, paths: &[PathBuf]) -> bool {
    unsafe {
        let ids: Vec<*const ITEMIDLIST> = paths
            .iter()
            .map(|p| ILCreateFromPathW(&crate::sys::wide(&p.display().to_string())) as *const _)
            .filter(|p: &*const ITEMIDLIST| !p.is_null())
            .collect();
        if ids.is_empty() {
            return false;
        }
        let r = SHCreateShellItemArrayFromIDLists(&ids)
            .and_then(|a| a.BindToHandler::<_, IDataObject>(None, &BHID_DataObject))
            .and_then(|d| SHDoDragDrop(Some(hwnd), &d, None, DROPEFFECT_COPY | DROPEFFECT_LINK | DROPEFFECT_MOVE));
        for i in ids {
            ILFree(Some(i));
        }
        r.is_ok_and(|e| e != DROPEFFECT_NONE)
    }
}
