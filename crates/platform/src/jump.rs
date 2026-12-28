//! Read the taskbar's groups on a short-lived STA. The UI gets labels and opaque
//! handles only. The original Shell object stays in its apartment until a click
//! or until the last copy of the menu is dropped.
use crate::apps::{self, Document, Kind};
use crate::jump_com::{self, Category, Group};
use crate::util::{reg_u32, take, text};
use smooth_core::i18n::tr;
use std::collections::HashSet;
use std::path::Path;
use std::sync::mpsc::{channel, Sender};
use std::time::Duration;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Storage::EnhancedStorage::*;
use windows::Win32::System::Com::StructuredStorage::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::HKEY_CURRENT_USER;
use windows::Win32::System::SystemServices::SFGAO_FOLDER;
use windows::Win32::UI::Shell::{PropertiesSystem::IPropertyStore, *};
use windows::Win32::UI::WindowsAndMessaging::*;

type Request = (usize, Sender<bool>);

#[derive(Clone, Debug)]
pub struct Entry {
    pub(super) group: String,
    pub(super) label: String,
    pub(super) task: bool,
    pub(super) folder: bool,
    action: Option<(Sender<Request>, usize)>,
}

impl Entry {
    pub(super) fn invoke(&self) -> bool {
        let Some((tx, index)) = &self.action else { return false };
        let (done, result) = channel();
        tx.send((*index, done)).is_ok() && result.recv_timeout(Duration::from_secs(10)).unwrap_or(false)
    }
}

pub(super) fn sample(group: &str, label: &str, task: bool) -> Document {
    let entry = Entry { group: group.into(), label: label.into(), task, folder: !task, action: None };
    Document { opener: String::new(), path: label.into(), kind: Kind::Native(Box::new(entry)) }
}

fn property(store: &IPropertyStore, key: &PROPERTYKEY) -> String {
    unsafe {
        let Ok(mut value) = store.GetValue(key) else { return String::new() };
        let s = PropVariantToStringAlloc(&value).map(take).unwrap_or_default();
        let _ = PropVariantClear(&mut value);
        s
    }
}

fn separator(store: &IPropertyStore) -> bool {
    unsafe {
        let Ok(mut value) = store.GetValue(&PKEY_AppUserModel_IsDestListSeparator) else { return false };
        let separator = PropVariantToBooleanWithDefault(&value, false).as_bool();
        let _ = PropVariantClear(&mut value);
        separator
    }
}

fn display(s: String) -> String {
    let mut buf = [0; 1024];
    if s.starts_with('@') && unsafe { SHLoadIndirectString(&HSTRING::from(&s), &mut buf, None) }.is_ok() {
        text(&buf)
    } else {
        s
    }
}

enum Action {
    File(Document),
    Link(IShellLinkW),
    Item(IShellItem),
}

impl Action {
    fn run(&self) -> Result<()> {
        unsafe {
            let menu: IContextMenu = match self {
                Self::File(doc) => return if apps::open_document(doc) { Ok(()) } else { Err(E_FAIL.into()) },
                Self::Item(item) => item.BindToHandler(None, &BHID_SFUIObject)?,
                Self::Link(link) => link.cast()?,
            };
            // Use the shell's default verb. Do not rebuild executable command lines
            // from arguments stored by another application.
            let popup = CreatePopupMenu()?;
            let query = menu.QueryContextMenu(popup, 0, 1, 0x7fff, CMF_DEFAULTONLY);
            let cmd = GetMenuDefaultItem(popup, 0, GET_MENU_DEFAULT_ITEM_FLAGS(0));
            let _ = DestroyMenu(popup);
            query.ok()?;
            if !(1..=0x7fff).contains(&cmd) {
                return Err(E_FAIL.into());
            }
            let info = CMINVOKECOMMANDINFO {
                cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32,
                fMask: SEE_MASK_FLAG_LOG_USAGE,
                lpVerb: PCSTR((cmd - 1) as usize as *const u8),
                nShow: SW_SHOWNORMAL.0,
                ..Default::default()
            };
            menu.InvokeCommand(&info)
        }
    }
}

