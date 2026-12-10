//! NSIS & installer process identity guard for TORI Download Manager.
//! Verifies full canonical path, non-reparse directory tree, volume/file ID,
//! current-user SID ownership, and pinned process creation time before termination.

mod policy;
#[cfg(windows)]
mod win32;

use policy::{GuardExitCode, GuardMode};

fn parse_args() -> Result<ParsedCli, GuardExitCode> {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("tdm-process-guard {}", env!("CARGO_PKG_VERSION"));
        return Err(GuardExitCode::Success);
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("Usage: tdm-process-guard --install-dir <DIR> --mode <preinstall|postinstall|preuninstall> [--guard-upstream-basename <NAME>] [--graceful-ms <MS>] [--allow-force-after-graceful] [--verify-only]");
        return Err(GuardExitCode::Success);
    }

    let mut install_dir: Option<String> = None;
    let mut mode: Option<GuardMode> = None;
    let mut upstream_guard_basenames: Vec<String> = Vec::new();
    let mut graceful_ms: u64 = 1500;
    let mut allow_force_after_graceful = false;
    let mut verify_only = false;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--install-dir" => {
                i += 1;
                install_dir = args.get(i).cloned();
            }
            "--mode" => {
                i += 1;
                mode = args.get(i).and_then(|v| GuardMode::parse(v));
            }
            "--guard-upstream-basename" => {
                i += 1;
                if let Some(name) = args.get(i) {
                    upstream_guard_basenames.push(name.clone());
                } else {
                    return Err(GuardExitCode::InvalidArguments);
                }
            }
            "--graceful-ms" => {
                i += 1;
                graceful_ms = args
                    .get(i)
                    .and_then(|v| v.parse::<u64>().ok())
                    .ok_or(GuardExitCode::InvalidArguments)?;
            }
            "--allow-force-after-graceful" => {
                allow_force_after_graceful = true;
            }
            "--verify-only" => {
                verify_only = true;
            }
            _ => return Err(GuardExitCode::InvalidArguments),
        }
        i += 1;
    }

    Ok(ParsedCli {
        install_dir: install_dir.ok_or(GuardExitCode::InvalidArguments)?,
        mode: mode.ok_or(GuardExitCode::InvalidArguments)?,
        upstream_guard_basenames,
        graceful_ms,
        allow_force_after_graceful,
        verify_only,
    })
}

struct ParsedCli {
    install_dir: String,
    mode: GuardMode,
    upstream_guard_basenames: Vec<String>,
    graceful_ms: u64,
    allow_force_after_graceful: bool,
    verify_only: bool,
}

fn main() {
    let cli = match parse_args() {
        Ok(c) => c,
        Err(code) => std::process::exit(code as i32),
    };

    #[cfg(windows)]
    let code = {
        let opts = win32::RunOptions {
            install_dir: cli.install_dir,
            mode: cli.mode,
            upstream_guard_basenames: cli.upstream_guard_basenames,
            graceful_ms: cli.graceful_ms,
            allow_force_after_graceful: cli.allow_force_after_graceful,
            verify_only: cli.verify_only,
        };
        win32::execute_guard(&opts)
    };

    #[cfg(not(windows))]
    let code = {
        let _ = cli;
        eprintln!("[tdm-process-guard] Supported only on Windows targets.");
        GuardExitCode::InvalidArguments
    };

    std::process::exit(code as i32);
}
