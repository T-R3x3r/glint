//! OneDrive for private accounts, for work and for school, with Microsoft Graph.

use super::*;
use crate::net::escape;
use serde_json::{json, Value};

pub struct OneDrive;

const DRIVE: &str = "https://graph.microsoft.com/v1.0/me/drive";
/// Larger files go in parts, which must be multiples of 320 KiB.
const PIECE: u64 = 10 << 20;
const RULE: &str = "@microsoft.graph.conflictBehavior";

/// The address or the name of the owner of the drive.
pub fn who(c: &Client) -> Res<String> {
    let v = good(c.call(Request::new("GET", format!("{DRIVE}?$select=owner")))?)?;
    let user = &v["owner"]["user"];
    Ok(user["email"].as_str().or(user["displayName"].as_str()).unwrap_or_default().into())
}

fn try_put(c: &Client, f: &Upload) -> Res<Stored> {
    let at = match &f.old {
        Some(id) => format!("{DRIVE}/items/{}", escape(id)),
        None => format!("{DRIVE}/root:/{FOLDER}/{}:", escape(&f.name)),
    };
    let rule = if f.old.is_some() { "replace" } else { "rename" };
    let v = if f.size <= PIECE {
        let r = Request::new("PUT", format!("{at}/content?{RULE}={rule}")).head("Content-Type", f.kind()).part(f.all());
        good(c.call_file(r, 0, f.size, true)?)?
    } else {
        let v = good(c.call(Request::new("POST", format!("{at}/createUploadSession")).json(&json!({ "item": { RULE: rule } })))?)?;
        let to = v["uploadUrl"].as_str().ok_or_else(incomplete)?.to_string();
        let mut last = Value::Null;
        for (from, n) in f.pieces(PIECE) {
            let range = format!("bytes {from}-{}/{}", from + n - 1, f.size);
            let r = Request::new("PUT", &to).head("Content-Range", range).part(Part::File(f.path.clone(), from, n));
            // The address has its own key. The server refuses the token of the user here.
            let r = c.call_file(r, from, f.size, false);
            if r.as_ref().is_err_and(|e| *e == Error::Cancelled) {
                let _ = Request::new("DELETE", &to).get();
            }
            last = good(r?)?;
        }
        last
    };
    Ok(Stored { id: v["id"].as_str().ok_or_else(incomplete)?.into(), url: None })
}

impl Api for OneDrive {
    fn put(&self, c: &Client, f: &Upload) -> Res<Stored> {
        match try_put(c, f) {
            Err(Error::Gone) if f.old.is_none() => {
                let v = json!({ "name": FOLDER, "folder": {}, RULE: "fail" });
                let r = c.call(Request::new("POST", format!("{DRIVE}/root/children")).json(&v))?;
                // 409: the folder exists.
                if r.status != 409 {
                    good(r)?;
                }
                try_put(c, f)
            }
            r => r,
        }
    }

    fn link(&self, c: &Client, s: &Stored) -> Res<Shared> {
        let make = |scope: &str| -> Res<String> {
            let r = Request::new("POST", format!("{DRIVE}/items/{}/createLink", escape(&s.id))).json(&json!({ "type": "view", "scope": scope }));
            let v = good(c.call(r)?)?;
            v["link"]["webUrl"].as_str().map(String::from).ok_or_else(incomplete)
        };
        match make("anonymous") {
            Ok(url) => Ok(Shared { url, limited: false }),
            // An organization can forbid links for everyone.
            Err(Error::Other(m)) => make("organization").map(|url| Shared { url, limited: true }).map_err(|_| Error::Other(m)),
            Err(e) => Err(e),
        }
    }

    fn delete(&self, c: &Client, id: &str) -> Res<()> {
        good(c.call(Request::new("DELETE", format!("{DRIVE}/items/{}", escape(id))))?).map(|_| ())
    }
}
