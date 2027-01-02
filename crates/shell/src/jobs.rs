//! Work done away from the interface: files, network, pictures. Each job sends its result back.
use crate::ask::{self, Audience, Outcome, Who};
use smooth_core::agents::{Agent, Maker};
use smooth_core::ai_tasks::{self, AgyRow, AiTask, CodexEvent, CodexMeta, TaskEnv, TaskPhase, TaskSource};
use smooth_core::color::Color;
use smooth_core::config::{Agy, Ai, Config, Tool};
use smooth_core::date::{self, Date};
use smooth_core::feeds::{self, Town, Weather};
use smooth_core::i18n::tr;
use smooth_core::ics::{self, Event};
use smooth_core::lyrics::{self, Song};
use smooth_core::removal::Remove;
use smooth_core::stash::{is_shot, picture_sum, read_text, Picture, StashKind};
use smooth_core::usage::{self, Plan};
use smooth_platform as os;
use smooth_platform::image::Pixels;
use smooth_platform::util::{data_dir, hwnd, thread, to_local};
use smooth_platform::Post;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

/// Which of several answers to the same question counts. A slow one may arrive after a newer one, or after what it is
/// about was removed from the settings. Each answer carries the number of its question.
pub struct Turn(AtomicU64);
impl Turn {
    /// Another question: answers to the ones before no longer count.
    pub fn next(&self) -> u64 {
        self.0.fetch_add(1, SeqCst) + 1
    }
    pub fn counts(&self, turn: u64) -> bool {
        self.0.load(SeqCst) == turn
    }
}
pub static WEATHER: Turn = Turn(AtomicU64::new(0));
pub static TOWNS: Turn = Turn(AtomicU64::new(0));
pub static CALENDARS: Turn = Turn(AtomicU64::new(0));
pub static GITHUB: Turn = Turn(AtomicU64::new(0));
pub static DOCUMENTS: Turn = Turn(AtomicU64::new(0));

/// Everything that arrives from other threads. A number in front is the turn it belongs to.
pub enum Msg {
    /// What is pinned in the Start menu of Windows, if it tells.
    StartPins(Option<Vec<smooth_core::tasks::Shortcut>>),
    Key(os::keys::Key),
    Track(Option<os::media::Track>),
    Players(Vec<os::media::Player>),
    /// Recordings of the song with that key; `None` if nobody answered.
    Songs(String, Option<Vec<Song>>),
    Levels([f32; os::audio::BANDS]),
    Sound(os::audio::Sound),
    /// A key has changed the brightness, or could do no more.
    Brightness(u8),
    Net(os::net::Net),
    /// A Bluetooth device has connected or left.
    Device,
    Screens(Vec<os::power::Screen>),
    Schemes((Option<os::power::Mode>, Vec<os::power::Plan>)),
    InUse(os::privacy::InUse),
    /// Windows is in Xbox mode, or no longer.
    Xbox(bool),
    Keyboard(os::keyboard::Now),
    Desks(os::desks::Desks),
    Notes(os::notify::Event),
    Tray(os::tray::Event),
    Numbers(os::badges::Numbers),
    Windows(os::wins::Change),
    Stats(os::stats::Stats, Option<Vec<os::stats::Process>>),
    Copied(Copied),
    /// Pictures dropped on the bar that were no files, and the text that came with them.
    Brought(Vec<Copied>, Option<String>),
    Downloaded(os::downloads::Download),
    /// Can Windows read words in pictures?
    Reads(bool),
    /// The words in a picture, or what went wrong.
    Words(Result<String, String>),
    /// The pointer moves with something dragged out of the stash.
    Dragged,
    /// It has been let go; `true` when somebody took it.
    Taken(bool),
    /// Nobody was there to hear of the click on a notification of that app.
    Unheard(String),
    /// An app with that name could not open what was dropped on it.
    NotOpened(String),
    /// To be pinned to the bar behind that app, or first of all.
    Dropped(Vec<smooth_core::tasks::Shortcut>, Option<String>),
    /// A file that could not be written.
    NotSaved(PathBuf),
    Icon(String, Option<Pixels>),
    /// The id and the name of an app that is gone, or what went wrong.
    Uninstalled(String, String, Result<(), String>),
    Apps(Vec<os::apps::App>),
    /// Installed apps changed on this computer.
    AppsChanged,
    /// Something was written in our own folder, by us or by somebody else.
    DataChanged,
    /// What is pinned to the Windows taskbar.
    Pins(Vec<smooth_core::tasks::Shortcut>),
    Name(String, String),
    AppRecent(u64, Vec<os::apps::Document>),
    DocumentFailed,
    Recent(Vec<(String, String)>),
    /// The last files of the app whose menu was opened.
    Documents(u64, Vec<String>),
    Files(String, Vec<os::files::Hit>),
    Weather(u64, Option<Weather>),
    Towns(u64, Vec<Town>),
    /// Latitude and longitude of this computer, if Windows tells.
    Here(u64, Option<(f64, f64)>),
    Events(u64, Vec<Event>),
    Github(u64, Vec<(Date, u8, u32)>),
    Limits(Vec<Plan>, Found),
    Agy(u64, crate::agy::Status, Vec<Plan>),
    /// One of the programs has answered, or a file with limits was written.
    MoreLimits,
    Release(crate::update::Answer),
    /// How much of the new version is here, 0–1.
    Fetched(f32),
    /// It is in place, or what went wrong.
    Updated(Result<(), String>),
    /// The agents of a program, if they could be read, and the files that tell about them where they are not always the same.
    Agents(Maker, Option<Vec<Agent>>, Vec<PathBuf>),
    Codex(CodexActivity),
    AgyTasks(AgyActivity),
    /// The desktop picture of every screen, the accent colour of the main one, and blurred pictures for the glass.
    Wallpaper(Vec<(isize, Pixels)>, Option<Color>, Vec<(isize, Pixels)>),
    /// The wallpaper may have changed.
    DesktopChanged,
    Wallpapers(Vec<String>),
    ChosenIcon(String, String),
    /// The drives that can be pulled out.
    Drives(Vec<os::drives::Drive>),
    /// Whether that one may be pulled out now.
    Ejected(os::drives::Drive, bool),
    /// What is in the recycle bin now.
    Recycled(String),
    ChosenTool(Tool, String),
    /// The settings are in the file the user chose, or what went wrong.
    Kept(Result<(), String>),
    /// Settings from such a file; `None` if there are none in it.
    Loaded(Option<Box<Config>>),
    /// Colour under the pointer while picking; `true` when it was clicked.
    Picked(Option<(Color, i32, i32, bool)>),
}

/// A way back to the interface's thread, which it wakes up.
#[derive(Clone)]
pub struct Link {
    tx: Sender<Msg>,
    host: isize,
    woken: Arc<AtomicBool>,
}
impl Link {
    pub fn new(host: isize) -> (Link, Receiver<Msg>) {
        let (tx, rx) = channel();
        (Link { tx, host, woken: Default::default() }, rx)
    }
    pub fn send(&self, m: Msg) {
        let _ = self.tx.send(m);
        // One wake-up is enough for any number of messages.
        if !self.woken.swap(true, SeqCst) {
            unsafe {
                let _ = PostMessageW(Some(hwnd(self.host)), crate::win::WAKE, WPARAM(0), LPARAM(0));
            }
        }
    }
    /// Call before reading the messages.
    pub fn awake(&self) {
        self.woken.store(false, SeqCst);
    }
    pub fn post<T: 'static>(&self, wrap: fn(T) -> Msg) -> Post<T> {
        let me = Mutex::new(self.clone());
        Arc::new(move |v| me.lock().unwrap().send(wrap(v)))
    }
}

