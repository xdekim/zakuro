//! Majora's Mask 3D's pause menus on the top screen, the way DekUI does it in an emulator:
//! the game's code (DekUI's Restoration + HD HUD build) gets svcs at three spots of its UI manager,
//! where it draws a screen's queue of layouts and where it draws each layout,
//! and while the top screen's UI is drawn the bottom screen's menu layouts go thru it too, moved and scaled

use zakuro_core::memory::Memory;
use zakuro_core::{Bus, Cpu, GuestHooks};

/// the svcs the patched code calls, and where, w/ the instruction each took the place of
pub const DRAW_SCREEN: (u32, u32, u32) = (0x00FF_FFF1, 0x0012_6814, 0xE1A0_4000); // mov r4, r0
pub const BEGIN_LAYOUT: (u32, u32, u32) = (0x00FF_FFF2, 0x0012_62F0, 0xE284_2008); // add r2, r4, #8
pub const END_LAYOUT: (u32, u32, u32) = (0x00FF_FFF3, 0x0012_62FC, 0xE586_0000); // str r0, [r6]

/// the UI manager's draw queues, by screen
const TOP_UI: u32 = 3;
const BOTTOM_UI: u32 = 5;

/// is the code patched for these hooks
pub fn patched(memory: &mut Memory) -> bool {
    [DRAW_SCREEN, BEGIN_LAYOUT, END_LAYOUT].iter().all(|&(svc, at, _)| memory.peek32(at) == 0xEF00_0000 | svc)
}

/// a layout's name, its resource's
fn layout_name(memory: &mut Memory, layout: u32) -> Option<String> {
    let resource = valid(memory.peek32(layout.checked_add(4)?))?;
    let name = valid(memory.peek32(resource + 0x18))?;
    let mut text = Vec::new();
    for i in 0..48 {
        let byte = memory.read8(name + i);
        if byte == 0 {
            return String::from_utf8(text).ok();
        }
        text.push(byte);
    }
    None
}

fn valid(pointer: u32) -> Option<u32> {
    (pointer >= 0x10_0000 && pointer & 3 == 0 && pointer < 0x4000_0000).then_some(pointer)
}

/// a queue's layouts, 16 priorities of up to 32 each
fn queue(memory: &mut Memory, queue: u32) -> Option<[Vec<u32>; 16]> {
    let queue = valid(queue)?;
    let mut buckets: [Vec<u32>; 16] = Default::default();
    let mut total = 0;
    for (priority, bucket) in buckets.iter_mut().enumerate() {
        let count = memory.peek32(queue + 0x804 + priority as u32 * 4);
        if count > 32 {
            return None;
        }
        for i in 0..count {
            bucket.push(valid(memory.peek32(queue + 4 + priority as u32 * 0x80 + i * 4))?);
        }
        total += count;
    }
    (memory.peek32(queue + 0x844) == total).then_some(buckets)
}

/// a 2D affine map, x' = xx x + xy y + tx, y' = yx x + yy y + ty, in the screen's pixels from its top left corner
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine {
    pub xx: f32,
    pub xy: f32,
    pub yx: f32,
    pub yy: f32,
    pub tx: f32,
    pub ty: f32,
}

impl Affine {
    pub fn scaled(scale: f32, tx: f32, ty: f32) -> Affine {
        Affine { xx: scale, xy: 0.0, yx: 0.0, yy: scale, tx, ty }
    }
}

/// a word changed for a draw, put back after it
struct Write {
    at: u32,
    before: u32,
}

