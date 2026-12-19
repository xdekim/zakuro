//! Majora's Mask 3D's pause pages the way DekUI has them: which one shows, its hints, Start closing any of them

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;

use zakuro_core::services::hid::{InputState, PadState};

/// the page the game shows, as mm3d_menus finds it in what it draws
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    None = 0,
    Items = 1,
    Masks = 2,
    Map = 3,
    Gear = 4,
}

impl Page {
    pub fn from_u8(value: u8) -> Page {
        match value {
            1 => Page::Items,
            2 => Page::Masks,
            3 => Page::Map,
            4 => Page::Gear,
            _ => Page::None,
        }
    }
}

/// frames Start's held as B
const PRESS: u32 = 6;

/// what the controller does on the pause pages the game's own buttons don't: Start (the console's Select, which
/// opens and closes Items and Masks) closes Gear and the map too; L and R between pages are mm3d_switch's
pub struct Pages {
    /// set by mm3d_menus each frame
    pub page: Arc<AtomicU8>,
    held: PadState,
    closing: u32,
}

impl Pages {
    pub fn new(page: Arc<AtomicU8>) -> Pages {
        Pages { page, held: PadState::empty(), closing: 0 }
    }

    /// the input the game gets this frame
    pub fn input(&mut self, mut input: InputState) -> InputState {
        let page = Page::from_u8(self.page.load(Ordering::Relaxed));
        let pressed = input.buttons & !self.held;
        self.held = input.buttons;
        if matches!(page, Page::Gear | Page::Map) && pressed.contains(PadState::SELECT) {
            self.closing = PRESS;
        }
        if self.closing > 0 {
            self.closing -= 1;
            input.buttons = PadState::B;
        }
        input
    }
}

/// the page L or R goes to that the bar doesn't name, w/ where it's shown: true on the right, under the title bar
pub fn next_page(page: Page) -> Option<(&'static str, &'static str, bool)> {
    match page {
        Page::Items => Some(("R", "Map \u{25B6}", true)),
        Page::Map => Some(("L", "\u{25C0} Items", false)),
        _ => None,
    }
}

/// the tab the page is, and whether the game leaves all tabs to be drawn (Gear's page) or only Gear's
pub fn tabs(page: Page) -> Option<(usize, bool)> {
    match page {
        Page::Gear => Some((0, true)),
        Page::Masks => Some((1, false)),
        Page::Items => Some((2, false)),
        _ => None,
    }
}

/// the buttons a page takes, and what each does, for the hint bar under it
pub fn hints(page: Page) -> &'static [(&'static str, &'static str)] {
    match page {
        Page::Items | Page::Masks => &[("L/R", "Change tab"), ("A", "Choose"), ("B", "Return"), ("ZL", "Equip I"), ("ZR", "Equip II")],
        Page::Gear => &[("L/R", "Change tab"), ("A", "Choose"), ("B", "Return")],
        Page::Map => &[("L", "Items"), ("X", "Zoom in"), ("B", "Return")],
        Page::None => &[],
    }
}
