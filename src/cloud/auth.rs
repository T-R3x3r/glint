//! The sign-in. The user signs in on the page of the cloud in the browser, thus Glint never sees
//! a password. The browser then opens an address on this computer that has a code for Glint
//! (OAuth 2 with PKCE, RFC 8252).

use super::*;
use crate::command::Command;
use crate::net::query;
use serde_json::Value;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, TcpListener, TcpStream};
use windows::Win32::Security::Cryptography::*;

/// Dropbox accepts only complete addresses, thus the port is always the same.
const DROPBOX_PORT: u16 = 47815;
/// The time for the sign-in in seconds.
pub const PATIENCE: u64 = 900;

struct Way {
    /// The pages for the sign-in and for the tokens.
    page: &'static str,
    token: &'static str,
    scope: &'static str,
    extra: &'static [(&'static str, &'static str)],
}
fn way(c: Cloud) -> Way {
    match c {
        Cloud::Dropbox => Way {
            page: "https://www.dropbox.com/oauth2/authorize",
            token: "https://api.dropboxapi.com/oauth2/token",
            scope: "account_info.read files.content.write sharing.read sharing.write",
            extra: &[("token_access_type", "offline")],
        },
        Cloud::OneDrive => Way {
            page: "https://login.microsoftonline.com/common/oauth2/v2.0/authorize",
            token: "https://login.microsoftonline.com/common/oauth2/v2.0/token",
            // Links need this permission. The one for only the folder of the app is not sufficient.
            scope: "openid email profile offline_access Files.ReadWrite",
            extra: &[("prompt", "select_account")],
        },
        _ => Way {
            page: "https://accounts.google.com/o/oauth2/v2/auth",
            token: "https://oauth2.googleapis.com/token",
            scope: "https://www.googleapis.com/auth/drive.file",
            extra: &[("access_type", "offline"), ("prompt", "consent")],
        },
    }
}

// --- The sign-in that runs now ---

pub struct Wait {
    cloud: Cloud,
    pub stop: AtomicBool,
    /// The progress while Glint downloads the tool for the sign-in: 1 to 99, and 100 for the
    /// installation. Zero means that the user signs in.
    pub percent: AtomicU32,
}
static WAIT: Mutex<Option<Arc<Wait>>> = Mutex::new(None);

/// The cloud for which the user signs in at this moment.
pub fn waiting() -> Option<Cloud> {
    WAIT.lock().unwrap().as_ref().map(|w| w.cloud)
}
/// The progress of the download that the sign-in needs, from 1 to 100.
pub fn download() -> Option<u32> {
    WAIT.lock().unwrap().as_ref().map(|w| w.percent.load(Relaxed)).filter(|p| *p > 0)
}
pub fn cancel_sign_in() {
    if let Some(w) = WAIT.lock().unwrap().take() {
        w.stop.store(true, Relaxed);
    }
}

/// Starts the sign-in. `server` is the address of a Nextcloud.
pub fn connect(cloud: Cloud, server: &str) {
    cancel_sign_in();
    let w = Arc::new(Wait { cloud, stop: AtomicBool::new(false), percent: AtomicU32::new(0) });
    *WAIT.lock().unwrap() = Some(w.clone());
    let server = server.to_string();
    let keep = shot::SendBox(app::KeepAlive::new());
    std::thread::spawn(move || {
        // `ShellExecute` can need COM.
        util::com_thread();
        let r = match cloud {
            Cloud::Mega => mega::sign_in(&w.stop),
            Cloud::Nextcloud => nextcloud::sign_in(&server, &w.stop, util::open_url),
            _ if rclone::serves(cloud) => rclone::sign_in(cloud, &w),
            _ => sign_in(cloud, &w.stop),
        };
        app::post(move || {
            let _keep = keep.take();
            let mut now = WAIT.lock().unwrap();
            let current = now.as_ref().is_some_and(|n| Arc::ptr_eq(n, &w));
            if current {
                *now = None;
            }
            drop(now);
            if !current {
                std::thread::spawn(|| rclone::tidy(false));
                return;
            }
            match r {
                Ok(a) => {
                    toast::show_long("cloud-check", &trf!("{0} is connected", cloud.name()), &a.name);
                    store::add(a);
                }
                Err(Error::Cancelled) => {}
                Err(x) => toast::error(&trf!("{0} is not connected", cloud.name()), &x.text(cloud)),
            }
            // A failed sign-in and an earlier one to the same cloud can have files.
            std::thread::spawn(|| rclone::tidy(false));
            crate::ui::window::all().iter().for_each(|w| w.invalidate());
        });
    });
}

