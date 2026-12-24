//! MEGA. It has no sign-in for other apps, because the password of the user encrypts all files.
//! Its own tool MEGAcmd does the work, and the user signs in there.

use super::*;
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

pub struct Mega;

/// The page with the installer of MEGAcmd.
pub const PAGE: &str = "https://mega.io/cmd";

fn folder() -> Option<PathBuf> {
    // A test has its own folder with a program of the same name.
    let own = std::env::var_os("GLINT_MEGACMD").filter(|_| crate::testing::headless()).map(PathBuf::from);
    let dir = own.or_else(|| Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("MEGAcmd")))?;
    dir.join("MEGAclient.exe").is_file().then_some(dir)
}
pub fn installed() -> bool {
    folder().is_some()
}

/// Runs a command of MEGAcmd. Returns its output.
fn run(args: &[&str], go_on: &dyn Fn() -> bool) -> Res<String> {
    let exe = folder().ok_or(Error::Other(tr("MEGAcmd is not installed.").into()))?.join("MEGAclient.exe");
    let text = |e: std::io::Error| Error::Other(e.to_string());
    // The client can start the server of MEGAcmd, which keeps a pipe open. A file has no such problem.
    let path = util::temp_file("txt");
    let file = std::fs::File::create(&path).map_err(text)?;
    let err = file.try_clone().map_err(text)?;
    let mut p = Command::new(exe).args(args).creation_flags(CREATE_NO_WINDOW.0).stdin(Stdio::null()).stdout(file).stderr(err).spawn().map_err(text)?;
    let status = loop {
        if let Some(s) = p.try_wait().map_err(text)? {
            break s;
        }
        if !go_on() {
            let _ = p.kill();
            let _ = std::fs::remove_file(&path);
            return Err(Error::Cancelled);
        }
        std::thread::sleep(Duration::from_millis(40));
    };
    let out = read_text(&std::fs::read(&path).unwrap_or_default());
    let _ = std::fs::remove_file(&path);
    if status.success() {
        return Ok(out);
    }
    crate::log!("MEGAcmd {}: {status} {}", args.first().unwrap_or(&""), out.trim());
    let has = |t: &str| out.to_lowercase().contains(t);
    Err(match status.code().map(i32::abs) {
        // The codes of MEGA: not signed in, and not found.
        Some(57) => Error::SignIn,
        Some(53) => Error::Gone,
        _ if has("not logged in") => Error::SignIn,
        _ if has("over quota") || has("quota exceeded") => Error::Full,
        _ => Error::Other(out.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("MEGAcmd").into()),
    })
}
/// The console programs of Windows can write UTF-16 or UTF-8.
fn read_text(b: &[u8]) -> String {
    if b.contains(&0) {
        let v: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        String::from_utf16_lossy(&v)
    } else {
        String::from_utf8_lossy(b).to_string()
    }
}

/// Waits until the user is signed in to MEGAcmd.
pub fn sign_in(stop: &AtomicBool) -> Res<Account> {
    let start = Instant::now();
    let mut asked = false;
    while start.elapsed().as_secs() < 900 {
        match run(&["whoami"], &|| !stop.load(Relaxed)) {
            Ok(out) => {
                let name = out.split_whitespace().find(|w| w.contains('@')).unwrap_or("MEGA").to_string();
                return Ok(Account { name, ..Account::new(Cloud::Mega) });
            }
            Err(Error::SignIn) => {}
            Err(e) => return Err(e),
        }
        if !asked {
            asked = true;
            if let Some(d) = folder() {
                util::open_path(&d.join("MEGAcmdShell.exe"));
            }
        }
        for _ in 0..20 {
            if stop.load(Relaxed) {
                return Err(Error::Cancelled);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    Err(Error::Cancelled)
}

/// The link in the output of a command.
fn address(out: &str) -> Option<String> {
    out.split_whitespace().find(|w| w.starts_with("https://mega")).map(|w| w.trim_end_matches([')', '.', ',']).to_string())
}

impl Api for Mega {
    fn put(&self, c: &Client, f: &Upload) -> Res<Stored> {
        let go_on = || c.go_on();
        let local = f.path.file_name().unwrap_or_default().to_string_lossy();
        let dir = match &f.old {
            // The new version needs the name of the earlier one.
            Some(old) if old.ends_with(&format!("/{local}")) => old[..old.len() - local.len() - 1].to_string(),
            Some(_) => return Err(Error::Gone),
            // MEGA would replace a file of another capture with the same name.
            None => match run(&["ls", &format!("/{FOLDER}/{local}")], &go_on) {
                Ok(_) => format!("/{FOLDER}/{:08x}", util::random() as u32),
                Err(Error::Gone) => format!("/{FOLDER}"),
                Err(e) => return Err(e),
            },
        };
        run(&["put", "-c", &f.path.to_string_lossy(), &format!("{dir}/")], &go_on)?;
        Ok(Stored { id: format!("{dir}/{local}"), url: None })
    }

    fn link(&self, c: &Client, s: &Stored) -> Res<Shared> {
        let made = run(&["export", "-a", "-f", &s.id], &|| c.go_on());
        // The file can have a link already.
        let out = match &made {
            Ok(o) if address(o).is_some() => o.clone(),
            _ => run(&["export", &s.id], &|| c.go_on())?,
        };
        let url = address(&out).ok_or_else(|| made.err().unwrap_or_else(incomplete))?;
        Ok(Shared { url, limited: false })
    }

    fn delete(&self, _c: &Client, id: &str) -> Res<()> {
        run(&["rm", "-f", id], &|| true).map(|_| ())
    }

    fn keeps_links(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_in_the_output() {
        let out = "Exported /Glint/1a2b/a b.png: https://mega.nz/file/Abc123#key_-x\r\n";
        let wide: Vec<u8> = out.encode_utf16().flat_map(u16::to_le_bytes).collect();
        for text in [read_text(out.as_bytes()), read_text(&wide)] {
            assert_eq!(address(&text).as_deref(), Some("https://mega.nz/file/Abc123#key_-x"));
        }
        assert_eq!(address("a.png (file, shared as exported permanent file link: https://mega.nz/file/A#b)").as_deref(), Some("https://mega.nz/file/A#b"));
        assert_eq!(address("Couldn't find a.png"), None);
    }
}
