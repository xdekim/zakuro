//! Majora's Mask 3D's Items and Masks menus on the top screen, laid out the way DekUI does it in an emulator
//! (its src/mm3d/native_inventory.h): the game's code (DekUI's Restoration + HD HUD build) gets svcs where the pause
//! page draws, where the UI manager draws a screen's queue of layouts and where it draws each layout.
//! While the top screen's UI is drawn the bottom screen's menu goes thru it too, each part moved on its own:
//! the grid scaled down at the left, the I/X/Y/II strip turned into a row above it, the tabs under it,
//! the bottom screen's backdrop behind them and the item's description smaller at the right

use zakuro_core::memory::Memory;
use zakuro_core::{Bus, GuestHooks, System};

/// the svcs the patched code calls, and where, w/ the instruction each took the place of
pub const CAPTURE: (u32, u32, u32) = (0x00FF_FFF0, 0x0059_E3E8, 0xE1A0_4000); // mov r4, r0, the pause page in r0
pub const DRAW_SCREEN: (u32, u32, u32) = (0x00FF_FFF1, 0x0012_6814, 0xE1A0_4000); // mov r4, r0
pub const BEGIN_LAYOUT: (u32, u32, u32) = (0x00FF_FFF2, 0x0012_62F0, 0xE284_2008); // add r2, r4, #8
pub const END_LAYOUT: (u32, u32, u32) = (0x00FF_FFF3, 0x0012_62FC, 0xE586_0000); // str r0, [r6]
/// where the Items and Masks pages start and end, and where the item's 3D model is drawn (DekUI's item_preview.h)
pub const PAGE_OPEN: (u32, u32, u32) = (0x00FF_FFE0, 0x005C_250C, 0xE1A0_4000); // mov r4, r0, the page in r0, its controller in r1
pub const PAGE_CLOSE: (u32, u32, u32) = (0x00FF_FFE1, 0x005C_27DC, 0xE1A0_4000); // mov r4, r0
pub const MODELS: (u32, u32, u32) = (0x00FF_FFE2, 0x0011_1C6C, 0xE1A0_4000); // mov r4, r0, the models' context in r0
pub const MODEL_BEGIN: (u32, u32, u32) = (0x00FF_FFE3, 0x0011_22E4, 0xE1A0_1006); // mov r1, r6, its matrix in r6
pub const MODEL_END: (u32, u32, u32) = (0x00FF_FFE4, 0x0011_22EC, 0xE320_F000); // nop
/// where the pause screen copies the top screen's picture, to show the paused scene behind the menu
pub const SCENE_COPY: (u32, u32, u32) = (0x00FF_FFE5, 0x0012_0648, 0xE087_0108); // add r0, r7, r8, lsl #2
/// where the Gear page opens, r0 the page, and closes
pub const GEAR_OPEN: (u32, u32, u32) = (0x00FF_FFE6, 0x005A_6B44, 0xE1A0_4000); // mov r4, r0
pub const GEAR_CLOSE: (u32, u32, u32) = (0x00FF_FFE7, 0x005A_5FC8, 0xE1A0_5000); // mov r5, r0
/// how far Gear's backdrop is lowered to clear the title bar it's drawn over
const GEAR_BACKDROP_DROP: f32 = 31.0;
/// every hook the code's patched w/
pub const HOOKS: [(u32, u32, u32); 12] =
    [CAPTURE, DRAW_SCREEN, BEGIN_LAYOUT, END_LAYOUT, PAGE_OPEN, PAGE_CLOSE, MODELS, MODEL_BEGIN, MODEL_END, SCENE_COPY, GEAR_OPEN, GEAR_CLOSE];

/// the UI manager's draw queues, by screen
const TOP_BACKDROP: u32 = 0;
const TOP_UI: u32 = 3;
const BOTTOM_BACKDROP: u32 = 4;
const BOTTOM_UI: u32 = 5;

/// is the code patched for these hooks
pub fn patched(memory: &mut Memory) -> bool {
    HOOKS.iter().chain(&crate::mm3d_switch::HOOKS).all(|&(svc, at, _)| memory.peek32(at) & 0x0FFF_FFFF == 0x0F00_0000 | svc)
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

/// where a part goes, its left top corner moved by x, y and it scaled
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub x: f32,
    pub y: f32,
    pub scale: f32,
}

const fn pose(x: f32, y: f32, scale: f32) -> Pose {
    Pose { x, y, scale }
}

/// DekUI's own (resources/mm3d/defaults/presentation.json), made for a top screen 16:9 wide, whose left edge is
/// 13.3 pixels left of the console's: these are on the console's 400 wide one, moved right by as much
const WIDE: f32 = 40.0 / 3.0;

/// where the menu's parts go on the top screen
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// the grid, its panel and its icons
    pub panel: Pose,
    /// Masks' grid's further, its 6 columns being wider than Items' 5
    pub masks: Pose,
    /// the I/X/Y/II strip as a row, each slot spacing apart
    pub row: Pose,
    pub spacing: f32,
    /// the Return, Masks and Items tabs
    pub tabs: [Pose; 3],
    /// the bottom screen's brown backdrop
    pub backdrop: Pose,
    /// the item's description, around the middle of where it is
    pub description: Pose,
    /// the item's 3D model, in its own units, scaled around where it is
    pub model: Pose,
    /// Gear's panel, its strip of four event icons as a row, and its Return
    pub gear: Pose,
    pub gear_strip: Pose,
    pub gear_return: Affine,
}

impl Default for Placement {
    fn default() -> Placement {
        Placement {
            panel: pose(-12.7 + WIDE, 84.4, 0.57),
            masks: pose(1.8, 0.0, 0.97),
            // lower than DekUI's, whose strip covers the title bar's edge
            row: pose(-14.3 + WIDE, 34.0, 0.55),
            spacing: 68.6,
            // DekUI hides Return off the screen for a Gear tab of its own, this keeps it where that one is
            // raised by 7 from DekUI's, whose bottom edge cuts them off
            tabs: [pose(-14.9 + WIDE, 12.7, 0.62), pose(-34.1 + WIDE, 14.3, 0.64), pose(-65.4 + WIDE, 14.3, 0.64)],
            // up to the strip's right edge, the paused scene shows right of it (DekUI's own reaches further)
            backdrop: pose(150.0 - 320.0, 0.0, 1.0),
            description: pose(73.1, -6.0, 0.62),
            model: pose(3.55, 0.53, 0.87),
            gear: pose(-11.3 + WIDE, 84.6, 0.55),
            // lower like the slot row, DekUI hides Return off the screen
            gear_strip: pose(-259.6 + WIDE, 35.0, 0.59),
            gear_return: Affine::scaled(0.62, -14.9 + WIDE, 12.7 + 202.0 * (1.0 - 0.62)),
        }
    }
}

