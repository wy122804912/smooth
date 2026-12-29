//! Right-click menus.
use crate::search;
use crate::state::*;
use crate::ui::*;
use smooth_compose::painter::Shared;
use smooth_core::config::DateShows;
use smooth_core::i18n::tr;
use smooth_core::removal::{self, Remove};
use smooth_core::stash::StashKind;
use smooth_core::{rect, Rect};

struct Item {
    glyph: char,
    label: String,
    act: Act,
    bad: bool,
}
pub const MAX_WIDTH: f32 = 388.0;
const ROW: f32 = 34.0;
const GAP: f32 = 9.0;
const GROUP: char = '\x01';
const GROUP_HEIGHT: f32 = 26.0;
const PADDING: f32 = 7.0;
/// Marks a line that only says something.
const QUESTION: char = ' ';
/// Leaves the place of the icon empty.
const NONE: char = '\0';

/// Names what the uninstaller belongs to, which may be more than the app that was clicked.
pub fn question(st: &State, id: &str) -> String {
    let name = match st.app(id).map(|a| &a.remove) {
        Some(Remove::Entry(e)) => removal::title(&st.app_name(id), e),
        _ => st.app_name(id),
    };
    tr("Uninstall {}?").replace("{}", &name)
}
fn items(st: &State, monitor: isize, m: &Menu) -> Vec<Option<Item>> {
    let i = |glyph, label: &str, act| Some(Item { glyph, label: label.into(), act, bad: false });
    let bad = |glyph, label: &str, act| Some(Item { glyph, label: label.into(), act, bad: true });
    match m {
        Menu::App(id) => {
            let t = st.tasks.iter().find(|t| t.id == *id);
            let windows = st.windows_on(id, monitor).len();
            let open = windows > 0;
            let game = id.starts_with("steam:");
            let mut v = vec![];
            if open && !game {
                v.push(i(g::ADD, tr("New window"), Act::NewWindow(id.clone())));
            } else if !open {
                v.push(i(g::WINDOW, tr("Open"), Act::Launch(id.clone())));
            }
            if !game {
                v.push(i(g::SHIELD, tr("Run as administrator"), Act::Admin(id.clone())));
            }
            v.extend(search::place(st, id).map(|(glyph, label, act)| i(glyph, label, act)));
            if windows > 1 {
                // The way to them without a mouse to hover with.
                v.push(i(g::APPS, tr("All windows"), Act::Windows(id.clone())));
            }
            if !game {
                v.push(i(g::CLOCK, tr("Recent"), Act::Open(What::Menu(Menu::Recent(id.clone())))));
            }
            v.push(None);
            v.push(if t.is_some_and(|t| t.pinned) { i(g::UNPIN, tr("Unpin from the bar"), Act::Unpin(id.clone())) } else { i(g::PIN, tr("Pin to the bar"), Act::Pin(id.clone())) });
            v.push(if st.cfg.bar.icons.contains_key(id) { i(g::RESTART, tr("Original icon"), Act::ResetIcon(id.clone())) } else { i(g::PICTURE, tr("Change icon…"), Act::ChooseIcon(id.clone())) });
            v.push(i(g::HIDE, tr("Hide from the bar"), Act::HideApp(id.clone())));
            if open {
                v.push(None);
                // Explorer is also the desktop.
                if !id.eq_ignore_ascii_case(smooth_core::tasks::EXPLORER) {
                    v.push(bad(g::STOP, tr("End task"), Act::EndTask(id.clone())));
                }
                // Last, where Windows has it.
                v.push(i(g::CLOSE, if windows > 1 { tr("Close all windows") } else { tr("Close") }, Act::CloseApp(id.clone())));
            }
            v
        }
        Menu::Recent(id) => {
            let back = format!("{} · {}", tr("Back"), st.app_name(id));
            let mut rows = vec![i(g::BACK, &back, Act::Open(What::Menu(Menu::App(id.clone())))), None];
            match st.app_recent.as_deref() {
                None => rows.push(i(QUESTION, tr("Refreshing…"), Act::None)),
                Some([]) => rows.push(i(QUESTION, tr("Nothing here yet"), Act::None)),
                Some(docs) => {
                    let mut group = None;
                    for doc in docs {
                        if doc.group() != group {
                            group = doc.group();
                            if let Some(title) = group {
                                rows.push(i(GROUP, title, Act::None));
                            }
                        }
                        let icon = if doc.is_task() {
                            g::BOLT
                        } else if matches!(doc.kind, smooth_platform::apps::Kind::Desktop) {
                            g::SCREEN
                        } else if doc.is_folder() {
                            g::FOLDER
                        } else {
                            g::FILE
                        };
                        rows.push(i(icon, &doc.label(), Act::OpenDocument(doc.clone())));
                    }
                }
            }
            rows
        }
        Menu::StartApp(id) => {
            let [run, pins, gone] = search::with_app(st, id);
            let mut v = vec![i(g::WINDOW, tr("Open"), Act::Launch(id.clone()))];
            v.extend(run.into_iter().map(|(glyph, label, act)| i(glyph, label, act)));
            v.push(None);
            v.extend(pins.into_iter().map(|(glyph, label, act)| i(glyph, label, act)));
            if !gone.is_empty() {
                v.push(None);
                v.extend(gone.into_iter().map(|(glyph, label, act)| bad(glyph, label, act)));
            }
            v
        }
        Menu::Uninstall(id) => {
            // The question comes first, right under the pointer, so a second click hits nothing.
            let first = Item { glyph: QUESTION, label: question(st, id), act: Act::None, bad: false };
            vec![Some(first), None, bad(g::DELETE, tr("Uninstall"), Act::Uninstall(id.clone())), i(g::CLOSE, tr("Cancel"), Act::None)]
        }
        Menu::File(path) => {
            vec![i(g::WINDOW, tr("Open"), Act::Url(path.clone())), i(g::FOLDER, tr("Show in folder"), Act::Reveal(path.clone())), i(g::COPY, tr("Copy the path"), Act::Copy(path.clone()))]
        }
        Menu::Bar => {
            let mut v = vec![];
            if st.update.newer().is_some() {
                v = vec![i(g::DOWNLOAD, tr("Update Smooth"), Act::Open(What::Update)), None];
            }
            if !super::bar::opens_quick(st) {
                v.extend([i(g::WIFI[4], tr("Quick settings"), Act::Open(What::Quick(Quick::Main))), None]);
            }
            v.extend([
                i(g::SETTINGS, tr("Settings"), Act::Open(What::Settings(Page::General))),
                i(g::ISLANDS, tr("What is on the bar"), Act::Open(What::Settings(Page::Islands))),
                None,
                i(g::SPEED, tr("Task Manager"), Act::Url(smooth_platform::util::system("taskmgr.exe"))),
                i(g::RESTART, tr("Restart Explorer"), Act::RestartExplorer),
                None,
                i(g::CLOSE, tr("Quit"), Act::Quit),
            ]);
            v
        }
        Menu::Language => {
            let now = st.cfg.general.language.as_str();
            let line = |code: &str, label: &str| {
                let chosen = code.to_string();
                let act = Act::Set(std::rc::Rc::new(move |c: &mut smooth_core::config::Config| c.general.language = chosen.clone()));
                i(if now == code { g::CHECK } else { NONE }, label, act)
            };
            let mut v = vec![line(smooth_core::i18n::AUTO, tr("Auto"))];
            v.extend(smooth_core::i18n::locales().iter().map(|l| line(l.code, l.name())));
            v
        }
        Menu::Screens => {
            let now = st.only().map(|d| &d.key);
            let line = |key: Option<&String>, label: &str| i(if now == key { g::CHECK } else { NONE }, label, Act::Only(key.cloned()));
            [line(None, tr("All screens"))].into_iter().chain(st.choice().iter().map(|d| line(Some(&d.key), &d.name))).collect()
        }
        Menu::Date => {
            let line = |d: DateShows| {
                let act = Act::Set(std::rc::Rc::new(move |c: &mut smooth_core::config::Config| c.status.date = d));
                i(if st.cfg.status.date == d { g::CHECK } else { NONE }, &super::settings::date_name(st, d), act)
            };
            DateShows::ALL.iter().map(|d| line(*d)).collect()
        }
        Menu::Keyboard => {
            let now = &st.keyboard;
            let mut v: Vec<_> = now.layouts.iter().map(|l| i(if l.id == now.id { g::CHECK } else { NONE }, &l.name, Act::Keyboard(l.id))).collect();
            v.extend([None, i(g::SETTINGS, tr("Language settings"), Act::Url("ms-settings:regionlanguage".into()))]);
            v
        }
        Menu::Power => {
            let mut v = vec![i(g::LOCK, tr("Lock"), Act::Session(Session::Lock)), i(g::MOON, tr("Sleep"), Act::Session(Session::Sleep))];
            if st.can_hibernate {
                v.push(i(g::HIBERNATE, tr("Hibernate"), Act::Session(Session::Hibernate)));
            }
            v.extend([
                i(g::SIGN_OUT, tr("Sign out"), Act::Session(Session::SignOut)),
                None,
                i(g::RESTART, tr("Restart"), Act::Session(Session::Restart)),
                i(g::POWER, tr("Shut down"), Act::Session(Session::ShutDown)),
            ]);
            v
        }
        Menu::Tray(pid, key) => {
            let (glyph, label) = if st.cfg.bar.tray_pins.contains(key) { (g::UNPIN, tr("Unpin from the bar")) } else { (g::PIN, tr("Pin to the bar")) };
            let mut rows = vec![i(glyph, label, super::quick::toggle_pin(key.clone()))];
            if let Some(pid) = pid {
                rows.push(bad(g::STOP, tr("End task"), Act::EndProcess(*pid)));
            }
            rows
        }
        Menu::Stash(id) => {
            let Some(x) = st.stash.items.iter().find(|i| i.id == *id) else { return vec![] };
            let mut v = vec![
                i(g::PASTE, tr("Paste"), Act::Paste(*id)),
                i(g::COPY, tr("Copy"), Act::StashCopy(*id)),
                i(if x.pinned { g::UNPIN } else { g::PIN }, if x.pinned { tr("Unpin") } else { tr("Keep") }, Act::StashPin(*id)),
                None,
            ];
            match &x.kind {
                StashKind::Files(f) => {
                    if let Some(f) = f.first() {
                        v.push(i(g::WINDOW, tr("Open"), Act::Url(f.clone())));
                        v.push(i(g::FOLDER, tr("Show in folder"), Act::Reveal(f.clone())));
                    }
                }
                StashKind::Text(_) if x.link().is_some() => v.extend(x.link().map(|l| i(g::GLOBE, tr("Open link"), Act::Url(l.into())))),
                StashKind::Image(p) => {
                    v.extend([i(g::WINDOW, tr("Open"), Act::Url(p.clone())), i(g::EDIT, tr("Draw on it"), Act::Edit(p.clone())), i(g::FOLDER, tr("Show in folder"), Act::Reveal(p.clone()))])
                }
                _ => {}
            }
            if v.last().is_some_and(|l| l.is_some()) {
                v.push(None);
            }
            v.push(bad(g::DELETE, tr("Delete"), Act::StashDelete(*id)));
            v
        }
    }
}

