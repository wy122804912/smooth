//! Quick settings: what the status island grows into.
use super::bar::{battery_color, battery_glyph, device_color, device_glyph, net_glyph, percent, volume_glyph};
use crate::state::*;
use crate::ui::*;
use smooth_core::config::{Theme, Tile};
use smooth_core::i18n::{pair, tr};
use smooth_core::{rect, Rect};
use smooth_platform::drives::Drive;
use smooth_platform::net::{Bluetooth, BtAction, Net, Wifi};
use smooth_platform::power::Mode;
use smooth_platform::vpn;
use std::rc::Rc;

const W: f32 = 384.0;
const PAD: f32 = 16.0;
const TRAY_COLS: usize = 8;
/// Where Windows has its Bluetooth devices, and pairs new ones.
const DEVICES: &str = "ms-settings:bluetooth";

/// The icons in the quick settings themselves.
fn tray(st: &State) -> Vec<usize> {
    if st.cfg.bar.tray_arrow {
        vec![]
    } else {
        st.tray_icons()
    }
}
#[derive(Debug, PartialEq)]
enum TrayRow<'a> {
    Missing(&'a str),
    Received(usize),
}

/// A pin can belong to an app that is not running. Only report what the tray actually received.
fn every_tray(st: &State) -> Vec<TrayRow<'_>> {
    let bar = &st.cfg.bar;
    let absent = bar.tray_pins.iter().filter(|k| !st.tray.iter().any(|i| i.pin_key == **k)).map(|k| TrayRow::Missing(k));
    let visible = st.tray_icons().into_iter().map(TrayRow::Received);
    let other = st.tray.iter().enumerate().filter(|(_, i)| !i.of_windows() && (!i.available() || bar.tray_hidden.contains(&i.pin_key))).map(|(i, _)| TrayRow::Received(i));
    absent.chain(visible).chain(other).collect()
}

fn pin_name(key: &str) -> &str {
    if let Some(id) = key.strip_prefix("guid:") {
        return id;
    }
    let name = key.strip_prefix("app:").or_else(|| key.strip_prefix("class:")).unwrap_or(key);
    name.rsplit_once(':').map_or(name, |(app, _)| app)
}