struct Row {
    label: String,
    tip: String,
    folder: bool,
    key: (String, String),
    action: Action,
}

fn link_row(link: IShellLinkW) -> Option<Row> {
    let store: IPropertyStore = link.cast().ok()?;
    if separator(&store) {
        return None;
    }
    let mut buf = vec![0u16; 32768];
    let target = unsafe { link.GetPath(&mut buf, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32) }.map(|_| text(&buf)).unwrap_or_default();
    let description = unsafe { link.GetDescription(&mut buf) }.map(|_| text(&buf)).unwrap_or_default();
    let mut label = display(property(&store, &PKEY_Title));
    if label.trim().is_empty() {
        label = description.clone();
    }
    if label.trim().is_empty() {
        label = Path::new(&target).file_name()?.to_str()?.into();
    }
    let args = property(&store, &PKEY_Link_Arguments);
    let key = if target.is_empty() { (label.clone(), args) } else { (target.to_lowercase(), args) };
    let tip = if description.trim().is_empty() { label.clone() } else { description };
    Some(Row { label, tip, folder: target.is_empty() || Path::new(&target).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("exe")), key, action: Action::Link(link) })
}

fn item_row(item: IShellItem, id: &str, exe: &str) -> Option<Row> {
    let name = |kind| unsafe { item.GetDisplayName(kind) }.ok().map(take);
    let label = name(SIGDN_NORMALDISPLAY)?;
    let path = name(SIGDN_FILESYSPATH);
    let tip = path.clone().unwrap_or_else(|| label.clone());
    let folder = unsafe { item.GetAttributes(SFGAO_FOLDER) }.is_ok_and(|a| a.contains(SFGAO_FOLDER));
    let key = (path.clone().or_else(|| name(SIGDN_DESKTOPABSOLUTEPARSING)).unwrap_or_else(|| label.clone()).to_lowercase(), String::new());
    let explorer = id.eq_ignore_ascii_case(smooth_core::tasks::EXPLORER);
    let opener = if id.contains('!') || explorer { id } else { exe };
    let action = match path {
        Some(path) if !opener.is_empty() && (!explorer || folder) => Action::File(Document { opener: opener.into(), path, kind: if folder { Kind::Folder } else { Kind::File } }),
        _ => Action::Item(item),
    };
    Some(Row { label, tip, folder, key, action })
}

fn title(kind: &Category) -> &str {
    match kind {
        Category::Pinned => tr("Pinned"),
        Category::Recent => tr("Recent"),
        Category::Frequent => tr("Frequent"),
        Category::Tasks => tr("Tasks"),
        Category::Custom(name) if name.trim().is_empty() => tr("Recent"),
        Category::Custom(name) => name,
    }
}

fn collect(groups: Vec<Group>, id: &str, exe: &str, send: &Sender<Request>, limit: usize) -> (Vec<Document>, Vec<Action>) {
    let mut docs = vec![];
    let mut actions = vec![];
    let mut seen = HashSet::new();
    let mut remaining = limit;
    for group in groups {
        let task = matches!(group.kind, Category::Tasks);
        let group_name = title(&group.kind);
        let automatic = matches!(group.kind, Category::Recent | Category::Frequent);
        for obj in group.items {
            // Keep the pinned and application-defined groups intact. Only fill
            // the remaining destination slots with automatic history.
            if automatic && remaining == 0 {
                break;
            }
            let row = match obj.cast::<IShellLinkW>() {
                Ok(link) => link_row(link),
                Err(_) => obj.cast::<IShellItem>().ok().and_then(|item| item_row(item, id, exe)),
            };
            let Some(row) = row else { continue };
            if row.label.trim().is_empty() || !seen.insert((task, row.key)) {
                continue;
            }
            let entry = Entry { group: group_name.into(), label: row.label, task, folder: !task && row.folder, action: Some((send.clone(), actions.len())) };
            docs.push(Document { opener: String::new(), path: row.tip, kind: Kind::Native(Box::new(entry)) });
            actions.push(row.action);
            if !task {
                remaining = remaining.saturating_sub(1);
            }
        }
    }
    (docs, actions)
}