fn sign_in(cloud: Cloud, stop: &AtomicBool) -> Res<Account> {
    let way = way(cloud);
    let (app, secret) = keys::get(cloud);
    let door = Door::open(if cloud == Cloud::Dropbox { DROPBOX_PORT } else { 0 })?;
    let back = match cloud {
        Cloud::Dropbox => format!("http://localhost:{}/", door.port),
        Cloud::OneDrive => format!("http://localhost:{}", door.port),
        _ => format!("http://127.0.0.1:{}", door.port),
    };
    let (verifier, state) = (secret_text()?, secret_text()?);
    let challenge = base64(&sha256(verifier.as_bytes())?, true);
    let mut q = vec![
        ("client_id", app.as_str()),
        ("response_type", "code"),
        ("redirect_uri", &back),
        ("scope", way.scope),
        ("state", &state),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
    ];
    q.extend(way.extra);
    util::open_url(&format!("{}?{}", way.page, query(&q)));
    let code = door.wait(&state, cloud, stop)?;
    let mut fields = vec![("grant_type", "authorization_code"), ("code", &code), ("redirect_uri", &back), ("code_verifier", &verifier), ("client_id", &app)];
    if !secret.is_empty() {
        fields.push(("client_secret", &secret));
    }
    let v = tokens(cloud, &fields)?;
    let token = v["refresh_token"].as_str().ok_or_else(incomplete)?.to_string();
    let mut acc = Account { token, app, secret, ..Account::new(cloud) };
    remember(acc.id, &v);
    let c = Client { acc: acc.clone(), job: None };
    acc.name = match cloud {
        Cloud::Dropbox => dropbox::who(&c)?,
        Cloud::OneDrive => id_name(&v),
        _ => google::who(&c)?,
    };
    Ok(acc)
}

/// Sends a request to the token page of a cloud.
fn tokens(cloud: Cloud, fields: &[(&str, &str)]) -> Res<Value> {
    let r = Request::new("POST", way(cloud).token).form(fields).get()?;
    let v = r.json();
    if r.ok() && v["access_token"].is_string() {
        return Ok(v);
    }
    let code = v["error"].as_str().unwrap_or_default();
    let text = v["error_description"].as_str().unwrap_or(code);
    crate::log!("{}: status {} {text}", cloud.name(), r.status);
    Err(match code {
        "invalid_grant" | "interaction_required" => Error::SignIn,
        "" => reason(&r),
        // The next lines have only numbers for the support.
        _ => Error::Other(text.lines().next().unwrap_or_default().split(" Trace ID").next().unwrap_or_default().into()),
    })
}

/// The name in the identity of Microsoft. The text comes directly from its server.
fn id_name(v: &Value) -> String {
    let part = v["id_token"].as_str().and_then(|t| t.split('.').nth(1)).and_then(unbase64);
    let v: Value = part.and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    ["email", "preferred_username", "name"].iter().find_map(|k| v[k].as_str().filter(|s| !s.is_empty())).unwrap_or("OneDrive").into()
}

// --- Access tokens ---

/// The access tokens of the sign-ins. They are valid for some hours and stay only in memory.
static ACCESS: Mutex<Vec<(u64, String, Instant)>> = Mutex::new(vec![]);

pub fn remember(id: u64, v: &Value) -> String {
    let token = v["access_token"].as_str().unwrap_or_default().to_string();
    let secs = v["expires_in"].as_u64().unwrap_or(3600).clamp(60, 86400) - 50;
    let mut all = ACCESS.lock().unwrap();
    all.retain(|a| a.0 != id);
    all.push((id, token.clone(), Instant::now() + Duration::from_secs(secs)));
    token
}

/// The value of the `Authorization` header. With `fresh`, the server refused the last one.
pub fn header(a: &Account, fresh: bool) -> Res<String> {
    if a.cloud == Cloud::Nextcloud {
        let text = base64(format!("{}:{}", a.user, a.token).as_bytes(), false);
        return if fresh { Err(Error::SignIn) } else { Ok(format!("Basic {text}")) };
    }
    // Two uploads at the same time must not use the same refresh token.
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap();
    if !fresh {
        let all = ACCESS.lock().unwrap();
        if let Some(t) = all.iter().find(|t| t.0 == a.id && t.2 > Instant::now()) {
            return Ok(format!("Bearer {}", t.1));
        }
    }
    // The tool gets the new tokens of its accounts.
    if a.app == rclone::APP {
        return Err(Error::SignIn);
    }
    let token = store::token(a);
    let mut fields = vec![("grant_type", "refresh_token"), ("refresh_token", token.as_str()), ("client_id", &a.app)];
    if !a.secret.is_empty() {
        fields.push(("client_secret", &a.secret));
    }
    let v = tokens(a.cloud, &fields)?;
    if let Some(t) = v["refresh_token"].as_str() {
        store::new_token(a.id, t);
    }
    Ok(format!("Bearer {}", remember(a.id, &v)))
}