fn height(rows: &[Option<Item>]) -> f32 {
    rows.iter()
        .map(|row| match row {
            None => GAP,
            Some(i) if i.glyph == GROUP => GROUP_HEIGHT,
            _ => ROW,
        })
        .sum()
}

fn menu_height(rows: &[Option<Item>], ctx: Ctx, m: &Menu) -> f32 {
    let full = height(rows) + 2.0 * PADDING;
    if matches!(m, Menu::Recent(_)) {
        full.min(620.0).min(ctx.h - 2.0 * crate::layout::MARGIN)
    } else {
        full
    }
}

pub fn size(st: &State, sh: &Shared, ctx: Ctx, m: &Menu) -> (f32, f32) {
    let v = items(st, ctx.monitor, m);
    let w = v.iter().flatten().map(|i| {
        let heading = matches!(i.glyph, QUESTION | GROUP);
        sh.measure(&i.label, 13.0, if heading { 600 } else { 400 }, None).0 - if heading { 28.0 } else { 0.0 }
    });
    let w = w.fold(120.0, f32::max).min(MAX_WIDTH - 68.0);
    (w.ceil() + 68.0, menu_height(&v, ctx, m))
}

pub fn draw(ui: &mut Ui, m: &Menu) {
    let mut area = ui.p.area().inset(PADDING, PADDING);
    let rows = items(ui.st, ui.ctx.monitor, m);
    if matches!(m, Menu::Recent(_)) && height(&rows) > area.h {
        // Leave Back and its separator in place while scrolling the destinations.
        let total = height(&rows[2..]);
        let header = area.cut_top(ROW + GAP);
        draw_rows(ui, header, rows.into_iter().take(2));
        ui.out.body = Some((area, total));
    } else {
        draw_rows(ui, area, rows);
    }
}

