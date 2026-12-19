//! game controllers, any the system knows, read thru gilrs,
//! plus the Switch's Pro Controller on macOS read from its reports, see pro_controller

use gilrs::{Axis, Button, EventType, Gamepad, Gilrs};
use zakuro_core::services::hid::{InputState, PadState};

use crate::pro_controller::{read_directly, Controllers, Report};
use crate::settings::PadButtons;
use crate::touch_controls::TouchControls;

/// how far a stick has to lean b4 it counts, some rest a bit off center
const DEADZONE: f32 = 0.15;

pub struct Gamepads {
    /// none when the system couldn't be asked for controllers
    gilrs: Option<Gilrs>,
    buttons: PadButtons,
    /// Pro Controllers read from their own reports, on macOS
    pro: Controllers,
    /// the buttons they held at the last poll, to tell which got pressed since
    pro_held: Vec<Button>,
    /// the running game's buttons that touch the bottom screen, see touch_controls
    touch: Option<TouchControls>,
    /// while the screens are switched for the touch screen, the touchpad touches it
    menu_mode: bool,
    /// after switching, the touchpad waits for the finger to lift, so the press that switched touches nothing
    touchpad_wait: std::cell::Cell<bool>,
    /// after the screens switch, the chord buttons still held from b4 press nothing till they're let go,
    /// so the press that opened a menu doesn't do what the button does in it too
    stale: std::cell::RefCell<Option<Vec<Button>>>,
}

/// is gilrs's reading of a controller left out, a Pro Controller's or DualSense's while one is read from its reports
fn left_out(pad: &Gamepad, reports: &[Report]) -> bool {
    !reports.is_empty() && read_directly(pad.vendor_id(), pad.product_id(), pad.name())
}

impl Gamepads {
    pub fn new(buttons: PadButtons) -> Gamepads {
        let gilrs = Gilrs::new()
            .inspect_err(|error| log::warn!("controllers are not available, {error}"))
            .ok();
        Gamepads {
            gilrs,
            buttons,
            pro: Controllers::new(),
            pro_held: Vec::new(),
            touch: None,
            menu_mode: false,
            touchpad_wait: std::cell::Cell::new(false),
            stale: std::cell::RefCell::new(Some(Vec::new())),
        }
    }

    /// the running game's touch controls, none for a game w/o
    pub fn set_touch_controls(&mut self, touch: Option<TouchControls>) {
        self.touch = touch;
        self.menu_mode = false;
    }

    pub fn touch_controls(&self) -> Option<&TouchControls> {
        self.touch.as_ref()
    }

    pub fn set_menu_mode(&mut self, on: bool) {
        self.menu_mode = on;
        self.touchpad_wait.set(true);
        // taken at the next poll, from the buttons held then
        *self.stale.borrow_mut() = None;
    }

    /// does the game get the button as its own, not taken by the touch controls
    fn the_games(&self, button: Button) -> bool {
        !self.touch.as_ref().is_some_and(|touch| touch.takes(button))
    }

    /// the console's buttons the held chord buttons press, but none for ones held since b4 the screens switched
    fn chords(&self, held: impl Fn(Button) -> bool) -> PadState {
        let Some(touch) = &self.touch else { return PadState::empty() };
        let mut stale = self.stale.borrow_mut();
        let stale = stale.get_or_insert_with(|| touch.chords.iter().chain(&touch.menu_chords).map(|&(button, _)| button).filter(|&button| held(button)).collect());
        stale.retain(|&button| held(button));
        touch.chord(self.menu_mode, |button| held(button) && !stale.contains(&button))
    }

    /// the point a held touch button holds down
    fn touch_point(&self, held: impl Fn(Button) -> bool) -> Option<(u16, u16)> {
        self.touch.as_ref()?.touch.iter().find(|&&(button, _)| held(button)).map(|&(_, point)| point)
    }

    pub fn set_buttons(&mut self, buttons: PadButtons) {
        self.buttons = buttons;
    }

    /// takes in what the controllers did since the last call and returns the buttons pressed meanwhile
    pub fn poll(&mut self) -> Vec<Button> {
        let mut pressed = Vec::new();
        let reports = self.pro.reports();
        if let Some(gilrs) = &mut self.gilrs {
            while let Some(event) = gilrs.next_event() {
                match event.event {
                    EventType::ButtonPressed(button, _) if !left_out(&gilrs.gamepad(event.id), &reports) => pressed.push(button),
                    EventType::Connected => {
                        log::info!("controller connected, {}", gilrs.gamepad(event.id).name());
                    }
                    EventType::Disconnected => log::info!("controller disconnected"),
                    _ => {}
                }
            }
        }
        let held: Vec<Button> = reports.iter().flat_map(|report| report.buttons.iter().copied()).collect();
        pressed.extend(held.iter().filter(|button| !self.pro_held.contains(button)));
        self.pro_held = held;
        pressed
    }

    /// is a PlayStation controller connected, a DualSense or a DualShock, by Sony's id or its name
    pub fn playstation(&self) -> bool {
        self.gilrs.as_ref().is_some_and(|gilrs| {
            gilrs.gamepads().any(|(_, pad)| {
                let name = pad.name().to_ascii_lowercase();
                pad.vendor_id() == Some(crate::pro_controller::SONY)
                    || ["dualsense", "dualshock", "ps5 controller", "ps4 controller", "ps3 controller"].iter().any(|kind| name.contains(kind))
            })
        })
    }

