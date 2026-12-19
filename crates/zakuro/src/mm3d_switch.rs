//! Majora's Mask 3D's pause pages in a row, Gear, Masks, Items and Map, L and R going from one to the next the way
//! the game goes between Masks and Items: the screen manager's told the next page, the outgoing one's close and the
//! incoming one's open aren't waited on, the paused scene's picture is kept and the incoming page shows at once,
//! as DekUI does it (Restoration + HD HUD v110, USA)

use zakuro_core::memory::Memory;
use zakuro_core::{Bus, System};

/// (svc, pc, the instr there) of each hook
/// the screen manager's tick, r0 its context
pub const TICK: (u32, u32, u32) = (0x00FF_FFD0, 0x0010_4DD0, 0xE1A0_4000); // mov r4, r0
/// its wait for a page to be ready, r1 its context, r2 the check it calls
pub const READY: (u32, u32, u32) = (0x00FF_FFD1, 0x0010_FDA4, 0xE12F_FF32); // blx r2
/// a layout's animation step, r0 the layout, s0 the frames it goes on
pub const ANIMATE: (u32, u32, u32) = (0x00FF_FFD2, 0x0016_1AEC, 0xE1A0_4000); // mov r4, r0
/// the paused scene's picture let go when Items and Masks close, open and Gear closes
pub const RELEASE_TAIL: (u32, u32, u32) = (0x00FF_FFD3, 0x005C_27B8, 0xEAEF_E2D8); // b 0x1bb320
pub const RELEASE_OPEN: (u32, u32, u32) = (0x00FF_FFD4, 0x005C_2468, 0x1BEF_58FD); // blne 0x198864
pub const RELEASE_GEAR: (u32, u32, u32) = (0x00FF_FFD5, 0x005A_5FF4, 0xEBEF_CA1A); // bl 0x198864
/// the map's close sound
pub const MAP_SOUND: (u32, u32, u32) = (0x00FF_FFD7, 0x0059_730C, 0xEBF1_A4F4); // bl 0x2006e4
pub const HOOKS: [(u32, u32, u32); 7] = [TICK, READY, ANIMATE, RELEASE_TAIL, RELEASE_OPEN, RELEASE_GEAR, MAP_SOUND];

const ITEMS: u32 = 0x0063_9EC4;
const MASKS: u32 = 0x0063_9F74;
const GEAR: u32 = 0x0063_A270;
const MAP: u32 = 0x0063_9DE4;
/// where the game keeps each page
const ITEMS_AT: u32 = 0x0065_6B10;
const GEAR_AT: u32 = 0x0065_6B0C;
const MASKS_AT: u32 = 0x0065_6B18;
const MAP_AT: u32 = 0x0065_6B14;
const RELEASE: u32 = 0x0019_8864;
const RELEASE_TAIL_TO: u32 = 0x001B_B320;
const MAP_SOUND_TO: u32 = 0x0020_06E4;

fn valid(pointer: u32) -> Option<u32> {
    (pointer >= 0x10_0000 && pointer & 3 == 0 && pointer < 0x4000_0000).then_some(pointer)
}

fn byte(memory: &mut Memory, at: u32) -> u8 {
    memory.read8(at)
}

fn named(memory: &mut Memory, at: u32, expected: &str) -> bool {
    if !(0x10_0000..0x3FFF_FFC0).contains(&at) {
        return false;
    }
    expected.bytes().chain(std::iter::once(0)).enumerate().all(|(i, want)| memory.read8(at + i as u32) == want)
}

fn layout_named(memory: &mut Memory, layout: u32, name: &str) -> bool {
    let Some(layout) = valid(layout) else { return false };
    let Some(resource) = valid(memory.peek32(layout + 4)) else { return false };
    let at = memory.peek32(resource + 0x18);
    named(memory, at, name)
}

/// a page change under way
#[derive(Default, Debug)]
pub struct Switch {
    context: u32,
    source: u32,
    target: u32,
    target_vtable: u32,
    opening_ticks: u32,
    waiting_ticks: u32,
    keep_capture: bool,
}

impl Switch {
    /// the change asked of the screen manager and not yet taken
    fn pending(&self, memory: &mut Memory, context: u32) -> bool {
        self.context != 0 && context == self.context && memory.peek32(context + 8) == self.source && memory.peek32(context + 12) == self.target
    }

    /// is the scene's picture the change keeps the one being let go
    fn keeps(&self, memory: &mut Memory, capture: u32) -> bool {
        if !self.keep_capture || !self.pending(memory, self.context) {
            return false;
        }
        let Some(ui) = valid(memory.peek32(self.context + 4)) else { return false };
        let Some(game) = valid(memory.peek32(ui + 0x16c)) else { return false };
        byte(memory, game + 0x13d) == 4 && capture == game + 0x11010
    }

