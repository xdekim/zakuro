//! Majora's Mask 3D's pause pages in a row the way DekUI has them, Gear, Masks, Items and Map, L and R going
//! from one to the next: between Masks and Items the game's own L and R do it, past them the controller's press
//! becomes closing the page and opening the next one w/ the buttons that open it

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

    /// what opens it from playing, Restoration's buttons, and what then takes it there from the page they open
    fn opener(self) -> (PadState, Option<PadState>) {
        match self {
            Page::Items => (PadState::SELECT, None),
            Page::Masks => (PadState::SELECT, Some(PadState::R)),
            Page::Map => (PadState::ZR | PadState::SELECT, None),
            Page::Gear => (PadState::ZR | PadState::START, None),
            Page::None => (PadState::empty(), None),
        }
    }

    /// the page L or R goes to, none where the game's own does it or there's nothing that way
    fn next(self, right: bool) -> Option<Page> {
        match (self, right) {
            (Page::Gear, true) => Some(Page::Masks),
            (Page::Masks, false) => Some(Page::Gear),
            (Page::Items, true) => Some(Page::Map),
            (Page::Map, false) => Some(Page::Items),
            _ => None,
        }
    }
}

/// how long a press is held, and how long a step waits for the game b4 giving up
const PRESS: u32 = 6;
const PATIENCE: u32 = 150;
/// frames w/ no page b4 the next one's opened, the closing one gone for good
const SETTLED: u32 = 6;
/// frames an opened page takes to come in b4 it takes a press
const SETTLING: u32 = 30;

#[derive(Debug, PartialEq)]
enum Step {
    /// B closes the page
    Close(u32),
    /// till no page shows for a while
    Closed { waited: u32, clear: u32 },
    /// the buttons that open the page, held for a few frames
    Open(u32),
    /// till it shows
    Opened(u32),
    /// the opened page's coming in, which takes no presses
    Ready(u32),
    /// a press that goes on from the opened page to the one asked for
    Then(u32),
}

/// goes from page to page on L and R
pub struct Pages {
    /// set by mm3d_menus each frame
    pub page: Arc<AtomicU8>,
    held: PadState,
    target: Page,
    step: Option<Step>,
}

impl Pages {
    pub fn new(page: Arc<AtomicU8>) -> Pages {
        Pages { page, held: PadState::empty(), target: Page::None, step: None }
    }

    /// the input the game gets this frame, the controller's or the presses of a page change under way
    pub fn input(&mut self, mut input: InputState) -> InputState {
        let page = Page::from_u8(self.page.load(Ordering::Relaxed));
        let pressed = input.buttons & !self.held;
        self.held = input.buttons;
        if self.step.is_none() && page != Page::None {
            let shoulder = [(PadState::R, true), (PadState::L, false)].into_iter().find(|(button, _)| pressed.contains(*button));
            if let Some((_, right)) = shoulder {
                match page.next(right) {
                    Some(target) => {
                        log::info!("mm3d: {page:?} to {target:?}");
                        self.target = target;
                        self.step = Some(Step::Close(0));
                    }
                    // the game's own L and R between Masks and Items, nothing past Gear and Map
                    None if matches!(page, Page::Gear | Page::Map) => input.buttons.remove(PadState::L | PadState::R),
                    None => {}
                }
            }
        }
        let Some(step) = self.step.take() else { return input };
        input.buttons = PadState::empty();
        let (opener, then) = self.target.opener();
        self.step = match step {
            Step::Close(n) => {
                input.buttons = PadState::B;
                Some(if n + 1 < PRESS { Step::Close(n + 1) } else { Step::Closed { waited: 0, clear: 0 } })
            }
            Step::Closed { waited, clear } => {
                let clear = if page == Page::None { clear + 1 } else { 0 };
                if clear >= SETTLED {
                    Some(Step::Open(0))
                } else if waited >= PATIENCE {
                    log::warn!("mm3d: the page didn't close");
                    None
                } else {
                    Some(Step::Closed { waited: waited + 1, clear })
                }
            }
            Step::Open(n) => {
                input.buttons = opener;
                Some(if n + 1 < PRESS { Step::Open(n + 1) } else { Step::Opened(0) })
            }
            Step::Opened(waited) => {
                let wanted = if then.is_some() { Page::Items } else { self.target };
                if page == wanted {
                    then.map(|_| Step::Ready(0))
                } else if waited >= PATIENCE {
                    log::warn!("mm3d: {:?} didn't open", self.target);
                    None
                } else {
                    Some(Step::Opened(waited + 1))
                }
            }
            Step::Ready(n) => Some(if n < SETTLING { Step::Ready(n + 1) } else { Step::Then(0) }),
            Step::Then(n) => {
                input.buttons = then.unwrap_or_default();
                (n + 1 < PRESS).then_some(Step::Then(n + 1))
            }
        };
        input
    }
}

/// the buttons a page takes, and what each does, for the hint bar under it
pub fn hints(page: Page) -> &'static [(&'static str, &'static str)] {
    match page {
        Page::Items | Page::Masks => &[("L/R", "Change tab"), ("A", "Choose"), ("B", "Return"), ("ZL", "Equip to I"), ("ZR", "Equip to II")],
        Page::Gear => &[("L/R", "Change tab"), ("A", "Choose"), ("B", "Return")],
        Page::Map => &[("L", "Items"), ("X", "Zoom in"), ("B", "Return")],
        Page::None => &[],
    }
}
