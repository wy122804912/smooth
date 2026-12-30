//! Buttons for a remote pointer. Modifiers live only in the view until the chord is complete.
use crate::app::App;
use crate::state::{Act, Quick, What};
use crate::ui::{g, Kind, Ui};
use crate::views::topic;
use smooth_core::{i18n::tr, Rect};
use smooth_platform::{keys, util, wins};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const CTRL: u8 = 1;
const ALT: u8 = 2;
const SHIFT: u8 = 4;
const ROW: f32 = 50.0;
pub const HEIGHT: f32 = 7.0 * ROW;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Modifier(u8),
    Stroke(VIRTUAL_KEY),
    Copy,
    Paste,
    Keyboard,
}

fn chord(key: Key, selected: u8) -> Option<(Vec<VIRTUAL_KEY>, VIRTUAL_KEY)> {
    let (bits, last) = match key {
        Key::Stroke(v) => (selected, v),
        Key::Copy => (CTRL, VK_C),
        Key::Paste => (CTRL, VK_V),
        _ => return None,
    };
    let mods = [(CTRL, VK_CONTROL), (ALT, VK_MENU), (SHIFT, VK_SHIFT)].into_iter().filter_map(|(bit, vk)| (bits & bit != 0).then_some(vk)).collect();
    Some((mods, last))
}

impl App {
    pub fn shortcut_key(&mut self, key: Key) {
        if self.panel() != Some(&What::Quick(Quick::Keys)) || self.run.hands_off {
            return;
        }
        if let Key::Modifier(bit) = key {
            self.st.modifiers ^= bit;
            self.dirty |= topic::VIEW;
            return;
        }
        let target = self.before;
        let selected = std::mem::take(&mut self.st.modifiers);
        self.close(true);
        let ok = if key == Key::Keyboard {
            // InputPane can decline on desktops without touch support.
            (target != 0 && wins::foreground() == target && crate::win::keyboard(target, true).unwrap_or(false)) || util::run(&util::system("osk.exe"), "", false)
        } else {
            target != 0 && wins::foreground() == target && chord(key, selected).is_some_and(|(mods, vk)| keys::shortcut(&mods, vk))
        };
        if !ok {
            self.say(tr("Shortcuts"), tr("That did not work"));
        }
    }
}

pub fn draw(ui: &mut Ui, mut area: Rect) {
    use Key::*;
    let mut line = |items: &[(&str, Key)]| {
        let row = area.cut_top(ROW).inset(0.0, 3.0);
        for (&(name, key), r) in items.iter().zip(row.columns(items.len(), 6.0)) {
            let selected = matches!(key, Modifier(bit) if ui.st.modifiers & bit != 0);
            let glyph = (key == Keyboard).then_some(g::KEYBOARD);
            ui.button(r, glyph, name, if selected { Kind::Primary } else { Kind::Normal }, Act::Shortcut(key));
        }
    };
    line(&[(tr("Touch keyboard"), Keyboard)]);
    line(&[(tr("Copy"), Copy), (tr("Paste"), Paste)]);
    line(&[("Ctrl", Modifier(CTRL)), ("Alt", Modifier(ALT)), ("Shift", Modifier(SHIFT))]);
    line(&[("Esc", Stroke(VK_ESCAPE)), ("Tab", Stroke(VK_TAB)), ("F5", Stroke(VK_F5)), ("Enter", Stroke(VK_RETURN))]);
    line(&[("A", Stroke(VK_A)), ("S", Stroke(VK_S)), ("Z", Stroke(VK_Z)), ("Y", Stroke(VK_Y)), ("F", Stroke(VK_F))]);
    line(&[("Home", Stroke(VK_HOME)), ("End", Stroke(VK_END)), ("Del", Stroke(VK_DELETE)), ("⌫", Stroke(VK_BACK))]);
    line(&[("←", Stroke(VK_LEFT)), ("↑", Stroke(VK_UP)), ("↓", Stroke(VK_DOWN)), ("→", Stroke(VK_RIGHT))]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modifiers_are_local_and_copy_paste_are_exact() {
        assert_eq!(chord(Key::Modifier(CTRL), ALT), None);
        assert_eq!(chord(Key::Stroke(VK_TAB), ALT | SHIFT), Some((vec![VK_MENU, VK_SHIFT], VK_TAB)));
        assert_eq!(chord(Key::Copy, ALT), Some((vec![VK_CONTROL], VK_C)));
        assert_eq!(chord(Key::Paste, SHIFT), Some((vec![VK_CONTROL], VK_V)));
    }
}