/// Loads pictures. Windows takes some 35 ms for one icon of a store app, hence several threads.
pub struct Loader(Sender<(String, Option<isize>)>);
impl Loader {
    pub fn new(link: &Link) -> Loader {
        let (tx, rx) = channel::<(String, Option<isize>)>();
        let rx = Arc::new(Mutex::new(rx));
        for _ in 0..4 {
            let (rx, link) = (rx.clone(), link.clone());
            thread("pictures", move || loop {
                let Ok((key, window)) = rx.lock().unwrap().recv() else { return };
                let p = crate::icons::load(&key, window);
                link.send(Msg::Icon(key, p));
            });
        }
        Loader(tx)
    }
    pub fn load(&self, key: String, window: Option<isize>) {
        let _ = self.0.send((key, window));
    }
}

pub struct Copied {
    pub kind: StashKind,
    pub picture: Option<Picture>,
    /// A small version of a screenshot, to show at once.
    pub small: Option<Pixels>,
}

/// Reads what was copied, when told that something was. Programs may take their time to hand it over,
/// and a big picture takes a while to save.
pub fn clips(link: &Link) -> Sender<()> {
    let (tx, rx) = channel::<()>();
    let link = link.clone();
    thread("clipboard", move || {
        let (reader, mut sequence) = (os::clipboard::reader(), 0);
        while rx.recv().is_ok() {
            // Some programs clear it first and open it again to fill it, and would find us in the way.
            std::thread::sleep(Duration::from_millis(20));
            // Of several in a row only the last is still there.
            while rx.try_recv().is_ok() {}
            // What we copied ourselves is already where it belongs.
            if os::clipboard::owner() == link.host {
                continue;
            }
            // Asked first: the program may be gone once its picture has been read.
            let mut from = os::clipboard::owner_program().unwrap_or_default();
            // The Snipping Tool gives up saving its file when somebody opens the clipboard before it is done.
            if is_shot(&from, os::keys::since_snip()) {
                os::clipboard::settle();
                // Something else may have been copied meanwhile.
                from = os::clipboard::owner_program().unwrap_or(from);
            }
            let shot = || is_shot(&from, os::keys::since_snip());
            let plain = |kind| Some(Copied { kind, picture: None, small: None });
            let c = os::clipboard::read_changed(reader, &mut sequence).and_then(|c| match c {
                os::clipboard::Clip::Text(t) => plain(StashKind::Text(t)),
                os::clipboard::Clip::Files(f) => plain(StashKind::Files(f)),
                os::clipboard::Clip::Image(p) => keep_picture(&p, None, shot()),
                os::clipboard::Clip::Png(b) => keep_picture(&os::image::decode(&b, 0).ok()?, Some(&b), shot()),
            });
            if let Some(c) = c {
                link.send(Msg::Copied(c));
            }
        }
    });
    tx
}
/// Keep pictures that came as the bytes of a file. Whatever cannot be read is left out.
pub fn bring(link: &Link, pictures: Vec<Vec<u8>>, text: Option<String>) {
    let link = link.clone();
    thread("bring", move || {
        let one = |b: &Vec<u8>| {
            let png = b.starts_with(b"\x89PNG").then_some(&b[..]);
            // Never a screenshot, whatever was pressed a moment ago.
            keep_picture(&os::image::decode(b, 0).ok()?, png, false)
        };
        link.send(Msg::Brought(pictures.iter().filter_map(one).collect(), text));
    });
}
/// The longer side of a picture that is looked at closely.
pub const BIG: u32 = 720;
/// Save a picture that was copied. It gets a name that says something wherever it is dragged to, in a
/// folder of its own.
fn keep_picture(p: &Pixels, png: Option<&[u8]>, shot: bool) -> Option<Copied> {
    let dir = data_dir().join("stash");
    // The same picture gets the same name, so copying it twice keeps it once.
    let sum = picture_sum(p.w, p.h, &p.bgra);
    let own = dir.join(format!("{sum:016x}"));
    // Versions before 0.4 had no folders.
    let old = own.with_extension("png");
    let there = || std::fs::read_dir(&own).ok()?.flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|e| e == "png"));
    let path = Some(old).filter(|o| o.exists()).or_else(there).unwrap_or_else(|| {
        let what = if shot { tr("Screenshot") } else { tr("Picture") };
        own.join(format!("{what} {}.png", date::stamp(os::util::local_now())))
    });
    let bytes = match os::vault::read(&path) {
        Ok(b) => b.len(),
        // Not there yet, or sealed with a key that is gone.
        Err(_) => {
            let b = png.map_or_else(|| os::image::png(p), |b| Ok(b.to_vec())).ok()?;
            let n = b.len();
            smooth_core::store::write_atomic(&path, &os::vault::seal(b)).ok()?;
            n
        }
    };
    let k = (BIG as f32 / p.w.max(p.h) as f32).min(1.0);
    Some(Copied {
        picture: Some(Picture { w: p.w, h: p.h, bytes: bytes as u64, shot }),
        small: shot.then(|| p.shrink((p.w as f32 * k) as u32, (p.h as f32 * k) as u32)),
        kind: StashKind::Image(path.to_string_lossy().into_owned()),
    })
}

pub fn reads(link: &Link) {
    let link = link.clone();
    thread("reads", move || link.send(Msg::Reads(os::ocr::ready())));
}
pub fn words(link: &Link, path: String) {
    let link = link.clone();
    thread("words", move || link.send(Msg::Words(os::ocr::read(&path).map(|l| read_text(&l)).map_err(|e| e.message()))));
}

/// Measures the computer when asked. `None`: nobody looks any more.
pub fn stats(link: &Link) -> Sender<Option<os::stats::Ask>> {
    let (tx, rx) = channel::<Option<os::stats::Ask>>();
    let link = link.clone();
    thread("stats", move || {
        let mut s = os::stats::Sampler::default();
        while let Ok(mut ask) = rx.recv() {
            while let Ok(next) = rx.try_recv() {
                ask = next;
            }
            let Some(ask) = ask else {
                s.rest();
                continue;
            };
            let now = s.sample(&ask);
            let list = match &ask.top {
                Some((by, windows)) => Some(s.top(6, *by, windows)),
                None => {
                    s.clear_top();
                    None
                }
            };
            link.send(Msg::Stats(now, list));
        }
    });
    tx
}

