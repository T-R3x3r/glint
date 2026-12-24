//! The ids with which Glint presents itself to the clouds. They are public: each installed app
//! contains its id, and the sign-in is safe without a secret (PKCE).
//!
//! `docs/cloud-setup.md` tells how to get an id. A user can also enter an own id in the settings.

use super::Cloud;
use crate::lang::en;
use crate::settings;

const ONEDRIVE: &str = "";
const DROPBOX: &str = "";
const GOOGLE: &str = "";
/// Google gives a second key to desktop apps. It is not confidential.
const GOOGLE_SECRET: &str = "";

type Field = (&'static str, &'static str);
const ONEDRIVE_FIELDS: &[Field] = &[("onedrive", en("Application (client) ID"))];
const DROPBOX_FIELDS: &[Field] = &[("dropbox", en("App key"))];
const GOOGLE_FIELDS: &[Field] = &[("google", en("Client ID")), ("google-secret", en("Client secret"))];

/// The fields for own ids: the name in the settings file and the label.
pub fn fields(c: Cloud) -> &'static [Field] {
    match c {
        Cloud::OneDrive => ONEDRIVE_FIELDS,
        Cloud::Dropbox => DROPBOX_FIELDS,
        Cloud::Google => GOOGLE_FIELDS,
        _ => &[],
    }
}
/// The page on which the user registers an app.
pub fn page(c: Cloud) -> &'static str {
    match c {
        Cloud::OneDrive => "https://entra.microsoft.com/#view/Microsoft_AAD_RegisteredApps/ApplicationsListBlade",
        Cloud::Dropbox => "https://www.dropbox.com/developers/apps",
        _ => "https://console.cloud.google.com/auth/clients",
    }
}

/// The id and the second key. An own id replaces the one of Glint.
pub fn get(c: Cloud) -> (String, String) {
    let s = settings::get();
    let own = |name: &str| s.cloud_keys.get(name).map(|k| k.trim().to_string()).filter(|k| !k.is_empty());
    let built_in = match c {
        Cloud::OneDrive => (ONEDRIVE, ""),
        Cloud::Dropbox => (DROPBOX, ""),
        Cloud::Google => (GOOGLE, GOOGLE_SECRET),
        _ => ("", ""),
    };
    match own(c.key()) {
        Some(k) => (k, own(&format!("{}-secret", c.key())).unwrap_or_default()),
        None => (built_in.0.into(), built_in.1.into()),
    }
}
/// Whether the user can sign in without an own id.
pub fn has_key(c: Cloud) -> bool {
    fields(c).is_empty() || !get(c).0.is_empty()
}
