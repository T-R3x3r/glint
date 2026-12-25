//! OneDrive and Dropbox without an own app id. These clouds let only registered apps sign in. The
//! open source tool rclone has a registration, thus it signs in and sends the files for Glint.
//! Glint downloads the tool one time, after the user agreed.

use super::auth::{secret_text, sha256, unbase64, Wait, PATIENCE};
use super::*;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::{mpsc, OnceLock};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::JobObjects::*;
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

pub struct Rclone;

/// The mark of an account that uses the tool.
pub const APP: &str = "rclone";
const VERSION: &str = "1.76.1";
/// The SHA-256 sum of the file from downloads.rclone.org. Another file does not start.
const SUM: &str = "dd427474e0cdb8bf1461c742340c893f153ec7bede92e5c1c80659248ec1dfa8";
/// The size of the download, for the question to the user.
pub const MEGABYTES: u32 = 32;
const LIMIT: usize = 64 << 20;
/// The port at which the tool waits for the browser.
const PORT: u16 = 53682;
/// The name of the account in the settings file of the tool.
const REMOTE: &str = "cloud";

/// Whether the sign-in to a cloud goes through the tool.
pub fn serves(c: Cloud) -> bool {
    matches!(c, Cloud::OneDrive | Cloud::Dropbox) && !keys::has_key(c)
}

// --- The program ---

fn tools() -> PathBuf {
    app::data_dir().join("tools")
}
fn folder() -> PathBuf {
    tools().join(format!("rclone-{VERSION}"))
}
/// This file exists only after a complete installation.
fn mark() -> PathBuf {
    folder().join("ready")
}
pub fn installed() -> bool {
    mark().is_file()
}

fn install(w: &Wait) -> Res<()> {
    // After a cancelled sign-in, the next one can start before the first one ends.
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap();
    if installed() {
        return Ok(());
    }
    let text = |e: std::io::Error| Error::Other(e.to_string());
    let name = format!("rclone-v{VERSION}-windows-amd64");
    w.percent.store(1, Relaxed);
    let r = Request::new("GET", format!("https://downloads.rclone.org/v{VERSION}/{name}.zip"));
    let r = r.download(LIMIT, &|done, all| {
        w.percent.store(((done * 99 / all.max(1)) as u32).clamp(1, 99), Relaxed);
        !w.stop.load(Relaxed)
    })?;
    if !r.ok() {
        return Err(super::reason(&r));
    }
    let sum: String = sha256(&r.body)?.iter().map(|b| format!("{b:02x}")).collect();
    if sum != SUM {
        crate::log!("rclone: the sum of the file is {sum}");
        return Err(Error::Other(tr("The downloaded file is not correct.").into()));
    }
    w.percent.store(100, Relaxed);
    let _ = std::fs::remove_dir_all(tools());
    std::fs::create_dir_all(folder()).map_err(text)?;
    let zip = folder().join("rclone.zip");
    std::fs::write(&zip, &r.body).map_err(text)?;
    drop(r);
    // Windows contains this program, which also reads ZIP files.
    let tar = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or("C:\\Windows".into())).join("System32\\tar.exe");
    let part = format!("{name}/rclone.exe");
    let done = Command::new(tar).args(["-xf", "rclone.zip", "--strip-components", "1", &part]).current_dir(folder()).creation_flags(CREATE_NO_WINDOW.0).status();
    let _ = std::fs::remove_file(&zip);
    if !done.map_err(text)?.success() {
        return Err(Error::Other(tr("The downloaded file is not correct.").into()));
    }
    // The first start takes longer, because Windows examines the new program.
    run(None, &["version"], &|| !w.stop.load(Relaxed), &mut |_| {})?;
    std::fs::write(mark(), VERSION).map_err(text)
}

/// The settings file of the tool for one account. The tool encrypts it with a password that only
/// the encrypted account file of Glint has.
fn config(a: &Account) -> PathBuf {
    app::data_dir().join(format!("rclone-{:x}.conf", a.id))
}