static APPS: AtomicU64 = AtomicU64::new(0);
/// `folders`: also those of the Start menu.
pub fn apps(link: &Link, folders: bool) {
    let link = link.clone();
    let turn = APPS.fetch_add(1, SeqCst) + 1;
    thread("apps", move || {
        // Quick to read, so the bar does not wait for the list of apps to have its pins.
        link.send(Msg::Pins(os::apps::taskbar_pins()));
        let mut v = os::apps::installed();
        if folders {
            os::apps::sort_into_folders(&mut v);
        }
        let games = os::apps::steam();
        fn key(a: &os::apps::App) -> (&str, &str) {
            (&a.id, &a.name)
        }
        let shortcuts = smooth_core::tasks::steam_shortcuts(v.iter().map(key), games.iter().map(key));
        for (g, shortcut) in games.into_iter().zip(shortcuts) {
            // Keep the Start shortcut and let the manifest supply the game folder.
            if let Some(i) = shortcut {
                let a = &mut v[i];
                if a.id == g.id && a.place.is_empty() {
                    a.place = g.place;
                }
            } else {
                v.push(g);
            }
        }
        v.sort_by_cached_key(|a| smooth_core::search::plain(&a.name));
        // A newer scan has started in the meantime.
        if APPS.load(SeqCst) == turn {
            link.send(Msg::Apps(v));
        }
    });
}
pub fn drives(link: &Link) {
    let link = link.clone();
    thread("drives", move || link.send(Msg::Drives(os::drives::list())));
}
pub fn eject(link: &Link, d: os::drives::Drive) {
    let link = link.clone();
    thread("eject", move || {
        let done = os::drives::eject(&d);
        link.send(Msg::Ejected(d, done));
    });
}
/// Remove an app, and tell when it is gone. An uninstaller asks questions and starts others to do the
/// work, so what counts is the list of Windows. After ten minutes nobody waits any more.
pub fn uninstall(link: &Link, a: os::apps::App) {
    let link = link.clone();
    thread("uninstall", move || {
        let there = || match &a.remove {
            Remove::Entry(e) => os::apps::listed(e),
            Remove::Steam(_) => os::apps::steam().iter().any(|g| g.id == a.id),
            _ => false,
        };
        let done = match os::apps::uninstall(&a.remove) {
            Ok(false) => return,
            Ok(true) => {
                let mut turns = 0;
                while there() {
                    turns += 1;
                    if turns > 300 {
                        return;
                    }
                    std::thread::sleep(Duration::from_secs(2));
                }
                Ok(())
            }
            Err(e) => Err(e),
        };
        link.send(Msg::Uninstalled(a.id, a.name, done));
    });
}
pub fn describe(link: &Link, exe: String) {
    let link = link.clone();
    thread("name", move || {
        let name = os::wins::describe(&exe);
        link.send(Msg::Name(exe, name));
    });
}
/// Ask Windows what is pinned in its Start menu.
pub fn start_pins(link: &Link) {
    let link = link.clone();
    thread("start-pins", move || link.send(Msg::StartPins(os::apps::start_pins())));
}
pub fn recent(link: &Link) {
    let link = link.clone();
    thread("recent", move || link.send(Msg::Recent(os::apps::recent(6))));
}
pub fn documents(link: &Link, id: String) {
    let (link, turn) = (link.clone(), DOCUMENTS.next());
    thread("documents", move || link.send(Msg::Documents(turn, os::jumps::recent(&id))));
}
/// Without this one, and with the next in its place.
pub fn forget_recent(link: &Link, path: String) {
    let link = link.clone();
    thread("recent", move || {
        os::apps::forget_recent(&path);
        link.send(Msg::Recent(os::apps::recent(6)))
    });
}
pub fn wallpapers(link: &Link) {
    let link = link.clone();
    thread("wallpapers", move || link.send(Msg::Wallpapers(os::wallpaper::choices(60))));
}

static QUERY: AtomicU64 = AtomicU64::new(0);
/// `everything`: ask the program of that name first, if it runs.
pub fn files(link: &Link, query: String, everything: bool) {
    let link = link.clone();
    let turn = QUERY.fetch_add(1, SeqCst) + 1;
    thread("files", move || {
        const MAX: usize = 8;
        // Something else may be typed in the meantime.
        let current = || QUERY.load(SeqCst) == turn;
        if let Some(hits) = everything.then(|| os::files::everything(&query, MAX)).flatten() {
            if current() {
                link.send(Msg::Files(query, hits));
            }
            return;
        }
        let mut hits = os::files::search(&query, MAX).unwrap_or_default();
        if current() {
            link.send(Msg::Files(query.clone(), hits.clone()));
        }
        if hits.len() < MAX && current() {
            let more = os::files::elsewhere(&query, MAX - hits.len());
            if !more.is_empty() && current() {
                hits.extend(more);
                link.send(Msg::Files(query, hits));
            }
        }
    });
}

pub fn weather(link: &Link, t: &Town, air: bool) {
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={:.3}&longitude={:.3}&current=temperature_2m,apparent_temperature,relative_humidity_2m,wind_speed_10m,weather_code,is_day&hourly=temperature_2m,weather_code,precipitation_probability,is_day&daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max,uv_index_max,sunrise,sunset&timezone=auto&forecast_days=7",
        t.lat, t.lon
    );
    let air = air.then(|| format!("https://air-quality-api.open-meteo.com/v1/air-quality?latitude={:.3}&longitude={:.3}&current=european_aqi,us_aqi", t.lat, t.lon));
    let (link, turn) = (link.clone(), WEATHER.next());
    thread("weather", move || {
        let mut w = os::web::get(&url).ok().and_then(|j| feeds::weather(&j));
        if let (Some(w), Some(air)) = (&mut w, air) {
            w.air = os::web::get(&air).ok().and_then(|j| feeds::air(&j));
        }
        link.send(Msg::Weather(turn, w))
    });
}
pub fn songs(link: &Link, key: String, url: String) {
    let link = link.clone();
    thread("lyrics", move || {
        let found = match os::web::get(&url) {
            Ok(j) => Some(lyrics::songs(&j)),
            Err(e) if os::web::missing(&e) => Some(vec![]),
            Err(_) => None,
        };
        link.send(Msg::Songs(key, found))
    });
}
pub fn towns(link: &Link, name: &str) {
    // It knows `zh`, but not `zh-tw`.
    let lang = smooth_core::i18n::language_code().split('-').next().unwrap_or("en");
    let (link, turn, names) = (link.clone(), TOWNS.next(), feeds::town_names(name));
    let name = name.trim().to_string();
    let han = feeds::contains_han(&name);
    let queries = feeds::place_queries(&name);
    thread("towns", move || {
        let mut list = Vec::new();
        // Open-Meteo stores many Chinese counties only under their pinyin name, so a Chinese name is
        // looked up in OpenStreetMap (Photon) first; the weather itself still comes from Open-Meteo.
        if han {
            for q in queries {
                let url = format!("https://photon.komoot.io/api/?limit=6&osm_tag=place&q={}", smooth_core::search::encode(&q));
                if let Ok(j) = os::web::get(&url) {
                    list = feeds::photon_towns(&j);
                    if !list.is_empty() {
                        break;
                    }
                }
            }
        }
        if !list.is_empty() {
            return link.send(Msg::Towns(turn, list));
        }
        let ask = |name: &String| {
            let url = format!("https://geocoding-api.open-meteo.com/v1/search?count=50&language={lang}&name={}", smooth_core::search::encode(name));
            Some(feeds::towns(&os::web::get(&url).ok()?, name)).filter(|t| !t.is_empty())
        };
        link.send(Msg::Towns(turn, names.iter().find_map(ask).unwrap_or_default()));
    });
}
pub fn here(link: &Link) {
    let (link, turn) = (link.clone(), TOWNS.next());
    thread("here", move || link.send(Msg::Here(turn, os::place::here().ok())));
}
/// Calendars from last year to next year; a calendar that cannot be fetched keeps its last copy.
pub fn calendars(link: &Link, urls: Vec<String>) {
    // Many years of appointments can be longer than other documents.
    const LARGEST: usize = 32 << 20;
    let (link, turn) = (link.clone(), CALENDARS.next());
    thread("calendars", move || {
        let today = Date::of(os::util::local_now());
        let dir = data_dir().join("calendars");
        let _ = std::fs::create_dir_all(&dir);
        let mut all = vec![];
        let mut keep = std::collections::HashSet::new();
        for u in &urls {
            let local = std::path::Path::new(u).is_file();
            let name = format!("{:016x}.ics", hash(u));
            let copy = dir.join(&name);
            let text = if local {
                ics::read_file(std::path::Path::new(u), LARGEST).unwrap_or_default()
            } else {
                keep.insert(name);
                match os::web::get_up_to(u, LARGEST) {
                    Ok(t) if ics::whole(&t) => {
                        let _ = smooth_core::store::write_atomic(&copy, t.as_bytes());
                        t
                    }
                    _ => std::fs::read_to_string(&copy).unwrap_or_default(),
                }
            };
            all.extend(ics::events(&text, today.add(-60), today.add(370), &to_local));
        }
        // Remove cached copies of calendars that were removed from settings.
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.ends_with(".ics") && !keep.contains(&name) {
                let _ = std::fs::remove_file(e.path());
            }
        }
        all.sort_by_key(|e| e.start);
        link.send(Msg::Events(turn, all));
    });
}
fn hash(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}
pub fn github(link: &Link, user: &str) {
    if user.is_empty() || !user.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return;
    }
    let url = format!("https://github.com/users/{user}/contributions");
    let (link, turn) = (link.clone(), GITHUB.next());
    thread("github", move || {
        if let Ok(t) = os::web::get(&url) {
            link.send(Msg::Github(turn, feeds::contributions(&t)));
        }
    });
}

