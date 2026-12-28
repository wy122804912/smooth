//! Recent projects and connections that Windows does not return as filesystem items.
use crate::{sqlite::Db, util::reg_text, zed_recent};
use serde_json::Value;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use windows::Win32::System::Registry::HKEY_CURRENT_USER;
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

#[derive(Clone, Debug)]
pub enum Kind {
    Native(Box<crate::jump::Entry>),
    File,
    Folder,
    Desktop,
    Code { uri: String, workspace: bool },
    Zed { roots: Vec<PathBuf>, wsl: Option<String> },
}

#[derive(Clone, Debug)]
pub struct Document {
    pub opener: String,
    pub path: String,
    pub kind: Kind,
}

impl Document {
    pub fn group(&self) -> Option<&str> {
        match &self.kind {
            Kind::Native(entry) => Some(&entry.group),
            _ => None,
        }
    }

    pub fn is_folder(&self) -> bool {
        match &self.kind {
            Kind::Native(entry) => entry.folder,
            Kind::File | Kind::Desktop => false,
            _ => true,
        }
    }

    pub fn is_task(&self) -> bool {
        matches!(&self.kind, Kind::Native(entry) if entry.task)
    }

    pub fn sample(group: &str, label: &str, task: bool) -> Self {
        crate::jump::sample(group, label, task)
    }

    pub fn label(&self) -> String {
        if let Kind::Native(entry) = &self.kind {
            return entry.label.clone();
        }
        let leaf = |p: &Path| p.file_name().unwrap_or(p.as_os_str()).to_string_lossy().into_owned();
        let name = leaf(Path::new(&self.path));
        match &self.kind {
            Kind::Zed { roots, wsl } => {
                let mut title = roots.iter().map(|p| leaf(p)).collect::<Vec<_>>().join(", ");
                if let Some(distro) = wsl {
                    title = format!("[WSL: {distro}] {title}");
                }
                title
            }
            Kind::Code { uri, .. } if uri.starts_with("vscode-remote://") => {
                let authority = self.path.trim_start_matches("vscode-remote://").split('/').next().unwrap_or_default();
                let remote = authority.replace("wsl+", "WSL: ").replace("ssh-remote+", "SSH: ");
                format!("{name} [{remote}]")
            }
            _ => name,
        }
    }

    pub fn tip(&self) -> String {
        match &self.kind {
            Kind::Zed { roots, wsl } => {
                let paths = roots.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>().join(", ");
                if let Some(distro) = wsl {
                    format!("WSL: {distro} · {paths}")
                } else {
                    paths
                }
            }
            _ => self.path.clone(),
        }
    }

    // Supply individual arguments, never a command line taken from a history database.
    fn command(&self) -> Option<Command> {
        let program = Path::new(&self.opener);
        if !program.is_absolute() || !program.is_file() {
            return None;
        }
        let mut cmd = Command::new(program);
        match &self.kind {
            Kind::Desktop if valid_server(&self.path) => {
                cmd.arg(format!("/v:{}", self.path));
            }
            Kind::Code { uri, workspace } => {
                cmd.arg(if *workspace { "--file-uri" } else { "--folder-uri" }).arg(uri);
            }
            Kind::Zed { roots, wsl } => {
                if let Some(distro) = wsl {
                    cmd.arg("--wsl").arg(distro);
                }
                cmd.args(roots);
            }
            _ => return None,
        }
        cmd.creation_flags(CREATE_NO_WINDOW.0);
        Some(cmd)
    }

    pub(super) fn launch(&self) -> bool {
        match &self.kind {
            Kind::Native(entry) => entry.invoke(),
            _ => self.command().is_some_and(|mut cmd| cmd.spawn().is_ok()),
        }
    }
}

pub(super) fn for_app(ids: &[String], exe: &str) -> Option<Vec<Document>> {
    let is = |id: &str| ids.iter().any(|i| i.eq_ignore_ascii_case(id));
    let program = Path::new(exe);
    let name = program.file_name().unwrap_or_default();
    if name.eq_ignore_ascii_case("mstsc.exe") || is("Microsoft.Windows.RemoteDesktop") {
        let mstsc = PathBuf::from(std::env::var_os("SystemRoot")?).join(r"System32\mstsc.exe");
        return Some(desktops(&mstsc));
    }
    if name.eq_ignore_ascii_case("Code.exe") {
        return code_history(program).map(|json| code_projects(&json, exe));
    }
    if name.eq_ignore_ascii_case("Zed.exe") {
        let cli = program.parent()?.join(r"bin\Zed.exe");
        let launcher = if cli.is_file() { cli.as_path() } else { program };
        let projects = zed_recent::projects();
        if projects.is_empty() {
            return None;
        }
        return Some(
            projects
                .into_iter()
                .map(|p| Document { opener: launcher.to_string_lossy().into_owned(), path: p.paths[0].to_string_lossy().into_owned(), kind: Kind::Zed { roots: p.paths, wsl: p.wsl } })
                .collect(),
        );
    }
    None
}

fn valid_server(s: &str) -> bool {
    !s.is_empty() && s.len() <= 512 && !s.starts_with('-') && s.chars().all(|c| c.is_alphanumeric() || "._-:[]%".contains(c))
}

fn desktops(mstsc: &Path) -> Vec<Document> {
    let mut docs: Vec<Document> = vec![];
    for n in 0..10 {
        let Some(path) = reg_text(HKEY_CURRENT_USER, r"Software\Microsoft\Terminal Server Client\Default", &format!("MRU{n}")) else { continue };
        if valid_server(&path) && !docs.iter().any(|d| d.path.eq_ignore_ascii_case(&path)) {
            docs.push(Document { opener: mstsc.to_string_lossy().into_owned(), path, kind: Kind::Desktop });
        }
        if docs.len() == 8 {
            break;
        }
    }
    docs
}