/// Removes the files of accounts that do not exist any more. `tool` also removes the tool itself if
/// no account needs it.
pub fn tidy(tool: bool) {
    if auth::waiting().is_some() {
        return;
    }
    let ids: Vec<u64> = accounts().iter().filter(|a| a.app == APP).map(|a| a.id).collect();
    SERVERS.lock().unwrap().retain(|s| ids.contains(&s.id));
    let keep: Vec<String> = ids.iter().map(|id| format!("rclone-{id:x}.conf")).collect();
    for f in std::fs::read_dir(app::data_dir()).into_iter().flatten().flatten() {
        let name = f.file_name().to_string_lossy().to_string();
        if name.starts_with("rclone-") && name.contains(".conf") && !keep.iter().any(|k| name.starts_with(k.as_str())) {
            let _ = std::fs::remove_file(f.path());
        }
    }
    // Windows can still use the file of a program that ended some milliseconds ago.
    for _ in 0..5 {
        if !tool || !keep.is_empty() || !tools().exists() || std::fs::remove_dir_all(tools()).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Windows ends the programs in this group together with Glint.
fn bind(p: &std::process::Child) {
    static GROUP: OnceLock<usize> = OnceLock::new();
    let g = *GROUP.get_or_init(|| unsafe {
        let Ok(g) = CreateJobObjectW(None, None) else { return 0 };
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let size = size_of_val(&info) as u32;
        let _ = SetInformationJobObject(g, JobObjectExtendedLimitInformation, &info as *const _ as _, size);
        g.0 as usize
    });
    if g != 0 {
        let _ = unsafe { AssignProcessToJobObject(HANDLE(g as _), HANDLE(p.as_raw_handle())) };
    }
}

/// The tool with the settings for an account.
fn command(a: Option<&Account>, args: &[&str]) -> Command {
    let mut c = Command::new(folder().join("rclone.exe"));
    // The user can have own settings for the tool, which are not for Glint.
    for (k, _) in std::env::vars_os().filter(|(k, _)| k.to_string_lossy().to_uppercase().starts_with("RCLONE_")) {
        c.env_remove(k);
    }
    match a {
        Some(a) => c.env("RCLONE_CONFIG", config(a)).env("RCLONE_CONFIG_PASS", &a.token),
        None => c.env("RCLONE_CONFIG", ""),
    };
    c.env("RCLONE_ASK_PASSWORD", "false").env("RCLONE_USE_JSON_LOG", "true");
    // Without a connection, more attempts only delay the message.
    c.env("RCLONE_LOW_LEVEL_RETRIES", "4");
    // The requests of a test stay on this computer.
    if let Some(t) = crate::net::test_server() {
        c.env("HTTPS_PROXY", t).env("RCLONE_NO_CHECK_CERTIFICATE", "true");
    }
    c.args(args).creation_flags(CREATE_NO_WINDOW.0).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    c
}

/// Runs a command of the tool and returns its output. `line` gets each message of the tool.
fn run(a: Option<&Account>, args: &[&str], go_on: &dyn Fn() -> bool, line: &mut dyn FnMut(&Value)) -> Res<String> {
    let text = |e: std::io::Error| Error::Other(e.to_string());
    let mut p = command(a, args).spawn().map_err(text)?;
    bind(&p);
    let (mut out, err) = (p.stdout.take().unwrap(), p.stderr.take().unwrap());
    let out = std::thread::spawn(move || {
        let mut b = vec![];
        let _ = out.read_to_end(&mut b);
        String::from_utf8_lossy(&b).to_string()
    });
    let (send, get) = mpsc::channel();
    std::thread::spawn(move || {
        for l in BufReader::new(err).split(b'\n').map_while(Result::ok) {
            let _ = send.send(serde_json::from_slice::<Value>(&l).unwrap_or(Value::Null));
        }
    });
    let mut last = String::new();
    loop {
        match get.recv_timeout(Duration::from_millis(40)) {
            Ok(v) => {
                if v["stats"].is_null() && v["level"] != "info" {
                    last = v["msg"].as_str().unwrap_or(&last).trim().to_string();
                }
                line(&v);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        if !go_on() {
            let _ = p.kill();
            let _ = p.wait();
            return Err(Error::Cancelled);
        }
    }
    let status = p.wait().map_err(text)?;
    if status.success() {
        return Ok(out.join().unwrap_or_default());
    }
    crate::log!("rclone {}: {status} {last}", args.first().unwrap_or(&""));
    Err(fault(status.code().unwrap_or(1), &last))
}

/// Finds the reason in the last message of the tool.
fn fault(code: i32, text: &str) -> Error {
    let low = text.to_lowercase();
    let has = |list: &[&str]| list.iter().any(|t| low.contains(t));
    if has(&["access_denied"]) {
        Error::Other(tr("You did not permit the access.").into())
    } else if has(&["auth webserver"]) {
        Error::Other(trf!("Another app uses the port {0} of this computer.", PORT))
    } else if has(&["no such host", "dial tcp", "connectex", "i/o timeout", "handshake timeout", "network is unreachable", "wsarecv", "wsasend"]) {
        Error::Offline(text.into())
    } else if has(&["insufficient_space", "insufficientstorage", "quotalimitreached", "insufficient storage"]) {
        Error::Full
    } else if has(&["invalid_grant", "couldn't fetch token", "invalid_access_token", "expired_access_token", "invalidauthenticationtoken", "unauthenticated", "empty token", "token expired", "unable to decrypt", "didn't find section"]) {
        Error::SignIn
    } else if matches!(code, 3 | 4) || has(&["object not found", "directory not found", "itemnotfound", "path/not_found"]) {
        Error::Gone
    } else {
        // "Failed to copyto: the reason"
        let t = text.strip_prefix("Failed to ").and_then(|t| t.split_once(": ")).map_or(text, |t| t.1);
        Error::Other(t.lines().next().filter(|t| !t.is_empty()).unwrap_or(APP).into())
    }
}

// --- The running tool ---

/// The start of the tool needs more time than an upload. Thus it continues to run for some minutes
/// and answers requests on this computer. Only Glint knows the key for them.
struct Server {
    id: u64,
    port: u16,
    key: String,
    program: std::process::Child,
    used: Instant,
}
static SERVERS: Mutex<Vec<Server>> = Mutex::new(vec![]);
/// The time in seconds after which a tool without work ends.
const IDLE: u64 = 300;

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.program.kill();
        let _ = self.program.wait();
    }
}

/// The port and the key of the tool for an account. Starts it if necessary.
fn server(a: &Account, go_on: &dyn Fn() -> bool) -> Res<(u16, String)> {
    let text = |e: std::io::Error| Error::Other(e.to_string());
    let mut all = SERVERS.lock().unwrap();
    all.retain_mut(|s| matches!(s.program.try_wait(), Ok(None)));
    if let Some(s) = all.iter_mut().find(|s| s.id == a.id) {
        s.used = Instant::now();
        return Ok((s.port, s.key.clone()));
    }
    let key = secret_text()?;
    let mut c = command(Some(a), &["rcd"]);
    c.env("RCLONE_RC_ADDR", "127.0.0.1:0").env("RCLONE_RC_USER", APP).env("RCLONE_RC_PASS", &key).stdout(Stdio::null());
    let mut program = c.spawn().map_err(text)?;
    bind(&program);
    let err = program.stderr.take().unwrap();
    let mut s = Server { id: a.id, port: 0, key, program, used: Instant::now() };
    let (send, get) = mpsc::channel();
    std::thread::spawn(move || {
        let mut last = String::new();
        for l in BufReader::new(err).split(b'\n').map_while(Result::ok) {
            let v: Value = serde_json::from_slice(&l).unwrap_or(Value::Null);
            last = v["msg"].as_str().unwrap_or(&last).trim().to_string();
            let port = last.split_once("Serving remote control on http://127.0.0.1:").and_then(|p| p.1.trim_end_matches('/').parse().ok());
            if let Some(p) = port {
                let _ = send.send(Ok::<u16, String>(p));
            }
        }
        let _ = send.send(Err(last));
    });
    s.port = loop {
        match get.recv_timeout(Duration::from_millis(40)) {
            Ok(Ok(p)) => break p,
            Ok(Err(m)) => return Err(fault(1, &m)),
            Err(_) if go_on() => {}
            Err(_) => return Err(Error::Cancelled),
        }
    };
    let r = (s.port, s.key.clone());
    all.push(s);
    let id = a.id;
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(10));
        let mut all = SERVERS.lock().unwrap();
        all.retain(|s| s.id != id || s.used.elapsed().as_secs() < IDLE);
        if !all.iter().any(|s| s.id == id) {
            break;
        }
    });
    Ok(r)
}

