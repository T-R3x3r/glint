#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod agent;
mod annotate;
mod app;
mod capture;
mod clipboard;
mod command;
mod countdown;
mod dnd;
mod files;
mod gfx;
mod history;
mod install;
mod ipc;
mod keys;
mod look;
mod mp4;
mod ocr;
mod pin;
mod prefs;
mod prompt;
mod quick;
mod record;
mod scroll;
mod select;
mod settings;
mod share;
mod shot;
mod strip;
mod studio;
mod testing;
mod toast;
mod ui;
mod util;
mod worker;

fn main() {
    std::panic::set_hook(Box::new(|p| log!("{p}")));
    let args: Vec<String> = std::env::args().skip(1).collect();
    let first = args.first().map(|s| s.as_str()).unwrap_or("");
    match first {
        "" => agent::main(false),
        "--agent" => agent::main(true),
        "--worker" => worker::main(args.get(1).map_or("warm", |s| s.as_str())),
        "quit" => {
            ipc::to_running_worker("quit");
            ipc::to_agent("quit");
        }
        "--help" | "-h" | "-?" | "/?" | "help" => util::tell(&command::help()),
        "--version" | "-v" => util::tell(&format!("Glint {}\n", env!("CARGO_PKG_VERSION"))),
        "--install" => install::install(args.iter().any(|a| a == "--quiet")),
        "--uninstall" => install::uninstall(args.iter().any(|a| a == "--quiet")),
        u if u.starts_with("glint:") => {
            if settings::get().url_api {
                ipc::to_worker(u.trim_start_matches("glint:").trim_start_matches('/'));
            }
        }
        p if std::path::Path::new(p).is_file() => {
            let full = std::fs::canonicalize(p).unwrap_or_else(|_| p.into());
            let full = full.to_string_lossy().trim_start_matches(r"\\?\").to_string();
            ipc::to_worker(&format!("open?path={}", command::encode(&full)));
        }
        cmd => ipc::to_worker(cmd),
    }
}
