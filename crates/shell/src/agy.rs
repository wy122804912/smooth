//! Optional Google Antigravity CLI integration. Authentication belongs to agy.
use crate::jobs::{Link, Msg};
use smooth_core::config::Agy;
use smooth_core::usage::{self, Plan};
use smooth_platform::util;
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    Off,
    Checking,
    Missing,
    Login,
    Failed,
    Empty,
    Ready,
}

fn executable() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("agy").join("bin"));
    let path = std::env::var_os("PATH").unwrap_or_default();
    local.into_iter().chain(std::env::split_paths(&path)).filter(|p| p.is_absolute()).map(|p| p.join("agy.exe")).find(|p| p.is_file())
}

pub fn refresh(link: &Link, source: Agy, generation: u64) {
    let link = link.clone();
    util::thread("agy usage", move || {
        let (status, plans) = query(source).unwrap_or_else(|status| (status, vec![]));
        link.send(Msg::Agy(generation, status, plans));
    });
}

fn query(source: Agy) -> Result<(Status, Vec<Plan>), Status> {
    let mut cmd = match source {
        Agy::Off => return Err(Status::Off),
        Agy::Windows => Command::new(executable().ok_or(Status::Missing)?),
        Agy::Wsl => {
            let system = PathBuf::from(std::env::var_os("SystemRoot").ok_or(Status::Missing)?).join("System32");
            let mut cmd = Command::new(system.join("wsl.exe"));
            // Run in the default user's home without evaluating a shell profile.
            cmd.args(["--cd", "~", "--exec", "./.gemini/bin/agy"]);
            cmd
        }
    };
    let mut child = cmd.args(["usage", "--json"]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).creation_flags(CREATE_NO_WINDOW.0).spawn().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            Status::Missing
        } else {
            Status::Failed
        }
    })?;

    // Drain while the child runs: a response may exceed the Windows pipe buffer.
    const MAX: u64 = 1024 * 1024;
    let stderr = child.stderr.take().unwrap();
    let (report, errors) = std::sync::mpsc::channel();
    util::thread("agy status", move || {
        let mut bytes = vec![];
        let _ = stderr.take(16384).read_to_end(&mut bytes);
        let message = String::from_utf8_lossy(&bytes);
        let reason = if message.contains("Please sign in") {
            Status::Login
        } else if message.contains("No such file") {
            Status::Missing
        } else {
            Status::Failed
        };
        let _ = report.send(reason);
    });
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let start = Instant::now();
    let timeout = Duration::from_secs(15);
    util::thread("agy output", move || {
        let mut text = String::new();
        if stdout.take(MAX + 1).read_to_string(&mut text).is_ok() && text.len() <= MAX as usize {
            let _ = tx.send(text);
        }
    });
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) => return Err(errors.recv_timeout(Duration::from_millis(500)).unwrap_or(Status::Failed)),
            Ok(None) if start.elapsed() < timeout => std::thread::sleep(Duration::from_millis(100)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Status::Failed);
            }
        }
    }
    let json = rx.recv_timeout(timeout.saturating_sub(start.elapsed())).map_err(|_| Status::Failed)?;
    let plans = usage::agy(&json, util::now());
    if plans.is_empty() {
        Err(Status::Empty)
    } else {
        Ok((Status::Ready, plans))
    }
}