// --- The address on this computer ---

struct Door {
    port: u16,
    listeners: Vec<TcpListener>,
}
impl Door {
    /// Opens a port that only this computer can reach. Zero selects a free port.
    fn open(port: u16) -> Res<Door> {
        let v4 = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).map_err(|e| {
            crate::log!("port {port}: {e}");
            Error::Other(trf!("Another app uses the port {0} of this computer.", port))
        })?;
        let port = v4.local_addr().map_or(port, |a| a.port());
        // A browser can use both addresses for the name "localhost".
        let mut listeners = vec![v4];
        listeners.extend(TcpListener::bind((Ipv6Addr::LOCALHOST, port)));
        for l in &listeners {
            l.set_nonblocking(true).map_err(|e| Error::Other(e.to_string()))?;
        }
        Ok(Door { port, listeners })
    }

    /// Waits until the browser brings the code.
    fn wait(&self, state: &str, cloud: Cloud, stop: &AtomicBool) -> Res<String> {
        let start = Instant::now();
        // A browser opens more connections than it uses, thus no connection may block the others.
        let mut open: Vec<(TcpStream, Vec<u8>)> = vec![];
        while start.elapsed().as_secs() < PATIENCE && !stop.load(Relaxed) {
            for l in &self.listeners {
                while let Ok((s, _)) = l.accept() {
                    if open.len() < 32 && s.set_nonblocking(true).is_ok() {
                        open.push((s, vec![]));
                    }
                }
            }
            let mut result = None;
            open.retain_mut(|(s, data)| {
                let mut b = [0; 4096];
                match s.read(&mut b) {
                    Ok(0) => return false,
                    Ok(n) => data.extend_from_slice(&b[..n]),
                    Err(e) => return e.kind() == std::io::ErrorKind::WouldBlock,
                }
                if !data.windows(4).any(|w| w == b"\r\n\r\n") {
                    return data.len() < 32768;
                }
                let (status, body) = match answer(&String::from_utf8_lossy(data), state) {
                    Answer::Code(c) => {
                        result = Some(Ok(c));
                        ("200 OK", message(cloud, true))
                    }
                    Answer::Refused(m) => {
                        result = Some(Err(m));
                        ("200 OK", message(cloud, false))
                    }
                    Answer::Nothing => ("404 Not Found", "<h1>Glint</h1>".into()),
                };
                reply(s, status, &body);
                false
            });
            match result {
                Some(Ok(c)) => return Ok(c),
                Some(Err(m)) if m == "access_denied" => return Err(Error::Other(tr("You did not permit the access.").into())),
                Some(Err(m)) => return Err(Error::Other(m)),
                None => std::thread::sleep(Duration::from_millis(40)),
            }
        }
        Err(Error::Cancelled)
    }
}

#[derive(Debug, PartialEq)]
enum Answer {
    Code(String),
    Refused(String),
    Nothing,
}
/// Reads the request of the browser. Only the page that Glint opened knows `state`.
fn answer(request: &str, state: &str) -> Answer {
    let mut line = request.lines().next().unwrap_or_default().split(' ');
    let (Some("GET"), Some(path)) = (line.next(), line.next()) else { return Answer::Nothing };
    let c = Command::parse(path);
    if !c.name.is_empty() || c.get("state") != Some(state) {
        return Answer::Nothing;
    }
    match (c.get("code"), c.get("error")) {
        (Some(code), None) if !code.is_empty() => Answer::Code(code.into()),
        (_, Some("access_denied")) => Answer::Refused("access_denied".into()),
        (_, Some(e)) => Answer::Refused(c.get("error_description").filter(|d| !d.is_empty()).unwrap_or(e).into()),
        _ => Answer::Nothing,
    }
}