fn tray_status(st: &State, item: &TrayRow<'_>) -> Option<&'static str> {
    match item {
        TrayRow::Missing(_) => Some("Pinned icon not reported"),
        TrayRow::Received(i) if st.tray[*i].hidden => Some("Hidden by app"),
        TrayRow::Received(i) if st.cfg.bar.tray_hidden.contains(&st.tray[*i].pin_key) => Some("Hidden"),
        TrayRow::Received(i) if st.tray[*i].blank() => Some("Blank icon"),
        _ => None,
    }
}

fn tray_label(st: &State, i: usize) -> String {
    let tip = &st.tray[i].tip;
    if tip.is_empty() {
        tr("App in the background").to_string()
    } else {
        tip.replace(['\r', '\n'], " ")
    }
}

pub(super) fn toggle_pin(key: String) -> Act {
    Act::Set(Rc::new(move |cfg| cfg.bar.toggle_tray_pin(&key)))
}

pub(super) fn toggle_hidden(key: String) -> Act {
    Act::Set(Rc::new(move |cfg| cfg.bar.toggle_tray_hidden(&key)))
}

pub(super) fn tray_icon(ui: &mut Ui, i: usize, q: Rect) {
    let (tip, key) = (tray_label(ui.st, i), ui.st.tray[i].pin_key.clone());
    if ui.st.tray_drag.as_ref().is_some_and(|d| d.key == key) {
        // It hangs on the pointer, and this is where it would go.
        ui.p.fill(q.center(26.0, 26.0), 9.0, ui.c.track);
    } else {
        ui.picture(&IconRef::File(format!("tray:{i}")), q.center(16.0, 16.0));
    }
    let s = ui.spot(q, &tip, 11.0, Act::Tray(i));
    s.alt = Act::TrayMenu(i);
    s.tip = Some(tip);
    s.drag = Some(key);
}
fn tray_rows(ui: &mut Ui, a: &mut Rect, icons: &[usize], cols: usize) {
    for row in icons.chunks(cols) {
        for (i, r) in row.iter().zip(a.cut_top(42.0).columns(cols, 0.0)) {
            tray_icon(ui, *i, r.center(38.0, 38.0));
        }
    }
}
/// How many of `n` stand next to each other behind the arrow: one row, or a block that is wider than high with as few gaps as can be.
fn across(n: usize) -> usize {
    if n <= 5 {
        return n.max(1);
    }
    (3..=6usize).filter(|c| (2..*c).contains(&n.div_ceil(*c))).min_by_key(|c| (n.next_multiple_of(*c) - n, n.div_ceil(*c))).unwrap_or(6)
}
#[test]
fn icons_behind_the_arrow_take_no_more_room_than_they_need() {
    let shape = |n: usize| (across(n), n.div_ceil(across(n)));
    assert_eq!([0, 1, 5, 6, 7, 11, 16, 20, 40].map(shape), [(1, 0), (1, 1), (5, 1), (3, 2), (4, 2), (6, 2), (6, 3), (5, 4), (6, 7)]);
    assert!((6..25).all(|n| n % across(n) != 1), "none is alone in the last row");
}
#[test]
fn tray_diagnostics_distinguish_missing_blank_and_both_kinds_of_hidden() {
    let look = smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
    let mut st = State::new(Default::default(), look);
    st.cfg.general.replace_taskbar = true;
    st.cfg.bar.tray_arrow = false;
    assert!(foot_height(&st, W - 2. * PAD) > 36.0, "refresh stays accessible even before the first icon arrives");
    let icon = |key: &str, hidden, alpha: Option<u8>| {
        let mut i = smooth_platform::tray::Icon::default();
        i.pin_key = key.to_string();
        i.hidden = hidden;
        i.image = alpha.map(|a| smooth_platform::image::Pixels { w: 1, h: 1, bgra: vec![0, 0, 0, a] }.into());
        i
    };
    st.tray = vec![icon("normal", false, Some(255)), icon("blank", false, Some(0)), icon("hidden", false, Some(255)), icon("suppressed", true, None), icon("empty", false, None)];
    st.cfg.bar.tray_hidden = vec!["hidden".into()];
    st.cfg.bar.tray_pins = vec!["app:chat:7".into(), "blank".into(), "suppressed".into()];
    let rows = every_tray(&st);
    assert_eq!(rows[0], TrayRow::Missing("app:chat:7"));
    assert_eq!(pin_name("app:chat:7"), "chat");
    assert_eq!(
        rows.iter().map(|row| tray_status(&st, row)).collect::<Vec<_>>(),
        [Some("Pinned icon not reported"), None, Some("Blank icon"), Some("Hidden"), Some("Hidden by app"), Some("Blank icon")]
    );
    st.tray.push(icon("app:chat:7", false, Some(255)));
    assert!(!every_tray(&st).iter().any(|r| matches!(r, TrayRow::Missing(_))));
}
pub fn tray_size(st: &State, ctx: Ctx) -> (f32, f32) {
    let n = super::bar::other_tray(st, ctx).len().max(1);
    (across(n) as f32 * 42.0 + 14.0, n.div_ceil(across(n)) as f32 * 42.0 + 14.0)
}
pub fn tray_panel(ui: &mut Ui) {
    let icons = super::bar::other_tray(ui.st, ui.ctx);
    let mut a = ui.p.area().inset(7.0, 7.0);
    tray_rows(ui, &mut a, &icons, across(icons.len()));
}
fn brightness(st: &State, ctx: Ctx) -> Option<&smooth_platform::power::Screen> {
    let all = || st.screens.first().filter(|_| st.cfg.quick.all_screens);
    st.screens.iter().find(|s| s.monitor == ctx.monitor).or_else(all)
}

#[test]
fn brightness_never_controls_a_different_screen() {
    let look = smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
    let mut st = State::new(Default::default(), look);
    let ctx = Ctx { fit: Default::default(), apps: 10, monitor: 1, w: 1920.0, h: 1080.0 };
    st.screens.push(smooth_platform::power::Screen { monitor: 2, level: 0.5 });
    assert!(brightness(&st, ctx).is_none());
    st.screens.push(smooth_platform::power::Screen { monitor: 1, level: 0.3 });
    assert_eq!(brightness(&st, ctx).unwrap().level, 0.3);
    // Unless it is there for all of them.
    st.screens.pop();
    st.cfg.quick.all_screens = true;
    assert_eq!(brightness(&st, ctx).unwrap().level, 0.5);
}

#[test]
fn one_click_does_not_cut_the_connection() {
    let look = smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
    let mut st = State::new(Default::default(), look);
    let net = |ssid: &str, connected| Wifi { ssid: ssid.into(), secure: true, known: connected, connected, ..Default::default() };
    let (home, other) = (net("home", true), net("other", false));
    assert!(matches!(click(&st, &home), Some(Act::Network(s)) if s == "home"));
    assert!(matches!(click(&st, &other), Some(Act::Connect(s, true)) if s == "other"));
    st.wifi_open = Some("home".into());
    assert!(opened(&st, &home) && !opened(&st, &other));
    st.net.joining = Some("other".into());
    assert!(click(&st, &other).is_none());

    // A password is hidden until somebody wants to see it, and nothing else ever is.
    assert!(st.masked(Field::WifiPassword) && !st.masked(Field::Search));
    st.wifi_show = true;
    assert!(!st.masked(Field::WifiPassword));

    // One that could not be joined can be forgotten, if there is something to forget.
    (st.net.joining, st.net.failed) = (None, Some("other".into()));
    assert!(!opened(&st, &other));
    let saved = Wifi { known: true, ..other };
    assert!(opened(&st, &saved));
    st.net.joining = Some("other".into());
    assert!(!opened(&st, &saved));
}

/// How tiles look and what they are called.
pub fn tile(t: Tile) -> (char, &'static str) {
    match t {
        Tile::Network => (g::WIFI[4], tr("Network")),
        Tile::Bluetooth => (g::BLUETOOTH, "Bluetooth"),
        Tile::Sound => (g::SPEAKER, tr("Sound")),
        Tile::Power => (g::SPEED, tr("Power")),
        Tile::Vpn => (g::VPN, "VPN"),
        Tile::Quiet => (g::BELL, tr("Do not disturb")),
        Tile::Focus => (g::FOCUS, tr("Focus")),
        Tile::Theme => (g::BRUSH, tr("Theme")),
        Tile::Screenshot => (g::PICTURE, tr("Screenshot")),
        Tile::ColourPicker => (g::PICKER, tr("Colour picker")),
        Tile::NightLight => (g::NIGHT, tr("Night light")),
        Tile::DarkMode => (g::CONTRAST, tr("Dark mode")),
        Tile::Airplane => (g::AIRPLANE, tr("Airplane mode")),
        Tile::Hotspot => (g::HOTSPOT, tr("Hotspot")),
        Tile::BatterySaver => (g::LEAF, tr("Battery saver")),
        Tile::Microphones => (g::MIC_OFF, tr("Mute microphones")),
        Tile::Cast => (g::CAST, tr("Cast")),
        Tile::Project => (g::SCREEN, tr("Project")),
        Tile::Accessibility => (g::ACCESS, tr("Accessibility")),
    }
}
/// Where a right click leads: to the page Windows has for it, or else to the list of tiles.
fn page(t: Tile) -> Act {
    let page = match t {
        Tile::Network => "ms-settings:network",
        Tile::Bluetooth => DEVICES,
        Tile::Sound | Tile::Microphones => "ms-settings:sound",
        Tile::Power => "ms-settings:powersleep",
        Tile::Vpn => vpn::PAGE,
        Tile::NightLight => "ms-settings:nightlight",
        Tile::DarkMode => "ms-settings:personalization-colors",
        Tile::Airplane => smooth_platform::net::AIRPLANE_PAGE,
        Tile::Hotspot => smooth_platform::hotspot::PAGE,
        Tile::BatterySaver => "ms-settings:batterysaver",
        Tile::Project => "ms-settings:display",
        Tile::Accessibility => "ms-settings:easeofaccess",
        _ => return Act::Open(What::Settings(Page::Quick)),
    };
    Act::Url(page.into())
}
/// Whether this computer has any use for it.
pub fn useful(st: &State, t: Tile) -> bool {
    t != Tile::BatterySaver || st.battery.is_some()
}
/// Those of one kind that are shown, in their order.
fn tiles(st: &State, wide: bool) -> Vec<Tile> {
    st.cfg.quick.tiles.iter().copied().filter(|t| t.wide() == wide && useful(st, *t)).collect()
}
const WIDE: (usize, f32) = (2, 62.0);
const SMALL: (usize, f32) = (4, 66.0);
/// What so many tiles take up, with the gap below them.
fn tiles_height(n: usize, (cols, h): (usize, f32)) -> f32 {
    match n.div_ceil(cols) {
        0 => 0.0,
        rows => rows as f32 * (h + 8.0) + 4.0,
    }
}
fn small_height(st: &State) -> f32 {
    let h = tiles_height(tiles(st, false).len(), SMALL);
    // The mixer takes their place, and has to fit into it.
    if st.mixer {
        h.max(tiles_height(8, SMALL))
    } else {
        h
    }
}

/// The drives that can be pulled out. With more of them there would be no room for the rest.
fn drives(st: &State) -> &[Drive] {
    let n = if st.cfg.quick.drives { st.drives.len().min(4) } else { 0 };
    &st.drives[..n]
}
fn drives_height(st: &State) -> f32 {
    drives(st).len() as f32 * 54.0
}
/// The icons in the background, and the last row.
fn tray_cols(width: f32) -> usize {
    ((width / 40.).floor() as usize).clamp(1, TRAY_COLS)
}
fn foot_height(st: &State, width: f32) -> f32 {
    match tray(st).len().div_ceil(tray_cols(width)) {
        0 if st.cfg.bar.tray_arrow || !st.cfg.general.replace_taskbar => 36.0,
        rows => 28.0 + rows as f32 * 42.0 + 8.0 + 36.0,
    }
}

pub fn size(st: &State, ctx: Ctx, q: Quick) -> (f32, f32) {
    let h = match q {
        Quick::Main => {
            let sliders = 1.0 + brightness(st, ctx).is_some() as u8 as f32;
            PAD * 2.0 + tiles_height(tiles(st, true).len(), WIDE) + sliders * 48.0 + small_height(st) + drives_height(st) + foot_height(st, (ctx.w - 16.).min(W) - 2. * PAD)
        }
        Quick::Keys => PAD * 2.0 + 48.0 + crate::keypad::HEIGHT,
        Quick::Wifi | Quick::Bluetooth => 440.0,
        Quick::Vpn => (PAD * 2.0 + 48.0 + (st.net.vpns.len() as f32 * 48.0).max(150.0) + 46.0).min(440.0),
        Quick::Tray => (PAD * 2.0 + 48.0 + every_tray(st).len().max(1) as f32 * 46.0).min(500.0),
        Quick::Sound => (PAD * 2.0 + 48.0 + 28.0 + st.sound.devices.len() as f32 * 44.0 + 44.0 + session_height(st)).min(620.0),
        Quick::Power => {
            let above = if st.battery.is_some() { 76.0 } else { 0.0 } + if st.mode.is_some() { 28.0 + 40.0 + 12.0 } else { 0.0 };
            PAD * 2.0 + 48.0 + above + 28.0 + (st.plans.len() as f32 * 42.0).min(260.0) + 44.0
        }
    };
    (W.min((ctx.w - 16.0).max(1.0)), h.min(ctx.h - 24.0))
}

pub fn draw(ui: &mut Ui, q: Quick) {
    let a = ui.p.area().inset(PAD, PAD);
    match q {
        Quick::Main => main(ui, a),
        Quick::Keys => {
            let mut a = a;
            head(ui, &mut a, tr("Shortcuts"), None);
            ui.out.body = Some((a, crate::keypad::HEIGHT));
        }
        Quick::Tray => {
            let mut a = a;
            let mut header = a.cut_top(48.0);
            let refresh = header.cut_right(36.0).cut_top(36.0);
            head(ui, &mut header, tr("Show on the bar"), None);
            ui.icon_button(refresh, g::REFRESH, tr("Refresh"), Act::RefreshTray);
            let n = every_tray(ui.st).len();
            if n == 0 {
                ui.center(tr("No tray icons"), a, 13.0, 400, ui.c.dim);
            } else {
                ui.out.body = Some((a, n as f32 * 46.0));
            }
        }
        Quick::Wifi => wifi(ui, a),
        Quick::Bluetooth => bluetooth(ui, a),
        Quick::Vpn => {
            let mut a = a;
            head(ui, &mut a, "VPN", None);
            ui.button(a.cut_bottom(36.0), Some(g::SETTINGS), tr("Windows settings"), Kind::Normal, page(Tile::Vpn));
            a.cut_bottom(10.0);
            let n = ui.st.net.vpns.len();
            if n == 0 {
                ui.empty(a, g::VPN, tr("No VPN is set up"), "");
            } else {
                ui.out.body = Some((a, n as f32 * 48.0));
            }
        }
        Quick::Sound => {
            let mut a = a;
            head(ui, &mut a, tr("Sound"), None);
            let st = ui.st;
            ui.out.body = Some((a, 28.0 + st.sound.devices.len() as f32 * 44.0 + 44.0 + session_height(st)));
        }
        Quick::Power => power(ui, a),
    }
}

fn head(ui: &mut Ui, a: &mut Rect, title: &str, switch: Option<(bool, Act)>) {
    let mut h = a.cut_top(36.0);
    a.cut_top(12.0);
    ui.icon_button(h.cut_left(34.0).center(32.0, 32.0), g::BACK, tr("Back"), Act::Open(What::Quick(Quick::Main)));
    h.cut_left(8.0);
    if let Some((on, act)) = switch {
        ui.toggle(h.cut_right(46.0), 0.0, 12.0, on, title, act);
    }
    ui.text(title, h, 15.0, 600, ui.c.text);
}

/// A wide tile: the left part switches, the arrow leads further.
#[allow(clippy::too_many_arguments)]
fn wide(ui: &mut Ui, r: Rect, t: Tile, glyph: char, title: &str, sub: &str, on: bool, act: Act, more: Option<Act>) {
    let c = ui.c;
    if on {
        ui.chosen(r, 17.0, 0.24);
    } else {
        ui.plate(r, 17.0, c.card);
    }
    // Some have nothing to switch and only lead further.
    let role = if matches!(act, Act::Open(_) | Act::Url(_)) { Role::Button } else { Role::Toggle(on) };
    let s = ui.spot(r, &pair(title, sub), 17.0, act);
    s.role = role;
    s.alt = page(t);
    let mut a = r.inset(11.0, 0.0);
    let i = a.cut_left(36.0).center(36.0, 36.0);
    ui.p.circle(i.cx(), i.cy(), 18.0, if on { c.accent } else { c.track });
    ui.p.icon(glyph, i, 16.0, if on { c.on_accent } else { c.text });
    a.cut_left(10.0);
    if let Some(m) = more {
        let b = a.cut_right(22.0);
        ui.p.icon(g::RIGHT, b, 11.0, c.dim);
        ui.spot(rect(b.x - 6.0, r.y, r.right() - b.x + 6.0, r.h), &pair(title, tr("more")), 17.0, m);
    }
    ui.text(title, rect(a.x, a.cy() - 18.0, a.w, 18.0), 13.0, 600, c.text);
    ui.text(sub, rect(a.x, a.cy() + 1.0, a.w, 16.0), 11.5, 400, c.dim);
}

fn small(ui: &mut Ui, r: Rect, t: Tile, glyph: char, label: &str, on: Option<bool>, act: Act) {
    let c = ui.c;
    let lit = on == Some(true);
    if lit {
        ui.p.fill(r, 15.0, c.accent);
    } else {
        ui.plate(r, 15.0, c.card);
    }
    ui.p.icon(glyph, rect(r.x, r.y + 9.0, r.w, 24.0), 17.0, if lit { c.on_accent } else { c.text });
    let name = rect(r.x + 2.0, r.bottom() - 25.0, r.w - 4.0, 16.0);
    // The same name as in the settings, or a shorter one where a language has no room for it.
    let short = if label == tr("Do not disturb") && ui.p.measure(label, 10.8, 400) > name.w { tr("Quiet") } else { label };
    // Some languages need a little more room. Smaller letters are a little wider in proportion.
    let size = (10.8 * (name.w - 1.0) / ui.p.measure(short, 10.8, 400)).clamp(9.6, 10.8);
    ui.center(short, name, size, 400, if lit { c.on_accent } else { c.dim });
    let s = ui.spot(r, label, 15.0, act);
    s.alt = page(t);
    if let Some(v) = on {
        s.role = Role::Toggle(v);
    }
}

pub fn mode_name(m: Mode) -> &'static str {
    match m {
        Mode::Efficiency => tr("Efficiency"),
        Mode::Balanced => tr("Balanced"),
        Mode::Performance => tr("Performance"),
    }
}