    /// does a controller hold button down
    pub fn holding(&self, button: Button) -> bool {
        let reports = self.pro.reports();
        reports.iter().any(|report| report.buttons.contains(&button))
            || self.gilrs.as_ref().is_some_and(|gilrs| {
                gilrs.gamepads().any(|(_, pad)| !left_out(&pad, &reports) && pad.is_pressed(button))
            })
    }

    /// what the controllers hold down, over what the keyboard does
    pub fn apply(&self, mut state: InputState) -> InputState {
        let reports = self.pro.reports();
        // w/ touch controls the touchpad touches only while the screens are switched for it
        let touchpad = self.touch.is_none() || self.menu_mode;
        let finger = reports.iter().any(|report| report.touch.is_some());
        if self.touchpad_wait.get() && !finger {
            self.touchpad_wait.set(false);
        }
        for report in &reports {
            for (button, bound) in self.buttons.map() {
                if report.buttons.contains(&bound) && self.the_games(bound) {
                    state.buttons.set(button, true);
                }
            }
            sticks(&mut state, report.left, report.right);
            if state.touch.is_none() {
                state.touch = self.touch_point(|button| report.buttons.contains(&button));
            }
            state.buttons |= self.chords(|button| report.buttons.contains(&button));
            // a finger on a DualSense's touchpad touches the bottom screen where it is, unless the mouse already does
            if let (None, Some([u, v]), true, false) = (state.touch, report.touch, touchpad, self.touchpad_wait.get()) {
                state.touch = Some((((u * 320.0) as u16).min(319), ((v * 240.0) as u16).min(239)));
            }
        }
        let Some(gilrs) = &self.gilrs else { return state };
        for (_, pad) in gilrs.gamepads() {
            if left_out(&pad, &reports) {
                continue;
            }
            for (button, bound) in self.buttons.map() {
                if pad.is_pressed(bound) && self.the_games(bound) {
                    state.buttons.set(button, true);
                }
            }
            if state.touch.is_none() {
                state.touch = self.touch_point(|button| pad.is_pressed(button));
            }
            state.buttons |= self.chords(|button| pad.is_pressed(button));
            // the d pad of some controllers is a pair of axes
            let dpad = [
                (PadState::RIGHT, pad.value(Axis::DPadX) > 0.5),
                (PadState::LEFT, pad.value(Axis::DPadX) < -0.5),
                (PadState::UP, pad.value(Axis::DPadY) > 0.5),
                (PadState::DOWN, pad.value(Axis::DPadY) < -0.5),
            ];
            for (button, held) in dpad {
                if held {
                    state.buttons.set(button, true);
                }
            }
            let left = [pad.value(Axis::LeftStickX), pad.value(Axis::LeftStickY)];
            let right = [pad.value(Axis::RightStickX), pad.value(Axis::RightStickY)];
            sticks(&mut state, left, right);
        }
        state
    }
}

/// the left stick is the circle pad and the right one the C stick, up positive like the console has it,
/// each once it leans past the deadzone
fn sticks(state: &mut InputState, [x, y]: [f32; 2], [cx, cy]: [f32; 2]) {
    if x.hypot(y) > DEADZONE {
        state.circle_x = x.clamp(-1.0, 1.0);
        state.circle_y = y.clamp(-1.0, 1.0);
    }
    if cx.hypot(cy) > DEADZONE {
        state.c_stick_x = cx.clamp(-1.0, 1.0);
        state.c_stick_y = cy.clamp(-1.0, 1.0);
    }
}

/// a controller button as a person would call it
pub fn button_name(button: Button) -> &'static str {
    match button {
        Button::South => "Bottom face",
        Button::East => "Right face",
        Button::North => "Top face",
        Button::West => "Left face",
        Button::LeftTrigger => "LB / L1",
        Button::RightTrigger => "RB / R1",
        Button::LeftTrigger2 => "LT / L2",
        Button::RightTrigger2 => "RT / R2",
        Button::Select => "Back / Select",
        Button::Start => "Start",
        Button::Mode => "Home",
        Button::LeftThumb => "Left stick",
        Button::RightThumb => "Right stick",
        Button::DPadUp => "D-pad up",
        Button::DPadDown => "D-pad down",
        Button::DPadLeft => "D-pad left",
        Button::DPadRight => "D-pad right",
        Button::C => "C",
        Button::Z => "Z",
        Button::Unknown => "unknown",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// w/ no controller, or no way to ask for one, the keyboard's input goes thru as it was
    #[test]
    fn no_controller_leaves_the_keyboard_alone() {
        let gamepads = Gamepads::new(PadButtons::default());
        if gamepads.gilrs.as_ref().is_some_and(|gilrs| gilrs.gamepads().next().is_some()) {
            return;
        }
        let state = InputState { buttons: PadState::A, circle_x: 1.0, circle_y: 0.0, touch: Some((1, 2)), ..InputState::default() };
        let applied = gamepads.apply(state);
        assert_eq!(applied.buttons, PadState::A);
        assert_eq!((applied.circle_x, applied.circle_y, applied.touch), (1.0, 0.0, Some((1, 2))));
    }
}