/// Sends a request to the running tool.
fn ask(a: &Account, what: &str, v: &Value, go_on: &dyn Fn() -> bool) -> Res<Value> {
    let (port, key) = server(a, go_on)?;
    let text = |e: std::io::Error| Error::Other(e.to_string());
    let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).map_err(text)?;
    s.set_read_timeout(Some(Duration::from_millis(40))).map_err(text)?;
    let (body, sign) = (v.to_string(), auth::base64(format!("{APP}:{key}").as_bytes(), false));
    // With version 1.0, the answer comes in one piece, and then the connection ends.
    let head = format!("POST /{what} HTTP/1.0\r\nAuthorization: Basic {sign}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n", body.len());
    s.write_all((head + &body).as_bytes()).map_err(text)?;
    let (mut data, mut b) = (vec![], [0; 8192]);
    loop {
        match s.read(&mut b) {
            Ok(0) => break,
            Ok(n) => data.extend_from_slice(&b[..n]),
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                if !go_on() {
                    return Err(Error::Cancelled);
                }
            }
            Err(e) => return Err(text(e)),
        }
    }
    let data = String::from_utf8_lossy(&data);
    let (head, body) = data.split_once("\r\n\r\n").ok_or_else(incomplete)?;
    let v: Value = serde_json::from_str(body).unwrap_or_default();
    if head.split(' ').nth(1) == Some("200") {
        return Ok(v);
    }
    let m = v["error"].as_str().unwrap_or_default();
    crate::log!("rclone {what}: {m}");
    Err(fault(1, m))
}