fn wide_tile(ui: &mut Ui, r: Rect, t: Tile) {
    let st = ui.st;
    let n = &st.net;
    let open = |q: Quick| Act::Open(What::Quick(q));
    match t {
        Tile::Network => {
            let wifi_name = n.wifi_name.as_deref().filter(|s| !s.is_empty());
            let name = wifi_name.or_else(|| (!n.name.is_empty()).then_some(n.name.as_str())).unwrap_or(tr("Not connected"));
            match n.wifi {
                Some(on) if n.wireless || wifi_name.is_some() || n.name.is_empty() => {
                    let glyph = if on {
                        if n.wireless {
                            net_glyph(st)
                        } else {
                            g::WIFI[n.bars.min(4) as usize]
                        }
                    } else {
                        g::WIFI[0]
                    };
                    wide(ui, r, t, glyph, "Wi-Fi", if on { name } else { tr("Off") }, on, Act::Wifi(!on), Some(open(Quick::Wifi)))
                }
                w => {
                    let act = if w.is_some() { open(Quick::Wifi) } else { page(t) };
                    wide(ui, r, t, net_glyph(st), tr("Network"), name, n.online, act, w.map(|_| open(Quick::Wifi)))
                }
            }
        }
        Tile::Bluetooth => {
            let on = n.bluetooth.unwrap_or(false);
            // Of several the one that needs charging first.
            let device = n.devices.iter().filter(|d| d.connected).min_by_key(|d| d.battery.unwrap_or(u8::MAX));
            let device = device.map(|d| d.battery.map_or(d.name.clone(), |v| format!("{} · {}", smooth_core::i18n::percent(v), d.name)));
            let sub = match &device {
                _ if n.bluetooth.is_none() => tr("Not available"),
                _ if !on => tr("Off"),
                Some(d) => d,
                None => tr("On"),
            };
            wide(ui, r, t, g::BLUETOOTH, "Bluetooth", sub, on, Act::Bluetooth(!on), n.bluetooth.map(|_| open(Quick::Bluetooth)));
        }
        Tile::Sound => {
            let out = st.sound.devices.iter().find(|d| d.id == st.sound.device);
            let glyph = if out.is_some_and(|d| d.headphones) { g::HEADPHONES } else { g::SPEAKER };
            wide(ui, r, t, glyph, tr("Sound"), out.map_or(tr("No output"), |d| &d.name), !st.sound.muted && out.is_some(), Act::Mute, Some(open(Quick::Sound)));
        }
        Tile::Power => {
            let plan = st.mode.map(mode_name).or(st.plans.iter().find(|p| p.active).map(|p| p.name.as_str())).unwrap_or("");
            let saver = st.battery.is_some_and(|b| b.saver) || st.mode == Some(Mode::Efficiency);
            wide(ui, r, t, if saver { g::LEAF } else { g::SPEED }, tr("Power"), plan, saver, open(Quick::Power), Some(open(Quick::Power)));
        }
        Tile::Vpn => {
            let on = n.vpns.iter().find(|v| v.connected);
            let sub = match &n.dialing {
                Some((_, connect)) => under_way(*connect),
                None => on.map_or(tr("Not connected"), |v| &v.name),
            };
            wide(ui, r, t, g::VPN, "VPN", sub, on.is_some(), dial(st), Some(open(Quick::Vpn)));
        }
        _ => {}
    }
}

fn small_tile(ui: &mut Ui, r: Rect, t: Tile) {
    let (st, dark) = (ui.st, ui.c.dark);
    let (mut glyph, mut name) = tile(t);
    let (on, act) = match t {
        Tile::Quiet => (Some(st.cfg.alerts.do_not_disturb), Act::Set(Rc::new(|c| c.alerts.do_not_disturb ^= true))),
        Tile::Focus => {
            let on = st.timer.as_ref().is_some_and(|t| t.focus);
            (Some(on), if on { Act::TimerStop } else { Act::Focus })
        }
        Tile::Theme => {
            name = if dark { tr("Dark") } else { tr("Light") };
            (Some(dark), Act::Set(Rc::new(move |c| c.look.theme = if dark { Theme::Light } else { Theme::Dark })))
        }
        Tile::Screenshot => (None, Act::Url("ms-screenclip:".into())),
        Tile::ColourPicker => (None, Act::ColorPicker),
        Tile::NightLight => (st.night, st.night.map_or(page(t), |on| Act::Night(!on))),
        Tile::DarkMode => (Some(st.all_dark), Act::AllDark(!st.all_dark)),
        Tile::Airplane => (st.net.airplane, st.net.airplane.map_or(page(t), |on| Act::Airplane(!on))),
        Tile::Hotspot => (st.net.hotspot, st.net.hotspot.map_or(page(t), |on| Act::Hotspot(!on))),
        // Windows lets nobody else switch it.
        Tile::BatterySaver => (st.battery.map(|b| b.saver), page(t)),
        Tile::Microphones => {
            let quiet = st.sound.quiet == Some(true);
            (glyph, name) = if quiet { (g::MIC_OFF, tr("Muted")) } else { (g::MIC, tr("Microphone")) };
            (st.sound.quiet, st.sound.quiet.map_or(page(t), |on| Act::Quiet(!on)))
        }
        Tile::Cast => (None, Act::Url("ms-settings-connectabledevices:devicediscovery".into())),
        Tile::Project => (None, Act::Url(smooth_platform::util::system("DisplaySwitch.exe"))),
        Tile::Accessibility => (None, page(t)),
        _ => return,
    };
    small(ui, r, t, glyph, name, on, act);
}

