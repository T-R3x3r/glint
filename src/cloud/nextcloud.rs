//! Nextcloud on the own server of the user.

use super::*;
use crate::net::escape;
use serde_json::Value;

pub struct Nextcloud;

/// For a larger file, Glint asks for the name before it sends the file.
const ASK_FIRST: u64 = 2 << 20;

/// The address of a file in the drive of the user.
fn file(a: &Account, path: &str) -> String {
    let path: Vec<String> = path.split('/').filter(|p| !p.is_empty()).map(escape).collect();
    format!("{}/remote.php/dav/files/{}/{}", a.server, escape(&a.user), path.join("/"))
}

/// Makes the address of a server from the text that the user typed.
pub fn server(text: &str) -> Option<String> {
    let t = text.trim();
    let t = t.strip_prefix("https://").unwrap_or(t);
    // A copied address of a page has more parts.
    let t = ["/index.php", "/apps/", "/login", "/s/", "?", "#"].iter().fold(t, |t, end| t.split(end).next().unwrap_or(t));
    let t = t.trim_end_matches('/');
    let good = !t.is_empty() && !t.contains("://") && !t.contains(|c: char| c.is_whitespace() || c == '@');
    good.then(|| format!("https://{t}"))
}

/// The user signs in on a page of the server. The server then gives a password only for Glint.
pub fn sign_in(at: &str, stop: &AtomicBool, open: impl FnOnce(&str)) -> Res<Account> {
    let r = Request::new("POST", format!("{at}/index.php/login/v2")).get()?;
    let v = if r.ok() { r.json() } else { Value::Null };
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let (page, poll, token) = (text(&v["login"]), text(&v["poll"]["endpoint"]), text(&v["poll"]["token"]));
    // Windows opens the page, thus it must be a page of the web.
    if !page.starts_with("https://") || !poll.starts_with("https://") || token.is_empty() {
        return Err(Error::Other(tr("There is no Nextcloud with a secure connection at this address.").into()));
    }
    open(&page);
    let start = Instant::now();
    while start.elapsed().as_secs() < 1200 {
        for _ in 0..10 {
            if stop.load(Relaxed) {
                return Err(Error::Cancelled);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let r = Request::new("POST", &poll).form(&[("token", &token)]).get();
        // 404: the user is not ready. A short loss of the connection does not matter.
        let Some(v) = r.ok().filter(|r| r.ok()).map(|r| r.json()) else { continue };
        let (user, token) = (text(&v["loginName"]), text(&v["appPassword"]));
        let own = text(&v["server"]);
        // Behind a proxy, a server can tell an address without encryption. The typed one is safe.
        let server = if own.starts_with("https://") { own.trim_end_matches('/') } else { at }.to_string();
        if user.is_empty() || token.is_empty() {
            return Err(incomplete());
        }
        let name = format!("{user} ({})", server.trim_start_matches("https://"));
        return Ok(Account { name, token, server, user, ..Account::new(Cloud::Nextcloud) });
    }
    Err(Error::Cancelled)
}

impl Api for Nextcloud {
    fn put(&self, c: &Client, f: &Upload) -> Res<Stored> {
        let send = |path: &str, new: bool| {
            let r = Request::new("PUT", file(&c.acc, path)).head("Content-Type", f.kind()).part(f.all());
            c.call_file(if new { r.head("If-None-Match", "*") } else { r }, 0, f.size, true)
        };
        if let Some(old) = &f.old {
            // A PUT would make a new file in place of a deleted one, and the link would not work.
            good(c.call(Request::new("PROPFIND", file(&c.acc, old)).head("Depth", "0"))?)?;
            good(send(old, false)?)?;
            return Ok(Stored { id: old.clone(), url: None });
        }
        let exists = |path: &str| -> Res<bool> { Ok(c.call(Request::new("PROPFIND", file(&c.acc, path)).head("Depth", "0"))?.ok()) };
        let (stem, ext) = f.name.rsplit_once('.').unwrap_or((&f.name, ""));
        for n in 1..100 {
            let name = if n == 1 { f.name.clone() } else { format!("{stem} ({n}).{ext}") };
            let path = format!("/{FOLDER}/{name}");
            // The server refuses an existing name only after it has the complete file.
            if f.size > ASK_FIRST && exists(&path)? {
                continue;
            }
            let mut r = send(&path, true)?;
            if matches!(r.status, 404 | 409) {
                // The folder does not exist.
                c.call(Request::new("MKCOL", file(&c.acc, FOLDER)))?;
                r = send(&path, true)?;
            }
            // 412: another file has this name.
            if r.status != 412 {
                good(r)?;
                return Ok(Stored { id: path, url: None });
            }
        }
        Err(Error::Other(tr("The file could not be saved").into()))
    }

    fn link(&self, c: &Client, s: &Stored) -> Res<Shared> {
        let r = Request::new("POST", format!("{}/ocs/v2.php/apps/files_sharing/api/v1/shares?format=json", c.acc.server));
        let v = good(c.call(r.head("OCS-APIRequest", "true").form(&[("path", &s.id), ("shareType", "3"), ("permissions", "1")]))?)?;
        let v = &v["ocs"]["data"];
        let token = || v["token"].as_str().map(|t| format!("{}/s/{}", c.acc.server, escape(t)));
        // The address in the answer can be without encryption when the server is behind a proxy.
        let url = v["url"].as_str().filter(|u| u.starts_with("https://")).map(String::from).or_else(token).ok_or_else(incomplete)?;
        Ok(Shared { url, limited: false })
    }

    fn delete(&self, c: &Client, id: &str) -> Res<()> {
        good(c.call(Request::new("DELETE", file(&c.acc, id)))?).map(|_| ())
    }

    fn leave(&self, c: &Client) {
        let r = Request::new("DELETE", format!("{}/ocs/v2.php/core/apppassword?format=json", c.acc.server));
        let _ = c.call(r.head("OCS-APIRequest", "true"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_addresses() {
        for text in ["cloud.example.com", " https://cloud.example.com/ ", "cloud.example.com/index.php/apps/files", "https://cloud.example.com/login?x=1"] {
            assert_eq!(server(text).as_deref(), Some("https://cloud.example.com"), "{text}");
        }
        assert_eq!(server("example.com/nextcloud/").as_deref(), Some("https://example.com/nextcloud"));
        for wrong in ["", "http://a.com", "a b", "me@a.com", "file://c"] {
            assert_eq!(server(wrong), None, "{wrong}");
        }
        let a = Account { server: "https://a.com".into(), user: "ü b".into(), ..Account::new(Cloud::Nextcloud) };
        assert_eq!(file(&a, "/Glint/a b.png"), "https://a.com/remote.php/dav/files/%C3%BC%20b/Glint/a%20b.png");
    }
}
