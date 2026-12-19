//! per game, controller buttons that hold a point of the bottom screen down, and a button that
//! switches the screens to another arrangement while the touch screen's needed,
//! for playing on a TV where nobody reaches the touch screen
//! read from touch_controls.toml next to settings.toml, games by their program id as settings key them:
//!
//! ```toml
//! ["0004000000125500"]
//! toggle = "Select"
//! menu_layout = "side_by_side"
//! [ "0004000000125500".touch ]
//! RightThumb = [31, 23]
//! [ "0004000000125500".chords ]
//! LeftTrigger2 = ["ZR", "X"]
//! ```
//! a chord's button presses the console's buttons it lists instead of its own, for a game's
//! button combinations (like Project Restoration's ZR + X) on a button of their own

use std::collections::BTreeMap;
use std::path::Path;

use gilrs::Button;
use serde::Deserialize;

use zakuro_core::services::hid::PadState;

use crate::settings::Screens;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Raw {
    touch: BTreeMap<String, [u16; 2]>,
    chords: BTreeMap<String, Vec<String>>,
    menu_chords: BTreeMap<String, Vec<String>>,
    toggle: Option<String>,
    menu_layout: Option<Screens>,
    auto_menu: Option<String>,
    menus_on_top: bool,
    button_glyphs: ButtonGlyphs,
}

/// the marks a game's own drawn hints for buttons get (the menus the hooks draw)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ButtonGlyphs {
    /// a PlayStation controller's shapes while one is connected, the game's letters otherwise
    #[default]
    Auto,
    Playstation,
    /// the game's own letters
    Letters,
}

/// what a game's controls do w/ the bottom screen
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TouchControls {
    /// a button and the point of the bottom screen it holds down, in its 320 by 240 pixels
    pub touch: Vec<(Button, (u16, u16))>,
    /// the button that switches to menu_layout and back, and lets the touchpad touch meanwhile
    pub toggle: Option<Button>,
    pub menu_layout: Screens,
    /// a button and the console's buttons it presses instead of the one it's bound to
    pub chords: Vec<(Button, PadState)>,
    /// chords that stand in for those while the screens are arranged for a menu, like a button that opened one closing it
    pub menu_chords: Vec<(Button, PadState)>,
    /// how to tell from the game's memory that it shows a menu, which switches to menu_layout on its own
    pub auto_menu: Option<MenuWatch>,
    /// a game patched to call the host while drawing its menus draws its bottom screen's on the top one (see mm3d_menus),
    /// rather than the window showing both screens for them
    pub menus_on_top: bool,
    pub button_glyphs: ButtonGlyphs,
}

/// games whose memory says when they're in a menu
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuWatch {
    /// The Legend of Zelda: Majora's Mask 3D 1.1 (USA), w/ or w/o Project Restoration
    MajorasMask3d,
}

impl MenuWatch {
    fn named(name: &str) -> Option<MenuWatch> {
        match name {
            "mm3d" => Some(MenuWatch::MajorasMask3d),
            _ => None,
        }
    }

    /// is the game in a menu (or a title or file screen) rather than playing
    pub fn in_menu(self, mut read: impl FnMut(u32) -> u32) -> bool {
        match self {
            MenuWatch::MajorasMask3d => {
                // the UI manager, its main (gameplay) screen and the screen it shows now,
                // then the game state the UI belongs to, 0x402 while playing
                let ui = read(0x72f5c0);
                let main = read(0x656b04);
                if ui == 0 || main == 0 || read(0x72f5c4) != main || read(0x72f5c8) != 0 {
                    return true;
                }
                let game = read(ui + 0x16c);
                game == 0 || game & 3 != 0 || read(game + 0x13c) & 0xffff != 0x402
            }
        }
    }
}

/// follows a game's menus, a change counts once it held a few frames so a flicker doesn't switch the screens
#[derive(Debug, Default)]
pub struct MenuFollower {
    shown: bool,
    seen: bool,
    frames: u32,
}

impl MenuFollower {
    const FRAMES: u32 = 4;

    /// the game's latest frame was in a menu or not, some when the screens should switch to that
    pub fn update(&mut self, in_menu: bool) -> Option<bool> {
        if in_menu != self.seen {
            self.seen = in_menu;
            self.frames = 0;
        }
        self.frames = self.frames.saturating_add(1);
        if self.frames >= Self::FRAMES && self.seen != self.shown {
            self.shown = self.seen;
            return Some(self.shown);
        }
        None
    }
}

impl TouchControls {
    /// is a button the game no longer gets as one of its own
    pub fn takes(&self, button: Button) -> bool {
        self.toggle == Some(button)
            || self.touch.iter().any(|&(bound, _)| bound == button)
            || self.chords.iter().chain(&self.menu_chords).any(|&(bound, _)| bound == button)
    }

    /// the console's buttons the held chord buttons press, in a menu its own chords first
    pub fn chord(&self, menu: bool, held: impl Fn(Button) -> bool) -> PadState {
        let in_menu = |button: Button| menu && self.menu_chords.iter().any(|&(bound, _)| bound == button);
        let menu_chords = self.menu_chords.iter().filter(|_| menu);
        let chords = self.chords.iter().filter(|&&(button, _)| !in_menu(button));
        menu_chords.chain(chords).filter(|&&(button, _)| held(button)).fold(PadState::empty(), |all, &(_, pad)| all | pad)
    }
}