fn small_tiles(ui: &mut Ui, mut a: Rect) {
    for row in tiles(ui.st, false).chunks(SMALL.0) {
        for (t, r) in row.iter().zip(a.cut_top(SMALL.1).columns(SMALL.0, 8.0)) {
            small_tile(ui, r, *t);
        }
        a.cut_top(8.0);
    }
}

/// What a slider is set to, at its end. The filled part may reach into the text, which changes its colour there.
fn level(ui: &mut Ui, r: Rect, v: f32, text: &str) {
    if !ui.st.cfg.quick.percent {
        return;
    }
    let (mut rest, c) = (r, ui.c);
    let full = rest.cut_left(r.h + (r.w - r.h) * v.clamp(0.0, 1.0));
    for (part, ink) in [(full, c.on_accent), (rest, c.text)] {
        ui.p.clip(part);
        ui.right(text, r.inset(14.0, 0.0), 12.5, 600, ink);
        ui.p.unclip();
    }
}

fn main(ui: &mut Ui, mut a: Rect) {
    let mut foot = a.cut_bottom(36.);
    let (st, c) = (ui.st, ui.c);
    let all = tiles(st, true);
    let mut area = a.cut_top(tiles_height(all.len(), WIDE));
    for row in all.chunks(WIDE.0) {
        // One without a neighbour has the row for itself.
        for (t, r) in row.iter().zip(area.cut_top(WIDE.1).columns(row.len(), 8.0)) {
            wide_tile(ui, r, *t);
        }
        area.cut_top(8.0);
    }
    if let Some(s) = brightness(st, ui.ctx) {
        let r = a.cut_top(38.0);
        ui.slider(r, s.level, Some(g::SUN), tr("Brightness"), Slide::Brightness(s.monitor));
        level(ui, r, s.level, &percent(s.level));
        a.cut_top(10.0);
    }
    let mut volume = a.cut_top(38.0);
    let button = volume.cut_right(38.0);
    volume.cut_right(6.0);
    let loud = if st.sound.muted { 0.0 } else { st.sound.volume };
    ui.slider(volume, loud, Some(volume_glyph(st)), tr("Volume"), Slide::Volume).alt = Act::Open(What::Quick(Quick::Sound));
    level(ui, volume, loud, &if st.sound.muted { tr("Muted").to_string() } else { percent(loud) });
    a.cut_top(10.0);

    let label = tr("Volume mixer");
    let toggle = ui.icon_button(button, if st.mixer { g::UP } else { g::DOWN }, label, Act::Mixer);
    toggle.role = Role::Toggle(st.mixer);
    toggle.tip = Some(label.into());

    // Use the tile area so the volume control and the tray stay under the pointer.
    let all = small_height(st);
    let mut area = a.cut_top(all.min((a.h - drives_height(st) - foot_height(st, a.w) + 36.0).max(SMALL.1)));
    if st.mixer {
        ui.text(label, area.cut_top(28.0).inset(4.0, 0.0), 12.5, 600, c.dim);
        area.cut_bottom(12.0);
        ui.out.body = Some((area, session_height(st)));
    } else if area.h < all - 1.0 {
        // A low screen has no room for all of them at once.
        area.cut_bottom(8.0);
        ui.out.body = Some((area, all - 12.0));
    } else {
        small_tiles(ui, area);
    }
    for d in drives(st) {
        drive(ui, a.cut_top(46.0), d);
        a.cut_top(8.0);
    }
    let icons = tray(st);
    if !icons.is_empty() || (!st.cfg.bar.tray_arrow && st.cfg.general.replace_taskbar) {
        let mut heading = a.cut_top(28.0).inset(4.0, 0.0);
        let label = tr("Tray icons");
        let width = (ui.p.measure(label, 13.0, 600) + 40.0).min(heading.w * 0.5);
        ui.button(heading.cut_right(width), Some(g::PIN), label, Kind::Normal, Act::Open(What::Quick(Quick::Tray)));
        ui.icon_button(heading.cut_right(34.0), g::REFRESH, tr("Refresh"), Act::RefreshTray);
        ui.text(&format!("{} · {}", tr("In the background"), icons.len()), heading, 12.5, 600, c.dim);
        let cols = tray_cols(a.w);
        let visible = icons.len().min(cols * ((a.h / 42.) as usize));
        tray_rows(ui, &mut a, &icons[..visible], cols);
        a.cut_top(8.0);
    }

    ui.icon_button(foot.cut_right(36.0), g::POWER, tr("Power"), Act::Open(What::Menu(Menu::Power)));
    ui.icon_button(foot.cut_right(36.0), g::SETTINGS, tr("Settings"), Act::Open(What::Settings(Page::General)));
    ui.icon_button(foot.cut_right(36.0), g::LOCK, tr("Lock"), Act::Session(Session::Lock));
    ui.icon_button(foot.cut_right(36.0), g::KEYBOARD, tr("Shortcuts"), Act::Open(What::Quick(Quick::Keys)));
    if let Some(b) = &st.battery {
        ui.p.icon(battery_glyph(b), foot.cut_left(24.0), 18.0, battery_color(b, &c, c.text));
        foot.cut_left(6.0);
        let left = b.minutes.map(|m| format!(" · {}", smooth_core::i18n::span(m as i64 * 60))).unwrap_or_default();
        let text = smooth_core::i18n::percent(b.percent) + &left;
        let w = ui.p.measure(&text, 12.5, 400) + 2.0;
        ui.text(&text, foot.cut_left(w), 12.5, 400, c.dim);
        foot.cut_left(14.0);
    }
    if let Some(m) = st.in_use.microphone.first() {
        ui.p.icon(g::MIC, foot.cut_left(20.0), 14.0, c.warn);
        foot.cut_left(6.0);
        let name = st.app_name(m);
        let whole = tr("{} is listening").replace("{}", &name);
        // Next to the battery there is often only room for the name.
        ui.text(if ui.p.measure(&whole, 12.5, 400) <= foot.w { &whole } else { &name }, foot, 12.5, 400, c.dim);
    }
}

/// A click opens it, the button lets go of it.
fn drive(ui: &mut Ui, r: Rect, d: &Drive) {
    let c = ui.c;
    let (name, going) = (d.name(), ui.st.ejecting.contains(&d.number));
    let free = || d.free().map(|n| tr("{} free").replace("{}", &bytes(n))).unwrap_or_default();
    let sub = if going { tr("Ejecting…").into() } else { free() };
    ui.card(r);
    let mut q = r.inset(14.0, 0.0);
    ui.p.icon(g::USB, q.cut_left(20.0), 16.0, c.text);
    q.cut_left(12.0);
    let label = tr("Eject");
    let b = q.cut_right(ui.p.measure(label, 12.0, 600) + 24.0);
    let b = b.center(b.w, 28.0);
    q.cut_right(8.0);
    ui.text(&name, if sub.is_empty() { q } else { rect(q.x, q.y + 5.0, q.w, 19.0) }, 13.0, 600, c.text);
    ui.text(&sub, rect(q.x, q.y + 23.0, q.w, 16.0), 11.5, 400, c.dim);
    if let Some(first) = d.disks.first().filter(|_| !going) {
        ui.spot(r, &name, 16.0, Act::Url(format!("{}:\\", first.letter))).detail = sub;
        ui.plate(b, 10.0, c.track);
        ui.center(label, b, 12.0, 600, c.text);
        ui.spot(b, &pair(label, name), 10.0, Act::Eject(d.number));
    }
}

/// What the battery is doing, in words.
pub fn battery(b: &smooth_platform::power::Battery) -> String {
    if b.charging {
        tr("Charging").to_string()
    } else if b.plugged {
        tr("Plugged in").to_string()
    } else {
        b.minutes.map_or(tr("On battery").to_string(), |m| tr("{} left").replace("{}", &smooth_core::i18n::span(m as i64 * 60)))
    }
}