    /// a pressed L or R on a page the game doesn't go on from itself becomes the change to the next one
    fn tick(&mut self, memory: &mut Memory, context: u32) {
        if self.context != 0 {
            self.waiting_ticks += 1;
            if context != self.context || self.waiting_ticks > 120 {
                *self = Switch::default();
                return;
            }
            if self.pending(memory, context) {
                return;
            }
            if memory.peek32(context + 8) == self.target && memory.peek32(context + 12) == 0 && self.opening_ticks > 0 {
                self.opening_ticks -= 1;
                return;
            }
            *self = Switch::default();
        }
        if valid(context).is_none() || memory.peek32(context + 12) != 0 || byte(memory, context + 16) != 1 || byte(memory, context + 17) != 1 {
            return;
        }
        let current = memory.peek32(context + 8);
        let Some(ui) = valid(memory.peek32(context + 4)) else { return };
        let Some(game) = valid(memory.peek32(ui + 0x16c)) else { return };
        if byte(memory, game + 0x13d) != 4 {
            return;
        }
        let pressed = memory.peek32(game + 0x34);
        let [items, gear, masks, map] = [ITEMS_AT, GEAR_AT, MASKS_AT, MAP_AT].map(|at| memory.peek32(at));
        if [items, gear, masks, map].iter().any(|&page| valid(page).is_none())
            || memory.peek32(items) != ITEMS
            || memory.peek32(masks) != MASKS
            || memory.peek32(gear) != GEAR
            || memory.peek32(map) != MAP
        {
            return;
        }
        // other buttons pressed with it leave it be
        if pressed & 0xc0f != 0 {
            return;
        }
        let shoulder = pressed & 0x300;
        let (target, vtable) = if (current == items && shoulder == 0x100) || (current == masks && shoulder == 0x200) {
            // browsing (2) or an item chosen (3)
            let state = byte(memory, current + 0x9f);
            if state != 2 && state != 3 {
                return;
            }
            let from_items = current == items;
            let panel = memory.peek32(current + 0xc0);
            if !layout_named(memory, panel, if from_items { "MenuItem" } else { "MenuMask" }) {
                return;
            }
            if from_items {
                // as Restoration's map shortcut, never back into soaring
                let mode = memory.peek32(map + 0x78c);
                memory.write32(map + 0x78c, mode & !0x00ff_0000);
                (map, MAP)
            } else {
                (gear, GEAR)
            }
        } else if current == gear && shoulder == 0x100 {
            let panel = memory.peek32(gear + 0x14);
            if byte(memory, gear + 0x194) != 2 || !layout_named(memory, panel, "MenuCollect") {
                return;
            }
            (masks, MASKS)
        } else if current == map && shoulder == 0x200 {
            let panel = memory.peek32(map + 0x18);
            if byte(memory, map + 0x78e) != 0 || !layout_named(memory, panel, "MenuMapDungeon") {
                return;
            }
            (items, ITEMS)
        } else {
            return;
        };
        // a map opened alone may have no picture of the scene, then Items takes its own
        let capture = memory.peek32(game + 0x11018);
        *self = Switch {
            context,
            source: current,
            target,
            target_vtable: vtable,
            opening_ticks: 1,
            waiting_ticks: 0,
            keep_capture: valid(capture).is_some(),
        };
        log::debug!("mm3d: page 0x{:08X} to 0x{target:08X}", memory.peek32(current));
        memory.write32(context + 12, target);
        // this press is taken
        memory.write32(game + 0x34, pressed & !shoulder);
    }

    /// the map's backdrop, shared w/ playing, seeks to the end of its own reveal
    fn finish_map_background(&self, memory: &mut Memory, layout: u32) {
        if byte(memory, self.target + 0x78d) != 0 || byte(memory, self.target + 0x78e) != 0 || !layout_named(memory, layout, "BackGround") {
            return;
        }
        let (Some(player), Some(intro)) = (valid(memory.peek32(layout + 0x170)), valid(memory.peek32(layout + 0x174))) else { return };
        let (name, duration, flags) = (memory.peek32(intro + 8), memory.peek32(intro + 12), memory.peek32(player + 8));
        if duration == 0 || duration > 120 || flags == 0 || !named(memory, name, "in_background_anim") {
            return;
        }
        memory.write32(player + 12, intro);
        memory.write32(player + 0x10, (duration as f32).to_bits());
        // playing, no loop, changed
        memory.write32(player + 8, (flags & 0xff00_0000) | 0x10001);
    }