/// Where the status line command leaves what Claude Code told it about an account; the usual one has no name.
pub fn claude_file(account: &str) -> PathBuf {
    data_dir().join(if account.is_empty() { "claude.json".into() } else { format!("claude-{account}.json") })
}
fn age(p: &Path) -> Option<i64> {
    Some(p.metadata().ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64)
}
/// What the search for limits came upon.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    /// A change to local sign-in state can mean a different account.
    pub codex_since: Option<i64>,
    /// Accounts T3 Code knows; `None` when it is not on this PC.
    pub t3: Option<usize>,
    /// The same for Orca.
    pub orca: Option<usize>,
    /// The Claude app writes its limits down here.
    pub claude: bool,
    /// Accounts in each source of one's own.
    pub own: Vec<usize>,
    /// GitHub Copilot has been used on this PC, and OpenCode.
    pub copilot: bool,
    pub opencode: bool,
    /// What came of asking Claude Code and Codex.
    pub asked: [Outcome; 2],
}

pub fn agents(link: &Link, by: Maker) {
    let link = link.clone();
    thread("agents", move || {
        let (all, files) = match by {
            Maker::T3 => (os::agents::root().and_then(|r| os::agents::read(&r)).map(|r| smooth_core::agents::agents(&r, by)), vec![]),
            Maker::OpenCode => (os::opencode::database().and_then(|f| os::opencode::read(&f)).map(|r| smooth_core::agents::agents(&r, by)), vec![]),
            Maker::Copilot => os::copilot::root().map(|r| os::copilot::read(&r)).map_or((None, vec![]), |(all, files)| (Some(all), files)),
        };
        link.send(Msg::Agents(by, all, files));
    });
}
/// Tells the limits, and asks the programs themselves if what they left is old and somebody would see the answer.
pub fn limits(link: &Link, cfg: &Ai, by: Audience) {
    let (link, cfg) = (link.clone(), cfg.clone());
    thread("limits", move || {
        let Some((all, found)) = read_limits(&cfg) else { return };
        let seen = |id: &str| all.iter().find(|p| p.id == id).map(|p| p.seen);
        let asks = [(Who::Claude, cfg.claude && cfg.ask_claude, seen("claude")), (Who::Codex, cfg.codex && cfg.ask_codex, seen("codex"))];
        // Nobody waits for the answers.
        link.send(Msg::Limits(all, found));
        let mut new = false;
        for (who, wanted, seen) in asks {
            if wanted {
                new |= ask::ask(who, seen, by);
            } else {
                ask::forget(who);
            }
        }
        if new {
            link.send(Msg::MoreLimits);
        }
    });
}
/// Reads the limits the tools left on this computer, and whatever else the settings name. `None` if somebody signed in meanwhile.
fn read_limits(cfg: &Ai) -> Option<(Vec<Plan>, Found)> {
    let app = claude_app_file();
    let claude = app.is_some();
    let mut all = vec![];
    if cfg.claude {
        // An account nobody has used for a month is probably gone.
        let recent = os::util::now() - 30 * 86400;
        let told = smooth_core::store::claude_files(&data_dir()).into_iter().filter_map(|(account, f)| usage::claude_of(&account, &os::util::read(&f)?, age(&f)?));
        all.extend(told.filter(|p| p.id == "claude" || p.seen > recent));
        all.extend(app.and_then(claude_app));
        all.extend(ask::known(Who::Claude).0.filter(|_| cfg.ask_claude));
    }
    let home = cfg.codex.then(codex_home).flatten();
    let since = || age(&home.as_ref()?.join("auth.json"));
    let codex_since = since();
    if let Some(home) = &home {
        all.extend(codex(home.join("sessions"), codex_since));
        let (asked, _) = ask::known(Who::Codex);
        if asked.as_ref().is_some_and(|p| codex_since.is_some_and(|t| p.seen < t)) {
            ask::forget(Who::Codex);
        } else {
            all.extend(asked.filter(|_| cfg.ask_codex));
        }
    }
    if cfg.codex {
        if let Some(wsl_home) = os::wsl::codex_home_running() {
            let wsl_since = age(&wsl_home.join("auth.json"));
            all.extend(codex(wsl_home.join("sessions"), wsl_since));
        }
    }
    let files = os::agents::limits(cfg.t3);
    let mut t3: Vec<Plan> = files.iter().flatten().filter_map(|t| usage::t3(t)).collect();
    // It reads all accounts together, so one that stayed behind was removed there.
    let newest = t3.iter().map(|p| p.seen).max().unwrap_or(0);
    t3.retain(|p| p.seen > newest - 86400);
    let orca = orca_file().map(|f| if cfg.orca { orca(f) } else { vec![] });
    let mut found = Found {
        codex_since,
        t3: files.map(|_| t3.len()),
        orca: orca.as_ref().map(Vec::len),
        claude,
        own: vec![],
        copilot: os::copilot::root().is_some(),
        opencode: os::opencode::database().is_some(),
        asked: [Who::Claude, Who::Codex].map(|w| ask::known(w).1),
    };
    all.extend(t3);
    all.extend(orca.into_iter().flatten());
    for s in &cfg.sources {
        let own = match s.starts_with("https://") {
            true => usage::own(&fetched(s), s, os::util::now()),
            false => os::util::read(s).map(|t| usage::own(&t, s, age(s.as_ref()).unwrap_or(0))).unwrap_or_default(),
        };
        found.own.push(own.len());
        all.extend(own);
    }
    // A slow custom source may have kept this worker alive across an account switch.
    (since() == codex_since).then(|| (usage::in_order(usage::merge(all)), found))
}
/// Tells when a file with limits of one's own changes, for as long as the answer is kept. Others may be written all the time next to it.
pub fn watch_source(link: &Link, path: &str) -> Option<os::files::Watch> {
    let (link, path) = (link.clone(), PathBuf::from(path));
    let dir = path.parent()?.to_path_buf();
    let written = |p: &Path| p.metadata().and_then(|m| m.modified()).ok();
    let mut last = written(&path);
    os::files::watch(&dir, move || {
        let now = written(&path);
        if now != std::mem::replace(&mut last, now) {
            link.send(Msg::MoreLimits);
        }
    })
}
/// A page that was asked for before.
struct Page {
    url: String,
    text: String,
    /// When it came. `None` while somebody is still waiting for it.
    at: Option<Instant>,
}
/// A page, asked for at most every five minutes.
fn fetched(url: &str) -> String {
    static KEPT: Mutex<Vec<Page>> = Mutex::new(vec![]);
    kept(&KEPT, url, || os::web::get(url).ok())
}
/// Nobody waits for a page that somebody else is fetching: a server may take very long, and the other limits have nothing to do with it.
fn kept(pages: &Mutex<Vec<Page>>, url: &str, get: impl FnOnce() -> Option<String>) -> String {
    {
        let mut pages = pages.lock().unwrap();
        match pages.iter_mut().find(|p| p.url == url) {
            Some(p) if p.at.is_none_or(|t| t.elapsed().as_secs() < 290) => return p.text.clone(),
            Some(p) => p.at = None,
            None => pages.push(Page { url: url.into(), text: String::new(), at: None }),
        }
    }
    let got = get();
    let mut pages = pages.lock().unwrap();
    match got {
        Some(text) => {
            if let Some(p) = pages.iter_mut().find(|p| p.url == url) {
                (p.text, p.at) = (text.clone(), Some(Instant::now()));
            }
            text
        }
        None => {
            pages.retain(|p| p.url != url);
            String::new()
        }
    }
}
type Dated = (std::time::SystemTime, PathBuf);
fn orca_file() -> Option<Dated> {
    let f = PathBuf::from(std::env::var_os("APPDATA")?).join(r"orca\orca-usage-readings.json");
    Some((f.metadata().ok()?.modified().ok()?, f))
}
/// It keeps many readings, so they are only gone through again when there are new ones.
fn orca(f: Dated) -> Vec<Plan> {
    static KEPT: Mutex<Option<(Dated, Vec<Plan>)>> = Mutex::new(None);
    let mut kept = KEPT.lock().unwrap();
    match &*kept {
        Some((of, plans)) if *of == f => plans.clone(),
        _ => {
            let plans = os::util::read(&f.1).map(|t| usage::orca(&t)).unwrap_or_default();
            kept.insert((f, plans)).1.clone()
        }
    }
}
/// In the folder of the Claude app: there is one for each edition of it, including MSIX packages.
fn claude_app_file() -> Option<Dated> {
    let dir = |v: &str| std::env::var_os(v).map(PathBuf::from);
    claude_app_file_in(dir("LOCALAPPDATA").as_deref(), dir("APPDATA").as_deref())
}
fn claude_app_file_in(local: Option<&Path>, roaming: Option<&Path>) -> Option<Dated> {
    const NAME: &str = "plan-usage-history.json";
    let editions = local.into_iter().flat_map(|d| std::fs::read_dir(d.join("Claude-Data")).into_iter().flatten().flatten().map(|e| e.path()));
    let msix = local.into_iter().flat_map(|d| {
        std::fs::read_dir(d.join("Packages"))
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().to_ascii_lowercase().starts_with("claude_"))
            .map(|e| e.path().join(r"LocalCache\Roaming\Claude"))
    });
    let files = editions.chain(msix).chain(roaming.map(|d| d.join("Claude"))).map(|d| d.join(NAME));
    files.filter_map(|f| Some((f.metadata().ok()?.modified().ok()?, f))).max_by_key(|f| f.0)
}
fn claude_app(f: Dated) -> Option<Plan> {
    // It is written a few times an hour and looked at more often.
    static KEPT: Mutex<Option<(Dated, String)>> = Mutex::new(None);
    let mut kept = KEPT.lock().unwrap();
    if kept.as_ref().is_none_or(|k| k.0 != f) {
        let text = os::util::read(&f.1)?;
        *kept = Some((f, text));
    }
    usage::claude_app(&kept.as_ref()?.1, os::util::now())
}
fn codex_home() -> Option<PathBuf> {
    std::env::var_os("CODEX_HOME").filter(|p| !p.is_empty()).map(PathBuf::from).or_else(|| Some(PathBuf::from(std::env::var_os("USERPROFILE")?).join(".codex")))
}
fn recent_sessions(root: PathBuf) -> Vec<(i64, PathBuf)> {
    // Year, month, day: the newest folders are the last ones by name.
    let newest = |p: &PathBuf| {
        let mut v: Vec<PathBuf> = std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path()).collect();
        v.sort();
        v.reverse();
        v
    };
    let days = newest(&root).into_iter().take(2).flat_map(|y| newest(&y).into_iter().take(2)).flat_map(|m| newest(&m).into_iter().take(4));
    let mut files: Vec<_> = days.take(6).flat_map(|d| newest(&d)).filter_map(|f| Some((age(&f)?, f))).collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    files.truncate(12);
    files
}
fn codex(root: PathBuf, since: Option<i64>) -> Option<Plan> {
    use std::collections::HashMap;
    use std::io::{Read, Seek, SeekFrom};
    let files = usage::codex_files(&root);
    // Nothing has to be read again while none of them has grown.
    type Seen = (Option<i64>, Vec<(PathBuf, u64)>);
    type Cache = HashMap<PathBuf, (Seen, Option<Plan>)>;
    static KEPT: Mutex<Option<Cache>> = Mutex::new(None);
    let seen = (since, files.iter().map(|(_, f)| (f.clone(), f.metadata().map_or(0, |m| m.len()))).collect());
    let mut kept = KEPT.lock().unwrap();
    let map = kept.get_or_insert_with(HashMap::new);
    if let Some((_, plan)) = map.get(&root).filter(|k| k.0 == seen) {
        return plan.clone();
    }
    let plan = usage::newest_codex(&files, since, |f| {
        // The limits are repeated all the time, so the end of the file is enough.
        let mut f = std::fs::File::open(f).ok()?;
        let len = f.metadata().ok()?.len();
        f.seek(SeekFrom::Start(len.saturating_sub(512 << 10))).ok()?;
        let mut b = vec![];
        f.take(512 << 10).read_to_end(&mut b).ok()?;
        Some(b)
    });
    map.insert(root, (seen, plan.clone()));
    plan
}

