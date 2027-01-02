//! Pure logic for AGY and Codex AI task tracking, recent completion history, and smart window matching.
use serde_json::Value;
use std::collections::HashMap;

/// Which AI tool owns a tracked task.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TaskSource {
    Agy,
    Codex,
}

impl TaskSource {
    pub fn name(self) -> &'static str {
        match self {
            TaskSource::Agy => "AGY",
            TaskSource::Codex => "Codex",
        }
    }
}

/// Where the task runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TaskEnv {
    Windows,
    Wsl,
}

impl TaskEnv {
    pub fn label(self) -> &'static str {
        match self {
            TaskEnv::Windows => "Win",
            TaskEnv::Wsl => "WSL",
        }
    }
}

/// Lifecycle phase of a tracked AI task.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskPhase {
    Working,
    Waiting,
    Done,
    Aborted,
}

impl TaskPhase {
    pub fn is_active(self) -> bool {
        matches!(self, TaskPhase::Working | TaskPhase::Waiting)
    }
    pub fn waits(self) -> bool {
        self == TaskPhase::Waiting
    }
}

/// One active or recently completed AGY / Codex task.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AiTask {
    pub key: String,
    pub source: TaskSource,
    pub env: TaskEnv,
    pub project: String,
    pub title: String,
    pub origin: String,
    pub phase: TaskPhase,
    pub started_at: i64,
    pub updated_at: i64,
}

impl AiTask {
    /// Compact label for the pill (no prompts or command bodies).
    pub fn pill_label(&self) -> String {
        let focus = if !self.project.is_empty() {
            self.project.as_str()
        } else if !self.title.is_empty() {
            self.title.as_str()
        } else {
            return self.source.name().to_string();
        };
        format!("{} · {focus}", self.source.name())
    }

    /// Primary display line in the expanded AI panel.
    pub fn panel_title(&self) -> String {
        match (self.project.is_empty(), self.title.is_empty()) {
            (false, false) if !self.title.eq_ignore_ascii_case(&self.project) => format!("{} · {}", self.project, self.title),
            (_, false) => self.title.clone(),
            (false, true) => self.project.clone(),
            (true, true) => self.source.name().to_string(),
        }
    }

    /// Elapsed seconds since start, clamped to zero.
    pub fn elapsed_secs(&self, now: i64) -> i64 {
        if self.started_at <= 0 {
            0
        } else {
            (now - self.started_at).max(0)
        }
    }
}

/// Bounded queue of recently finished or aborted tasks (default: 5 minutes, max 5 items).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecentDone {
    items: Vec<AiTask>,
}

impl RecentDone {
    pub const TTL_SECS: i64 = 300;
    pub const MAX_ITEMS: usize = 5;

    pub fn items(&self) -> &[AiTask] {
        &self.items
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn get(&self, key: &str) -> Option<&AiTask> {
        self.items.iter().find(|t| t.key == key)
    }

    pub fn push(&mut self, mut task: AiTask, now: i64) {
        if task.updated_at <= 0 {
            task.updated_at = now;
        }
        self.items.retain(|t| t.key != task.key);
        self.items.insert(0, task);
        self.prune(now);
    }

    pub fn prune(&mut self, now: i64) -> bool {
        let before = self.items.len();
        self.items.retain(|t| now - t.updated_at <= Self::TTL_SECS);
        if self.items.len() > Self::MAX_ITEMS {
            self.items.truncate(Self::MAX_ITEMS);
        }
        self.items.len() != before
    }

    pub fn dismiss(&mut self, key: &str) -> bool {
        let before = self.items.len();
        self.items.retain(|t| t.key != key);
        self.items.len() != before
    }

    pub fn clear(&mut self) -> bool {
        let had = !self.items.is_empty();
        self.items.clear();
        had
    }
}

/// Raw row read from Antigravity `conversation_summaries.db`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgyRow {
    pub id: String,
    pub title: String,
    pub workspace_uris: String,
    pub status: String,
    pub parent_id: String,
    pub killed: bool,
    pub last_modified: String,
    pub waiting: bool,
}