// --- The sign-in ---

/// The question that the tool has during its setup.
fn answer(question: &Value) -> String {
    let o = &question["Option"];
    if o["Name"] == "config_driveid" {
        let list = o["Examples"].as_array().map_or(&[][..], |v| v);
        let all: Vec<(&str, &str)> = list.iter().filter_map(|e| Some((e["Value"].as_str()?, e["Help"].as_str()?))).collect();
        return drive(&all).unwrap_or_default().into();
    }
    match &o["Default"] {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        v => v.to_string(),
    }
}
/// Selects the drive of the user. An account can also have hidden drives of the system.
fn drive<'a>(all: &[(&'a str, &str)]) -> Option<&'a str> {
    let hidden = |name: &str| ["Bundles_", "ODCMetadataArchive", "PersonalCacheLibrary", "Preservation"].iter().any(|h| name.starts_with(h));
    let named = all.iter().find(|d| d.1.starts_with("OneDrive"));
    named.or(all.iter().find(|d| !hidden(d.1))).or(all.first()).map(|d| d.0)
}

/// Installs the tool if necessary, and signs in through the browser.
pub fn sign_in(cloud: Cloud, w: &Wait) -> Res<Account> {
    let r = install(w);
    w.percent.store(0, Relaxed);
    r?;
    let mut a = Account { token: secret_text()?, app: APP.into(), ..Account::new(cloud) };
    let page = util::temp_file("html");
    // The tool selects one of the two texts.
    let body = format!("{{{{if .OK}}}}{}{{{{else}}}}{}{{{{end}}}}", auth::message(cloud, true), auth::message(cloud, false));
    let ok = util::write_file(&page, auth::page(&body).as_bytes()).is_ok();
    let start = Instant::now();
    let go_on = || !w.stop.load(Relaxed) && start.elapsed().as_secs() < PATIENCE;
    let r = setup(&a, if ok { Some(&page) } else { None }, &go_on);
    let _ = std::fs::remove_file(&page);
    r?;
    a.name = who(&a, &go_on).unwrap_or_default();
    Ok(a)
}
/// The name of the user, for the settings. The tool does not tell it, but its token is sufficient
/// for the question to the cloud.
fn who(a: &Account, go_on: &dyn Fn() -> bool) -> Res<String> {
    let all: Value = serde_json::from_str(&run(Some(a), &["config", "dump"], go_on, &mut |_| {})?).unwrap_or_default();
    let token = all[REMOTE]["token"].as_str().and_then(|t| serde_json::from_str(t).ok()).unwrap_or(Value::Null);
    auth::remember(a.id, &token);
    let c = Client { acc: a.clone(), job: None };
    if a.cloud == Cloud::OneDrive { onedrive::who(&c) } else { dropbox::who(&c) }
}