/// Only session metadata and lifecycle events affect the pill. Never display prompts, commands or responses.
#[derive(Default)]
pub struct CodexActivity {
    sessions: Vec<Session>,
    next_id: u64,
}

struct Session {
    id: u64,
    env: TaskEnv,
    path: PathBuf,
    meta: CodexMeta,
    len: u64,
    phase: Option<TaskPhase>,
    started_at: Option<i64>,
    updated_at: i64,
    finished_now: Option<TaskPhase>,
    waiting_now: bool,
}

impl Session {
    fn key(&self) -> String {
        let env = self.env.label().to_ascii_lowercase();
        if !self.meta.id.is_empty() {
            format!("codex:{env}:{}", self.meta.id)
        } else {
            format!("codex:{env}:#{}", self.id)
        }
    }

    fn to_task(&self, phase: TaskPhase) -> AiTask {
        let title = if self.meta.project.is_empty() {
            format!("Codex #{}", self.id)
        } else {
            String::new()
        };
        AiTask {
            key: self.key(),
            source: TaskSource::Codex,
            env: self.env,
            project: self.meta.project.clone(),
            title,
            origin: self.meta.origin.clone(),
            phase,
            started_at: self.started_at.unwrap_or(self.updated_at),
            updated_at: self.updated_at,
        }
    }
}