/// Parses raw Antigravity rows into top-level tasks, bubbling waiting/working child state to roots.
pub fn parse_agy_rows(rows: &[AgyRow], env: TaskEnv, now: i64) -> Vec<AiTask> {
    let by_id: HashMap<&str, &AgyRow> = rows.iter().map(|r| (r.id.as_str(), r)).collect();
    let mut out: Vec<AiTask> = Vec::new();
    let mut index_by_id: HashMap<String, usize> = HashMap::new();

    for r in rows.iter().filter(|r| r.parent_id.is_empty() && !r.id.is_empty()) {
        let phase = agy_phase(r);
        let updated = parse_iso_unix(&r.last_modified).unwrap_or(now);
        let project = extract_project(&r.workspace_uris);
        let title = clean_title(&r.title);
        let idx = out.len();
        index_by_id.insert(r.id.clone(), idx);
        out.push(AiTask {
            key: format!("agy:{}:{id}", env.label().to_ascii_lowercase(), id = r.id),
            source: TaskSource::Agy,
            env,
            project,
            title,
            origin: "Antigravity".to_string(),
            phase,
            started_at: updated,
            updated_at: updated,
        });
    }

    for r in rows.iter().filter(|r| !r.parent_id.is_empty()) {
        let child_phase = agy_phase(r);
        if !child_phase.is_active() {
            continue;
        }
        let mut cur = r;
        for _ in 0..rows.len() {
            if cur.parent_id.is_empty() {
                break;
            }
            match by_id.get(cur.parent_id.as_str()) {
                Some(parent) => cur = parent,
                None => break,
            }
        }
        if let Some(&idx) = index_by_id.get(&cur.id) {
            if child_phase == TaskPhase::Waiting && out[idx].phase.is_active() {
                out[idx].phase = TaskPhase::Waiting;
            }
        }
    }

    out
}

fn agy_phase(r: &AgyRow) -> TaskPhase {
    if r.killed {
        return TaskPhase::Aborted;
    }
    match r.status.as_str() {
        "CASCADE_RUN_STATUS_RUNNING" | "RUN_STATE_RUNNING" => {
            if r.waiting {
                TaskPhase::Waiting
            } else {
                TaskPhase::Working
            }
        }
        "CASCADE_RUN_STATUS_WAITING_FOR_USER" | "WAITING_FOR_USER" => TaskPhase::Waiting,
        "CASCADE_RUN_STATUS_CANCELLING" | "RUN_STATE_CANCELLING" | "CASCADE_RUN_STATUS_CANCELLED" => TaskPhase::Aborted,
        _ => TaskPhase::Done,
    }
}

/// Checks the tail of an Antigravity `transcript.jsonl` to detect whether the active turn is waiting for user input.
pub fn agy_transcript_waits(tail: &str) -> bool {
    let mut pending_question = false;
    for line in tail.lines() {
        let line = line.trim();
        if line.is_empty() || !line.starts_with('{') {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        let status = v.get("status").and_then(Value::as_str).unwrap_or("");
        if matches!(status, "WAITING_FOR_USER" | "WAITING_FOR_APPROVAL" | "PENDING_USER_ACTION") {
            pending_question = true;
            continue;
        }
        let kind = v.get("type").and_then(Value::as_str).unwrap_or("");
        match kind {
            "USER_INPUT" => {
                pending_question = false;
            }
            "PLANNER_RESPONSE" => {
                let asks = v
                    .get("tool_calls")
                    .and_then(Value::as_array)
                    .is_some_and(|calls| {
                        calls.iter().any(|c| {
                            matches!(
                                c.get("name").and_then(Value::as_str),
                                Some("ask_question" | "request_user_input" | "notify_user")
                            )
                        })
                    });
                pending_question = asks;
            }
            "GENERIC" | "TOOL_RESULT" => {
                // Any subsequent non-waiting tool result clears a previous ask_question.
                if status == "DONE" || status == "ERROR" {
                    pending_question = false;
                }
            }
            _ => {}
        }
    }
    pending_question
}

/// Metadata extracted from a Codex session's `session_meta` entry.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CodexMeta {
    pub id: String,
    pub project: String,
    pub origin: String,
}