fn wifi(ui: &mut Ui, mut a: Rect) {
    let st = ui.st;
    let on = st.net.wifi.unwrap_or(false);
    head(ui, &mut a, "Wi-Fi", st.net.wifi.map(|on| (on, Act::Wifi(!on))));
    let mut foot = a.cut_bottom(36.0);
    if on {
        let refresh = foot.cut_left(132.0);
        foot.cut_left(8.0);
        if st.net.scanning {
            ui.button(refresh, None, tr("Refreshing…"), Kind::Quiet, Act::None).glow = None;
        } else {
            ui.button(refresh, Some(g::REFRESH), tr("Refresh"), Kind::Normal, Act::RefreshWifi);
        }
    }
    ui.button(foot, None, tr("Network settings"), Kind::Normal, Act::Url("ms-settings:network-wifi".into()));
    a.cut_bottom(10.0);
    if !on {
        ui.empty(a, g::WIFI[0], tr("Wi-Fi is off"), "");
    } else if st.net.blocked {
        ui.empty(rect(a.x, a.y, a.w, a.h - 40.0), g::PLACE, tr("Windows hides the network list"), tr("Allow location access for desktop apps"));
        ui.button(rect(a.cx() - 90.0, a.bottom() - 110.0, 180.0, 34.0), None, tr("Open settings"), Kind::Normal, Act::Url("ms-settings:privacy-location".into()));
    } else if st.net.networks.is_empty() {
        ui.empty(a, g::WIFI[4], tr("Looking for networks…"), "");
    } else {
        let ask = st.wifi_ask.as_deref().is_some_and(|ssid| st.net.networks.iter().any(|w| w.ssid == ssid));
        let more = ask as usize + st.net.networks.iter().filter(|w| opened(st, w)).count();
        ui.out.body = Some((a, st.net.networks.len() as f32 * 48.0 + more as f32 * 46.0));
    }
}

/// Whether there are buttons under a network: when the one in use was clicked, and when a saved one could not be joined.
/// Its password may have changed, and Windows asks for the new one only after the old one is forgotten.
fn opened(st: &State, w: &Wifi) -> bool {
    let is = |n: &Option<String>| n.as_deref() == Some(&w.ssid);
    !is(&st.net.joining) && if w.connected { is(&st.wifi_open) } else { w.known && is(&st.net.failed) }
}

/// What a click on a network does. The one in use is not given up before somebody has seen what the button says,
/// and one that is being joined is left alone.
fn click(st: &State, w: &Wifi) -> Option<Act> {
    match () {
        _ if st.net.joining.as_deref() == Some(&w.ssid) => None,
        _ if w.connected => Some(Act::Network(w.ssid.clone())),
        _ => Some(Act::Connect(w.ssid.clone(), w.secure && !w.known)),
    }
}

/// What a click on the tile does: with a single VPN there is nothing to choose.
fn dial(st: &State) -> Act {
    let all = &st.net.vpns;
    match (all.iter().find(|v| v.connected), all.as_slice()) {
        _ if st.net.dialing.is_some() => Act::Open(What::Quick(Quick::Vpn)),
        (Some(v), _) => Act::Vpn(v.name.clone(), false),
        (_, [v]) => Act::Vpn(v.name.clone(), true),
        (_, []) => page(Tile::Vpn),
        _ => Act::Open(What::Quick(Quick::Vpn)),
    }
}

const BT_HEADING: f32 = 28.0;
const BT_ROW: f32 = 52.0;

fn bluetooth_height(devices: &[Bluetooth]) -> f32 {
    let groups = [true, false].into_iter().filter(|&paired| devices.iter().any(|d| d.paired == paired)).count();
    groups as f32 * BT_HEADING + devices.len() as f32 * BT_ROW
}

fn bluetooth(ui: &mut Ui, mut a: Rect) {
    let n = &ui.st.net;
    head(ui, &mut a, "Bluetooth", n.bluetooth.map(|on| (on, Act::Bluetooth(!on))));
    if n.bluetooth != Some(true) {
        ui.empty(a, g::BLUETOOTH, if n.bluetooth.is_none() { tr("Not available") } else { tr("Bluetooth is off") }, "");
        return;
    }
    if let Some(id) = &ui.st.bt_unpair {
        // The confirmation never shares the original delete button's hit area, even on a narrow display.
        let mut prompt = a.center(a.w, 174.0);
        let buttons = prompt.cut_bottom(42.0).columns(2, 10.0);
        ui.button(buttons[1], None, tr("Cancel"), Kind::Normal, Act::AskUnpair(None));
        if let Some(d) = n.unpair_target(id) {
            ui.p.icon(device_glyph(d.kind), prompt.cut_top(42.0), 28.0, ui.c.text);
            ui.center(tr("Unpair this device?"), prompt.cut_top(36.0), 15.0, 600, ui.c.text);
            let name = bluetooth_name(n, d);
            ui.center(&name, prompt.cut_top(30.0), 14.0, 500, ui.c.dim);
            ui.button(buttons[0], Some(g::DELETE), tr("Unpair"), Kind::Normal, Act::BluetoothDevice(id.clone(), BtAction::Unpair)).detail = name;
        } else {
            ui.center(tr("Not available"), prompt, 14.0, 500, ui.c.dim);
        }
        return;
    }
    let foot = a.cut_bottom(36.0);
    if let Some((_, action)) = n.bt_busy.as_ref().filter(|(id, _)| !n.devices.iter().any(|d| d.id == *id)) {
        ui.center(bluetooth_progress(*action), foot, 13.0, 500, ui.c.dim);
    } else if n.bt_scanning {
        ui.center(tr("Searching…"), foot, 13.0, 500, ui.c.dim);
    } else if n.bt_busy.is_none() {
        ui.button(foot, Some(g::REFRESH), tr("Refresh"), Kind::Normal, Act::DiscoverBluetooth);
    }
    a.cut_bottom(10.0);
    if n.bt_error.as_ref().is_some_and(|id| !n.devices.iter().any(|d| d.id == *id)) {
        ui.center(tr("That did not work"), a.cut_bottom(28.0), 12.5, 500, ui.c.warn);
    }
    if n.devices.is_empty() {
        ui.empty(a, g::BLUETOOTH, if n.bt_scanning { tr("Nearby devices") } else { tr("No devices found") }, "");
    } else {
        ui.out.body = Some((a, bluetooth_height(&n.devices)));
    }
}

fn bluetooth_progress(action: BtAction) -> &'static str {
    match action {
        BtAction::Pair => tr("Pairing…"),
        BtAction::Connect => tr("Connecting…"),
        BtAction::Disconnect => tr("Disconnecting…"),
        BtAction::Unpair => tr("Unpairing…"),
    }
}

fn bluetooth_action(n: &Net, d: &Bluetooth) -> (&'static str, Act) {
    if let Some((id, action)) = &n.bt_busy {
        return (if *id == d.id { bluetooth_progress(*action) } else { "" }, Act::None);
    }
    if let Some(a) = n.asked(d).filter(|a| !a.failed) {
        return (under_way(a.connect), Act::None);
    }
    let action = d.action();
    let label = match action {
        BtAction::Pair => tr("Pair"),
        BtAction::Connect => tr("Connect"),
        BtAction::Disconnect => tr("Disconnect"),
        BtAction::Unpair => tr("Unpair"),
    };
    let act = if d.audio && d.paired { Act::Device(d.container, !d.connected) } else { Act::BluetoothDevice(d.id.clone(), action) };
    (label, act)
}

fn bluetooth_name(n: &Net, d: &Bluetooth) -> String {
    if let Some(address) = d.address.filter(|_| n.devices.iter().any(|other| other.name == d.name && other.id != d.id)) {
        return format!("{} · {:04X}", d.name, address & 0xffff);
    }
    d.name.clone()
}

#[test]
fn bluetooth_actions_follow_the_device_identity_and_disable_while_busy() {
    let make = |id: &str, paired, connected| Bluetooth { id: id.into(), name: "Speaker".into(), paired, connected, ..Default::default() };
    let mut n = Net { devices: vec![make("a", true, true), make("b", true, false), make("c", false, false)], ..Default::default() };
    for (d, expected) in n.devices.iter().zip([BtAction::Disconnect, BtAction::Connect, BtAction::Pair]) {
        assert!(matches!(bluetooth_action(&n, d).1, Act::BluetoothDevice(id, action) if id == d.id && action == expected));
    }
    n.bt_busy = Some(("b".into(), BtAction::Connect));
    assert_eq!(bluetooth_action(&n, &n.devices[1]).0, tr("Connecting…"));
    assert!(n.devices.iter().all(|d| matches!(bluetooth_action(&n, d).1, Act::None)));
    n.bt_busy = None;
    n.bt_error = Some("b".into());
    assert!(matches!(bluetooth_action(&n, &n.devices[1]).1, Act::BluetoothDevice(_, BtAction::Connect)));
    n.devices[1].address = Some(0x1234_abcd);
    assert_eq!(bluetooth_name(&n, &n.devices[1]), "Speaker · ABCD");
    assert_eq!(bluetooth_height(&n.devices), BT_HEADING * 2.0 + BT_ROW * 3.0);
    assert_eq!(bluetooth_height(&n.devices[..2]), BT_HEADING + BT_ROW * 2.0);
    assert!(bluetooth_height(&vec![make("a", true, false); 20]) > 440.0);
}