fn serve(ids: Vec<String>, exe: String, history: bool, ready: Sender<Vec<Document>>) {
    let (send, receive) = channel();
    let limit = reg_u32(HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced", "JumpListItems_Maximum").unwrap_or(12).clamp(1, 32) as usize;
    let mut seen = HashSet::new();
    let explicit = ids.iter().filter(|id| !Path::new(id).is_absolute()).cloned();
    let resolved = ids.iter().filter(|id| Path::new(id).is_absolute()).chain([&exe]).filter_map(|s| crate::jump_id::resolve(s));
    for id in explicit.chain(resolved) {
        if id.is_empty() || !seen.insert(id.to_lowercase()) {
            continue;
        }
        let Ok(groups) = jump_com::read(&id, history) else { continue };
        let (docs, actions) = collect(groups, &id, &exe, &send, limit);
        if docs.is_empty() {
            continue;
        }
        drop(send);
        if ready.send(docs).is_ok() {
            if let Ok((index, done)) = receive.recv() {
                let ok = actions.get(index).is_some_and(|action| action.run().is_ok());
                let _ = done.send(ok);
            }
        }
        return;
    }
}

pub(super) fn load(ids: &[String], exe: &str, history: bool) -> Option<Vec<Document>> {
    let (ready, result) = channel();
    let (ids, exe) = (ids.to_vec(), exe.to_owned());
    std::thread::Builder::new()
        .name("Jump List".into())
        .spawn(move || unsafe {
            if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() {
                serve(ids, exe, history, ready);
                CoUninitialize();
            }
        })
        .ok()?;
    result.recv_timeout(Duration::from_secs(3)).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(args: &str) -> IUnknown {
        unsafe {
            let target = std::env::current_exe().unwrap();
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            link.SetPath(&HSTRING::from(target.as_os_str())).unwrap();
            link.SetDescription(w!("Open project")).unwrap();
            link.SetArguments(&HSTRING::from(args)).unwrap();
            link.cast().unwrap()
        }
    }

    #[test]
    fn preserves_pins_distinct_arguments_and_tasks_without_exposing_arguments() {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap() };
        let groups = vec![
            Group { kind: Category::Pinned, items: vec![link("one")] },
            Group { kind: Category::Custom("Projects".into()), items: vec![link("one"), link("two")] },
            Group { kind: Category::Tasks, items: vec![link("one")] },
        ];
        let (tx, rx) = channel();
        let (docs, actions) = collect(groups, "App", "", &tx, 12);
        assert_eq!(docs.len(), 3);
        assert_eq!(actions.len(), docs.len());
        assert_eq!(docs[0].group(), Some(tr("Pinned")));
        assert_eq!(docs[1].group(), Some("Projects"));
        assert_eq!(docs[1].tip(), "Open project");
        assert!(docs[2].is_task());
        drop(tx);
        drop(docs);
        assert!(matches!(rx.try_recv(), Err(std::sync::mpsc::TryRecvError::Disconnected)));
        drop(actions);
        unsafe { CoUninitialize() };
    }

    #[test]
    fn long_history_does_not_hide_tasks() {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap() };
        let groups = vec![Group { kind: Category::Frequent, items: vec![link("one"), link("two")] }, Group { kind: Category::Tasks, items: vec![link("three")] }];
        let (tx, _rx) = channel();
        let (docs, actions) = collect(groups, "App", "", &tx, 1);
        assert_eq!(docs.len(), 2);
        assert_eq!(docs[0].group(), Some(tr("Frequent")));
        assert!(docs[1].is_task());
        drop(actions);
        unsafe { CoUninitialize() };
    }

    #[test]
    fn unavailable_identity_returns_control_to_fallback() {
        assert!(load(&[], "", true).is_none());
        assert!(!sample("Tasks", "Preview", true).launch());
    }
}