impl CodexActivity {
    pub fn tasks(&self) -> Vec<AiTask> {
        let mut list: Vec<_> = self
            .sessions
            .iter()
            .filter_map(|s| {
                let phase = s.phase.filter(|p| p.is_active())?;
                Some((!phase.waits(), s.started_at.unwrap_or(i64::MAX), s.id, s.to_task(phase)))
            })
            .collect();
        list.sort_by_key(|(not_wait, start, id, _)| (*not_wait, *start, *id));
        list.into_iter().map(|(_, _, _, t)| t).collect()
    }

    pub fn finished(&self) -> Vec<AiTask> {
        self.sessions
            .iter()
            .filter_map(|s| s.finished_now.map(|phase| s.to_task(phase)))
            .collect()
    }

    pub fn newly_waiting(&self) -> Vec<AiTask> {
        self.sessions
            .iter()
            .filter(|s| s.waiting_now && s.phase == Some(TaskPhase::Waiting))
            .map(|s| s.to_task(TaskPhase::Waiting))
            .collect()
    }

    fn refresh(&mut self, files: Vec<(TaskEnv, i64, PathBuf)>, now: i64) {
        use std::io::{Read, Seek, SeekFrom};
        let old = std::mem::take(&mut self.sessions);
        self.sessions = files
            .into_iter()
            .filter(|(_, stamp, _)| now - stamp < 900)
            .filter_map(|(env, stamp, path)| {
                let mut f = std::fs::File::open(&path).ok()?;
                let len = f.metadata().ok()?.len();
                let prev = old.iter().find(|s| s.path == path && s.env == env && s.len <= len);
                let meta = match prev {
                    Some(p) if !p.meta.project.is_empty() || !p.meta.id.is_empty() => p.meta.clone(),
                    _ => read_codex_meta(&mut f).unwrap_or_default(),
                };
                let offset = prev.map_or(0, |s| s.len).max(len.saturating_sub(256 * 1024));
                let was_active = prev.is_some_and(|s| s.phase.is_some_and(TaskPhase::is_active));
                let was_waiting = prev.is_some_and(|s| s.phase == Some(TaskPhase::Waiting));
                let mut session = Session {
                    id: prev.map_or(0, |s| s.id),
                    env,
                    path,
                    meta,
                    len: offset,
                    phase: prev.and_then(|s| s.phase),
                    started_at: prev.and_then(|s| s.started_at),
                    updated_at: prev.map_or(stamp, |s| s.updated_at),
                    finished_now: None,
                    waiting_now: false,
                };
                if len > offset {
                    f.seek(SeekFrom::Start(offset)).ok()?;
                    let mut bytes = Vec::new();
                    f.take(len - offset).read_to_end(&mut bytes).ok()?;
                    for line in bytes.split_inclusive(|b| *b == b'\n').filter(|l| l.ends_with(b"\n")) {
                        session.len += line.len() as u64;
                        if session.meta.project.is_empty() && session.meta.id.is_empty() {
                            if let Some(m) = ai_tasks::parse_codex_meta(line) {
                                session.meta = m;
                            }
                        }
                        if let Some(event) = ai_tasks::parse_codex_event(line) {
                            match event {
                                CodexEvent::Started => {
                                    if !session.phase.is_some_and(TaskPhase::is_active) {
                                        session.started_at = Some(now);
                                    }
                                    session.phase = Some(TaskPhase::Working);
                                    session.updated_at = now;
                                    session.finished_now = None;
                                }
                                CodexEvent::Waiting => {
                                    if session.started_at.is_none() {
                                        session.started_at = Some(now);
                                    }
                                    session.phase = Some(TaskPhase::Waiting);
                                    session.updated_at = now;
                                    session.finished_now = None;
                                }
                                CodexEvent::Completed => {
                                    if was_active || session.phase.is_some_and(TaskPhase::is_active) {
                                        session.finished_now = Some(TaskPhase::Done);
                                    }
                                    session.phase = None;
                                    session.updated_at = now;
                                }
                                CodexEvent::Aborted => {
                                    if was_active || session.phase.is_some_and(TaskPhase::is_active) {
                                        session.finished_now = Some(TaskPhase::Aborted);
                                    }
                                    session.phase = None;
                                    session.updated_at = now;
                                }
                            }
                        }
                    }
                }
                if (session.phase.is_some() || session.finished_now.is_some()) && session.id == 0 {
                    self.next_id += 1;
                    session.id = self.next_id;
                }
                session.waiting_now = !was_waiting && session.phase == Some(TaskPhase::Waiting);
                Some(session)
            })
            .collect();
    }
}

fn read_codex_meta(f: &mut std::fs::File) -> Option<CodexMeta> {
    use std::io::{Read, Seek, SeekFrom};
    f.seek(SeekFrom::Start(0)).ok()?;
    let mut buf = Vec::new();
    f.take(32 * 1024).read_to_end(&mut buf).ok()?;
    for line in buf.split_inclusive(|b| *b == b'\n').take(16) {
        if let Some(meta) = ai_tasks::parse_codex_meta(line) {
            return Some(meta);
        }
    }
    None
}

pub fn codex_activity(link: &Link, mut activity: CodexActivity) {
    let link = link.clone();
    thread("codex activity", move || {
        let mut files = Vec::new();
        if let Some(home) = codex_home() {
            files.extend(recent_sessions(home.join("sessions")).into_iter().map(|(s, p)| (TaskEnv::Windows, s, p)));
        }
        if let Some(wsl_home) = os::wsl::codex_home_running() {
            files.extend(recent_sessions(wsl_home.join("sessions")).into_iter().map(|(s, p)| (TaskEnv::Wsl, s, p)));
        }
        activity.refresh(files, os::util::now());
        link.send(Msg::Codex(activity));
    });
}

/// Read-only Antigravity conversation activity watcher (zero-wake for WSL).
#[derive(Default)]
pub struct AgyActivity {
    source: Agy,
    stamp: Option<(u64, std::time::SystemTime)>,
    last_db_read: Option<Instant>,
    rows: Vec<AgyRow>,
    started: std::collections::HashMap<String, i64>,
    prev_active: Vec<AiTask>,
    active: Vec<AiTask>,
    finished_now: Vec<AiTask>,
    waiting_now: Vec<AiTask>,
}

impl AgyActivity {
    pub fn tasks(&self) -> Vec<AiTask> {
        self.active.clone()
    }

    pub fn finished(&self) -> Vec<AiTask> {
        self.finished_now.clone()
    }

    pub fn newly_waiting(&self) -> Vec<AiTask> {
        self.waiting_now.clone()
    }

    fn clear_results(&mut self) {
        self.active.clear();
        self.finished_now.clear();
        self.waiting_now.clear();
    }