fn bluetooth_group<'a>(n: &'a Net, paired: bool, pins: &[String]) -> Vec<&'a Bluetooth> {
    let mut group: Vec<_> = n.devices.iter().filter(|d| d.paired == paired).collect();
    if paired && !pins.is_empty() {
        group.sort_by_cached_key(|d| {
            let key = d.pin_key();
            pins.iter().position(|p| *p == key).unwrap_or(usize::MAX)
        });
    }
    group
}

fn bluetooth_devices(ui: &mut Ui, mut area: Rect) {
    let (n, c) = (&ui.st.net, ui.c);
    let pins = &ui.st.cfg.quick.bluetooth_pins;
    for paired in [true, false] {
        let group = bluetooth_group(n, paired, pins);
        if group.is_empty() {
            continue;
        }
        ui.text(if paired { tr("Paired") } else { tr("Nearby devices") }, area.cut_top(BT_HEADING).inset(4.0, 0.0), 12.5, 600, c.dim);
        for d in group {
            let mut row = area.cut_top(BT_ROW).inset(0.0, 2.0);
            let (label, action) = bluetooth_action(n, d);
            let name = bluetooth_name(n, d);
            if paired && !d.id.is_empty() {
                let remove = row.cut_right(40.0);
                let pin = row.cut_right(40.0);
                let key = d.pin_key();
                let pinned = pins.contains(&key);
                let hint = if pinned { tr("Unpin from top") } else { tr("Pin to top") };
                if pinned {
                    ui.p.circle(pin.cx(), pin.cy(), 16.0, c.accent.alpha(0.18));
                }
                ui.p.icon(g::PIN, pin, 15.0, if pinned { c.accent } else { c.dim });
                let spot = ui.spot(pin, hint, 12.0, Act::Set(Rc::new(move |c| c.quick.toggle_bluetooth_pin(&key))));
                spot.tip = Some(hint.into());
                spot.detail = name.clone();
                if n.unpair_target(&d.id).is_some() {
                    ui.icon_button(remove, g::DELETE, tr("Unpair"), Act::AskUnpair(Some(d.id.clone()))).detail = name.clone();
                }
            }
            let mut r = row.inset(6.0, 0.0);
            let failed = n.bt_error.as_ref() == Some(&d.id) || n.asked(d).is_some_and(|a| a.failed);
            let status = if n.bt_wake.as_ref() == Some(&d.id) && !d.connected {
                tr("Wake the device to connect").to_string()
            } else if failed {
                tr("That did not work").to_string()
            } else if d.connected {
                match d.battery {
                    Some(level) => format!("{} · {}", tr("Connected"), smooth_core::i18n::percent(level)),
                    None => tr("Connected").to_string(),
                }
            } else if paired {
                tr("Not connected").to_string()
            } else {
                String::new()
            };
            let busy = matches!(action, Act::None);
            if !busy {
                let spot = ui.spot(row, &format!("{name} · {label}"), 12.0, action);
                spot.detail = status.clone();
                spot.tip = Some(name.clone());
            }
            if r.w >= 234.0 {
                let icon = r.cut_left(30.0).center(30.0, 30.0);
                ui.p.circle(icon.cx(), icon.cy(), 15.0, if d.connected { c.accent } else { c.track });
                ui.p.icon(device_glyph(d.kind), icon, 15.0, if d.connected { c.on_accent } else { c.text });
                r.cut_left(10.0);
            }
            if !label.is_empty() {
                let width = (ui.p.measure(label, 12.0, 600) + 20.0).clamp(60.0, 155.0).min(r.w * 0.55);
                let pill = r.cut_right(width).center(width, 28.0);
                if !busy {
                    ui.p.fill(pill, 12.0, if d.connected { c.track } else { c.accent.alpha(0.18) });
                }
                ui.center(label, pill, 12.0, 600, if busy { c.dim } else { c.text });
                r.cut_right(10.0);
            }
            if status.is_empty() {
                ui.text(&name, r, 13.0, 600, c.text);
            } else {
                ui.text(&name, rect(r.x, r.cy() - 19.0, r.w, 20.0), 13.0, 600, c.text);
                ui.text(
                    &status,
                    rect(r.x, r.cy() + 1.0, r.w, 17.0),
                    11.5,
                    400,
                    if failed {
                        c.warn
                    } else if let Some(b) = d.battery {
                        device_color(b, &c)
                    } else {
                        c.dim
                    },
                );
            }
        }
    }
}

fn power(ui: &mut Ui, mut a: Rect) {
    let (st, c) = (ui.st, ui.c);
    head(ui, &mut a, tr("Power"), None);
    if let Some(b) = &st.battery {
        let mut r = a.cut_top(64.0);
        a.cut_top(12.0);
        ui.card(r);
        r = r.inset(16.0, 0.0);
        let ring = r.cut_left(44.0);
        let col = battery_color(b, &c, c.good);
        ui.p.ring(ring.cx(), ring.cy(), 18.0, 4.5, b.percent as f32 / 100.0, col, c.track);
        r.cut_left(12.0);
        ui.text(&smooth_core::i18n::percent(b.percent), rect(r.x, r.cy() - 21.0, r.w, 22.0), 17.0, 600, c.text);
        ui.text(&battery(b), rect(r.x, r.cy() + 2.0, r.w, 18.0), 12.5, 400, c.dim);
    }
    if let Some(m) = st.mode {
        ui.text(tr("Mode"), a.cut_top(28.0).inset(4.0, 0.0), 12.5, 600, c.dim);
        let items: Vec<_> = [Mode::Efficiency, Mode::Balanced, Mode::Performance].into_iter().map(|x| (mode_name(x).to_string(), x == m, Act::Mode(x))).collect();
        ui.segments(a.cut_top(40.0), &items);
        a.cut_top(12.0);
    }
    ui.text(tr("Plan"), a.cut_top(28.0).inset(4.0, 0.0), 12.5, 600, c.dim);
    ui.button(a.cut_bottom(36.0), None, tr("Power settings"), Kind::Normal, Act::Url("ms-settings:powersleep".into()));
    a.cut_bottom(8.0);
    ui.out.body = Some((a, st.plans.len() as f32 * 42.0));
}

fn choice(ui: &mut Ui, r: Rect, label: &str, on: bool, act: Act) {
    let c = ui.c;
    if on {
        ui.chosen(r, 12.0, 0.22);
    } else {
        ui.plate(r, 12.0, c.card);
    }
    let mut a = r.inset(14.0, 0.0);
    if on {
        ui.p.icon(g::CHECK, a.cut_right(20.0), 13.0, c.accent);
    }
    ui.text(label, a, 13.0, if on { 600 } else { 400 }, c.text);
    ui.spot(r, label, 12.0, act).role = Role::Radio(on);
}