/// the strip's slots' anchors on the bottom screen (ItemIconSet2's item_set2_pos00..03)
const ANCHORS: [(f32, f32); 4] = [(292.0, 28.0), (293.0, 95.0), (283.0, 146.0), (292.0, 211.0)];
/// the slots' letters, I, X, Y and II, from their anchors on the bottom screen: at the square ones' top left corner,
/// up and left of the round ones
const LETTERS: [(f32, f32); 4] = [(-18.0, -16.0), (-19.0, -20.0), (-17.0, -20.0), (-17.0, -16.0)];
/// the tabs' anchors on the bottom screen, w/ their backing
const TAB_ANCHORS: [(f32, f32); 3] = [(0.0, 202.0), (64.0, 206.0), (154.0, 204.0)];
/// the middle of the description window on the top screen
const DESCRIPTION_MIDDLE: (f32, f32) = (200.0, 197.0);

impl Placement {
    fn grid(&self, masks: bool) -> Affine {
        let Pose { mut x, mut y, mut scale } = self.panel;
        if masks {
            x += self.masks.x;
            y += self.masks.y;
            scale *= self.masks.scale;
        }
        Affine::scaled(scale, x, y)
    }

    /// the whole strip turned a quarter, or a slot of it
    fn strip(&self, slot: Option<usize>) -> Affine {
        let Pose { x, y, scale } = self.row;
        match slot {
            None => Affine { xx: 0.0, xy: scale * (64.0 + 3.0 * self.spacing) / 240.0, yx: -scale, yy: 0.0, tx: x, ty: y + 320.0 * scale },
            Some(slot) => {
                let (ax, ay) = ANCHORS[slot];
                Affine::scaled(scale, x + scale * (32.0 + slot as f32 * self.spacing - ax), y + scale * (32.0 - ay))
            }
        }
    }

    fn tab(&self, index: usize) -> Affine {
        let Pose { x, y, scale } = self.tabs[index];
        let (ax, ay) = TAB_ANCHORS[index];
        Affine::scaled(scale, x + ax * (1.0 - scale), y + ay * (1.0 - scale))
    }

    /// Gear's strip of event icons turned into a row, all of it or an icon (its background's at (262,0,56,200)
    /// and its icons at (290,29+47*i) on the bottom screen)
    fn gear_strip(&self, slot: Option<usize>) -> Affine {
        let Pose { x, y, scale } = self.gear_strip;
        match slot {
            None => Affine { xx: 0.0, xy: scale, yx: -scale, yy: 0.0, tx: 260.0 + x, ty: y + 318.0 * scale },
            Some(slot) => {
                let cy = 29.0 + 47.0 * slot as f32;
                Affine::scaled(scale, 260.0 + x + scale * (cy - 290.0), y + scale * (28.0 - cy))
            }
        }
    }

    fn backdrop(&self) -> Affine {
        Affine::scaled(self.backdrop.scale, self.backdrop.x, self.backdrop.y)
    }

    fn description(&self) -> Affine {
        let Pose { x, y, scale } = self.description;
        let (mx, my) = DESCRIPTION_MIDDLE;
        Affine::scaled(scale, mx + x - scale * mx, my + y - scale * my)
    }
}

/// a word changed for a draw, put back after it
struct Write {
    at: u32,
    before: u32,
    after: u32,
}

/// the changes to a layout's panes for one draw, made only once all of them are known
#[derive(Default)]
struct Changes {
    writes: Vec<Write>,
    seen: Vec<u32>,
    /// the strip's I, X, Y and II hidden, for the controller's own marks drawn over where they are
    glyphs: bool,
    /// where those letters are, by slot, on the top screen in its pixels
    letters: Vec<(usize, f32, f32)>,
}

/// the controller's own marks for the pause strip's I, X, Y and II: whether to draw them,
/// and where the letters they take the place of are on the top screen, by slot, as the last frame drew them
#[derive(Clone, Copy, Debug, Default)]
pub struct Glyphs {
    pub on: bool,
    pub slots: [Option<(f32, f32)>; 4],
}

impl Changes {
    fn set(&mut self, memory: &mut Memory, at: u32, after: u32) {
        self.writes.push(Write { at, before: memory.peek32(at), after });
    }

    fn hide(&mut self, memory: &mut Memory, node: u32) {
        let flags = memory.peek32(node + 0xd4);
        self.set(memory, node + 0xd4, flags & !1);
    }

    fn apply(&self, memory: &mut Memory) {
        for write in &self.writes {
            memory.write32(write.at, write.after);
        }
    }
}

fn restore(memory: &mut Memory, writes: Vec<Write>) {
    for write in writes.into_iter().rev() {
        memory.write32(write.at, write.before);
    }
}

/// a string the game keeps, compared w/o reading past it
fn is_named(memory: &mut Memory, at: u32, expected: &str) -> bool {
    if valid(at & !3).is_none() {
        return false;
    }
    for (i, want) in expected.bytes().chain(std::iter::once(0)).enumerate() {
        if memory.read8(at + i as u32) != want {
            return false;
        }
    }
    true
}

/// a pane's name
fn named(memory: &mut Memory, node: u32, name: &str) -> bool {
    let at = memory.peek32(node + 0x10);
    is_named(memory, at, name)
}

/// a layout's resource's name
fn layout_named(memory: &mut Memory, layout: u32, name: &str) -> bool {
    let Some(layout) = valid(layout) else { return false };
    let Some(resource) = valid(memory.peek32(layout + 4)) else { return false };
    let at = memory.peek32(resource + 0x18);
    is_named(memory, at, name)
}

/// a pane's child by name
fn child(memory: &mut Memory, node: u32, name: &str) -> Option<u32> {
    children(memory, node)?.into_iter().find(|&kid| valid(kid).is_some() && named(memory, kid, name))
}