fn code_history(program: &Path) -> Option<String> {
    let portable = program.parent()?.join("data");
    let (shared, user) = if portable.is_dir() {
        (portable.join("shared-data"), portable.join("user-data"))
    } else {
        (PathBuf::from(std::env::var_os("USERPROFILE")?).join(".vscode-shared"), PathBuf::from(std::env::var_os("APPDATA")?).join("Code"))
    };
    [shared.join(r"sharedStorage\state.vscdb"), user.join(r"User\globalStorage\state.vscdb")]
        .into_iter()
        .find_map(|db| Db::open(&db)?.rows(c"SELECT value FROM ItemTable WHERE key='history.recentlyOpenedPathsList' LIMIT 1", 0)?.pop()?.pop())
}

// Decode only for display and local existence checks. VS Code needs the original URI.
fn decode(uri: &str) -> Option<String> {
    let mut bytes = uri.bytes();
    let mut out = vec![];
    while let Some(b) = bytes.next() {
        out.push(if b == b'%' {
            let hi = (bytes.next()? as char).to_digit(16)?;
            let lo = (bytes.next()? as char).to_digit(16)?;
            (hi * 16 + lo) as u8
        } else {
            b
        });
    }
    let text = String::from_utf8(out).ok()?;
    (!text.chars().any(char::is_control)).then_some(text)
}

fn code_projects(json: &str, exe: &str) -> Vec<Document> {
    let Ok(history) = serde_json::from_str::<Value>(json) else { return vec![] };
    let mut out: Vec<Document> = vec![];
    for entry in history["entries"].as_array().into_iter().flatten() {
        let (uri, workspace) = if let Some(folder) = entry["folderUri"].as_str() {
            (folder, false)
        } else if let Some(config) = entry["workspace"]["configPath"].as_str() {
            (config, true)
        } else {
            continue;
        };
        let Some(decoded) = decode(uri) else { continue };
        let path = if let Some(local) = decoded.strip_prefix("file:///") {
            let path = local.replace('/', r"\");
            let p = Path::new(&path);
            if !p.is_absolute() || !(if workspace { p.is_file() } else { p.is_dir() }) {
                continue;
            }
            path
        } else if uri.starts_with("vscode-remote://") {
            decoded
        } else {
            continue;
        };
        if out.iter().any(|d| d.path == path) {
            continue;
        }
        out.push(Document { opener: exe.into(), path, kind: Kind::Code { uri: uri.into(), workspace } });
        if out.len() == 8 {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(doc: &Document) -> Vec<String> {
        doc.command().unwrap().get_args().map(|s| s.to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn code_keeps_project_order_uri_and_workspace_kind() {
        let exe = std::env::current_exe().unwrap();
        let json = r#"{"entries":[
            {"fileUri":"file:///c%3A/temp/note.txt"},
            {"folderUri":"vscode-remote://wsl%2BUbuntu/home/%E9%A1%B9%E7%9B%AE%20A"},
            {"folderUri":"vscode-remote://wsl%2BUbuntu/home/%E9%A1%B9%E7%9B%AE%20A"},
            {"folderUri":"vscode-remote://wsl+Ubuntu/home/%00"},
            {"workspace":{"configPath":"vscode-remote://ssh-remote+host/dev/test.code-workspace"}},
            {"folderUri":"https://example.invalid/test"}
        ]}"#;
        let docs = code_projects(json, exe.to_str().unwrap());
        assert_eq!(docs.len(), 2);
        assert_eq!(docs[0].label(), "项目 A [WSL: Ubuntu]");
        assert_eq!(args(&docs[0]), ["--folder-uri", "vscode-remote://wsl%2BUbuntu/home/%E9%A1%B9%E7%9B%AE%20A"]);
        assert_eq!(args(&docs[1]), ["--file-uri", "vscode-remote://ssh-remote+host/dev/test.code-workspace"]);
        assert!(code_projects("invalid", "").is_empty());
    }

    #[test]
    fn local_folder_is_checked_after_decoding() {
        let dir = std::env::current_dir().unwrap();
        let uri = format!("file:///{}", dir.to_string_lossy().replace('\\', "/").replace(':', "%3A").replace(' ', "%20"));
        let json = serde_json::json!({"entries":[{"folderUri":uri}]}).to_string();
        let docs = code_projects(&json, "");
        assert_eq!(Path::new(&docs[0].path), dir);
    }

    #[test]
    fn zed_preserves_multiple_roots_and_spaces() {
        let opener = std::env::current_exe().unwrap().to_string_lossy().into_owned();
        let doc = Document { opener, path: "/a b".into(), kind: Kind::Zed { roots: vec!["/a b".into(), "/c".into()], wsl: Some("Ubuntu".into()) } };
        assert_eq!(args(&doc), ["--wsl", "Ubuntu", "/a b", "/c"]);
        assert_eq!(doc.label(), "[WSL: Ubuntu] a b, c");
    }

    #[test]
    fn desktop_only_passes_a_single_server() {
        let opener = std::env::current_exe().unwrap().to_string_lossy().into_owned();
        let mut doc = Document { opener, path: "[2001:db8::1]:3389".into(), kind: Kind::Desktop };
        assert_eq!(args(&doc), ["/v:[2001:db8::1]:3389"]);
        for invalid in ["", "host /admin", "host\" /v:bad", "host\n", "/edit"] {
            doc.path = invalid.into();
            assert!(doc.command().is_none());
        }
    }
}