pub fn body(ui: &mut Ui, q: Quick) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area();
    match q {
        Quick::Tray => {
            for item in every_tray(st) {
                let r = a.cut_top(46.0).inset(0.0, 2.0);
                ui.plate(r, 13.0, c.card);
                let mut row = r.inset(12.0, 0.0);
                let status = tray_status(st, &item).map(tr);
                let icon = row.cut_left(22.0).center(16.0, 16.0);
                row.cut_left(10.0);
                let label = match item {
                    TrayRow::Missing(key) => {
                        ui.p.icon(g::PIN, icon, 15.0, c.warn);
                        pin_name(key).to_string()
                    }
                    TrayRow::Received(i) => {
                        let t = &st.tray[i];
                        let key = t.pin_key.clone();
                        let label = if t.tip.trim().is_empty() && !key.is_empty() { pin_name(&key).to_string() } else { tray_label(st, i) };
                        if t.hidden {
                            ui.p.icon(g::HIDE, icon, 15.0, c.dim);
                        } else if t.blank() {
                            ui.p.icon(g::INFO, icon, 15.0, c.warn);
                        } else {
                            ui.picture(&IconRef::File(format!("tray:{i}")), icon);
                        }
                        if st.cfg.bar.tray_hidden.contains(&key) {
                            let show = tr("Show again");
                            let w = (ui.p.measure(show, 13.0, 600) + 24.0).min(row.w * 0.5);
                            ui.button(row.cut_right(w).center(w, 28.0), None, show, Kind::Normal, toggle_hidden(key));
                            row.cut_right(8.0);
                        } else if t.available() {
                            let on = st.cfg.bar.tray_pins.contains(&key);
                            ui.toggle(r, 12.0, 13.0, on, &label, toggle_pin(key.clone()));
                            row.cut_right(50.0);
                            ui.icon_button(row.cut_right(28.0).center(28.0, 28.0), g::HIDE, tr("Hide this icon"), toggle_hidden(key));
                            row.cut_right(6.0);
                        }
                        label
                    }
                };
                if let Some(status) = status {
                    ui.text(status, row.cut_bottom(20.0), 11.5, 400, c.dim);
                }
                ui.text(&label, row, 13.0, 500, c.text);
            }
        }
        Quick::Wifi => {
            for w in &st.net.networks {
                let r = a.cut_top(48.0).inset(0.0, 2.0);
                let act = click(st, w);
                let joining = act.is_none();
                if let Some(act) = act {
                    ui.spot(r, &w.ssid, 12.0, act).role = Role::Radio(w.connected);
                }
                let mut r = r.inset(12.0, 0.0);
                ui.p.icon(g::WIFI[(w.signal as usize / 25).clamp(1, 4)], r.cut_left(20.0), 16.0, if w.connected { c.accent } else { c.text });
                r.cut_left(12.0);
                if w.secure {
                    ui.p.icon(g::LOCK, r.cut_right(18.0), 11.0, c.faint);
                }
                if joining {
                    ui.text(&w.ssid, rect(r.x, r.y + 4.0, r.w, 20.0), 13.0, 600, c.text);
                    ui.text(tr("Connecting…"), rect(r.x, r.y + 22.0, r.w, 16.0), 11.5, 400, c.dim);
                } else if w.connected {
                    ui.text(&w.ssid, rect(r.x, r.y + 4.0, r.w, 20.0), 13.0, 600, c.text);
                    ui.text(tr("Connected"), rect(r.x, r.y + 22.0, r.w, 16.0), 11.5, 400, c.dim);
                } else if st.net.failed.as_deref() == Some(&w.ssid) {
                    ui.text(&w.ssid, rect(r.x, r.y + 4.0, r.w, 20.0), 13.0, 400, c.text);
                    ui.text(tr("Could not connect"), rect(r.x, r.y + 22.0, r.w, 16.0), 11.5, 400, c.warn);
                } else {
                    ui.text(&w.ssid, r, 13.0, 400, c.text);
                }
                if opened(st, w) {
                    let mut f = a.cut_top(46.0).inset(0.0, 4.0);
                    if st.wifi_forget.as_deref() == Some(&w.ssid) {
                        ui.button(f.cut_right(84.0), None, tr("Forget"), Kind::Primary, Act::Forget(w.ssid.clone()));
                        f.cut_right(8.0);
                        ui.button(f.cut_right(84.0), None, tr("Cancel"), Kind::Normal, Act::AskForget(None));
                        f.cut_right(8.0);
                        f.cut_left(12.0);
                        ui.text(tr("Forget this network?"), f, 13.0, 400, c.text);
                    } else {
                        if w.connected {
                            let half = if w.known { (f.w - 8.0) / 2.0 } else { f.w };
                            ui.button(f.cut_left(half), None, tr("Disconnect"), Kind::Normal, Act::Disconnect);
                            f.cut_left(8.0);
                        }
                        if w.known {
                            ui.button(f, None, tr("Forget"), Kind::Normal, Act::AskForget(Some(w.ssid.clone())));
                        }
                    }
                }
                if st.wifi_ask.as_deref() == Some(&w.ssid) {
                    let mut f = a.cut_top(46.0).inset(0.0, 4.0);
                    ui.button(f.cut_right(90.0), None, tr("Connect"), Kind::Primary, Act::Submit(Field::WifiPassword));
                    f.cut_right(4.0);
                    let eye = f.cut_right(34.0);
                    ui.icon_button(eye, if st.wifi_show { g::HIDE } else { g::SEE }, tr("Show password"), Act::ShowPassword).role = Role::Toggle(st.wifi_show);
                    f.cut_right(4.0);
                    ui.field(f, Field::WifiPassword, tr("Password"), Some(g::KEY), 13.0);
                }
            }
        }
        Quick::Bluetooth => bluetooth_devices(ui, a),
        Quick::Vpn => {
            for v in &st.net.vpns {
                let r = a.cut_top(48.0).inset(0.0, 2.0);
                let (sub, act) = match &st.net.dialing {
                    Some((name, connect)) if *name == v.name => (under_way(*connect), None),
                    _ => (if v.connected { tr("Connected") } else { tr("Not connected") }, Some(Act::Vpn(v.name.clone(), !v.connected))),
                };
                line(ui, r, (Tile::Vpn, g::VPN), &v.name, (sub, c.dim), v.connected, None, act);
            }
        }
        Quick::Sound => {
            // Windows also has spatial sound, and an output of its own for each app.
            part(ui, a.cut_top(28.0), tr("Play through"), "ms-settings:sound");
            for d in &st.sound.devices {
                let r = a.cut_top(44.0).inset(0.0, 2.0);
                choice(ui, r, &d.name, d.id == st.sound.device, Act::Output(d.id.clone()));
            }
            a.cut_top(12.0);
            part(ui, a.cut_top(28.0), tr("Apps"), "ms-settings:apps-volume");
            a.cut_top(4.0);
            sessions(ui, a);
        }
        Quick::Power => {
            for p in &st.plans {
                choice(ui, a.cut_top(42.0).inset(0.0, 2.0), &p.name, p.active, Act::Plan(p.id));
            }
        }
        Quick::Keys => crate::keypad::draw(ui, a),
        Quick::Main if st.mixer => sessions(ui, a),
        Quick::Main => small_tiles(ui, a),
    }
}

/// A heading with the way to the page of Windows that can do more.
fn part(ui: &mut Ui, r: Rect, title: &str, page: &str) {
    let mut r = r.inset(4.0, 0.0);
    let more = tr("Windows settings");
    let b = ui.icon_button(r.cut_right(28.0).center(28.0, 28.0), g::SETTINGS, &pair(title, more), Act::Url(page.into()));
    b.tip = Some(more.into());
    ui.text(title, r, 12.5, 600, ui.c.dim);
}

fn under_way(connect: bool) -> &'static str {
    if connect {
        tr("Connecting…")
    } else {
        tr("Disconnecting…")
    }
}
/// Something that can be connected, and how things stand. Without anything to do it is left alone.
#[allow(clippy::too_many_arguments)]
fn line(ui: &mut Ui, r: Rect, (t, glyph): (Tile, char), name: &str, (sub, col): (&str, smooth_core::color::Color), on: bool, battery: Option<u8>, act: Option<Act>) {
    let c = ui.c;
    let mut q = r.inset(12.0, 0.0);
    ui.p.icon(glyph, q.cut_left(20.0), 15.0, if on { c.accent } else { c.dim });
    q.cut_left(12.0);
    match &act {
        Some(Act::Device(_, connect) | Act::Vpn(_, connect)) => {
            let label = if *connect { tr("Connect") } else { tr("Disconnect") };
            let b = q.cut_right(ui.p.measure(label, 12.0, 600) + 22.0);
            let b = b.center(b.w, 28.0);
            ui.plate(b, 10.0, c.track);
            ui.center(label, b, 12.0, 600, c.text);
        }
        Some(_) => ui.p.icon(g::RIGHT, q.cut_right(12.0), 11.0, c.faint),
        None => {}
    }
    if let Some(b) = battery {
        q.cut_right(if act.is_some() { 10.0 } else { 0.0 });
        ui.right(&smooth_core::i18n::percent(b), q.cut_right(44.0), 12.5, 600, device_color(b, &c));
    }
    q.cut_right(8.0);
    ui.text(name, rect(q.x, q.y + 4.0, q.w, 20.0), 13.0, 600, c.text);
    ui.text(sub, rect(q.x, q.y + 22.0, q.w, 16.0), 11.5, 400, col);
    if let Some(act) = act {
        let s = ui.spot(r, name, 12.0, act);
        s.detail = sub.into();
        s.alt = page(t);
    }
}

fn session_height(st: &State) -> f32 {
    st.sound.sessions.len().max(1) as f32 * 56.0
}

