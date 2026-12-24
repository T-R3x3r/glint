//! Google Drive. Glint has access only to the files that it made.

use super::*;
use crate::net::{escape, query};
use serde_json::{json, Value};

pub struct Google;

const DRIVE: &str = "https://www.googleapis.com/drive/v3";
const UPLOAD: &str = "https://www.googleapis.com/upload/drive/v3/files";
/// Larger files go in parts, which must be multiples of 256 KiB.
const SMALL: u64 = 5_000_000;
const PIECE: u64 = 16 << 20;
const FOLDER_KIND: &str = "application/vnd.google-apps.folder";
const FIELDS: &str = "id,webViewLink";
/// The line between the parts of a small upload.
const EDGE: &str = "glint-part-of-the-upload";

/// The folders of the sign-ins that were used since the start of the program.
static KNOWN: Mutex<Vec<(u64, String)>> = Mutex::new(vec![]);

/// The name for the settings.
pub fn who(c: &Client) -> Res<String> {
    let v = good(c.call(Request::new("GET", format!("{DRIVE}/about?fields=user")))?)?;
    Ok(v["user"]["emailAddress"].as_str().or(v["user"]["displayName"].as_str()).unwrap_or("Google Drive").into())
}

/// Finds the folder of Glint or makes a new one.
fn folder(c: &Client) -> Res<String> {
    if let Some(k) = KNOWN.lock().unwrap().iter().find(|k| k.0 == c.acc.id) {
        return Ok(k.1.clone());
    }
    let q = format!("name = '{FOLDER}' and mimeType = '{FOLDER_KIND}' and trashed = false");
    let v = good(c.call(Request::new("GET", format!("{DRIVE}/files?{}", query(&[("q", &q), ("fields", "files(id)")]))))?)?;
    let id = match v["files"][0]["id"].as_str() {
        Some(id) => id.to_string(),
        None => {
            let v = json!({ "name": FOLDER, "mimeType": FOLDER_KIND });
            let v = good(c.call(Request::new("POST", format!("{DRIVE}/files?fields=id")).json(&v))?)?;
            v["id"].as_str().ok_or_else(incomplete)?.to_string()
        }
    };
    KNOWN.lock().unwrap().push((c.acc.id, id.clone()));
    Ok(id)
}

fn try_put(c: &Client, f: &Upload) -> Res<Stored> {
    let (method, at, about) = match &f.old {
        Some(id) => ("PATCH", format!("{UPLOAD}/{}", escape(id)), json!({})),
        None => ("POST", UPLOAD.to_string(), json!({ "name": f.name, "parents": [folder(c)?] })),
    };
    let new = |kind: &str| Request::new(method, format!("{at}?uploadType={kind}&fields={}", escape(FIELDS)));
    let v = if f.size <= SMALL {
        let head = format!("--{EDGE}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{about}\r\n--{EDGE}\r\nContent-Type: {}\r\n\r\n", f.kind());
        let r = new("multipart").head("Content-Type", format!("multipart/related; boundary={EDGE}"));
        let r = r.part(Part::Bytes(head.into_bytes())).part(f.all()).part(Part::Bytes(format!("\r\n--{EDGE}--\r\n").into_bytes()));
        good(c.call_file(r, 0, f.size, true)?)?
    } else {
        let r = new("resumable").head("X-Upload-Content-Type", f.kind()).head("X-Upload-Content-Length", f.size.to_string()).json(&about);
        let r = c.call(r)?;
        let to = r.header("Location").map(String::from);
        good(r)?;
        let to = to.ok_or_else(incomplete)?;
        let mut last = Value::Null;
        for (from, n) in f.pieces(PIECE) {
            let range = format!("bytes {from}-{}/{}", from + n - 1, f.size);
            let r = Request::new("PUT", &to).head("Content-Range", range).part(Part::File(f.path.clone(), from, n));
            let r = c.call_file(r, from, f.size, true)?;
            // 308: the server waits for the next part.
            if r.status != 308 {
                last = good(r)?;
            }
        }
        last
    };
    Ok(Stored { id: v["id"].as_str().ok_or_else(incomplete)?.into(), url: v["webViewLink"].as_str().map(String::from) })
}

impl Api for Google {
    fn put(&self, c: &Client, f: &Upload) -> Res<Stored> {
        match try_put(c, f) {
            // The user deleted the folder.
            Err(Error::Gone) if f.old.is_none() => {
                KNOWN.lock().unwrap().retain(|k| k.0 != c.acc.id);
                try_put(c, f)
            }
            r => r,
        }
    }

    fn link(&self, c: &Client, s: &Stored) -> Res<Shared> {
        let file = format!("{DRIVE}/files/{}", escape(&s.id));
        good(c.call(Request::new("POST", format!("{file}/permissions")).json(&json!({ "role": "reader", "type": "anyone" })))?)?;
        let url = match &s.url {
            Some(u) => u.clone(),
            None => good(c.call(Request::new("GET", format!("{file}?fields=webViewLink")))?)?["webViewLink"].as_str().ok_or_else(incomplete)?.into(),
        };
        Ok(Shared { url, limited: false })
    }

    /// Moves the file to the trash of the drive.
    fn delete(&self, c: &Client, id: &str) -> Res<()> {
        good(c.call(Request::new("PATCH", format!("{DRIVE}/files/{}", escape(id))).json(&json!({ "trashed": true })))?).map(|_| ())
    }

    fn leave(&self, c: &Client) {
        let _ = Request::new("POST", "https://oauth2.googleapis.com/revoke").form(&[("token", &c.acc.token)]).get();
    }
}