/// a button by the name gilrs gives it, like LeftTrigger2
fn button(name: &str) -> Option<Button> {
    toml::Value::String(name.to_owned()).try_into().ok()
}

/// buttons by name and the console's buttons they press
fn read_chords(raw: &BTreeMap<String, Vec<String>>) -> Vec<(Button, PadState)> {
    let mut chords = Vec::new();
    for (name, pads) in raw {
        let Some(bound) = button(name) else {
            log::warn!("touch_controls.toml: no controller button is called {name}");
            continue;
        };
        let mut pressed = PadState::empty();
        for pad in pads {
            match PadState::from_name(&pad.to_uppercase()) {
                Some(bit) => pressed |= bit,
                None => log::warn!("touch_controls.toml: the console has no button called {pad}"),
            }
        }
        chords.push((bound, pressed));
    }
    chords
}

/// the controls the file gives the game, none when it has none or the file can't be read
pub fn parse(text: &str, key: &str) -> Option<TouchControls> {
    let games: BTreeMap<String, Raw> = toml::from_str(text).inspect_err(|error| log::warn!("touch_controls.toml can't be read, {error}")).ok()?;
    let raw = games.get(key)?;
    let mut touch = Vec::new();
    for (name, [x, y]) in &raw.touch {
        match button(name) {
            Some(bound) => touch.push((bound, ((*x).min(319), (*y).min(239)))),
            None => log::warn!("touch_controls.toml: no controller button is called {name}"),
        }
    }
    let chords = read_chords(&raw.chords);
    let menu_chords = read_chords(&raw.menu_chords);
    let toggle = raw.toggle.as_deref().and_then(|name| {
        let found = button(name);
        if found.is_none() {
            log::warn!("touch_controls.toml: no controller button is called {name}");
        }
        found
    });
    let auto_menu = raw.auto_menu.as_deref().and_then(|name| {
        let found = MenuWatch::named(name);
        if found.is_none() {
            log::warn!("touch_controls.toml: no game's menus are known as {name}");
        }
        found
    });
    Some(TouchControls { touch, toggle, menu_layout: raw.menu_layout.unwrap_or(Screens::SideBySide), chords, menu_chords, auto_menu, menus_on_top: raw.menus_on_top, button_glyphs: raw.button_glyphs })
}

/// the controls for the game w/ that settings key, read from the folder settings.toml is in
pub fn load(dir: &Path, key: &str) -> Option<TouchControls> {
    let text = std::fs::read_to_string(dir.join("touch_controls.toml")).ok()?;
    let controls = parse(&text, key)?;
    log::info!(
        "touch controls: {} buttons touch the bottom screen, {} press chords, {:?} switches the screens",
        controls.touch.len(),
        controls.chords.len(),
        controls.toggle
    );
    Some(controls)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menus_switch_once_they_hold() {
        let mut follower = MenuFollower::default();
        assert_eq!(follower.update(true), None);
        assert_eq!(follower.update(false), None);
        assert_eq!((0..3).map(|_| follower.update(true)).collect::<Vec<_>>(), [None, None, None]);
        assert_eq!(follower.update(true), Some(true));
        assert_eq!(follower.update(true), None);
        assert_eq!((0..4).map(|_| follower.update(false)).last(), Some(Some(false)));
    }

    #[test]
    fn reads_a_games_controls() {
        let text = "[\"0004000000125500\"]\ntoggle = \"Select\"\nmenu_layout = \"stacked\"\n[\"0004000000125500\".touch]\nLeftTrigger2 = [291, 29]\nRightThumb = [400, 300]\nNoSuchButton = [1, 1]\n";
        let controls = parse(text, "0004000000125500").unwrap();
        assert_eq!(controls.toggle, Some(Button::Select));
        assert_eq!(controls.menu_layout, Screens::Stacked);
        assert!(controls.touch.contains(&(Button::LeftTrigger2, (291, 29))));
        assert!(controls.touch.contains(&(Button::RightThumb, (319, 239))));
        assert_eq!(controls.touch.len(), 2);
        assert!(controls.takes(Button::Select) && controls.takes(Button::LeftTrigger2) && !controls.takes(Button::South));
        assert_eq!(parse(text, "0004000000000000"), None);
        let text = "[\"0004000000125500\".chords]\nLeftTrigger2 = [\"ZR\", \"x\"]\nStart = [\"Select\"]\n";
        let controls = parse(text, "0004000000125500").unwrap();
        assert_eq!(controls.chord(false, |button| button == Button::LeftTrigger2), PadState::ZR | PadState::X);
        assert_eq!(controls.chord(false, |button| button == Button::Start || button == Button::LeftTrigger2), PadState::ZR | PadState::X | PadState::SELECT);
        assert!(controls.takes(Button::Start) && !controls.takes(Button::Select));
        assert_eq!(controls.auto_menu, None);
        let controls = parse("[g]\nauto_menu = \"mm3d\"\n[g.chords]\nSelect = [\"ZR\", \"Select\"]\nStart = [\"Select\"]\n[g.menu_chords]\nSelect = [\"B\"]\n", "g").unwrap();
        assert_eq!(controls.auto_menu, Some(MenuWatch::MajorasMask3d));
        let held = |button| button == Button::Select || button == Button::Start;
        assert_eq!(controls.chord(false, held), PadState::ZR | PadState::SELECT);
        assert_eq!(controls.chord(true, held), PadState::B | PadState::SELECT);
    }
}
