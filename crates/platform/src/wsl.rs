//! Zero-wake WSL detection and read-only AGY / WSL Codex task & quota discovery.
use crate::sqlite::Db;
use crate::util::{reg_text, system, utf16};
use smooth_core::ai_tasks::{agy_transcript_waits, AgyRow};
use smooth_core::config::Agy;
use std::ffi::CStr;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::channel;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};
use windows::Win32::System::Registry::HKEY_CURRENT_USER;
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

/// Default WSL distribution name from Windows registry.
pub fn default_distro() -> Option<String> {
    const LXSS: &str = r"Software\Microsoft\Windows\CurrentVersion\Lxss";
    let id = reg_text(HKEY_CURRENT_USER, LXSS, "DefaultDistribution")?;
    reg_text(HKEY_CURRENT_USER, &format!(r"{LXSS}\{id}"), "DistributionName")
}

struct WslCache {
    distro: String,
    running: bool,
    checked_at: Instant,
    home_unc: Option<PathBuf>,
}

/// Returns `(distro, \\wsl.localhost\<distro>\<home>)` ONLY when the default WSL distro is already running.
/// Never wakes a stopped WSL distribution.
pub fn running_default_home() -> Option<(String, PathBuf)> {
    static CACHE: Mutex<Option<WslCache>> = Mutex::new(None);
    let distro = default_distro()?;
    let mut guard = CACHE.lock().unwrap();

    if let Some(c) = guard.as_ref().filter(|c| c.distro == distro && c.checked_at.elapsed() < Duration::from_secs(15)) {
        return c.running.then(|| c.home_unc.clone().map(|p| (distro.clone(), p))).flatten();
    }

    let running = is_distro_running(&distro);
    let cached_home = guard.as_ref().filter(|c| c.distro == distro).and_then(|c| c.home_unc.clone());
    let home_unc = if running {
        cached_home.or_else(|| resolve_home_unc(&distro))
    } else {
        cached_home
    };
    let result = running.then(|| home_unc.clone().map(|p| (distro.clone(), p))).flatten();
    *guard = Some(WslCache { distro, running, checked_at: Instant::now(), home_unc });
    result
}

/// Returns `\\wsl.localhost\<distro>\<home>\.codex` only if the default WSL distro is already running.
pub fn codex_home_running() -> Option<PathBuf> {
    let (_, home) = running_default_home()?;
    let dir = home.join(".codex");
    dir.is_dir().then_some(dir)
}

/// Returns Windows-side `%USERPROFILE%\.gemini\antigravity` if it exists.
pub fn agy_windows_root() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("USERPROFILE")?).join(r".gemini\antigravity");
    dir.is_dir().then_some(dir)
}

/// Returns `(distro_if_wsl, agy_root_path)` for the configured AGY source without waking WSL.
pub fn agy_root(source: Agy) -> Option<(Option<String>, PathBuf)> {
    match source {
        Agy::Off => None,
        Agy::Windows => Some((None, agy_windows_root()?)),
        Agy::Wsl => {
            let (distro, home) = running_default_home()?;
            let dir = home.join(".gemini").join("antigravity");
            dir.is_dir().then_some((Some(distro), dir))
        }
    }
}

/// Cheap `(len, modified)` stamp on `conversation_summaries.db-wal` (fallback `.db`).
pub fn agy_stamp(root: &Path) -> Option<(u64, SystemTime)> {
    let db = root.join("conversation_summaries.db");
    let wal = root.join("conversation_summaries.db-wal");
    let meta = File::open(&wal).or_else(|_| File::open(&db)).ok()?.metadata().ok()?;
    Some((meta.len(), meta.modified().ok()?))
}

const AGY_SQL: &CStr = c"
SELECT conversation_id, title, workspace_uris, status, parent_conversation_id, killed, last_modified_time
FROM conversation_summaries
WHERE status = 'CASCADE_RUN_STATUS_RUNNING'
   OR last_modified_time > datetime('now', '-2 days')
ORDER BY last_modified_time DESC
LIMIT 32";

/// Reads recent / running Antigravity conversation summaries without mutating the DB.
pub fn read_agy_rows(source: Agy) -> Option<Vec<AgyRow>> {
    let (distro, root) = agy_root(source)?;
    let mut rows = match distro {
        None => read_agy_windows(&root)?,
        Some(distro) => read_agy_wsl(&distro)?,
    };
    for r in &mut rows {
        if r.status == "CASCADE_RUN_STATUS_RUNNING" {
            r.waiting = agy_session_waits(&root, &r.id);
        }
    }
    Some(rows)
}

