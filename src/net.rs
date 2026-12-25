//! HTTPS requests with the network library of Windows. It uses the proxy of the system and its
//! certificates. Only the cloud functions send requests.

use serde_json::Value;
use std::ffi::c_void;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::OnceLock;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Networking::WinHttp::*;

/// The largest answer that a request accepts.
const MAX_REPLY: usize = 8 << 20;
const PIECE: usize = 128 << 10;

/// A part of the data that a request sends.
pub enum Part {
    Bytes(Vec<u8>),
    /// A file, the first byte and the number of bytes.
    File(PathBuf, u64, u64),
}

pub struct Request {
    pub method: &'static str,
    pub url: String,
    pub headers: Vec<(&'static str, String)>,
    pub body: Vec<Part>,
}

#[derive(Debug, PartialEq)]
pub enum Fail {
    Cancelled,
    /// There is no connection to the server.
    Offline(String),
}

pub struct Reply {
    pub status: u32,
    pub body: Vec<u8>,
    headers: String,
}

impl Request {
    pub fn new(method: &'static str, url: impl Into<String>) -> Request {
        Request { method, url: url.into(), headers: vec![], body: vec![] }
    }
    pub fn head(mut self, name: &'static str, value: impl Into<String>) -> Request {
        self.headers.push((name, value.into()));
        self
    }
    pub fn bytes(mut self, kind: &str, data: Vec<u8>) -> Request {
        self.body.push(Part::Bytes(data));
        self.head("Content-Type", kind)
    }
    pub fn json(self, v: &Value) -> Request {
        self.bytes("application/json; charset=UTF-8", v.to_string().into_bytes())
    }
    pub fn form(self, fields: &[(&str, &str)]) -> Request {
        self.bytes("application/x-www-form-urlencoded", query(fields).into_bytes())
    }
    pub fn part(mut self, p: Part) -> Request {
        self.body.push(p);
        self
    }

    /// Sends the request and waits for the answer. `sent` receives the number of bytes that are
    /// on their way, and it returns `false` to stop.
    pub fn send(&self, sent: &dyn Fn(u64) -> bool) -> Result<Reply, Fail> {
        self.exchange(MAX_REPLY, sent, &|_, _| true)
    }
    /// Gets a file with a maximum of `limit` bytes. `got` receives the number of bytes that are
    /// here and the size of the file, and it returns `false` to stop.
    pub fn download(&self, limit: usize, got: &dyn Fn(u64, u64) -> bool) -> Result<Reply, Fail> {
        self.exchange(limit, &|_| got(0, 0), got)
    }
    fn exchange(&self, limit: usize, sent: &dyn Fn(u64) -> bool, got: &dyn Fn(u64, u64) -> bool) -> Result<Reply, Fail> {
        let offline = |e: windows::core::Error| Fail::Offline(e.message().trim().to_string());
        let url = real_address(&self.url);
        let (secure, host, port, path) = split(&url).ok_or_else(|| Fail::Offline(format!("wrong address: {}", self.url)))?;
        let total: u64 = self.body.iter().map(|p| if let Part::File(_, _, n) = p { *n } else if let Part::Bytes(b) = p { b.len() as u64 } else { 0 }).sum();
        unsafe {
            let c = Handle::new(WinHttpConnect(session()?, &HSTRING::from(host), port, 0))?;
            let flags = if secure { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
            let r = Handle::new(WinHttpOpenRequest(c.0, &HSTRING::from(self.method), &HSTRING::from(path), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), flags))?;
            // A redirection could send the token of the user to another server.
            let off = (WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES).to_le_bytes();
            WinHttpSetOption(Some(r.0), WINHTTP_OPTION_DISABLE_FEATURE, Some(&off)).map_err(offline)?;
            for (name, value) in &self.headers {
                // A line break would start another header.
                let line: String = format!("{name}: {value}").chars().filter(|c| !c.is_control()).collect();
                WinHttpAddRequestHeaders(r.0, &line.encode_utf16().collect::<Vec<u16>>(), WINHTTP_ADDREQ_FLAG_ADD).map_err(offline)?;
            }
            let small = u32::try_from(total).ok();
            if small.is_none() {
                let line = format!("Content-Length: {total}");
                WinHttpAddRequestHeaders(r.0, &line.encode_utf16().collect::<Vec<u16>>(), WINHTTP_ADDREQ_FLAG_ADD).map_err(offline)?;
            }
            if !sent(0) {
                return Err(Fail::Cancelled);
            }
            WinHttpSendRequest(r.0, None, None, 0, small.unwrap_or(WINHTTP_IGNORE_REQUEST_TOTAL_LENGTH), 0).map_err(offline)?;
            let mut done = 0;
            // A server can answer before it has all data, for example when the file is too large.
            // The answer then has the reason.
            let mut early = None;
            for p in &self.body {
                let more = &mut |b: &[u8]| {
                    if early.is_some() {
                        return Ok(());
                    }
                    let mut n = 0;
                    if let Err(e) = WinHttpWriteData(r.0, Some(b.as_ptr() as _), b.len() as u32, &mut n) {
                        early = Some(e);
                    }
                    done += b.len() as u64;
                    if sent(done) { Ok(()) } else { Err(Fail::Cancelled) }
                };
                match p {
                    Part::Bytes(b) => b.chunks(PIECE).try_for_each(more)?,
                    Part::File(p, from, n) => read_file(p, *from, *n, more)?,
                }
            }
            if let Err(e) = WinHttpReceiveResponse(r.0, std::ptr::null_mut()) {
                return Err(offline(early.unwrap_or(e)));
            }
            let (mut status, mut n) = (0u32, 4u32);
            WinHttpQueryHeaders(r.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut status as *mut u32 as _), &mut n, std::ptr::null_mut()).map_err(offline)?;
            let mut reply = Reply { status, body: vec![], headers: raw_headers(r.0) };
            let size = reply.header("Content-Length").and_then(|n| n.parse().ok()).unwrap_or(0);
            let mut buf = vec![0u8; 64 << 10];
            loop {
                let mut n = 0;
                WinHttpReadData(r.0, buf.as_mut_ptr() as _, buf.len() as u32, &mut n).map_err(offline)?;
                if n == 0 {
                    break;
                }
                reply.body.extend_from_slice(&buf[..n as usize]);
                if reply.body.len() > limit {
                    return Err(Fail::Offline("the answer is too large".into()));
                }
                if !sent(total) || !got(reply.body.len() as u64, size) {
                    return Err(Fail::Cancelled);
                }
            }
            Ok(reply)
        }
    }
    /// Sends a short request that nobody needs to stop.
    pub fn get(&self) -> Result<Reply, Fail> {
        self.send(&|_| true)
    }
}