fn setup(a: &Account, page: Option<&Path>, go_on: &dyn Fn() -> bool) -> Res<()> {
    let mut quiet = |_: &Value| {};
    // The file has a password before the first token is in it.
    run(Some(a), &["config", "encryption", "set", "--password-command", "cmd.exe /d /c echo %RCLONE_CONFIG_PASS%"], go_on, &mut quiet)?;
    let kind = if a.cloud == Cloud::OneDrive { "onedrive" } else { "dropbox" };
    let page = page.map(|p| format!("config_template_file={}", p.display()));
    let mut own = vec!["config_is_local=true", "config_auth_no_browser=true"];
    own.extend(page.as_deref());
    if a.cloud == Cloud::OneDrive {
        own.extend(["config_type=onedrive", "config_drive_ok=true", "access_scopes=Files.Read Files.ReadWrite Files.Read.All Files.ReadWrite.All offline_access"]);
    } else {
        // A group of files would wait for more files. Small parts give a smooth progress.
        own.extend(["batch_mode=off", "chunk_size=16M"]);
    }
    let mut args = vec!["config", "create", REMOTE, kind, "--non-interactive"];
    args.extend(&own);
    let mut out = run(Some(a), &args, go_on, &mut |v| {
        let url = v["msg"].as_str().and_then(|m| m.split_once("go to the following link: ")).map(|m| m.1.trim());
        if let Some(u) = url.filter(|u| u.starts_with(&format!("http://127.0.0.1:{PORT}/"))) {
            util::open_url(u);
        }
    })?;
    // Each step can end with a question.
    for _ in 0..8 {
        let v: Value = serde_json::from_str(&out).map_err(|_| incomplete())?;
        if let Some(e) = v["Error"].as_str().filter(|e| !e.is_empty()) {
            crate::log!("rclone: {e}");
            return Err(fault(1, e));
        }
        let state = v["State"].as_str().unwrap_or_default();
        if state.is_empty() {
            // One request shows whether the sign-in is good.
            return ask(a, "operations/about", &json!({ "fs": format!("{REMOTE}:") }), go_on).map(|_| ());
        }
        let result = answer(&v);
        let mut args = vec!["config", "update", REMOTE, "--continue", "--state", state, "--result", &result];
        args.extend(&own);
        out = run(Some(a), &args, go_on, &mut quiet)?;
    }
    Err(incomplete())
}

// --- Files ---

/// Makes the address of the page from an address that downloads the file directly.
fn view(url: &str) -> String {
    // The drive of a company.
    if url.contains(".sharepoint.com/") {
        return url.replace("/_layouts/15/download.aspx?share=", "/_layouts/15/guestaccess.aspx?share=");
    }
    let code = url.strip_prefix("https://api.onedrive.com/v1.0/shares/u!").and_then(|u| u.strip_suffix("/root/content"));
    let page = code.and_then(unbase64).and_then(|b| String::from_utf8(b).ok());
    page.filter(|p| p.starts_with("https://")).unwrap_or_else(|| url.into())
}

impl Api for Rclone {
    fn put(&self, c: &Client, f: &Upload) -> Res<Stored> {
        let dir = f.path.parent().unwrap_or(Path::new("")).to_string_lossy();
        let file = f.path.file_name().unwrap_or_default().to_string_lossy();
        // Sends the file. Returns `false` when another file has the name.
        let send = |name: &str, new: bool| -> Res<bool> {
            let v = json!({
                // The tool must not translate special letters of the file name.
                "srcFs": format!(":local,encoding=Raw:{dir}"), "srcRemote": file,
                "dstFs": format!("{REMOTE}:{FOLDER}"), "dstRemote": name,
                "_async": true, "_config": { "IgnoreExisting": new },
            });
            let job = ask(&c.acc, "operations/copyfile", &v, &|| c.go_on())?["jobid"].as_u64().ok_or_else(incomplete)?;
            loop {
                let s = ask(&c.acc, "job/status", &json!({ "jobid": job }), &|| true)?;
                let t = ask(&c.acc, "core/stats", &json!({ "group": format!("job/{job}") }), &|| true)?;
                if s["success"] == true {
                    return Ok(t["transfers"].as_u64().unwrap_or(0) > 0);
                }
                if s["finished"] == true {
                    return Err(fault(1, s["error"].as_str().unwrap_or_default()));
                }
                if let (Some(j), Some(done)) = (c.job, t["bytes"].as_u64()) {
                    j.done.fetch_max(((done as f64 / f.size.max(1) as f64).min(1.0) * 940.0) as u32, Relaxed);
                }
                if !c.go_on() {
                    let _ = ask(&c.acc, "job/stop", &json!({ "jobid": job }), &|| true);
                    return Err(Error::Cancelled);
                }
                std::thread::sleep(Duration::from_millis(60));
            }
        };
        if let Some(old) = &f.old {
            // The id of another way to the same cloud is not a path.
            let name = old.strip_prefix(&format!("{FOLDER}/")).ok_or(Error::Gone)?;
            send(name, false)?;
            return Ok(Stored { id: old.clone(), url: None });
        }
        let (stem, ext) = f.name.rsplit_once('.').unwrap_or((&f.name, ""));
        for n in 1..100 {
            let name = if n == 1 { f.name.clone() } else { format!("{stem} ({n}).{ext}") };
            if send(&name, true)? {
                return Ok(Stored { id: format!("{FOLDER}/{name}"), url: None });
            }
        }
        Err(Error::Other(tr("The file could not be saved").into()))
    }