/// Refreshes only the `waiting` flag of currently running AGY sessions via direct read of `transcript.jsonl` tail.
pub fn agy_session_waits(root: &Path, id: &str) -> bool {
    if id.is_empty() || id.contains(['/', '\\']) {
        return false;
    }
    let path = root.join("brain").join(id).join(".system_generated").join("logs").join("transcript.jsonl");
    let Ok(mut f) = File::open(path) else { return false };
    let Ok(meta) = f.metadata() else { return false };
    let len = meta.len();
    const TAIL: u64 = 32 * 1024;
    if len > TAIL && f.seek(SeekFrom::Start(len - TAIL)).is_err() {
        return false;
    }
    let mut bytes = Vec::new();
    if f.take(TAIL).read_to_end(&mut bytes).is_err() {
        return false;
    }
    let text = String::from_utf8_lossy(&bytes);
    agy_transcript_waits(&text)
}

fn read_agy_windows(root: &Path) -> Option<Vec<AgyRow>> {
    let db = Db::open(&root.join("conversation_summaries.db"))?;
    let rows = db.rows(AGY_SQL, 0)?;
    rows.into_iter()
        .map(|v| {
            let [id, title, workspace_uris, status, parent_id, killed, last_modified] = <[String; 7]>::try_from(v).ok()?;
            Some(AgyRow {
                id,
                title,
                workspace_uris,
                status,
                parent_id,
                killed: killed == "1" || killed.eq_ignore_ascii_case("true"),
                last_modified,
                waiting: false,
            })
        })
        .collect()
}

const WSL_PY_QUERY: &str = r#"
import json, os, sqlite3, sys
p = os.path.expanduser('~/.gemini/antigravity/conversation_summaries.db')
if not os.path.exists(p):
    sys.exit(0)
con = sqlite3.connect(f'file:{p}?mode=ro', uri=True, timeout=1.0)
cur = con.cursor()
rows = cur.execute("""
SELECT conversation_id, title, workspace_uris, status, parent_conversation_id, killed, last_modified_time
FROM conversation_summaries
WHERE status = 'CASCADE_RUN_STATUS_RUNNING'
   OR last_modified_time > datetime('now', '-2 days')
ORDER BY last_modified_time DESC
LIMIT 32
""").fetchall()
out = []
for r in rows:
    out.append(["" if x is None else str(x) for x in r])
print(json.dumps(out, ensure_ascii=False))
"#;

fn read_agy_wsl(distro: &str) -> Option<Vec<AgyRow>> {
    let bytes = run_wsl(&["-d", distro, "--cd", "~", "--exec", "python3", "-c", WSL_PY_QUERY], Duration::from_secs(5))?;
    let text = String::from_utf8_lossy(&bytes);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Some(vec![]);
    }
    let raw: Vec<Vec<String>> = serde_json::from_str(trimmed).ok()?;
    let mut rows = Vec::with_capacity(raw.len());
    for v in raw {
        if let Ok([id, title, workspace_uris, status, parent_id, killed, last_modified]) = <[String; 7]>::try_from(v) {
            rows.push(AgyRow {
                id,
                title,
                workspace_uris,
                status,
                parent_id,
                killed: killed == "1" || killed.eq_ignore_ascii_case("true"),
                last_modified,
                waiting: false,
            });
        }
    }
    Some(rows)
}

fn is_distro_running(distro: &str) -> bool {
    run_wsl(&["--list", "--running", "--quiet"], Duration::from_secs(3))
        .is_some_and(|b| utf16(&b).lines().any(|l| l.trim().eq_ignore_ascii_case(distro)))
}

fn resolve_home_unc(distro: &str) -> Option<PathBuf> {
    let out = run_wsl(&["-d", distro, "--cd", "~", "--exec", "pwd"], Duration::from_secs(4))?;
    let linux_home = String::from_utf8_lossy(&out).trim().to_string();
    if !linux_home.starts_with('/') {
        return None;
    }
    let rel = linux_home.trim_start_matches('/').replace('/', "\\");
    let unc = if rel.is_empty() {
        format!(r"\\wsl.localhost\{distro}")
    } else {
        format!(r"\\wsl.localhost\{distro}\{rel}")
    };
    Some(PathBuf::from(unc))
}

fn run_wsl(args: &[&str], timeout: Duration) -> Option<Vec<u8>> {
    const MOST: u64 = 2 << 20;
    let mut c = Command::new(system("wsl.exe"));
    c.args(args).env_remove("WSL_UTF8").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut p = c.creation_flags(CREATE_NO_WINDOW.0).spawn().ok()?;
    let out = p.stdout.take()?;
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let mut b = vec![];
        let whole = out.take(MOST).read_to_end(&mut b).is_ok_and(|n| (n as u64) < MOST);
        let _ = tx.send(whole.then_some(b));
    });
    let b = rx.recv_timeout(timeout).ok().flatten();
    if b.is_none() {
        let _ = p.kill();
    }
    p.wait().ok()?.success().then_some(b?)
}