/// The page that the browser shows at the end of the sign-in.
pub fn page(body: &str) -> String {
    // The script removes the code from the address bar and from the history of the browser.
    format!(
        "<!doctype html><html><head><meta charset=utf-8><meta name=color-scheme content='light dark'><title>Glint</title><style>\
         body{{font:16px 'Segoe UI',sans-serif;display:grid;place-content:center;height:100vh;margin:0;text-align:center}}\
         h1{{font-size:26px;font-weight:600;margin:0 0 8px}}p{{margin:0;opacity:.7}}</style></head>\
         <body><script>history.replaceState(null,'','/')</script>{body}</body></html>"
    )
}
/// The text of the page.
pub fn message(cloud: Cloud, connected: bool) -> String {
    let title = if connected { trf!("{0} is connected to Glint", cloud.name()) } else { trf!("{0} is not connected", cloud.name()) };
    format!("<h1>{title}</h1><p>{}</p>", tr("You can close this page."))
}

fn reply(s: &mut TcpStream, status: &str, body: &str) {
    let page = page(body);
    let head = "Content-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close";
    let _ = s.set_nonblocking(false);
    let _ = s.set_write_timeout(Some(Duration::from_secs(2)));
    let _ = write!(s, "HTTP/1.1 {status}\r\n{head}\r\nContent-Length: {}\r\n\r\n{page}", page.len());
    let _ = s.shutdown(std::net::Shutdown::Write);
}

// --- Texts ---

/// A random text that nobody can guess.
pub fn secret_text() -> Res<String> {
    let mut b = [0u8; 48];
    let r = unsafe { BCryptGenRandom(None, &mut b, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    r.ok().map_err(|e| Error::Other(e.message()))?;
    Ok(base64(&b, true))
}
pub fn sha256(data: &[u8]) -> Res<[u8; 32]> {
    let mut out = [0u8; 32];
    let r = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut out) };
    r.ok().map_err(|e| Error::Other(e.message()))?;
    Ok(out)
}

fn letters(url: bool) -> [u8; 64] {
    let mut v = *b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    if url {
        (v[62], v[63]) = (b'-', b'_');
    }
    v
}
/// The variant for addresses has other signs and no "=" at the end.
pub fn base64(data: &[u8], url: bool) -> String {
    let abc = letters(url);
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                out.push(abc[(n >> (18 - 6 * i)) as usize & 63] as char);
            } else if !url {
                out.push('=');
            }
        }
    }
    out
}
pub fn unbase64(s: &str) -> Option<Vec<u8>> {
    let abc = letters(true);
    let (mut out, mut n, mut bits) = (vec![], 0u32, 0);
    for b in s.trim_end_matches('=').bytes() {
        n = n << 6 | abc.iter().position(|a| *a == b)? as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((n >> bits) as u8);
            n &= (1 << bits) - 1;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_is_correct() {
        for (a, b) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foobar", "Zm9vYmFy")] {
            assert_eq!(base64(a.as_bytes(), false), b);
            assert_eq!(unbase64(b).unwrap(), a.as_bytes());
        }
        assert_eq!(base64(&[0xfb, 0xff], true), "-_8");
        assert_eq!(unbase64("-_8").unwrap(), [0xfb, 0xff]);
        assert_eq!(unbase64("a b"), None);
    }

    /// The example of RFC 7636.
    #[test]
    fn the_challenge_belongs_to_the_verifier() {
        let c = sha256(b"dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk").unwrap();
        assert_eq!(base64(&c, true), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        let (a, b) = (secret_text().unwrap(), secret_text().unwrap());
        assert!(a.len() == 64 && a != b);
    }

    #[test]
    fn answers_of_the_browser() {
        let get = |path: &str| answer(&format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n"), "s1");
        assert_eq!(get("/?code=a%2Fb&state=s1"), Answer::Code("a/b".into()));
        assert_eq!(get("/?error=access_denied&error_description=No&state=s1"), Answer::Refused("access_denied".into()));
        assert_eq!(get("/?error=server_error&error_description=Not+now&state=s1"), Answer::Refused("Not now".into()));
        for wrong in ["/?code=a&state=s2", "/?code=a", "/favicon.ico", "/", "/?state=s1", "/x?code=a&state=s1"] {
            assert_eq!(get(wrong), Answer::Nothing, "{wrong}");
        }
        assert_eq!(answer("POST /?code=a&state=s1 HTTP/1.1", "s1"), Answer::Nothing);
    }

    #[test]
    fn the_identity_has_a_name() {
        let t = format!("x.{}.y", base64(br#"{"preferred_username":"ann@example.com","name":"Ann"}"#, true));
        assert_eq!(id_name(&serde_json::json!({ "id_token": t })), "ann@example.com");
        assert_eq!(id_name(&Value::Null), "OneDrive");
    }
}