/// the HUD's I, X, Y and II above its item buttons hidden, the buttons a controller presses known by their place
fn hide_item_letters(memory: &mut Memory, hud: u32, changes: &mut Changes) -> bool {
    let set = |memory: &mut Memory| -> Option<u32> {
        let all = child(memory, hud + 8, "all")?;
        let group = child(memory, all, "item_button_g")?;
        let set = child(memory, group, "item_icon_set")?;
        let root = embedded_root(memory, set)?;
        child(memory, root, "all")
    };
    let Some(all) = set(memory) else { return false };
    let mut hid = false;
    for (icon, letter) in [("icon_item_1_g", "disp_1_pane"), ("icon_item_x_g", "disp_x_pane"), ("icon_item_y_g", "disp_y_pane"), ("icon_item_2_g", "disp_2_pane")] {
        if let Some(pane) = child(memory, all, icon).and_then(|icon| child(memory, icon, letter)) {
            changes.hide(memory, pane);
            hid = true;
        }
    }
    hid
}

/// a pane's children
fn children(memory: &mut Memory, node: u32) -> Option<Vec<u32>> {
    let count = memory.peek32(node + 0x18);
    let list = memory.peek32(node + 0x14);
    if count > 256 || (count > 0 && valid(list).is_none()) {
        return None;
    }
    Some((0..count).map(|i| memory.peek32(list + i * 4)).collect())
}

/// the I/X/Y/II slot a pane of the strip belongs to, and which part of it, its item first
fn strip_slot(memory: &mut Memory, node: u32) -> Option<(usize, usize)> {
    const NAMES: [[&str; 4]; 4] = [
        ["item_set2_pos00", "disp_1_pane", "btn_corner01_g", "bb00_cbtn01"],
        ["item_set2_pos01", "disp_x_pane", "btn_x_g", "bb00_xbtn"],
        ["item_set2_pos02", "disp_y_pane", "btn_y_g", "bb00_ybtn"],
        ["item_set2_pos03", "disp_2_pane", "btn_corner03_g", "bb00_cbtn03"],
    ];
    let at = memory.peek32(node + 0x10);
    for (slot, names) in NAMES.iter().enumerate() {
        for (part, name) in names.iter().enumerate() {
            if is_named(memory, at, name) {
                return Some((slot, part));
            }
        }
    }
    None
}

/// how a pane and what it draws are moved
#[derive(Clone, Copy)]
enum Map {
    Plain(Affine),
    /// the strip's panes, each by the slot it's in, the whole strip's by its own
    Strip(Option<usize>),
}

/// maps the world matrix of a pane and all it draws, its children, an embedded layout's root or a group's,
/// false when something isn't like a pane (DekUI's NativeInventory::Hook::Transform)
fn transform(memory: &mut Memory, node: u32, map: Map, place: &Placement, changes: &mut Changes, depth: u32) -> bool {
    let Some(node) = valid(node) else { return false };
    if depth > 64 || changes.seen.len() >= 4096 || changes.seen.contains(&node) {
        return false;
    }
    changes.seen.push(node);
    let (affine, map) = match map {
        Map::Plain(affine) => (affine, map),
        Map::Strip(mut slot) => {
            let part = strip_slot(memory, node).map(|(at, part)| {
                slot = Some(at);
                part
            });
            // the slot's letter, hidden for the controller's mark drawn over it
            if part == Some(1) && changes.glyphs {
                // where the game draws it, from its slot's anchor: a hidden pane's world matrix isn't worked out
                if let Some(at) = slot {
                    let ((ax, ay), (dx, dy)) = (ANCHORS[at], LETTERS[at]);
                    let (x, y) = (ax + dx, ay + dy);
                    let affine = place.strip(slot);
                    changes.letters.push((at, affine.xx * x + affine.xy * y + affine.tx, affine.yx * x + affine.yy * y + affine.ty));
                }
                changes.hide(memory, node);
            }
            // the item in a slot moves w/ it, as a layout of its own does
            if part == Some(0) {
                let affine = place.strip(slot);
                (affine, Map::Plain(affine))
            } else {
                (place.strip(slot), Map::Strip(slot))
            }
        }
    };
    // the world matrix, rows at +e0 and +f0, x and y of each column read from them b4 any is written
    let x: Vec<f32> = (0..4).map(|col| f32::from_bits(memory.peek32(node + 0xe0 + col * 4))).collect();
    let y: Vec<f32> = (0..4).map(|col| f32::from_bits(memory.peek32(node + 0xf0 + col * 4))).collect();
    if x.iter().chain(&y).any(|value| !value.is_finite()) {
        return false;
    }
    for col in 0..4usize {
        let shift = col == 3;
        let row0 = affine.xx * x[col] + affine.xy * y[col] + if shift { affine.tx } else { 0.0 };
        let row1 = affine.yx * x[col] + affine.yy * y[col] + if shift { affine.ty } else { 0.0 };
        changes.set(memory, node + 0xe0 + col as u32 * 4, row0.to_bits());
        changes.set(memory, node + 0xf0 + col as u32 * 4, row1.to_bits());
    }
    let embedded = memory.peek32(node + 0x20);
    let group = memory.peek32(node + 0x24);
    if embedded != 0 {
        return valid(embedded).is_some() && transform(memory, embedded + 8, map, place, changes, depth + 1);
    }
    if group & 0xffff != 0xffff {
        let Some(owner) = valid(memory.peek32(node + 4)) else { return false };
        let count = memory.peek32(owner + 0x148);
        let list = memory.peek32(owner + 0x144);
        if group & 0xffff >= count || count > 1024 || valid(list).is_none() {
            return false;
        }
        let target = memory.peek32(list + (group & 0xffff) * 4);
        return target == 0 || (valid(target).is_some() && transform(memory, target + 4, map, place, changes, depth + 1));
    }
    let Some(list) = children(memory, node) else { return false };
    list.into_iter().all(|child| child == 0 || transform(memory, child, map, place, changes, depth + 1))
}