    fn apply_rows(&mut self, rows: Vec<AgyRow>, env: TaskEnv, now: i64) {
        self.rows = rows;
        let parsed = ai_tasks::parse_agy_rows(&self.rows, env, now);
        let mut next_active = Vec::new();
        for mut t in parsed {
            if t.phase.is_active() {
                let start = *self.started.entry(t.key.clone()).or_insert_with(|| t.started_at.min(now));
                t.started_at = start;
                next_active.push(t);
            }
        }
        next_active.sort_by_key(|t| (!t.phase.waits(), t.started_at));

        let mut finished = Vec::new();
        for prev in &self.prev_active {
            if !next_active.iter().any(|cur| cur.key == prev.key) {
                let final_phase = self
                    .rows
                    .iter()
                    .find(|r| format!("agy:{}:{}", env.label().to_ascii_lowercase(), r.id) == prev.key)
                    .map(|r| if r.killed { TaskPhase::Aborted } else { TaskPhase::Done })
                    .unwrap_or(TaskPhase::Done);
                let mut done = prev.clone();
                done.phase = final_phase;
                done.updated_at = now;
                finished.push(done);
                self.started.remove(&prev.key);
            }
        }

        let mut newly_waiting = Vec::new();
        for cur in &next_active {
            if cur.phase == TaskPhase::Waiting
                && !self.prev_active.iter().any(|p| p.key == cur.key && p.phase == TaskPhase::Waiting)
            {
                newly_waiting.push(cur.clone());
            }
        }

        self.prev_active = next_active.clone();
        self.active = next_active;
        self.finished_now = finished;
        self.waiting_now = newly_waiting;
    }

    fn refresh(&mut self, source: Agy, now: i64) {
        if self.source != source {
            *self = Self { source, ..Default::default() };
        }
        if source == Agy::Off {
            self.clear_results();
            return;
        }
        let Some((_, root)) = os::wsl::agy_root(source) else {
            self.stamp = None;
            self.rows.clear();
            self.prev_active.clear();
            self.started.clear();
            self.clear_results();
            return;
        };
        let env = match source {
            Agy::Wsl => TaskEnv::Wsl,
            _ => TaskEnv::Windows,
        };
        let stamp = os::wsl::agy_stamp(&root);
        let stale = self.last_db_read.is_none_or(|t| t.elapsed() >= Duration::from_secs(20));
        if stamp != self.stamp || stale {
            if let Some(rows) = os::wsl::read_agy_rows(source) {
                self.stamp = stamp;
                self.last_db_read = Some(Instant::now());
                self.apply_rows(rows, env, now);
                return;
            }
        }
        // DB unchanged: still refresh transcript waiting state cheaply for running sessions without spawning wsl.exe.
        if self.rows.iter().any(|r| r.status == "CASCADE_RUN_STATUS_RUNNING") {
            let mut rows = self.rows.clone();
            for r in &mut rows {
                if r.status == "CASCADE_RUN_STATUS_RUNNING" {
                    r.waiting = os::wsl::agy_session_waits(&root, &r.id);
                }
            }
            self.apply_rows(rows, env, now);
        } else {
            self.finished_now.clear();
            self.waiting_now.clear();
        }
    }
}

pub fn agy_activity(link: &Link, source: Agy, mut activity: AgyActivity) {
    let link = link.clone();
    thread("agy activity", move || {
        activity.refresh(source, os::util::now());
        link.send(Msg::AgyTasks(activity));
    });
}

static LOOK: AtomicU64 = AtomicU64::new(0);
/// The longer side of the small picture of a desktop.
const SMALL: f32 = 480.0;
/// `screens`: all with a bar, the main one first, as id, x, y, width, height. `blur`: whether the glass needs pictures too.
pub fn wallpaper(link: &Link, screens: Vec<(isize, i32, i32, i32, i32)>, blur: bool) {
    let link = link.clone();
    let turn = LOOK.fetch_add(1, SeqCst) + 1;
    thread("wallpaper", move || {
        let (mut small, mut accent, mut blurred) = (vec![], None, vec![]);
        for (id, x, y, w, h) in screens {
            let now = os::wallpaper::current(x + w / 2, y + h / 2);
            let k = SMALL / w.max(h).max(1) as f32;
            let p = os::wallpaper::pixels(&now, ((w as f32 * k) as u32).max(1), ((h as f32 * k) as u32).max(1));
            if small.is_empty() {
                accent = smooth_core::color::accent(&p.rgba());
            }
            small.push((id, p));
            if blur {
                let mut p = os::wallpaper::pixels(&now, (w / 8).max(1) as u32, (h / 8).max(1) as u32);
                p.blur(9);
                blurred.push((id, p));
            }
        }
        // Drop the result if a newer check has started.
        if LOOK.load(SeqCst) == turn {
            link.send(Msg::Wallpaper(small, accent, blurred));
        }
    });
}

/// Let the user choose a picture for an app.
pub fn choose_icon(link: &Link, id: String) {
    let link = link.clone();
    thread("icon", move || {
        if let Some(p) = crate::pick::picture() {
            link.send(os::image::load(&p, 16).map_or_else(|e| Msg::Kept(Err(e.message())), |_| Msg::ChosenIcon(id, p)));
        }
    });
}

/// Let the user choose a program that stands in for one of Windows.
pub fn choose_tool(link: &Link, t: Tool) {
    let link = link.clone();
    thread("tool", move || {
        if let Some(p) = crate::pick::program() {
            link.send(Msg::ChosenTool(t, p));
        }
    });
}

