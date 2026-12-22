//! The Windows share panel.

use std::cell::RefCell;
use std::path::PathBuf;
use windows::core::{factory, Result, HSTRING};
use windows::ApplicationModel::DataTransfer::*;
use windows::Foundation::TypedEventHandler;
use windows::Storage::{IStorageItem, StorageFile};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::IDataTransferManagerInterop;

thread_local! {
    /// The managers stay alive until the share panel has read the data.
    static ACTIVE: RefCell<Option<(DataTransferManager, i64)>> = const { RefCell::new(None) };
}

/// Opens the share panel for files. `owner` must be a window of this process.
pub fn files(owner: isize, paths: &[PathBuf]) {
    if let Err(e) = try_share(owner, paths.to_vec()) {
        crate::log!("share panel: {e}");
        if let Some(p) = paths.first() {
            crate::util::reveal(p);
        }
    }
}

fn try_share(owner: isize, paths: Vec<PathBuf>) -> Result<()> {
    let h = HWND(owner as _);
    let interop = factory::<DataTransferManager, IDataTransferManagerInterop>()?;
    let m: DataTransferManager = unsafe { interop.GetForWindow(h)? };
    let title = paths.first().and_then(|p| p.file_name()).unwrap_or_default().to_string_lossy().to_string();
    let token = m.DataRequested(&TypedEventHandler::new(move |_, a: windows::core::Ref<DataRequestedEventArgs>| {
        let Some(a) = a.as_ref() else { return Ok(()) };
        let req = a.Request()?;
        let data = req.Data()?;
        data.Properties()?.SetTitle(&HSTRING::from(&title))?;
        let deferral = req.GetDeferral()?;
        let paths = paths.clone();
        std::thread::spawn(move || {
            let r = (|| -> Result<()> {
                let mut items: Vec<Option<IStorageItem>> = vec![];
                for p in &paths {
                    let f = StorageFile::GetFileFromPathAsync(&HSTRING::from(p.as_os_str()))?.join()?;
                    items.push(Some(windows::core::Interface::cast(&f)?));
                }
                let list = windows_collections::IIterable::<IStorageItem>::from(items);
                data.SetStorageItemsReadOnly(&list)
            })();
            if let Err(e) = r {
                crate::log!("share data: {e}");
            }
            let _ = deferral.Complete();
        });
        Ok(())
    }))?;
    ACTIVE.with(|x| {
        if let Some((old, t)) = x.borrow_mut().replace((m, token)) {
            let _ = old.RemoveDataRequested(t);
        }
    });
    unsafe { interop.ShowShareUIForWindow(h) }
}