/// the Items or Masks page as it last drew
#[derive(Clone, Debug, Default, PartialEq)]
struct Page {
    /// its MenuItem or MenuMask layout
    panel: u32,
    masks: bool,
    /// the grid's ItemIconButton layouts
    icons: Vec<u32>,
    /// the I/X/Y/II slots' ItemIconButton layouts
    slots: Vec<u32>,
    /// the CursorItemCollect layouts
    cursors: Vec<u32>,
    /// the bottom screen's CommonBottomBg
    backdrop: u32,
    /// the Gear page's, its MenuCollect as the panel, at this address
    gear: Option<u32>,
}

impl Page {
    /// the page the pause screen's draw has in r0, when it's Items' or Masks'
    fn read(memory: &mut Memory, page: u32) -> Option<Page> {
        valid(page)?;
        let panel = memory.peek32(page + 0xc0);
        let masks = layout_named(memory, panel, "MenuMask");
        if !masks && !layout_named(memory, panel, "MenuItem") {
            return None;
        }
        let columns = if masks { 6 } else { 5 };
        let mut icons = Vec::new();
        for i in 0..4 * columns {
            let icon = memory.peek32(page + 0xd0 + i * 4);
            if !layout_named(memory, icon, "ItemIconButton") {
                return None;
            }
            icons.push(icon);
        }
        let mut slots = Vec::new();
        for i in 0..4 {
            let icon = memory.peek32(page + 0x2c + i * 4);
            if !layout_named(memory, icon, "ItemIconButton") {
                return None;
            }
            slots.push(icon);
        }
        let mut cursors = Vec::new();
        for i in 0..2 {
            let cursor = memory.peek32(page + 8 + i * 4);
            if layout_named(memory, cursor, "CursorItemCollect") {
                cursors.push(cursor);
            }
        }
        let backdrop = Some(memory.peek32(page + 4)).filter(|&backdrop| layout_named(memory, backdrop, "CommonBottomBg")).unwrap_or(0);
        Some(Page { panel, masks, icons, slots, cursors, backdrop, gear: None })
    }

    /// the Gear page as it opens, r0 at GEAR_OPEN
    fn read_gear(memory: &mut Memory, page: u32) -> Option<Page> {
        valid(page)?;
        let panel = memory.peek32(page + 0x14);
        let cursor = memory.peek32(page + 0x130);
        if !layout_named(memory, panel, "MenuCollect") || !layout_named(memory, cursor, "CursorItemCollect") {
            return None;
        }
        let backdrop = Some(memory.peek32(page + 0x18)).filter(|&backdrop| layout_named(memory, backdrop, "CommonBottomBg")).unwrap_or(0);
        Some(Page { panel, masks: false, icons: Vec::new(), slots: Vec::new(), cursors: vec![cursor], backdrop, gear: Some(page) })
    }

    /// whether two layouts sit at the same place, as a cursor on the icon it's over
    fn same_place(memory: &mut Memory, a: u32, b: u32) -> bool {
        (0..3).all(|i| {
            let (one, other) = (f32::from_bits(memory.peek32(a + 0x44 + i * 4)), f32::from_bits(memory.peek32(b + 0x44 + i * 4)));
            one.is_finite() && other.is_finite() && (one - other).abs() <= 0.001
        })
    }