/// Write the settings into a file the user chooses.
pub fn keep_settings(link: &Link, cfg: Config) {
    let link = link.clone();
    thread("settings", move || {
        if let Some(p) = crate::pick::settings(true) {
            link.send(Msg::Kept(cfg.save(Path::new(&p)).map_err(|e| e.to_string())));
        }
    });
}
/// Read them from such a file.
pub fn load_settings(link: &Link) {
    let link = link.clone();
    thread("settings", move || {
        if let Some(p) = crate::pick::settings(false) {
            link.send(Msg::Loaded(std::fs::read_to_string(p).ok().and_then(|t| Config::given(&t)).map(Box::new)));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_finds_a_resumed_session_in_an_old_folder() {
        use std::fs::{create_dir, create_dir_all, File};
        use std::io::Write;
        use std::time::{SystemTime, UNIX_EPOCH};

        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("smooth-codex-{}-{now}", std::process::id()));
        create_dir(&root).unwrap();
        let session = |day: &str, at: u64| {
            let dir = root.join(day);
            create_dir_all(&dir).unwrap();
            let mut file = File::options().create(true).append(true).open(dir.join("rollout-test.jsonl")).unwrap();
            writeln!(file, r#"{{"timestamp":{at},"payload":{{"rate_limits":{{"primary":{{"used_percent":25}}}}}}}}"#).unwrap();
            file.set_modified(UNIX_EPOCH + Duration::from_secs(at)).unwrap();
        };
        // The twelve newest files already fill the reader's budget.
        for day in 1..=12 {
            session(&format!("2026/03/{day:02}"), 100 + day);
        }
        session("2025/01/01", 50);
        let before = codex(root.clone(), None);
        session("2025/01/01", 200);
        session("backup/01/01", 300);
        let files = usage::codex_files(&root);
        let after = codex(root.clone(), None);
        let switched = codex(root.clone(), Some(200));
        std::fs::remove_dir_all(root).unwrap();
        assert_eq!(before.unwrap().seen, 112);
        assert_eq!(files.len(), 12);
        assert_eq!(files[0].0, 200);
        assert_eq!(after.unwrap().seen, 200);
        assert!(switched.is_none());
    }

    #[test]
    fn claude_app_file_finds_msix_and_picks_newest() {
        let base = std::env::temp_dir().join(format!("smooth-claude-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let local = base.join("Local");
        let roaming = base.join("Roaming");
        let old = roaming.join("Claude");
        let msix = local.join("Packages").join("Claude_pzs8sxrjxfjjc").join("LocalCache").join("Roaming").join("Claude");
        let other = local.join("Packages").join("Other_abc").join("LocalCache").join("Roaming").join("Claude");
        for d in [&old, &msix, &other] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(old.join("plan-usage-history.json"), "{}").unwrap();
        // Ensure a distinct newer timestamp for the MSIX file.
        std::thread::sleep(std::time::Duration::from_millis(20));
        let expected = msix.join("plan-usage-history.json");
        std::fs::write(&expected, "{}").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(other.join("plan-usage-history.json"), "{}").unwrap();

        let found = claude_app_file_in(Some(&local), Some(&roaming)).map(|(_, p)| p);
        assert_eq!(found, Some(expected));

        let _ = std::fs::remove_dir_all(&base);
    }
    #[test]
    fn looks_at_orca_again_when_it_wrote_something() {
        let f = std::env::temp_dir().join(format!("smooth-orca-{}.json", std::process::id()));
        let used = |used: i64, secs: u64| {
            std::fs::write(&f, format!(r#"{{"series":{{"local|codex|default|weekly":{{"points":[[100,{used},500]]}}}}}}"#)).unwrap();
            orca((std::time::UNIX_EPOCH + Duration::from_secs(secs), f.clone()))[0].windows[0].used
        };
        assert_eq!((used(15, 1), used(20, 1), used(20, 2)), (15.0, 15.0, 20.0));
        let _ = std::fs::remove_file(f);
    }
    #[test]
    fn a_slow_server_holds_up_nobody_else() {
        let pages = Mutex::new(vec![]);
        kept(&pages, "slow", || {
            // While this one is still on its way.
            assert_eq!(kept(&pages, "quick", || Some("b".into())), "b");
            assert_eq!(kept(&pages, "slow", || unreachable!("asked for twice")), "");
            Some("a".into())
        });
        for (url, text) in [("slow", "a"), ("quick", "b")] {
            assert_eq!(kept(&pages, url, || unreachable!("asked for again too soon")), text);
        }
        // Once it is old it is fetched again, and until then the last answer counts.
        pages.lock().unwrap()[0].at = Instant::now().checked_sub(std::time::Duration::from_secs(300));
        let text = kept(&pages, "slow", || {
            assert_eq!(kept(&pages, "slow", || unreachable!("asked for twice")), "a");
            Some("c".into())
        });
        assert_eq!(text, "c");
    }
}

#[cfg(test)]
mod activity_tests {
    use super::*;

    #[test]
    fn codex_reads_complete_events_incrementally() {
        use std::io::Write;
        let path = std::env::temp_dir().join(format!("smooth-activity-{}.jsonl", std::process::id()));
        let mut file = std::fs::File::create_new(&path).unwrap();
        let mut activity = CodexActivity::default();
        let files = || vec![(TaskEnv::Wsl, 100, path.clone())];
        let meta = serde_json::json!({"type":"session_meta","payload":{"id":"sess-1","cwd":"/mnt/d/project/smooth","originator":"codex_cli_rs"}});
        let event = |name: &str| serde_json::json!({"type":"event_msg","payload":{"type":name}});
        writeln!(file, "{meta}").unwrap();
        writeln!(file, "{}", event("task_complete")).unwrap();
        write!(file, "{}", event("task_started")).unwrap();
        activity.refresh(files(), 100);
        assert!(activity.finished().is_empty() && activity.tasks().is_empty());
        writeln!(file).unwrap();
        activity.refresh(files(), 101);
        let start = activity.tasks();
        assert_eq!(start.len(), 1);
        assert_eq!(start[0].project, "smooth");
        assert_eq!(start[0].env, TaskEnv::Wsl);
        assert_eq!(start[0].key, "codex:wsl:sess-1");
        writeln!(file, "{}", event("token_count")).unwrap();
        activity.refresh(files(), 102);
        assert_eq!(activity.tasks(), start);
        writeln!(file, "{}", event("exec_approval_request")).unwrap();
        activity.refresh(files(), 103);
        assert_eq!(activity.tasks()[0].phase, TaskPhase::Waiting);
        assert_eq!(activity.newly_waiting().len(), 1);
        writeln!(file, "{}", event("turn_aborted")).unwrap();
        activity.refresh(files(), 104);
        assert_eq!(activity.finished().len(), 1);
        assert_eq!(activity.finished()[0].phase, TaskPhase::Aborted);
        assert!(activity.tasks().is_empty());
        writeln!(file, "{}", event("task_started")).unwrap();
        activity.refresh(files(), 105);
        writeln!(file, "{}", event("task_complete")).unwrap();
        activity.refresh(files(), 106);
        assert_eq!(activity.finished().len(), 1);
        assert_eq!(activity.finished()[0].phase, TaskPhase::Done);
        assert!(activity.tasks().is_empty());
        activity.refresh(files(), 107);
        assert!(activity.finished().is_empty());
        writeln!(file, "{}", event("task_started")).unwrap();
        activity.refresh(files(), 108);
        activity.refresh(files(), 1001);
        assert!(activity.tasks().is_empty());
        drop(file);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn codex_tasks_keep_their_identity_as_files_change_order() {
        let a = std::env::temp_dir().join(format!("smooth-first-{}.jsonl", std::process::id()));
        let b = a.with_extension("other");
        let event = |name: &str| format!("{}\n", serde_json::json!({"type":"event_msg","payload":{"type":name}}));
        let start = event("task_started");
        std::fs::write(&a, &start).unwrap();
        std::fs::write(&b, &start).unwrap();
        let mut activity = CodexActivity::default();
        activity.refresh(vec![(TaskEnv::Windows, 100, a.clone()), (TaskEnv::Wsl, 100, b.clone())], 100);
        let both = activity.tasks();
        assert_eq!(both.len(), 2);
        assert_ne!(both[0].key, both[1].key);
        std::fs::write(&a, start + &event("task_complete")).unwrap();
        activity.refresh(vec![(TaskEnv::Wsl, 100, b.clone()), (TaskEnv::Windows, 101, a.clone())], 101);
        assert_eq!(activity.tasks(), [both[1].clone()]);
        assert_eq!(activity.finished().len(), 1);
        std::fs::remove_file(a).unwrap();
        std::fs::remove_file(b).unwrap();
    }

    #[test]
    fn agy_activity_tracks_waiting_and_completion_transitions() {
        let mut activity = AgyActivity::default();
        let row = |status: &str, waiting: bool| AgyRow {
            id: "conv-1".into(),
            title: "规划访谈".into(),
            workspace_uris: r#"["file:///mnt/d/project/smooth"]"#.into(),
            status: status.into(),
            parent_id: String::new(),
            killed: false,
            last_modified: "2027-01-02 03:40:01+00:00".into(),
            waiting,
        };
        activity.apply_rows(vec![row("CASCADE_RUN_STATUS_RUNNING", false)], TaskEnv::Wsl, 1_798_861_205);
        assert_eq!(activity.tasks().len(), 1);
        assert_eq!(activity.tasks()[0].phase, TaskPhase::Working);
        assert!(activity.newly_waiting().is_empty());

        activity.apply_rows(vec![row("CASCADE_RUN_STATUS_RUNNING", true)], TaskEnv::Wsl, 1_798_861_210);
        assert_eq!(activity.tasks()[0].phase, TaskPhase::Waiting);
        assert_eq!(activity.newly_waiting().len(), 1);

        activity.apply_rows(vec![row("CASCADE_RUN_STATUS_IDLE", false)], TaskEnv::Wsl, 1_798_861_220);
        assert!(activity.tasks().is_empty());
        assert_eq!(activity.finished().len(), 1);
        assert_eq!(activity.finished()[0].phase, TaskPhase::Done);
    }
}