/// maps the world matrix of a pane and all it draws, its children, an embedded layout's root or a group's,
/// writing down each word it changes, false when something isn't like a pane
/// (DekUI's NativeInventory::Hook::Transform)
fn transform(memory: &mut Memory, node: u32, map: Affine, writes: &mut Vec<Write>, seen: &mut Vec<u32>, depth: u32) -> bool {
    let Some(node) = valid(node) else { return false };
    if depth > 64 || seen.len() >= 4096 || seen.contains(&node) {
        return false;
    }
    seen.push(node);
    // the world matrix, rows at +e0 and +f0, x and y of each column read from them b4 any is written
    let x: Vec<f32> = (0..4).map(|col| f32::from_bits(memory.peek32(node + 0xe0 + col * 4))).collect();
    let y: Vec<f32> = (0..4).map(|col| f32::from_bits(memory.peek32(node + 0xf0 + col * 4))).collect();
    if x.iter().chain(&y).any(|value| !value.is_finite()) {
        return false;
    }
    for col in 0..4 {
        let shift = col == 3;
        let row0 = map.xx * x[col as usize] + map.xy * y[col as usize] + if shift { map.tx } else { 0.0 };
        let row1 = map.yx * x[col as usize] + map.yy * y[col as usize] + if shift { map.ty } else { 0.0 };
        for (at, value) in [(node + 0xe0 + col * 4, row0), (node + 0xf0 + col * 4, row1)] {
            writes.push(Write { at, before: memory.peek32(at) });
            memory.write32(at, value.to_bits());
        }
    }
    let embedded = memory.peek32(node + 0x20);
    let group = memory.peek32(node + 0x24);
    if embedded != 0 {
        return valid(embedded).is_some() && transform(memory, embedded + 8, map, writes, seen, depth + 1);
    }
    if group & 0xffff != 0xffff {
        let Some(owner) = valid(memory.peek32(node + 4)) else { return false };
        let count = memory.peek32(owner + 0x148);
        let list = memory.peek32(owner + 0x144);
        if group & 0xffff >= count || count > 1024 || valid(list).is_none() {
            return false;
        }
        let target = memory.peek32(list + (group & 0xffff) * 4);
        return target == 0 || (valid(target).is_some() && transform(memory, target + 4, map, writes, seen, depth + 1));
    }
    let count = memory.peek32(node + 0x18);
    let list = memory.peek32(node + 0x14);
    if count > 256 || (count > 0 && valid(list).is_none()) {
        return false;
    }
    for i in 0..count {
        let child = memory.peek32(list + i * 4);
        if child != 0 && !transform(memory, child, map, writes, seen, depth + 1) {
            return false;
        }
    }
    true
}

/// a queue's count of a priority, and its total
fn count_at(queue: u32, priority: u32) -> u32 {
    queue + 0x804 + priority * 4
}

/// the bottom screen's pause menu as the top screen draws it
pub struct Menus {
    /// where its layouts go on the top screen
    pub place: Affine,
    /// whether to, or only stand in for the instructions the hooks took the place of
    pub move_up: bool,
    /// set while the bottom screen shows nothing the player needs: its menu went up to the top one,
    /// or it shows the gameplay touch panel, as it does on the way into a menu
    pub shown: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// the bottom's menu went up this frame
    up: bool,
    /// what the queues held, for the debug log
    last_line: String,
    frame: u64,
    /// the screen whose queue is being drawn
    screen: u32,
    /// the top queue's counts b4 the bottom's layouts joined it, put back once it's drawn
    added: Option<(u32, Vec<(u32, u32)>, u32)>,
    /// the layouts that came from the bottom
    moved: Vec<u32>,
    /// the words each layout being drawn had changed, innermost last
    drawing: Vec<Vec<Write>>,
}

impl Default for Menus {
    fn default() -> Menus {
        Menus { place: Affine::scaled(0.5, 2.0, 32.0), move_up: true, shown: Default::default(), up: false, last_line: String::new(), frame: 0, screen: 0, added: None, moved: Vec::new(), drawing: Vec::new() }
    }
}

impl Menus {
    /// puts the top queue back like the game left it
    fn restore_queue(&mut self, memory: &mut Memory) {
        if let Some((queue, counts, total)) = self.added.take() {
            for (at, count) in counts {
                memory.write32(at, count);
            }
            memory.write32(queue + 0x844, total);
        }
        self.moved.clear();
    }