fn sessions(ui: &mut Ui, mut a: Rect) {
    let (st, c) = (ui.st, ui.c);
    if st.sound.sessions.is_empty() {
        ui.text(tr("Nothing is playing"), a.cut_top(40.0).inset(4.0, 0.0), 13.0, 400, c.faint);
    }
    for s in &st.sound.sessions {
        let mut r = a.cut_top(56.0).inset(4.0, 2.0);
        let name = if s.exe.is_empty() { tr("System sounds").to_string() } else { st.app_name(&s.exe) };
        let i = r.cut_left(32.0).center(30.0, 30.0);
        if s.exe.is_empty() {
            ui.p.icon(g::SPEAKER, i, 18.0, c.dim);
        } else {
            ui.picture(&IconRef::App(s.exe.clone()), i);
        }
        ui.spot(i, &format!("{} {name}", if s.muted { tr("Unmute") } else { tr("Mute") }), 9.0, Act::MuteApp(s.exe.clone(), !s.muted)).role = Role::Toggle(s.muted);
        r.cut_left(12.0);
        let mut top = r.cut_top(24.0);
        ui.right(&if s.muted { tr("Muted").to_string() } else { percent(s.volume) }, top.cut_right(64.0), 11.5, 400, c.dim);
        ui.text(&name, top, 12.5, 600, c.text);
        // The handle reaches past the end of the line, which leaves it that much room.
        let line = rect(r.x, r.y, r.w - 3.0, 18.0);
        let v = if s.muted { 0.0 } else { s.volume };
        let b = rect(line.x, line.cy() - 3.0, line.w, 6.0);
        ui.p.fill(b, 3.0, c.track);
        ui.p.fill(rect(b.x, b.y, (b.w * v).max(6.0), 6.0), 3.0, c.accent);
        ui.p.circle(b.x + b.w * v, b.cy(), 7.0, c.accent.mix(c.text, 0.35));
        let s = ui.spot(line, &name, 0.0, Act::Slide(Slide::App(s.exe.clone())));
        s.role = Role::Slider;
        s.glow = None;
        s.value = v;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unpair_requires_a_separate_confirmation_for_the_same_paired_endpoint() {
        use crate::ui::tests::{screen, state, Easel};
        let mut st = state();
        let ctx = screen(720.0);
        let easel = Easel::new();
        st.net.bluetooth = Some(true);
        st.net.devices = vec![Bluetooth { id: "a".into(), name: "Mouse".into(), paired: true, ..Default::default() }, Bluetooth { id: "b".into(), name: "Mouse".into(), ..Default::default() }];
        let list = easel.draw(&st, ctx, (276.0, bluetooth_height(&st.net.devices)), |ui| body(ui, Quick::Bluetooth));
        let unpair = |s: &Spot| matches!(s.act, Act::BluetoothDevice(_, BtAction::Unpair));
        assert!(!list.spots.iter().any(unpair));
        assert_eq!(list.spots.iter().filter(|s| matches!(s.act, Act::AskUnpair(Some(_)))).count(), 1);
        assert!(list.spots.iter().any(|s| matches!(&s.act, Act::AskUnpair(Some(id)) if id == "a")));
        st.bt_unpair = Some("a".into());
        let ask = |st: &State| easel.draw(st, ctx, (308.0, 440.0), |ui| draw(ui, Quick::Bluetooth));
        let prompt = ask(&st);
        assert!(prompt.body.is_none());
        assert!(prompt.spots.iter().any(|s| matches!(&s.act, Act::BluetoothDevice(id, BtAction::Unpair) if id == "a")));
        assert!(prompt.spots.iter().any(|s| matches!(s.act, Act::AskUnpair(None))));
        st.net.devices.remove(0);
        assert!(!ask(&st).spots.iter().any(unpair));
    }
    #[test]
    fn pinning_distinguishes_namesakes_and_survives_an_endpoint_change() {
        let device = |id: &str, container| Bluetooth { id: id.into(), container, paired: true, name: "Speaker".into(), ..Default::default() };
        let mut n = Net { devices: vec![device("a", 1), device("b", 2), device("c", 3)], ..Default::default() };
        let mut q = smooth_core::config::QuickCfg::default();
        q.toggle_bluetooth_pin(&n.devices[1].pin_key());
        n.devices[1].id = "b-le".into();
        let order = |pins: &[String]| bluetooth_group(&n, true, pins).iter().map(|d| d.container).collect::<Vec<_>>();
        assert_eq!(order(&q.bluetooth_pins), [2, 1, 3]);
        q.toggle_bluetooth_pin(&n.devices[2].pin_key());
        assert_eq!(order(&q.bluetooth_pins), [3, 2, 1]);
        q.toggle_bluetooth_pin(&n.devices[1].pin_key());
        assert_eq!(order(&q.bluetooth_pins), [3, 1, 2]);
    }
    #[test]
    fn every_paired_device_answers_a_click() {
        let mut n = Net::default();
        let phones = Bluetooth { container: 1, paired: true, audio: true, ..Default::default() };
        let mouse = Bluetooth { container: 2, paired: true, id: "mouse".into(), ..Default::default() };
        assert!(matches!(bluetooth_action(&n, &phones).1, Act::Device(1, true)));
        assert!(matches!(bluetooth_action(&n, &Bluetooth { connected: true, ..phones.clone() }).1, Act::Device(1, false)));
        assert!(matches!(bluetooth_action(&n, &mouse).1, Act::BluetoothDevice(_, BtAction::Connect)));
        n.asked.push(smooth_platform::net::Asked { device: 1, connect: true, failed: false });
        assert!(matches!(bluetooth_action(&n, &phones).1, Act::None));
        assert!(matches!(bluetooth_action(&n, &mouse).1, Act::BluetoothDevice(_, BtAction::Connect)));
        n.asked[0].failed = true;
        assert!(matches!(bluetooth_action(&n, &phones).1, Act::Device(1, true)));
    }
    #[test]
    fn mixer_keeps_volume_and_tray_in_place() {
        let look = smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let mut st = State::new(Default::default(), look);
        let ctx = Ctx { fit: Default::default(), apps: 10, monitor: 1, w: 1920.0, h: 1080.0 };
        let closed = size(&st, ctx, Quick::Main);
        st.mixer = true;
        assert_eq!(size(&st, ctx, Quick::Main), closed);
        assert_eq!(session_height(&st), 56.0);
        st.sound.sessions = vec![smooth_platform::audio::Session { exe: String::new(), volume: 0.5, muted: false, playing: true }; 10];
        assert_eq!(size(&st, ctx, Quick::Main), closed);
        assert_eq!(session_height(&st), 560.0);
    }
    #[test]
    fn project_opens_the_windows_chooser_and_offers_display_settings() {
        use crate::ui::tests::{screen, state, Easel};
        let mut st = state();
        st.cfg.quick.tiles = vec![Tile::Project];
        let ctx = screen(1080.0);
        let out = Easel::new().draw(&st, ctx, size(&st, ctx, Quick::Main), |ui| draw(ui, Quick::Main));
        let spot = out.spots.iter().find(|s| s.label == tr("Project")).unwrap();
        assert!(matches!(spot.role, Role::Button));
        assert!(matches!(&spot.act, Act::Url(path) if path == &smooth_platform::util::system("DisplaySwitch.exe")));
        assert!(matches!(&spot.alt, Act::Url(url) if url == "ms-settings:display"));
    }
    #[test]
    fn every_tile_that_was_chosen_is_there_and_answers() {
        use crate::ui::tests::{screen, state, Easel};
        let easel = Easel::new();
        let mut st = state();
        st.battery = Some(smooth_platform::power::Battery { percent: 78, charging: false, plugged: false, saver: false, minutes: None });
        let ctx = screen(1080.0);
        for n in 0..=Tile::ALL.len() {
            st.cfg.quick.tiles = Tile::ALL[..n].to_vec();
            let (w, h) = size(&st, ctx, Quick::Main);
            let out = easel.draw(&st, ctx, (w, h), |ui| draw(ui, Quick::Main));
            // Whatever is chosen, the last row ends where the panel does.
            assert_eq!(out.spots.iter().map(|s| s.r.bottom()).fold(0.0, f32::max), h - PAD);
            let slider = out.spots.iter().find(|s| matches!(s.act, Act::Slide(Slide::Volume))).unwrap().r;
            let above = out.spots.iter().filter(|s| s.r.bottom() <= slider.y && s.r.w > 100.0).count();
            let below = out.spots.iter().filter(|s| s.r.y >= slider.bottom() && s.r.h == SMALL.1).count();
            let wide = Tile::ALL[..n].iter().filter(|t| t.wide()).count();
            assert_eq!((above, below), (wide, n - wide));
        }
        // On a low screen they are in a list, and the row below stays in reach.
        let ctx = screen(420.0);
        let (w, h) = size(&st, ctx, Quick::Main);
        let out = easel.draw(&st, ctx, (w, h), |ui| draw(ui, Quick::Main));
        assert_eq!(out.spots.last().unwrap().r.bottom(), h - PAD);
        let (area, whole) = out.body.unwrap();
        let list = easel.draw(&st, ctx, (area.w, whole), |ui| body(ui, Quick::Main));
        assert!(area.h < whole && list.spots.last().unwrap().r.bottom() == whole);
    }
}
