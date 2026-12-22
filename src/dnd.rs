//! Turns on "Do Not Disturb" of Windows while a recording runs.
//!
//! Windows has no public function for this. The code uses the COM object of the system
//! settings. When it is not available, the recording continues without this step.

use crate::app;
use std::path::PathBuf;
use windows::core::{interface, IUnknown, IUnknown_Vtbl, Interface, GUID, HRESULT, HSTRING, PCWSTR, PWSTR};
use windows::Win32::System::Com::*;

#[interface("6bff4732-81ec-4ffb-ae67-b6c1bc29631f")]
unsafe trait IQuietHoursSettings: IUnknown {
    fn profile(&self, id: *mut PWSTR) -> HRESULT;
    fn set_profile(&self, id: PCWSTR) -> HRESULT;
}

const CLASS: GUID = GUID::from_u128(0xf53321fa_34f8_4b7f_b9a3_361877cb94cf);
const QUIET: &str = "Microsoft.QuietHoursProfile.PriorityOnly";

/// The file keeps the old value, so that a crash does not leave the mode on.
fn note() -> PathBuf {
    app::data_dir().join("dnd.txt")
}

fn settings() -> windows::core::Result<IQuietHoursSettings> {
    unsafe { CoCreateInstance::<_, IUnknown>(&CLASS, None, CLSCTX_LOCAL_SERVER)?.cast() }
}
fn read(q: &IQuietHoursSettings) -> windows::core::Result<String> {
    unsafe {
        let mut p = PWSTR::null();
        q.profile(&mut p).ok()?;
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as _));
        Ok(s)
    }
}
fn write(q: &IQuietHoursSettings, id: &str) -> windows::core::Result<()> {
    unsafe { q.set_profile(PCWSTR(HSTRING::from(id).as_ptr())).ok() }
}

/// Turns the mode on. `off` brings the old state back.
pub fn on() {
    let r = settings().and_then(|q| {
        let old = read(&q)?;
        if old != QUIET && !old.is_empty() {
            let _ = std::fs::write(note(), &old);
            write(&q, QUIET)?;
        }
        Ok(())
    });
    if let Err(e) = r {
        crate::log!("do not disturb: {e}");
    }
}

/// Restores the state before `on`. Does nothing when the mode was not changed.
pub fn off() {
    let Ok(old) = std::fs::read_to_string(note()) else { return };
    match settings().and_then(|q| write(&q, &old)) {
        Ok(()) => {
            let _ = std::fs::remove_file(note());
        }
        Err(e) => crate::log!("do not disturb: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes the current value again, thus the state of the computer does not change.
    #[test]
    #[ignore = "needs a desktop session"]
    fn the_system_object_answers() {
        crate::util::com_thread();
        let q = settings().unwrap();
        let old = read(&q).unwrap();
        println!("profile: {old}");
        assert!(old.starts_with("Microsoft.QuietHoursProfile."));
        write(&q, &old).unwrap();
        assert_eq!(read(&q).unwrap(), old);
    }
}
