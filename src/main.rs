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

use std::io::Write;
use std::process::ExitCode;

fn main() -> ExitCode {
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
        cmd => {
            let file = cmd.contains('\\') || std::path::Path::new(cmd).is_file();
            let c = command::Command::parse(&if file { format!("open?path={}", command::encode(cmd)) } else { cmd.to_string() });
            ipc::to_worker(&c.text());
            if let Err(e) = c.check() {
                // The window of Glint shows the error also to users without a console.
                let _ = writeln!(std::io::stderr(), "{e}");
                return ExitCode::from(2);
            }
        }
    }
    ExitCode::SUCCESS
}
