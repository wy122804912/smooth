//! Zed workspaces. Looking up a WSL project must not start the distribution.
use crate::sqlite::Db;
use std::path::PathBuf;

#[derive(Debug, PartialEq)]
pub(super) struct Project {
    pub(super) paths: Vec<PathBuf>,
    /// The value for the Zed CLI's --wsl option, using the default user when omitted.
    pub(super) wsl: Option<String>,
}

pub(super) fn projects() -> Vec<Project> {
    let Some(root) = std::env::var_os("LOCALAPPDATA") else { return vec![] };
    let Some(db) = Db::open(&PathBuf::from(root).join(r"Zed\db\0-stable\db.sqlite")) else { return vec![] };
    let rows = db.rows(
        c"SELECT w.paths, w.paths_order, c.user, c.distro, w.remote_connection_id IS NOT NULL
          FROM workspaces w LEFT JOIN remote_connections c ON c.id = w.remote_connection_id
          WHERE w.paths <> '' AND (w.remote_connection_id IS NULL OR c.kind = 'wsl')
          ORDER BY w.timestamp DESC, w.workspace_id DESC LIMIT ?1",
        32,
    );
    let mut out = vec![];
    for row in rows.unwrap_or_default() {
        let [roots, order, user, distro, remote] = row.as_slice() else { continue };
        let Some(project) = project(roots, order, user, distro, remote == "1") else { continue };
        if !out.contains(&project) {
            out.push(project);
            if out.len() == 8 {
                break;
            }
        }
    }
    out
}

fn project(roots: &str, order: &str, user: &str, distro: &str, remote: bool) -> Option<Project> {
    let wsl = if remote {
        let valid = |s: &str| !s.starts_with('-') && s.chars().all(|c| c.is_alphanumeric() || "._-".contains(c));
        if distro.is_empty() || !valid(distro) || !valid(user) {
            return None;
        }
        Some(if user.is_empty() { distro.to_string() } else { format!("{user}@{distro}") })
    } else {
        None
    };
    // Zed stores roots sorted by path. Each paths_order entry is that root's original position.
    let mut positions = order.split(',');
    let mut paths = vec![];
    for root in roots.lines() {
        let path = PathBuf::from(root);
        let valid = if remote { root.starts_with('/') } else { path.is_absolute() && path.is_dir() };
        if !valid || root.chars().any(char::is_control) {
            return None;
        }
        let position = positions.next().and_then(|s| s.parse::<usize>().ok()).unwrap_or(paths.len());
        paths.push((position, path));
    }
    paths.sort_by_key(|(index, _)| *index);
    (!paths.is_empty()).then(|| Project { paths: paths.into_iter().map(|(_, p)| p).collect(), wsl })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wsl_keeps_all_roots_in_workspace_order() {
        let p = project("/a\n/b\n/c", "2,0,1", "", "Ubuntu-24.04", true).unwrap();
        assert_eq!(p.wsl.as_deref(), Some("Ubuntu-24.04"));
        assert_eq!(p.paths, ["/b", "/c", "/a"].map(PathBuf::from));
        assert_eq!(project("/a b", "0", "dev", "Debian", true).unwrap().wsl.as_deref(), Some("dev@Debian"));
    }

    #[test]
    fn ignores_empty_or_invalid_workspaces() {
        assert!(project("", "", "", "", false).is_none());
        assert!(project("relative", "0", "", "", false).is_none());
        assert!(project("--help", "0", "", "Ubuntu", true).is_none());
        assert!(project("/a", "0", "", "--help", true).is_none());
        assert!(project("/a", "0", "", "", true).is_none());
        let dir = std::env::current_dir().unwrap();
        let local = project(dir.to_str().unwrap(), "0", "", "", false).unwrap();
        assert_eq!(local.paths, [dir]);
        assert!(local.wsl.is_none());
    }
}