    /// the bottom screen's menu layouts join the top screen's queue, in the same priorities, after its own
    fn bring_up(&mut self, memory: &mut Memory, manager: u32) {
        let top = memory.peek32(manager + 8 + TOP_UI * 4);
        let bottom = memory.peek32(manager + 8 + BOTTOM_UI * 4);
        if top == bottom {
            return;
        }
        let (Some(from), Some(to)) = (queue(memory, bottom), queue(memory, top)) else { return };
        let names: Vec<String> = from.iter().flatten().map(|&layout| layout_name(memory, layout).unwrap_or_default()).collect();
        if log::log_enabled!(target: "zakuro::mm3d_menus", log::Level::Debug) {
            let mut kinds = names.clone();
            kinds.dedup();
            let top: Vec<String> = to.iter().flatten().map(|&layout| layout_name(memory, layout).unwrap_or_default()).collect();
            let line = format!("bottom {} | top {}", kinds.join(" "), top.join(" "));
            if line != self.last_line {
                log::debug!("frame {}: {line}", self.frame);
                self.last_line = line;
            }
        }
        // the gameplay panel, and the map's backdrop w/ the place's name the top screen also shows
        if names.iter().all(|name| name == "TouchPanel" || name == "MenuMapDungeon") {
            self.up = true;
        }
        if !names.iter().any(|name| name == "MenuItem" || name == "MenuMask") {
            return;
        }
        let mut counts = Vec::new();
        let total = memory.peek32(top + 0x844);
        let mut added = 0;
        for priority in 0..16u32 {
            let (own, theirs) = (&to[priority as usize], &from[priority as usize]);
            if theirs.is_empty() || own.len() + theirs.len() > 32 {
                continue;
            }
            counts.push((count_at(top, priority), own.len() as u32));
            for (i, &layout) in theirs.iter().enumerate() {
                memory.write32(top + 4 + priority * 0x80 + (own.len() + i) as u32 * 4, layout);
                self.moved.push(layout);
            }
            memory.write32(count_at(top, priority), (own.len() + theirs.len()) as u32);
            added += theirs.len() as u32;
        }
        memory.write32(top + 0x844, total + added);
        self.added = Some((top, counts, total));
        self.up = self.up || added > 0;
    }
}

impl GuestHooks for Menus {
    fn svc(&mut self, number: u32, cpu: &mut Cpu, memory: &mut Memory) -> bool {
        let regs = &mut cpu.regs;
        match number {
            n if n == DRAW_SCREEN.0 => {
                regs[4] = regs[0];
                let (manager, screen) = (regs[0], regs[1]);
                self.restore_queue(memory);
                self.screen = screen;
                if screen == 0 {
                    self.frame += 1;
                    self.shown.store(self.up, std::sync::atomic::Ordering::Relaxed);
                    self.up = false;
                }
                if screen == TOP_UI && self.move_up {
                    self.bring_up(memory, manager);
                }
            }
            n if n == BEGIN_LAYOUT.0 => {
                let layout = regs[4];
                regs[2] = layout.wrapping_add(8);
                let mut writes = Vec::new();
                if self.screen == TOP_UI && self.moved.contains(&layout) {
                    let mut seen = Vec::new();
                    if !transform(memory, layout + 8, self.place, &mut writes, &mut seen, 0) {
                        // half done is worse than not at all
                        for write in writes.drain(..).rev() {
                            memory.write32(write.at, write.before);
                        }
                    }
                }
                self.drawing.push(writes);
            }
            n if n == END_LAYOUT.0 => {
                memory.write32(regs[6], regs[0]);
                if let Some(writes) = self.drawing.pop() {
                    for write in writes.into_iter().rev() {
                        memory.write32(write.at, write.before);
                    }
                }
            }
            _ => return false,
        }
        true
    }
}