    /// the map's title and X prompt seek to the end of their intro
    fn finish_map_hud(&self, memory: &mut Memory, layout: u32) {
        if !layout_named(memory, layout, "UpWorldMapHud") {
            return;
        }
        let (Some(player), intro) = (valid(memory.peek32(layout + 0x19c)), memory.peek32(layout + 0x1a4)) else { return };
        if valid(intro).is_none() || memory.peek32(player + 12) != intro {
            return;
        }
        let (flags, duration, name) = (memory.peek32(player + 8), memory.peek32(intro + 12), memory.peek32(intro + 8));
        if flags & 0xffff != 1 || duration == 0 || duration > 120 || !named(memory, name, "in_wmap_hud_anim") {
            return;
        }
        memory.write32(player + 0x10, (duration as f32).to_bits());
        memory.write32(player + 8, flags | 0x10000);
    }

    /// does the incoming page's layout skip to the end of its opening
    fn finish(&self, memory: &mut Memory, layout: u32) -> bool {
        if self.context == 0 || layout == 0 || memory.peek32(self.context + 8) != self.target || memory.peek32(self.context + 12) != 0 || memory.peek32(self.target) != self.target_vtable {
            return false;
        }
        let target = self.target;
        let owns = |memory: &mut Memory, offsets: &[u32]| offsets.iter().any(|&offset| memory.peek32(target + offset) == layout);
        match self.target_vtable {
            GEAR => owns(memory, &[0xc, 0x10, 0x14, 0x18, 0x130]),
            MAP => {
                if !owns(memory, &[0xc, 0x10, 0x14, 0x18, 0x1c, 0x20, 0x24, 0x2c]) {
                    return false;
                }
                // its reveal counter tops out at five
                memory.write32(target + 0x750, 5);
                if memory.peek32(target + 0x14) == layout {
                    self.finish_map_background(memory, layout);
                }
                if memory.peek32(target + 0x1c) == layout {
                    self.finish_map_hud(memory, layout);
                }
                true
            }
            _ => owns(memory, &[4, 8, 12, 0x24, 0x28, 0x68, 0xc0]),
        }
    }

    /// answers a hook, false for a number that isn't one of these
    pub fn svc(&mut self, number: u32, system: &mut System) -> bool {
        let (cpu, memory) = (&mut system.cpu, &mut system.memory);
        let regs = &mut cpu.regs;
        match number {
            n if n == TICK.0 => {
                self.tick(memory, regs[0]);
                regs[4] = regs[0];
            }
            n if n == READY.0 => {
                regs[14] = READY.1 + 4;
                if self.pending(memory, regs[1]) {
                    regs[0] = 1;
                    regs[15] = regs[14];
                } else {
                    regs[15] = regs[2] & !1;
                    cpu.cpsr.thumb = regs[2] & 1 != 0;
                }
            }
            n if n == ANIMATE.0 => {
                if self.finish(memory, regs[0]) {
                    cpu.vfp.regs[0] = 10.0f32.to_bits();
                }
                regs[4] = regs[0];
            }
            n if n == RELEASE_TAIL.0 => {
                // a tail branch, lr's the caller's
                regs[15] = if self.keeps(memory, regs[0]) { regs[14] } else { RELEASE_TAIL_TO };
            }
            n if n == RELEASE_OPEN.0 || n == RELEASE_GEAR.0 => {
                let at = if n == RELEASE_OPEN.0 { RELEASE_OPEN.1 } else { RELEASE_GEAR.1 };
                let keep = self.keeps(memory, regs[0]);
                regs[14] = at + 4;
                regs[15] = if keep { regs[14] } else { RELEASE };
                if keep && n == RELEASE_GEAR.0 {
                    // Gear also clears a byte on its graphics owner, kept when that's the shared picture's
                    let owner = memory.peek32(regs[0].wrapping_sub(0x11010) + 0x100);
                    let state = memory.peek32(0x0066_889c);
                    if valid(owner).is_some() && owner == state {
                        regs[15] = 0x005A_6000;
                    }
                }
            }
            n if n == MAP_SOUND.0 => {
                // a change from the map to Items stays in the menu, its exit sound's for real exits
                let switching = self.pending(memory, self.context) && self.target_vtable == ITEMS && memory.peek32(self.source) == MAP && memory.peek32(self.target) == ITEMS;
                regs[14] = MAP_SOUND.1 + 4;
                regs[15] = if switching { regs[14] } else { MAP_SOUND_TO };
            }
            _ => return false,
        }
        true
    }
}
