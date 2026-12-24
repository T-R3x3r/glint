//! Dropbox. Glint has access only to its own folder `Apps/Glint`.

use super::*;
use crate::net::header_json;
use serde_json::{json, Value};

pub struct Dropbox;

const API: &str = "https://api.dropboxapi.com/2";
const CONTENT: &str = "https://content.dropboxapi.com/2";
/// One request can have up to 150 MiB. The parts must be multiples of 4 MiB.
const PIECE: u64 = 48 << 20;

fn content(what: &str, arg: Value) -> Request {
    Request::new("POST", format!("{CONTENT}/files/{what}")).head("Dropbox-API-Arg", header_json(&arg)).head("Content-Type", "application/octet-stream")
}
fn rpc(what: &str, arg: Value) -> Request {
    Request::new("POST", format!("{API}/{what}")).json(&arg)
}

/// The name for the settings.
pub fn who(c: &Client) -> Res<String> {
    let v = good(c.call(Request::new("POST", format!("{API}/users/get_current_account")))?)?;
    Ok(v["email"].as_str().or(v["name"]["display_name"].as_str()).unwrap_or("Dropbox").into())
}

impl Api for Dropbox {
    fn put(&self, c: &Client, f: &Upload) -> Res<Stored> {
        let commit = match &f.old {
            Some(id) => json!({ "path": id, "mode": "overwrite", "mute": true }),
            None => json!({ "path": format!("/{}", f.name), "mode": "add", "autorename": true, "mute": true }),
        };
        let v = if f.size <= PIECE {
            good(c.call_file(content("upload", commit).part(f.all()), 0, f.size, true)?)?
        } else {
            let mut session = String::new();
            let mut last = Value::Null;
            for (from, n) in f.pieces(PIECE) {
                let cursor = json!({ "session_id": session, "offset": from });
                let r = match from {
                    0 => content("upload_session/start", json!({})),
                    _ if from + n < f.size => content("upload_session/append_v2", json!({ "cursor": cursor })),
                    _ => content("upload_session/finish", json!({ "cursor": cursor, "commit": commit })),
                };
                last = good(c.call_file(r.part(Part::File(f.path.clone(), from, n)), from, f.size, true)?)?;
                if from == 0 {
                    session = last["session_id"].as_str().ok_or_else(incomplete)?.into();
                }
            }
            last
        };
        Ok(Stored { id: v["id"].as_str().ok_or_else(incomplete)?.into(), url: None })
    }

    fn link(&self, c: &Client, s: &Stored) -> Res<Shared> {
        let r = c.call(rpc("sharing/create_shared_link_with_settings", json!({ "path": s.id })))?;
        let v = if r.status == 409 && r.text().contains("shared_link_already_exists") {
            let v = good(c.call(rpc("sharing/list_shared_links", json!({ "path": s.id, "direct_only": true })))?)?;
            v["links"][0].clone()
        } else {
            good(r)?
        };
        let url = v["url"].as_str().ok_or_else(incomplete)?;
        let limited = v["link_permissions"]["resolved_visibility"][".tag"].as_str().is_some_and(|t| t.starts_with("team"));
        Ok(Shared { url: url.into(), limited })
    }

    fn delete(&self, c: &Client, id: &str) -> Res<()> {
        good(c.call(rpc("files/delete_v2", json!({ "path": id })))?).map(|_| ())
    }

    fn leave(&self, c: &Client) {
        let _ = c.call(Request::new("POST", format!("{API}/auth/token/revoke")));
    }
}