    /// what a layout is to the menu on the top screen
    fn role(&self, memory: &mut Memory, layout: u32) -> Option<Role> {
        if layout == self.panel {
            return Some(Role::Panel);
        }
        if self.icons.contains(&layout) {
            return Some(Role::Grid);
        }
        if let Some(slot) = self.slots.iter().position(|&icon| icon == layout) {
            return Some(Role::Slot(slot));
        }
        if let Some(page) = self.gear.filter(|_| self.cursors.contains(&layout)) {
            // the slot it's on, the event icons' first
            let slot = (memory.peek32(page + 0x194) >> 8) & 255;
            return Some(Role::GearCursor((slot < 4).then_some(slot as usize)));
        }
        if self.cursors.contains(&layout) {
            if self.icons.clone().into_iter().any(|icon| Self::same_place(memory, layout, icon)) {
                return Some(Role::Grid);
            }
            if let Some(slot) = self.slots.clone().into_iter().position(|icon| Self::same_place(memory, layout, icon)) {
                return Some(Role::SlotCursor(slot));
            }
        }
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Role {
    Panel,
    Grid,
    Slot(usize),
    SlotCursor(usize),
    /// on an event icon, or on the panel
    GearCursor(Option<usize>),
}

/// the queue's buckets written back
fn write_queue(memory: &mut Memory, queue: u32, buckets: &[Vec<u32>; 16]) {
    let mut total = 0;
    for (priority, bucket) in buckets.iter().enumerate() {
        for (i, &layout) in bucket.iter().enumerate() {
            memory.write32(queue + 4 + priority as u32 * 0x80 + i as u32 * 4, layout);
        }
        memory.write32(queue + 0x804 + priority as u32 * 4, bucket.len() as u32);
        total += bucket.len() as u32;
    }
    memory.write32(queue + 0x844, total);
}

/// the bottom screen's Items and Masks menus as the top screen draws them
pub struct Menus {
    pub place: Placement,
    /// L and R going between the pause pages
    switch: crate::mm3d_switch::Switch,
    /// whether to, or only stand in for the instructions the hooks took the place of
    pub move_up: bool,
    /// the letters above the HUD's item buttons hidden while playing
    pub hide_hud_letters: bool,
    /// the controller's marks for the strip, read and told back each frame
    pub glyphs: std::sync::Arc<std::sync::Mutex<Glyphs>>,
    /// the strip's letters found while drawing this frame
    letters: [Option<(f32, f32)>; 4],
    /// set while the bottom screen shows nothing the player needs: its menu went up to the top one,
    /// or it shows the gameplay touch panel, as it does on the way into a menu
    pub shown: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// the pause page the game shows, a crate::mm3d_pages::Page
    pub page_shown: std::sync::Arc<std::sync::atomic::AtomicU8>,
    /// the bottom's menu went up this frame
    up: bool,
    /// the page the pause screen last drew
    page: Option<Page>,
    /// the open Gear page
    gear: Option<Page>,
    /// the layouts that went up this frame
    moved: Vec<u32>,
    /// the screen whose queue is being drawn
    screen: u32,
    /// a queue's counts b4 layouts joined it, put back once it's drawn
    added: Option<(u32, [Vec<u32>; 16])>,
    /// the words each layout being drawn had changed, innermost last
    drawing: Vec<Vec<Write>>,
    /// the open Items or Masks page and its models' context
    model_page: Option<(u32, u32)>,
    /// the models being drawn are the page's, and the first one's place, the rest scaled around it
    models: bool,
    anchor: Option<[f32; 3]>,
    /// the queues' layouts, for the debug log
    last_queues: String,
    /// the model matrix being drawn, as it was
    model: Option<(u32, [u32; 12])>,
}

impl Default for Menus {
    fn default() -> Menus {
        Menus {
            place: Placement::default(),
            switch: Default::default(),
            move_up: true,
            hide_hud_letters: true,
            // ZAKURO_MM3D_GLYPHS=1 hides the strip's letters w/o a window to draw the marks, to see where they'd go
            glyphs: std::sync::Arc::new(std::sync::Mutex::new(Glyphs { on: std::env::var_os("ZAKURO_MM3D_GLYPHS").is_some(), slots: [None; 4] })),
            letters: [None; 4],
            shown: Default::default(),
            page_shown: Default::default(),
            up: false,
            page: None,
            gear: None,
            moved: Vec::new(),
            screen: 0,
            added: None,
            drawing: Vec::new(),
            model_page: None,
            models: false,
            anchor: None,
            last_queues: String::new(),
            model: None,
        }
    }
}

impl Menus {
    /// puts a queue back like the game left it, once its screen's drawn
    /// puts back the queue changed for the screen just drawn, keeping what the game added to it meanwhile:
    /// drawing a page can show its description, which joins the queue then
    fn restore_queue(&mut self, memory: &mut Memory) {
        let Some((at, before)) = self.added.take() else { return };
        let Some(now) = queue(memory, at) else {
            write_queue(memory, at, &before);
            return;
        };
        let mut restored = before.clone();
        for (priority, bucket) in now.iter().enumerate() {
            for &layout in bucket {
                let ours = self.moved.contains(&layout);
                let known = before.iter().flatten().any(|&had| had == layout);
                if !ours && !known && restored[priority].len() < 32 {
                    restored[priority].push(layout);
                }
            }
        }
        write_queue(memory, at, &restored);
    }

    fn queues(memory: &mut Memory, manager: u32, from: u32, to: u32) -> Option<(u32, [Vec<u32>; 16], u32, [Vec<u32>; 16])> {
        let (from_at, to_at) = (memory.peek32(manager + 8 + from * 4), memory.peek32(manager + 8 + to * 4));
        if from_at == to_at {
            return None;
        }
        Some((from_at, queue(memory, from_at)?, to_at, queue(memory, to_at)?))
    }

    /// the bottom screen's backdrop goes behind the top screen's scene, last of its backdrops
    fn backdrop_up(&mut self, memory: &mut Memory, manager: u32, screen: u32) {
        let Some(page) = self.current(memory) else { return };
        if page.backdrop == 0 {
            return;
        }
        let Some((bottom_at, mut bottom, top_at, top)) = Self::queues(memory, manager, BOTTOM_BACKDROP, screen) else { return };
        let ui = memory.peek32(manager + 8 + BOTTOM_UI * 4);
        if !queue(memory, ui).is_some_and(|buckets| buckets.iter().flatten().any(|&layout| layout == page.panel)) {
            return;
        }
        if bottom.iter().flatten().filter(|&&layout| layout == page.backdrop).count() != 1 || top[15].len() >= 32 {
            return;
        }
        for bucket in bottom.iter_mut() {
            bucket.retain(|&layout| layout != page.backdrop);
        }
        write_queue(memory, bottom_at, &bottom);
        let mut moved = top.clone();
        if page.gear.is_some() {
            moved[0].push(page.backdrop);
        } else {
            moved[15].push(page.backdrop);
        }
        write_queue(memory, top_at, &moved);
        // the queue's as it was b4 any change this frame
        if !self.added.as_ref().is_some_and(|(at, _)| *at == top_at) {
            self.added = Some((top_at, top));
        }
        self.moved.push(page.backdrop);
    }

    /// the bottom screen's menu joins the top screen's queue, in the same priorities, after its own
    fn bring_up(&mut self, memory: &mut Memory, manager: u32) {
        let Some(page) = self.current(memory) else { return };
        let Some((_, bottom, top_at, top)) = Self::queues(memory, manager, BOTTOM_UI, TOP_UI) else { return };
        if bottom.iter().flatten().filter(|&&layout| layout == page.panel).count() != 1 || top.iter().flatten().any(|&layout| layout == page.panel) {
            return;
        }
        let mut moved = top.clone();
        for (priority, bucket) in bottom.iter().enumerate() {
            for &layout in bucket {
                if page.role(memory, layout).is_some() && !moved[priority].contains(&layout) {
                    moved[priority].push(layout);
                    self.moved.push(layout);
                }
            }
            if moved[priority].len() > 32 {
                self.moved.clear();
                return;
            }
        }
        write_queue(memory, top_at, &moved);
        self.added = Some((top_at, top));
        self.up = true;
    }

    /// what went up isn't drawn on the bottom screen too, but for the panel's other parts
    fn leave_bottom(&mut self, memory: &mut Memory, manager: u32) {
        let Some(page) = self.current(memory) else { return };
        let at = memory.peek32(manager + 8 + BOTTOM_UI * 4);
        let Some(mut bottom) = queue(memory, at) else { return };
        let before = bottom.clone();
        for bucket in bottom.iter_mut() {
            bucket.retain(|&layout| layout == page.panel || !self.moved.contains(&layout));
        }
        write_queue(memory, at, &bottom);
        self.added = Some((at, before));
    }

    /// the open page, Gear's while it's open
    fn current(&self, memory: &mut Memory) -> Option<Page> {
        match &self.gear {
            Some(gear) if layout_named(memory, gear.panel, "MenuCollect") => Some(gear.clone()),
            _ => self.page.clone(),
        }
    }

    /// the screen the bottom's backdrop goes in: Items and Masks draw the paused scene as a picture in the first,
    /// Gear keeps the scene live, so it goes after the title bar in the top's HUD, lowered below the bar
    fn backdrop_screen(page: &Page) -> u32 {
        if page.gear.is_some() {
            TOP_BACKDROP + 2
        } else {
            TOP_BACKDROP
        }
    }

    /// the changes a layout's draw needs on the screen being drawn
    fn prepare(&self, memory: &mut Memory, layout: u32) -> Option<Changes> {
        if log::log_enabled!(log::Level::Trace) {
            if let Ok(wanted) = std::env::var("ZAKURO_MM3D_DUMP") {
                if layout_named(memory, layout, &wanted) {
                    dump_tree(memory, layout);
                }
            }
        }
        if self.hide_hud_letters && layout_named(memory, layout, "Hud2") {
            let mut changes = Changes::default();
            return hide_item_letters(memory, layout, &mut changes).then_some(changes);
        }
        let page = &self.current(memory)?;
        let mut changes = Changes { glyphs: self.glyphs.lock().is_ok_and(|glyphs| glyphs.on), ..Changes::default() };
        if self.screen == Self::backdrop_screen(page) && layout == page.backdrop && self.moved.contains(&layout) {
            let mut place = self.place.backdrop();
            if page.gear.is_some() {
                // drawn after the title bar, so below it
                place.ty += GEAR_BACKDROP_DROP;
            }
            return transform(memory, layout + 8, Map::Plain(place), &self.place, &mut changes, 0).then_some(changes);
        }
        if !self.moved.contains(&page.panel) {
            return None;
        }
        if self.screen == TOP_UI && layout_named(memory, layout, "MessageWindow") {
            return transform(memory, layout + 8, Map::Plain(self.place.description()), &self.place, &mut changes, 0).then_some(changes);
        }
        let role = page.role(memory, layout)?;
        if role != Role::Panel && self.screen != TOP_UI {
            return None;
        }
        let ok = match role {
            Role::Panel => self.prepare_panel(memory, page, &mut changes),
            Role::Grid => transform(memory, layout + 8, Map::Plain(self.place.grid(page.masks)), &self.place, &mut changes, 0),
            Role::Slot(slot) | Role::SlotCursor(slot) => transform(memory, layout + 8, Map::Plain(self.place.strip(Some(slot))), &self.place, &mut changes, 0),
            Role::GearCursor(Some(slot)) => transform(memory, layout + 8, Map::Plain(self.place.gear_strip(Some(slot))), &self.place, &mut changes, 0),
            Role::GearCursor(None) => {
                let Pose { x, y, scale } = self.place.gear;
                transform(memory, layout + 8, Map::Plain(Affine::scaled(scale, x, y)), &self.place, &mut changes, 0)
            }
        };
        ok.then_some(changes)
    }

    /// the panel draws on both screens, the grid, strip and tabs on the top one and the rest on the bottom
    fn prepare_panel(&self, memory: &mut Memory, page: &Page, changes: &mut Changes) -> bool {
        let Some(root) = children(memory, page.panel + 8) else { return false };
        let [all] = root[..] else { return false };
        if !named(memory, all, "all") {
            return false;
        }
        let Some(parts) = children(memory, all) else { return false };
        if page.gear.is_some() {
            return self.prepare_gear(memory, parts, changes);
        }
        const GRID: [&str; 8] = ["item_panel_g", "item_set_pos_g", "mask_panel_g", "mask_set_pos_g", "set_frame0_g", "set_frame1_g", "set_frame2_g", "set_frame3_g"];
        for part in parts {
            if valid(part).is_none() {
                return false;
            }
            let grid = GRID.iter().any(|name| named(memory, part, name));
            let strip = named(memory, part, "right_item_set_l");
            let back = named(memory, part, "btn_return_l");
            let tabs = named(memory, part, "btn_item_omen_g");
            // Return's B, as in DekUI it's not drawn
            let up = (grid || strip || tabs) && !back;
            if up != (self.screen == TOP_UI) {
                changes.hide(memory, part);
                continue;
            }
            if self.screen != TOP_UI {
                continue;
            }
            let ok = if tabs {
                self.prepare_tabs(memory, part, changes)
            } else {
                let map = if strip {
                    Map::Strip(None)
                } else if back {
                    Map::Plain(self.place.tab(0))
                } else {
                    Map::Plain(self.place.grid(page.masks))
                };
                transform(memory, part, map, &self.place, changes, 0)
            };
            if !ok {
                return false;
            }
        }
        true
    }

    /// Gear's MenuCollect draws all on the top screen, its panel, its event icons as a row and its Return,
    /// the Options button and the tab back to the other pages, which L does, nowhere
    fn prepare_gear(&self, memory: &mut Memory, parts: Vec<u32>, changes: &mut Changes) -> bool {
        for part in parts {
            if valid(part).is_none() {
                return false;
            }
            if self.screen != TOP_UI || named(memory, part, "btn_option_g") || named(memory, part, "btn_return_top_g") {
                changes.hide(memory, part);
                continue;
            }
            let ok = if named(memory, part, "left_base_g") {
                let Pose { x, y, scale } = self.place.gear;
                transform(memory, part, Map::Plain(Affine::scaled(scale, x, y)), &self.place, changes, 0)
            } else if named(memory, part, "right_base_g") {
                self.prepare_gear_strip(memory, part, changes)
            } else if named(memory, part, "btn_return_l") {
                changes.hide(memory, part);
                true
            } else {
                false
            };
            if !ok {
                return false;
            }
        }
        true
    }

    /// the strip's background turned, its four event icons in a row
    fn prepare_gear_strip(&self, memory: &mut Memory, group: u32, changes: &mut Changes) -> bool {
        let Some(list) = children(memory, group) else { return false };
        const ICONS: [&str; 4] = ["icon_event00_l", "icon_event01_l", "icon_event02_l", "icon_event03_l"];
        for child in list {
            let slot = ICONS.iter().position(|name| named(memory, child, name));
            if slot.is_none() && !named(memory, child, "right_base_pane") {
                return false;
            }
            if !transform(memory, child, Map::Plain(self.place.gear_strip(slot)), &self.place, changes, 0) {
                return false;
            }
        }
        true
    }

    /// the Masks and Items tabs, each w/ its backing
    fn prepare_tabs(&self, memory: &mut Memory, group: u32, changes: &mut Changes) -> bool {
        let Some(list) = children(memory, group) else { return false };
        const NAMES: [(&str, usize); 4] = [("btn_omen_l", 1), ("bb_item_omen_pane00", 1), ("btn_item_l", 2), ("bb_item_omen_pane01", 2)];
        for child in list {
            let Some(&(_, tab)) = NAMES.iter().find(|(name, _)| named(memory, child, name)) else { return false };
            if !transform(memory, child, Map::Plain(self.place.tab(tab)), &self.place, changes, 0) {
                return false;
            }
        }
        true
    }
}

impl GuestHooks for Menus {
    fn svc(&mut self, number: u32, system: &mut System) -> bool {
        if crate::mm3d_switch::HOOKS.iter().any(|&(svc, _, _)| svc == number) {
            return self.switch.svc(number, system);
        }
        if number == SCENE_COPY.0 {
            let regs = &mut system.cpu.regs;
            regs[0] = regs[7].wrapping_add(regs[8] << 2);
            let eye = regs[4];
            let display = system.memory.peek32(regs[0] + if eye == 0 { 0xc } else { 0x14 });
            // the GPU keeps the picture it showed, which the CPU's reads of color buffers don't ask for
            system.sync_gpu(display, 400 * 240 * 3);
            return true;
        }
        let (cpu, memory) = (&mut system.cpu, &mut system.memory);
        let regs = &mut cpu.regs;
        match number {
            n if n == CAPTURE.0 => {
                regs[4] = regs[0];
                if self.move_up {
                    self.page = Page::read(memory, regs[0]);
                }
            }
            n if n == DRAW_SCREEN.0 => {
                regs[4] = regs[0];
                let (manager, screen) = (regs[0], regs[1]);
                self.restore_queue(memory);
                self.screen = screen;
                if !self.move_up {
                    if screen == TOP_UI && log::log_enabled!(log::Level::Debug) {
                        self.log_queues(memory, manager);
                    }
                    return true;
                }
                match screen {
                    TOP_BACKDROP => {
                        self.shown.store(self.up, std::sync::atomic::Ordering::Relaxed);
                        self.up = false;
                        self.moved.clear();
                        self.note_bottom(memory, manager);
                        self.note_page(memory, manager);
                        if self.current(memory).is_some_and(|page| Self::backdrop_screen(&page) == screen) {
                            self.backdrop_up(memory, manager, screen);
                        }
                    }
                    1 | 2 if self.current(memory).is_some_and(|page| Self::backdrop_screen(&page) == screen) => self.backdrop_up(memory, manager, screen),
                    TOP_UI => {
                        if log::log_enabled!(log::Level::Debug) {
                            self.log_queues(memory, manager);
                        }
                        self.bring_up(memory, manager);
                        // the letters the last frame drew, told to the window's marks
                        if let Ok(mut glyphs) = self.glyphs.lock() {
                            let slots = std::mem::take(&mut self.letters);
                            if slots != glyphs.slots {
                                log::debug!("the strip's letters at {slots:?}");
                            }
                            glyphs.slots = slots;
                        }
                    }
                    BOTTOM_UI if self.up => self.leave_bottom(memory, manager),
                    _ => {}
                }
            }
            n if n == BEGIN_LAYOUT.0 => {
                let layout = regs[4];
                regs[2] = layout.wrapping_add(8);
                let changes = if self.move_up { self.prepare(memory, layout) } else { None };
                let changes = changes.unwrap_or_default();
                for &(slot, x, y) in &changes.letters {
                    if let Some(letter) = self.letters.get_mut(slot) {
                        *letter = Some((x, y));
                    }
                }
                changes.apply(memory);
                self.drawing.push(changes.writes);
            }
            n if n == PAGE_OPEN.0 => {
                regs[4] = regs[0];
                let (page, controller) = (regs[0], regs[1]);
                self.model_page = None;
                if self.move_up && valid(page).is_some() && valid(controller).is_some() {
                    let panel = memory.peek32(page + 0xc0);
                    let context = memory.peek32(controller + 4);
                    if valid(context).is_some() && (layout_named(memory, panel, "MenuItem") || layout_named(memory, panel, "MenuMask")) {
                        self.model_page = Some((page, context));
                    }
                }
            }
            n if n == GEAR_OPEN.0 => {
                regs[4] = regs[0];
                if self.move_up {
                    self.gear = Page::read_gear(memory, regs[0]);
                    // its item's model moves like Items' does
                    let context = if valid(regs[1]).is_some() { memory.peek32(regs[1] + 4) } else { 0 };
                    self.model_page = (self.gear.is_some() && valid(context).is_some()).then_some((regs[0], context));
                }
            }
            n if n == GEAR_CLOSE.0 => {
                regs[5] = regs[0];
                if self.gear.as_ref().is_some_and(|gear| gear.gear == Some(regs[0])) {
                    self.gear = None;
                }
                if self.model_page.is_some_and(|(page, _)| page == regs[0]) {
                    self.model_page = None;
                }
            }
            n if n == PAGE_CLOSE.0 => {
                regs[4] = regs[0];
                if self.model_page.is_some_and(|(page, _)| page == regs[0]) {
                    self.model_page = None;
                }
            }
            n if n == MODELS.0 => {
                regs[4] = regs[0];
                self.models = self.model_page.is_some_and(|(_, context)| context == regs[0]);
                self.anchor = None;
            }
            n if n == MODEL_BEGIN.0 => {
                regs[1] = regs[6];
                let (context, at) = (regs[4], regs[6]);
                self.model = None;
                if self.models && self.up_last() && self.model_page.is_some_and(|(_, own)| own == context) && valid(at).is_some() {
                    self.move_model(memory, at);
                }
            }
            n if n == MODEL_END.0 => {
                if let Some((at, saved)) = self.model.take() {
                    for (i, word) in saved.into_iter().enumerate() {
                        memory.write32(at + i as u32 * 4, word);
                    }
                }
            }
            n if n == END_LAYOUT.0 => {
                memory.write32(regs[6], regs[0]);
                if let Some(writes) = self.drawing.pop() {
                    restore(memory, writes);
                }
            }
            _ => return false,
        }
        true
    }
}

impl Menus {
    /// what each screen draws, when it changes
    fn log_queues(&mut self, memory: &mut Memory, manager: u32) {
        let mut line = String::new();
        for screen in 0..6 {
            let at = memory.peek32(manager + 8 + screen * 4);
            let Some(buckets) = queue(memory, at) else { continue };
            line += &format!(" | {screen}:");
            for (priority, bucket) in buckets.iter().enumerate() {
                for &layout in bucket {
                    let name = valid(memory.peek32(layout + 4)).map(|resource| memory.peek32(resource + 0x18)).unwrap_or(0);
                    let mut text = String::new();
                    for i in 0..32 {
                        let byte = if valid(name & !3).is_some() { memory.read8(name + i) } else { 0 };
                        if byte == 0 {
                            break;
                        }
                        text.push(byte as char);
                    }
                    line += &format!(" {priority}.{text}");
                }
            }
        }
        let page = memory.peek32(0x656b0c);
        line += &format!(" | page 0x{page:08X} vtable 0x{:08X}", if valid(page).is_some() { memory.peek32(page) } else { 0 });
        if line != self.last_queues {
            log::debug!("queues{line}");
            self.last_queues = line;
        }
    }

    /// which pause page the game shows, by the layouts it draws
    fn note_page(&mut self, memory: &mut Memory, manager: u32) {
        use crate::mm3d_pages::Page;
        let mut page = Page::None;
        for screen in 0..6 {
            let at = memory.peek32(manager + 8 + screen * 4);
            let Some(buckets) = queue(memory, at) else { continue };
            for layout in buckets.into_iter().flatten() {
                for (name, kind) in [("MenuItem", Page::Items), ("MenuMask", Page::Masks), ("UpWorldMapBG", Page::Map), ("MenuMapDungeon", Page::Map), ("UpCollect", Page::Gear)] {
                    if layout_named(memory, layout, name) {
                        page = kind;
                    }
                }
            }
        }
        self.page_shown.store(page as u8, std::sync::atomic::Ordering::Relaxed);
    }

    /// the menu went up the last frame, as the models draw b4 the UI
    fn up_last(&self) -> bool {
        self.shown.load(std::sync::atomic::Ordering::Relaxed) && (self.page.is_some() || self.gear.is_some())
    }

    /// scales the model's 3x4 matrix around the first part's place and moves it (DekUI's ItemPreview::ModelBegin)
    fn move_model(&mut self, memory: &mut Memory, at: u32) {
        let saved: [u32; 12] = std::array::from_fn(|i| memory.peek32(at + i as u32 * 4));
        let mut values = saved.map(f32::from_bits);
        if values.iter().any(|value| !value.is_finite()) {
            return;
        }
        let anchor = *self.anchor.get_or_insert([values[3], values[7], values[11]]);
        let Pose { x, y, scale } = self.place.model;
        for row in 0..3 {
            for col in 0..3 {
                values[row * 4 + col] *= scale;
            }
            values[row * 4 + 3] = anchor[row] + scale * (values[row * 4 + 3] - anchor[row]);
        }
        // the model's y is up
        values[3] += x;
        values[7] -= y;
        for (i, value) in values.into_iter().enumerate() {
            memory.write32(at + i as u32 * 4, value.to_bits());
        }
        self.model = Some((at, saved));
    }

    /// the bottom screen shows only the gameplay touch panel, the map's backdrop w/ the place's name the top
    /// screen also shows, as on the way into a menu, or the title screen's backdrop
    fn note_bottom(&mut self, memory: &mut Memory, manager: u32) {
        let at = memory.peek32(manager + 8 + BOTTOM_UI * 4);
        let Some(bottom) = queue(memory, at) else { return };
        let layouts: Vec<u32> = bottom.iter().flatten().copied().collect();
        const UNNEEDED: [&str; 3] = ["TouchPanel", "MenuMapDungeon", "MenuStartup"];
        if layouts.iter().all(|&layout| UNNEEDED.iter().any(|name| layout_named(memory, layout, name))) {
            self.up = true;
        }
    }
}

/// a layout's nodes, w/ each one's place in its world matrix, for finding parts (trace only)
/// the root pane of the layout a part embeds, as the game finds it: its own, or its owner's by the part's index
fn embedded_root(memory: &mut Memory, node: u32) -> Option<u32> {
    let (embedded, group) = (memory.peek32(node + 0x20), memory.peek32(node + 0x24));
    if embedded != 0 {
        return valid(embedded).map(|embedded| embedded + 8);
    }
    let index = group & 0xffff;
    if index == 0xffff {
        return None;
    }
    let owner = valid(memory.peek32(node + 4))?;
    let (count, list) = (memory.peek32(owner + 0x148), memory.peek32(owner + 0x144));
    if count == 0 || count > 1024 || index >= count {
        return None;
    }
    valid(memory.peek32(valid(list)? + 4 * index)).map(|target| target + 4)
}

fn dump_tree(memory: &mut Memory, layout: u32) {
    fn name(memory: &mut Memory, node: u32) -> String {
        let at = memory.peek32(node + 0x10);
        (0..32).map(|i| memory.read8(at + i)).take_while(|&b| b != 0).map(char::from).collect()
    }
    fn walk(memory: &mut Memory, node: u32, depth: usize, out: &mut Vec<String>) {
        for kid in children(memory, node).unwrap_or_default() {
            let (x, y) = (f32::from_bits(memory.peek32(kid + 0xec)), f32::from_bits(memory.peek32(kid + 0xfc)));
            out.push(format!("{}{} ({x:.0},{y:.0})", "  ".repeat(depth), name(memory, kid)));
            // a part embedding another layout, that layout's panes under it (DekUI's EmbeddedRoot)
            if depth < 6 {
                if let Some(root) = embedded_root(memory, kid) {
                    out.push(format!("{}[embedded {root:08X}]", "  ".repeat(depth + 1)));
                    walk(memory, root, depth + 2, out);
                }
            }
            if depth < 6 {
                walk(memory, kid, depth + 1, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(memory, layout + 8, 0, &mut out);
    // and every pane the layout has, its own list, embedded parts' panes too
    let (list, count) = (memory.peek32(layout + 0x154), memory.peek32(layout + 0x158));
    if count <= 1024 && valid(list).is_some() {
        let nodes: Vec<u32> = (0..count).map(|i| memory.peek32(list + i * 4)).filter(|&node| valid(node).is_some()).collect();
        let names: Vec<String> = nodes.into_iter().map(|node| name(memory, node)).collect();
        out.push(format!("panes: {}", names.join(" ")));
    }
    log::trace!("tree of {layout:08X}:\n{}", out.join("\n"));
}