pub fn body(ui: &mut Ui, m: &Menu) {
    let rows = items(ui.st, ui.ctx.monitor, m);
    draw_rows(ui, ui.p.area(), rows.into_iter().skip(2));
}

fn draw_rows(ui: &mut Ui, mut a: Rect, rows: impl IntoIterator<Item = Option<Item>>) {
    let c = ui.c;
    for i in rows {
        let Some(i) = i else {
            let r = a.cut_top(GAP);
            ui.p.fill(rect(r.x + 8.0, r.cy() - 0.5, r.w - 16.0, 1.0), 0.0, c.line);
            continue;
        };
        if i.glyph == GROUP {
            ui.text(&i.label, a.cut_top(GROUP_HEIGHT).inset(11.0, 0.0), 12.0, 600, c.dim);
            continue;
        }
        let r = a.cut_top(ROW);
        if i.glyph == QUESTION {
            ui.text(&i.label, r.inset(11.0, 0.0), 13.0, 600, c.text);
            continue;
        }
        let mut q = r.inset(11.0, 0.0);
        if matches!(i.act, Act::Open(What::Menu(Menu::Recent(_)))) {
            if ui.st.app_recent.is_some() {
                ui.p.fill(r, 11.0, c.accent.alpha(0.15));
            }
            ui.p.icon(g::RIGHT, q.cut_right(14.0), 11.0, c.dim);
        }
        let spot = ui.spot(r, &i.label, 11.0, i.act);
        if let Act::OpenDocument(doc) = &spot.act {
            spot.tip = Some(doc.tip());
            if let Some(group) = doc.group() {
                spot.detail = group.into();
            }
        }
        let col = if i.bad { c.bad } else { c.text };
        let place = q.cut_left(16.0);
        if i.glyph != NONE {
            ui.p.icon(i.glyph, place, 14.0, if i.bad { c.bad } else { c.dim });
        }
        q.cut_left(12.0);
        ui.text(&i.label, q, 13.0, 400, col);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use smooth_platform::{
        apps::{App, Document},
        util::SystemLook,
    };

    #[test]
    fn jump_list_preserves_groups_and_all_destinations_on_small_screens() {
        let look = SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let mut st = State::new(Default::default(), look);
        let m = Menu::Recent("Notes".into());
        let mut docs = vec![Document::sample("Pinned", "A", false)];
        docs.extend((1..39).map(|n| Document::sample("Projects", &format!("Project {n}"), false)));
        docs.push(Document::sample("Tasks", "New window", true));
        st.app_recent = Some(docs);
        let rows = items(&st, 0, &m);
        let headings: Vec<_> = rows.iter().flatten().filter(|i| i.glyph == GROUP).map(|i| i.label.as_str()).collect();
        assert_eq!(headings, ["Pinned", "Projects", "Tasks"]);
        assert_eq!(rows.iter().flatten().filter(|i| matches!(i.act, Act::OpenDocument(_))).count(), 40);
        assert_eq!(rows.last().unwrap().as_ref().unwrap().glyph, g::BOLT);
        let ctx = Ctx { apps: 1, monitor: 0, w: 800.0, h: 480.0 };
        assert!(menu_height(&rows, ctx, &m) <= ctx.h - 2.0 * crate::layout::MARGIN);
        assert!(height(&rows[2..]) > ctx.h);
    }

    #[test]
    fn recent_is_separate_and_keeps_the_app_menu() {
        let look = SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let mut st = State::new(Default::default(), look);
        let exe = r"C:\Tools\Notes.exe";
        st.apps.push(App { id: "Notes".into(), name: "Notes".into(), target: exe.into(), ..Default::default() });
        assert_eq!(st.document_app(exe, 0), (vec!["Notes".to_string()], exe.to_string()));
        let link = r"C:\Tools\Notes.LNK";
        assert_eq!(st.document_app(link, 0).0, [link]);
        st.shortcuts.push(smooth_core::tasks::Shortcut { id: "Notes".into(), program: exe.into(), file: link.into() });
        assert_eq!(st.document_app(link, 0).0, ["Notes", link]);
        let root = Menu::App("Notes".into());
        let sub = Menu::Recent("Notes".into());
        let menu = items(&st, 0, &root);
        assert!(menu.iter().flatten().any(|row| matches!(&row.act, Act::Open(What::Menu(m)) if m == &sub)));
        assert!(menu.iter().flatten().any(|row| matches!(row.act, Act::Pin(_))));
        assert!(menu.iter().flatten().any(|row| matches!(row.act, Act::Launch(_))));
        st.recent.push(("Unrelated".into(), "Other".into()));
        for state in [None, Some(vec![])] {
            st.app_recent = state;
            let rows = items(&st, 0, &sub);
            assert_eq!(rows.len(), 3);
            assert!(matches!(&rows[0].as_ref().unwrap().act, Act::Open(What::Menu(m)) if m == &root));
            assert_eq!(rows[2].as_ref().unwrap().glyph, QUESTION);
        }
        st.app_recent = Some(vec![Document { opener: exe.into(), path: r"C:\One\Notes.txt".into(), kind: smooth_platform::apps::Kind::File }]);
        let rows = items(&st, 0, &sub);
        let row = rows[2].as_ref().unwrap();
        assert_eq!(row.label, "Notes.txt");
        assert!(matches!(&row.act, Act::OpenDocument(d) if d.opener == exe && d.path == r"C:\One\Notes.txt"));
    }
}
