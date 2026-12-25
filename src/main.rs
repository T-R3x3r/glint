#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// The macro of this module must come before its use.
#[macro_use]
mod lang;

mod agent;
mod annotate;
mod app;
mod capture;
mod clipboard;
mod cloud;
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
mod net;
mod ocr;
mod pin;
mod prefs;
mod printkey;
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
        "" => {
            if !install::use_other_copy() {
                agent::main(false);
            }
        }
        "--agent" => agent::main(true),
        "--worker" => worker::main(args.get(1).map_or("warm", |s| s.as_str())),
        _ if command::Command::parse(first).name == "quit" => {
            if !ipc::to_agent(first) {
                ipc::to_running_worker(first);
            }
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
            let c = command::Command::from_arg(cmd);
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