pub fn parse_codex_meta(line: &[u8]) -> Option<CodexMeta> {
    let text = std::str::from_utf8(line).ok()?;
    if !text.contains("session_meta") {
        return None;
    }
    let v: Value = serde_json::from_str(text).ok()?;
    if v.get("type").and_then(Value::as_str) != Some("session_meta") {
        return None;
    }
    let payload = v.get("payload")?;
    let id = payload
        .get("id")
        .or_else(|| payload.get("session_id"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let cwd = payload.get("cwd").and_then(Value::as_str).unwrap_or("");
    let project = extract_project(cwd);
    let origin = payload
        .get("originator")
        .or_else(|| payload.get("source"))
        .and_then(Value::as_str)
        .map(clean_title)
        .unwrap_or_default();
    Some(CodexMeta { id, project, origin })
}

/// Lifecycle event extracted from a Codex `event_msg` line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodexEvent {
    Started,
    Waiting,
    Completed,
    Aborted,
}

pub fn parse_codex_event(line: &[u8]) -> Option<CodexEvent> {
    let text = std::str::from_utf8(line).ok()?;
    if !text.contains("event_msg") {
        return None;
    }
    let v: Value = serde_json::from_str(text).ok()?;
    if v.get("type").and_then(Value::as_str) != Some("event_msg") {
        return None;
    }
    match v.get("payload")?.get("type")?.as_str()? {
        "task_started" => Some(CodexEvent::Started),
        "task_complete" => Some(CodexEvent::Completed),
        "turn_aborted" => Some(CodexEvent::Aborted),
        "request_user_input" | "exec_approval_request" | "apply_patch_approval_request" | "elicitation_request" => {
            Some(CodexEvent::Waiting)
        }
        _ => None,
    }
}

/// Extracts a concise folder/project name from a file path, file URI, or JSON array of workspace URIs.
pub fn extract_project(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let first = if trimmed.starts_with('[') {
        serde_json::from_str::<Vec<String>>(trimmed)
            .ok()
            .and_then(|mut v| if v.is_empty() { None } else { Some(v.remove(0)) })
            .unwrap_or_default()
    } else {
        trimmed.to_string()
    };
    let path = first
        .strip_prefix("file:///")
        .or_else(|| first.strip_prefix("file://"))
        .unwrap_or(&first);
    let cleaned = path.trim_end_matches(['/', '\\']);
    let last = cleaned.rsplit(['/', '\\']).next().unwrap_or("");
    percent_decode_simple(last).trim().to_string()
}

fn percent_decode_simple(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn clean_title(s: &str) -> String {
    let line = s.lines().next().unwrap_or("").trim();
    let mut out = String::new();
    for (i, ch) in line.chars().enumerate() {
        if i >= 64 {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

/// Parses UTC ISO-8601 / SQLite datetime strings (`YYYY-MM-DD[T ]HH:MM:SS...`) into Unix seconds.
pub fn parse_iso_unix(s: &str) -> Option<i64> {
    let s = s.trim();
    if s.len() < 19 {
        return None;
    }
    let b = s.as_bytes();
    if b[4] != b'-' || b[7] != b'-' || (b[10] != b'T' && b[10] != b' ') || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let y: i64 = s[0..4].parse().ok()?;
    let m: i64 = s[5..7].parse().ok()?;
    let d: i64 = s[8..10].parse().ok()?;
    let hh: i64 = s[11..13].parse().ok()?;
    let mm: i64 = s[14..16].parse().ok()?;
    let ss: i64 = s[17..19].parse().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || hh > 23 || mm > 59 || ss > 60 {
        return None;
    }
    let days = days_from_civil(y, m, d);
    Some(days * 86400 + hh * 3600 + mm * 60 + ss.min(59))
}

/// Howard Hinnant's civil-to-days algorithm relative to 1970-01-01.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = y - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// Lightweight view of an open top-level window used for smart task-to-window matching.
#[derive(Clone, Copy, Debug)]
pub struct WindowCandidate<'a> {
    pub hwnd: isize,
    pub exe_name: &'a str,
    pub title: &'a str,
}

/// Scores open windows to pick the best target for clicking an AGY or Codex task.
pub fn match_window(task: &AiTask, windows: &[WindowCandidate<'_>]) -> Option<isize> {
    let title_needle = task.title.trim().to_lowercase();
    let proj_needle = task.project.trim().to_lowercase();
    let has_title = title_needle.chars().count() >= 2;
    let has_proj = proj_needle.chars().count() >= 2;

    let mut best: Option<(i32, isize)> = None;
    for w in windows {
        let exe = w.exe_name.to_ascii_lowercase();
        let win_title = w.title.to_lowercase();

        let title_hit = has_title && win_title.contains(&title_needle);
        let proj_hit = has_proj && win_title.contains(&proj_needle);

        let score = match task.source {
            TaskSource::Agy => {
                let is_agy = exe.contains("antigravity");
                let is_ide_or_term = is_ide(&exe) || is_terminal(&exe);
                if is_agy && title_hit {
                    120
                } else if is_agy && proj_hit {
                    100
                } else if is_ide_or_term && title_hit {
                    80
                } else if is_ide_or_term && proj_hit {
                    65
                } else if title_hit {
                    45
                } else if proj_hit {
                    30
                } else if is_agy {
                    20
                } else {
                    0
                }
            }
            TaskSource::Codex => {
                let is_codex = exe == "codex.exe";
                let is_term = is_terminal(&exe);
                let is_ide_win = is_ide(&exe) || exe.contains("antigravity");
                let origin_is_app = task.origin.to_ascii_lowercase().contains("desktop") || task.origin.to_ascii_lowercase().contains("app");
                if is_codex && (title_hit || proj_hit) {
                    115
                } else if is_term && (title_hit || proj_hit) {
                    if task.env == TaskEnv::Wsl { 110 } else { 95 }
                } else if is_ide_win && (title_hit || proj_hit) {
                    85
                } else if title_hit {
                    45
                } else if proj_hit {
                    35
                } else if is_codex && (task.env == TaskEnv::Windows || origin_is_app) {
                    25
                } else if is_term && task.env == TaskEnv::Wsl {
                    22
                } else if is_codex {
                    18
                } else if is_term {
                    15
                } else {
                    0
                }
            }
        };

        if score > 0 && best.is_none_or(|(s, _)| score > s) {
            best = Some((score, w.hwnd));
        }
    }
    best.map(|(_, hwnd)| hwnd)
}

fn is_terminal(exe: &str) -> bool {
    matches!(
        exe,
        "windowsterminal.exe" | "wt.exe" | "pwsh.exe" | "powershell.exe" | "cmd.exe" | "wsl.exe" | "wezterm-gui.exe" | "alacritty.exe" | "mintty.exe" | "conemu64.exe"
    )
}

fn is_ide(exe: &str) -> bool {
    matches!(exe, "code.exe" | "cursor.exe" | "windsurf.exe" | "zed.exe" | "idea64.exe" | "phpstorm64.exe" | "goland64.exe")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_project_from_uris_and_paths() {
        assert_eq!(extract_project(r#"["file:///mnt/d/project/smooth","file:///tmp/other"]"#), "smooth");
        assert_eq!(extract_project(r"D:\project\Tools3000\"), "Tools3000");
        assert_eq!(extract_project("/mnt/d/my%20repo/"), "my repo");
        assert_eq!(extract_project(""), "");
    }

    #[test]
    fn parses_agy_rows_and_bubbles_child_waiting() {
        let rows = vec![
            AgyRow {
                id: "root".into(),
                title: "Smooth 新功能规划访谈".into(),
                workspace_uris: r#"["file:///mnt/d/project/smooth"]"#.into(),
                status: "CASCADE_RUN_STATUS_RUNNING".into(),
                parent_id: "".into(),
                killed: false,
                last_modified: "2027-01-02 03:40:01.540+00:00".into(),
                waiting: false,
            },
            AgyRow {
                id: "child".into(),
                title: "helper".into(),
                workspace_uris: "".into(),
                status: "CASCADE_RUN_STATUS_RUNNING".into(),
                parent_id: "root".into(),
                killed: false,
                last_modified: "2027-01-02 03:40:02.000+00:00".into(),
                waiting: true,
            },
        ];
        let tasks = parse_agy_rows(&rows, TaskEnv::Wsl, 1000);
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].phase, TaskPhase::Waiting);
        assert_eq!(tasks[0].project, "smooth");
        assert_eq!(tasks[0].title, "Smooth 新功能规划访谈");
        assert_eq!(tasks[0].pill_label(), "AGY · smooth");
    }

    #[test]
    fn detects_ask_question_waiting_in_transcript_tail() {
        let asking = concat!(
            r#"{"step_index":1,"type":"USER_INPUT","status":"DONE"}"#, "\n",
            r#"{"step_index":2,"type":"PLANNER_RESPONSE","status":"DONE","tool_calls":[{"name":"ask_question"}]}"#, "\n",
        );
        assert!(agy_transcript_waits(asking));

        let answered = format!(
            "{}{}\n",
            asking,
            r#"{"step_index":3,"type":"USER_INPUT","status":"DONE"}"#
        );
        assert!(!agy_transcript_waits(&answered));

        let next_tool = format!(
            "{}{}\n",
            asking,
            r#"{"step_index":3,"type":"GENERIC","status":"DONE"}"#
        );
        assert!(!agy_transcript_waits(&next_tool));
    }

    #[test]
    fn parses_codex_meta_and_lifecycle_events() {
        let meta = parse_codex_meta(
            br#"{"type":"session_meta","payload":{"id":"abc-1","cwd":"/mnt/d/project/smooth","originator":"codex_cli_rs"}}"#,
        )
        .unwrap();
        assert_eq!(meta.id, "abc-1");
        assert_eq!(meta.project, "smooth");
        assert_eq!(meta.origin, "codex_cli_rs");

        assert_eq!(parse_codex_event(br#"{"type":"event_msg","payload":{"type":"task_started"}}"#), Some(CodexEvent::Started));
        assert_eq!(parse_codex_event(br#"{"type":"event_msg","payload":{"type":"exec_approval_request"}}"#), Some(CodexEvent::Waiting));
        assert_eq!(parse_codex_event(br#"{"type":"event_msg","payload":{"type":"task_complete"}}"#), Some(CodexEvent::Completed));
        assert_eq!(parse_codex_event(br#"{"type":"event_msg","payload":{"type":"turn_aborted"}}"#), Some(CodexEvent::Aborted));
    }

    #[test]
    fn recent_done_enforces_ttl_and_capacity() {
        let mut recent = RecentDone::default();
        for i in 1..=7 {
            recent.push(
                AiTask {
                    key: format!("k{i}"),
                    source: TaskSource::Codex,
                    env: TaskEnv::Wsl,
                    project: format!("p{i}"),
                    title: String::new(),
                    origin: String::new(),
                    phase: TaskPhase::Done,
                    started_at: 100,
                    updated_at: 1000 + i * 10,
                },
                1000 + i * 10,
            );
        }
        assert_eq!(recent.len(), 5);
        assert_eq!(recent.items()[0].key, "k7");
        assert!(recent.dismiss("k7"));
        assert_eq!(recent.len(), 4);
        assert!(recent.prune(1400));
        assert!(recent.is_empty());
    }

    #[test]
    fn matches_best_window_by_title_project_and_fallback() {
        let task = AiTask {
            key: "agy:wsl:1".into(),
            source: TaskSource::Agy,
            env: TaskEnv::Wsl,
            project: "smooth".into(),
            title: "Smooth 新功能规划访谈".into(),
            origin: "Antigravity".into(),
            phase: TaskPhase::Working,
            started_at: 0,
            updated_at: 0,
        };
        let wins = [
            WindowCandidate { hwnd: 1, exe_name: "Antigravity.exe", title: "Antigravity - Tools3000" },
            WindowCandidate { hwnd: 2, exe_name: "Antigravity.exe", title: "Antigravity - smooth" },
            WindowCandidate { hwnd: 3, exe_name: "WindowsTerminal.exe", title: "smooth" },
        ];
        assert_eq!(match_window(&task, &wins), Some(2));

        let codex_wsl = AiTask {
            key: "codex:wsl:1".into(),
            source: TaskSource::Codex,
            env: TaskEnv::Wsl,
            project: "smooth".into(),
            title: String::new(),
            origin: "codex_cli_rs".into(),
            phase: TaskPhase::Working,
            started_at: 0,
            updated_at: 0,
        };
        assert_eq!(match_window(&codex_wsl, &wins), Some(3));
    }

    #[test]
    fn parses_iso_unix_timestamp() {
        assert_eq!(parse_iso_unix("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_iso_unix("2027-01-02 03:40:01.54097508+00:00"), Some(1_798_861_201));
    }
}
