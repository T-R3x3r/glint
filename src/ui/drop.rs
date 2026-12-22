//! Accepts files that the user drags onto a window.

use super::window::{self, Event};
use crate::gfx::*;
use std::path::PathBuf;
use windows::core::{implement, Ref, Result};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Com::*;
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

#[implement(IDropTarget)]
struct Target(isize);

pub fn register(h: HWND) {
    unsafe {
        let t: IDropTarget = Target(h.0 as isize).into();
        let _ = RegisterDragDrop(h, &t);
    }
}
pub fn revoke(h: HWND) {
    unsafe {
        let _ = RevokeDragDrop(h);
    }
}

fn format() -> FORMATETC {
    FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    }
}

/// The file names in a drop handle.
pub fn files_of(hd: HDROP) -> Vec<PathBuf> {
    unsafe {
        let n = DragQueryFileW(hd, u32::MAX, None);
        (0..n)
            .map(|i| {
                let len = DragQueryFileW(hd, i, None) as usize;
                let mut b = vec![0u16; len + 1];
                DragQueryFileW(hd, i, Some(&mut b));
                PathBuf::from(String::from_utf16_lossy(&b[..len]))
            })
            .collect()
    }
}

fn files_in(data: &IDataObject) -> Vec<PathBuf> {
    unsafe {
        let Ok(mut m) = data.GetData(&format()) else { return vec![] };
        let v = files_of(HDROP(m.u.hGlobal.0));
        ReleaseStgMedium(&mut m);
        v
    }
}

impl Target {
    fn local(&self, p: &POINTL) -> Pt {
        let mut q = POINT { x: p.x, y: p.y };
        unsafe {
            let _ = ScreenToClient(HWND(self.0 as _), &mut q);
        }
        let s = window::get(self.0).map_or(1.0, |w| w.scale());
        pt(q.x as f32 / s, q.y as f32 / s)
    }
    fn send(&self, e: Event) {
        if let Some(w) = window::get(self.0) {
            w.event(e);
        }
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, data: Ref<IDataObject>, _k: MODIFIERKEYS_FLAGS, p: &POINTL, fx: *mut DROPEFFECT) -> Result<()> {
        let ok = data.as_ref().is_some_and(|d| unsafe { d.QueryGetData(&format()).is_ok() });
        unsafe { *fx = if ok { DROPEFFECT_COPY } else { DROPEFFECT_NONE } };
        if ok {
            self.send(Event::DragOver(Some(self.local(p))));
        }
        Ok(())
    }
    fn DragOver(&self, _k: MODIFIERKEYS_FLAGS, p: &POINTL, fx: *mut DROPEFFECT) -> Result<()> {
        unsafe { *fx = DROPEFFECT_COPY };
        self.send(Event::DragOver(Some(self.local(p))));
        Ok(())
    }
    fn DragLeave(&self) -> Result<()> {
        self.send(Event::DragOver(None));
        Ok(())
    }
    fn Drop(&self, data: Ref<IDataObject>, _k: MODIFIERKEYS_FLAGS, p: &POINTL, fx: *mut DROPEFFECT) -> Result<()> {
        unsafe { *fx = DROPEFFECT_COPY };
        let files = data.as_ref().map(files_in).unwrap_or_default();
        self.send(Event::DragOver(None));
        if !files.is_empty() {
            self.send(Event::Drop(files, self.local(p)));
        }
        Ok(())
    }
}