    fn link(&self, c: &Client, s: &Stored) -> Res<Shared> {
        let make = |more: &str| -> Res<String> {
            let v = ask(&c.acc, "operations/publiclink", &json!({ "fs": format!("{REMOTE}{more}:"), "remote": s.id }), &|| c.go_on())?;
            v["url"].as_str().map(view).ok_or_else(incomplete)
        };
        match make("") {
            Ok(url) => Ok(Shared { url, limited: false }),
            // The rules of an organization can forbid links for everyone.
            Err(Error::Other(m)) if c.acc.cloud == Cloud::OneDrive => match make(",link_scope=organization") {
                Ok(url) => Ok(Shared { url, limited: true }),
                Err(_) => Err(Error::Other(m)),
            },
            Err(e) => Err(e),
        }
    }

    fn delete(&self, c: &Client, id: &str) -> Res<()> {
        if !id.starts_with(&format!("{FOLDER}/")) {
            return Err(Error::Other(tr("The file is from an earlier sign-in. Delete it on the web page of the cloud.").into()));
        }
        ask(&c.acc, "operations/deletefile", &json!({ "fs": format!("{REMOTE}:"), "remote": id }), &|| c.go_on()).map(|_| ())
    }

    fn leave(&self, _c: &Client) {
        tidy(true);
    }

    /// The user can delete the file in the cloud. A new request finds the link that exists.
    fn keeps_links(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_drive_of_the_user() {
        let all = [("a", "Bundles_b896e2 (personal)"), ("b", "ODCMetadataArchive (personal)"), ("c", "OneDrive (personal)")];
        assert_eq!(drive(&all), Some("c"));
        assert_eq!(drive(&[("a", "PersonalCacheLibrary (business)"), ("b", "Dokumente (business)")]), Some("b"));
        assert_eq!(drive(&[("a", "Bundles_1 (personal)")]), Some("a"));
        assert_eq!(drive(&[]), None);
        let q = json!({ "State": "x", "Option": { "Name": "config_driveid", "Default": "a", "Examples": [
            { "Value": "a", "Help": "Bundles_1 (personal)" }, { "Value": "c", "Help": "OneDrive (personal)" }] } });
        assert_eq!(answer(&q), "c");
        assert_eq!(answer(&json!({ "Option": { "Name": "other", "Default": true } })), "true");
        assert_eq!(answer(&json!({ "Option": { "Name": "other", "Default": "b" } })), "b");
    }

    #[test]
    fn links_show_the_page() {
        let page = "https://1drv.ms/i/s!Abc_d-e";
        let code = "aHR0cHM6Ly8xZHJ2Lm1zL2kvcyFBYmNfZC1l";
        assert_eq!(view(&format!("https://api.onedrive.com/v1.0/shares/u!{code}/root/content")), page);
        let company = "https://a-my.sharepoint.com/personal/ann_a_com/_layouts/15/";
        assert_eq!(view(&format!("{company}download.aspx?share=Eabc")), format!("{company}guestaccess.aspx?share=Eabc"));
        for same in ["https://www.dropbox.com/scl/fi/a/b.png?rlkey=c&dl=0", "https://api.onedrive.com/v1.0/shares/u!***/root/content"] {
            assert_eq!(view(same), same);
        }
    }

    #[test]
    fn reasons_of_errors() {
        let offline = "Failed to copyto: couldn't fetch token: Post \"https://x/token\": dial tcp: lookup x: no such host";
        assert!(matches!(fault(1, offline), Error::Offline(_)));
        assert_eq!(fault(1, "Failed to copyto: couldn't fetch token: invalid_grant: maybe token expired?"), Error::SignIn);
        assert_eq!(fault(1, "Attempt 2/2 failed with 1 errors and: path/insufficient_space/."), Error::Full);
        assert_eq!(fault(4, "Failed to deletefile: x"), Error::Gone);
        assert_eq!(fault(1, "Failed to link: accessDenied: Sharing is off"), Error::Other("accessDenied: Sharing is off".into()));
        assert_eq!(fault(1, ""), Error::Other("rclone".into()));
    }
}