impl Reply {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_default()
    }
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).to_string()
    }
    pub fn header(&self, name: &str) -> Option<&str> {
        let mut lines = self.headers.lines().filter_map(|l| l.split_once(':'));
        lines.find(|l| l.0.eq_ignore_ascii_case(name)).map(|l| l.1.trim())
    }
}

/// A handle that closes itself.
struct Handle(*mut c_void);
impl Handle {
    fn new(h: *mut c_void) -> Result<Handle, Fail> {
        if h.is_null() {
            return Err(Fail::Offline(windows::core::Error::from_thread().message().trim().to_string()));
        }
        Ok(Handle(h))
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// All requests use one session. Thus the next request can use the open connection.
fn session() -> Result<*mut c_void, Fail> {
    static ALL: OnceLock<usize> = OnceLock::new();
    let h = *ALL.get_or_init(|| unsafe {
        let name = if cfg!(test) { w!("Test") } else { w!("Glint") };
        let h = WinHttpOpen(name, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0);
        if !h.is_null() {
            let _ = WinHttpSetTimeouts(h, 15_000, 15_000, 60_000, 90_000);
        }
        h as usize
    });
    if h == 0 { Err(Fail::Offline("no network session".into())) } else { Ok(h as _) }
}

unsafe fn raw_headers(r: *mut c_void) -> String {
    let mut n = 0u32;
    let _ = WinHttpQueryHeaders(r, WINHTTP_QUERY_RAW_HEADERS_CRLF, PCWSTR::null(), None, &mut n, std::ptr::null_mut());
    let mut b = vec![0u16; n as usize / 2 + 1];
    n = b.len() as u32 * 2;
    match WinHttpQueryHeaders(r, WINHTTP_QUERY_RAW_HEADERS_CRLF, PCWSTR::null(), Some(b.as_mut_ptr() as _), &mut n, std::ptr::null_mut()) {
        Ok(()) => String::from_utf16_lossy(&b[..n as usize / 2]),
        Err(_) => String::new(),
    }
}

fn read_file(p: &PathBuf, from: u64, n: u64, f: &mut dyn FnMut(&[u8]) -> Result<(), Fail>) -> Result<(), Fail> {
    let text = |e: std::io::Error| Fail::Offline(e.to_string());
    let mut file = std::fs::File::open(p).map_err(text)?;
    file.seek(SeekFrom::Start(from)).map_err(text)?;
    let mut buf = vec![0u8; PIECE];
    let mut left = n;
    while left > 0 {
        let k = left.min(PIECE as u64) as usize;
        file.read_exact(&mut buf[..k]).map_err(text)?;
        f(&buf[..k])?;
        left -= k as u64;
    }
    Ok(())
}

/// Tests send all requests to a server on this computer: `GLINT_CLOUD=http://127.0.0.1:8080`.
/// The original server is then the first part of the path.
fn real_address(url: &str) -> String {
    match (test_server(), url.split_once("://")) {
        (Some(t), Some((_, rest))) if !url.starts_with(&t) => format!("{t}/{rest}"),
        _ => url.to_string(),
    }
}
pub fn test_server() -> Option<String> {
    std::env::var("GLINT_CLOUD").ok().filter(|_| crate::testing::headless())
}

/// The parts of an address: encrypted, host, port, and the path with the query. Only the test
/// server can have an address without encryption.
fn split(url: &str) -> Option<(bool, &str, u16, &str)> {
    let (scheme, rest) = url.split_once("://")?;
    let secure = scheme == "https";
    if !secure && test_server().is_none() {
        return None;
    }
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    let (host, path) = rest.split_at(end);
    let (host, port) = match host.rsplit_once(':') {
        Some((h, p)) if !h.ends_with(':') => (h, p.parse().ok()?),
        _ => (host, if secure { 443 } else { 80 }),
    };
    (!host.is_empty() && !host.contains('@')).then_some((secure, host, port, if path.is_empty() { "/" } else { path }))
}

/// Makes a text safe for one part of an address or for a form.
pub fn escape(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}
pub fn query(fields: &[(&str, &str)]) -> String {
    fields.iter().map(|(k, v)| format!("{}={}", escape(k), escape(v))).collect::<Vec<_>>().join("&")
}

/// A JSON text for a header, which can have only ASCII characters.
pub fn header_json(v: &Value) -> String {
    let mut out = String::new();
    for c in v.to_string().chars() {
        if c.is_ascii() && c != '\x7f' {
            out.push(c);
        } else {
            c.encode_utf16(&mut [0; 2]).iter().for_each(|u| out += &format!("\\u{u:04x}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(split("https://a.com/b/c?d=e"), Some((true, "a.com", 443, "/b/c?d=e")));
        assert_eq!(split("https://a.com:8443"), Some((true, "a.com", 8443, "/")));
        for wrong in ["http://a.com/", "a.com", "https://", "https://name@a.com/", "https://a.com:x/", "file://c/a"] {
            assert_eq!(split(wrong), None, "{wrong}");
        }
        assert_eq!(query(&[("a b", "ü&="), ("c", "~.-_/")]), "a%20b=%C3%BC%26%3D&c=~.-_%2F");
    }

    /// Sends requests without a sign-in to the real servers: `cargo test real_servers -- --ignored`.
    /// Each server must refuse them with an answer that the cloud functions understand.
    #[test]
    #[ignore = "needs a connection to the internet"]
    fn real_servers_answer() {
        let refresh = [("grant_type", "refresh_token"), ("refresh_token", "x"), ("client_id", "x")];
        let large = vec![0u8; 3 << 20];
        for r in [
            Request::new("POST", "https://api.dropboxapi.com/oauth2/token").form(&refresh),
            Request::new("POST", "https://api.dropboxapi.com/2/users/get_current_account"),
            Request::new("POST", "https://content.dropboxapi.com/2/files/upload").bytes("application/octet-stream", large.clone()),
            Request::new("POST", "https://login.microsoftonline.com/common/oauth2/v2.0/token").form(&refresh),
            Request::new("GET", "https://graph.microsoft.com/v1.0/me/drive"),
            Request::new("POST", "https://oauth2.googleapis.com/token").form(&refresh),
            Request::new("GET", "https://www.googleapis.com/drive/v3/about?fields=user"),
            Request::new("POST", "https://www.googleapis.com/upload/drive/v3/files?uploadType=media").bytes("image/png", large.clone()),
        ] {
            let a = r.get().unwrap_or_else(|e| panic!("{}: {e:?}", r.url));
            println!("{} {} {}", a.status, r.url, a.text().split_whitespace().collect::<Vec<_>>().join(" ").chars().take(300).collect::<String>());
            assert!((400..500).contains(&a.status), "{}", r.url);
            assert!(!a.text().is_empty() && a.header("Content-Type").is_some(), "{}", r.url);
        }
    }

    #[test]
    fn json_in_a_header_is_ascii() {
        let v = serde_json::json!({ "path": "/Töne 😀\n.png" });
        let s = header_json(&v);
        assert_eq!(s, r#"{"path":"/T\u00f6ne \ud83d\ude00\n.png"}"#);
        assert_eq!(serde_json::from_str::<Value>(&s).unwrap(), v);
    }
}
