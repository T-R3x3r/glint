//! Replaces the program `MEGAclient.exe` of MEGAcmd in tests. The files go to the folder `drive`
//! beside the program. The file `user.txt` has the name of the signed-in user.
//!
//!     rustc megacmd.rs -o MEGAclient.exe

use std::path::{Path, PathBuf};
use std::process::exit;

fn main() {
    let dir = std::env::current_exe().unwrap().parent().unwrap().to_path_buf();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let fail = |code: i32, text: &str| -> ! {
        eprintln!("[API:err: 00:00:00] {text}");
        exit(code)
    };
    let Ok(user) = std::fs::read_to_string(dir.join("user.txt")) else { fail(-57, "Not logged in") };
    let real = |p: &str| -> PathBuf { dir.join("drive").join(p.trim_start_matches('/')) };
    let link = |p: &str| -> PathBuf { PathBuf::from(format!("{}.link", real(p).display())) };
    let has = |p: &str| if !real(p).exists() { fail(-53, &format!("Couldn't find {p}")) };
    match words[..] {
        ["whoami"] => println!("Account e-mail: {}", user.trim()),
        ["ls", p] => {
            has(p);
            println!("{}", p.rsplit('/').next().unwrap());
        }
        ["put", "-c", from, to] if to.ends_with('/') => {
            let _ = std::fs::create_dir_all(real(to));
            let name = Path::new(from).file_name().unwrap().to_string_lossy().to_string();
            std::fs::copy(from, real(to).join(&name)).unwrap();
            println!("TRANSFERRING ||####||(1/1 MB: 100.00 %)\rUpload finished: {name}");
        }
        ["export", "-a", "-f", p] => {
            has(p);
            if link(p).exists() {
                fail(-12, &format!("{p} is already exported"));
            }
            std::fs::write(link(p), "").unwrap();
            println!("Exported {p}: https://mega.nz/file/Ab3dEf#k3y_-1234567890");
        }
        ["export", p] => {
            has(p);
            println!("{} (file, shared as exported permanent file link: https://mega.nz/file/Ab3dEf#k3y_-1234567890)", p.trim_start_matches('/'));
        }
        ["rm", "-f", p] => {
            has(p);
            std::fs::remove_file(real(p)).unwrap();
            let _ = std::fs::remove_file(link(p));
        }
        _ => fail(-51, &format!("Invalid command {words:?}")),
    }
}
