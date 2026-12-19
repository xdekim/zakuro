//! the frame timing overlay: how long each shown picture stayed up, which were in between ones,
//! and the refreshes that got none or went unshown, drawn over the game and written to frame_timing.csv

use std::collections::VecDeque;
use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

/// the shown pictures the graph has, a little over two seconds at 60
const KEPT: usize = 150;

/// one shown picture
#[derive(Clone, Copy, Default)]
struct Mark {
    /// since the one b4
    interval: f32,
    /// an in between picture
    between: bool,
    /// a frame of the game's that got no in between picture, its picture b4 stayed up twice as long
    missed: bool,
    /// refreshes that went unshown since the one b4, the game behind
    skipped: u32,
    /// emulating the game's frames since the one b4, getting this one ready (the menus, the pictures, MetalFX),
    /// and showing it, in ms
    emulating: f32,
    preparing: f32,
    showing: f32,
    /// the window had the focus
    focused: bool,
    /// MetalFX's last picture, waiting for the GPU's frame and its own work, in ms
    fx_wait: f32,
    fx: f32,
}

/// how long a shown picture took to get ready and to show
pub struct Times {
    pub preparing: Duration,
    pub showing: Duration,
}

pub struct FrameTiming {
    marks: VecDeque<Mark>,
    last_shown: Option<Instant>,
    started: Instant,
    /// the game's frames w/o an in between picture so far, as the system counted them at the last shown one
    missed_so_far: u64,
    skipped: u32,
    emulating: Duration,
    csv: Option<std::io::BufWriter<std::fs::File>>,
}

impl FrameTiming {
    /// writes frame_timing.csv into dir too, when there's one
    pub fn new(dir: Option<&Path>) -> Self {
        let csv = dir.and_then(|dir| std::fs::File::create(dir.join("frame_timing.csv")).ok()).map(std::io::BufWriter::new);
        let mut timing = Self {
            marks: VecDeque::with_capacity(KEPT),
            last_shown: None,
            started: Instant::now(),
            missed_so_far: u64::MAX,
            skipped: 0,
            emulating: Duration::ZERO,
            csv,
        };
        if let Some(csv) = &mut timing.csv {
            let _ = writeln!(csv, "seconds,interval_ms,between,missed,skipped,emulating_ms,preparing_ms,showing_ms,fx_wait_ms,fx_ms,focused");
        }
        timing
    }

    /// a refresh went unshown
    pub fn skipped(&mut self) {
        self.skipped += 1;
    }

    /// a frame of the game's was emulated, taking that long
    pub fn emulated(&mut self, took: Duration) {
        self.emulating += took;
    }

    /// a picture was shown, at shown after showing took that long, w/ the system's in betweens so far and MetalFX's last timing
    pub fn shown(&mut self, shown: Instant, times: Times, between: bool, focused: bool, missed_so_far: u64, fx: Option<(Duration, Duration)>) {
        let ms = |duration: Duration| duration.as_secs_f32() * 1000.0;
        let interval = self.last_shown.map_or(0.0, |last| ms(shown - last));
        self.last_shown = Some(shown);
        let missed = self.missed_so_far != u64::MAX && missed_so_far > self.missed_so_far;
        self.missed_so_far = missed_so_far;
        let (fx_wait, fx) = fx.map_or((0.0, 0.0), |(wait, work)| (ms(wait), ms(work)));
        let mark = Mark {
            interval,
            between,
            missed,
            skipped: std::mem::take(&mut self.skipped),
            emulating: ms(std::mem::take(&mut self.emulating)),
            preparing: ms(times.preparing),
            showing: ms(times.showing),
            focused,
            fx_wait,
            fx,
        };
        if let Some(csv) = &mut self.csv {
            let _ = writeln!(
                csv,
                "{:.3},{:.2},{},{},{},{:.2},{:.2},{:.2},{:.2},{:.2},{}",
                (shown - self.started).as_secs_f32(),
                mark.interval,
                mark.between as u8,
                mark.missed as u8,
                mark.skipped,
                mark.emulating,
                mark.preparing,
                mark.showing,
                mark.fx_wait,
                mark.fx,
                mark.focused as u8
            );
            // a few seconds' worth at a time, so the file has what the player just saw
            if self.marks.len() % 60 == 0 {
                let _ = csv.flush();
            }
        }
        if self.marks.len() == KEPT {
            self.marks.pop_front();
        }
        self.marks.push_back(mark);
    }

    /// the graph and numbers, top left over the game
    pub fn draw(&self, ctx: &egui::Context) {
        egui::Area::new(egui::Id::new("frame timing"))
            .anchor(egui::Align2::LEFT_TOP, egui::Vec2::new(8.0, 8.0))
            .interactable(false)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| self.contents(ui));
            });
    }

    fn contents(&self, ui: &mut egui::Ui) {
        let (width, height) = (KEPT as f32 * 2.0, 80.0);
        let (rect, _) = ui.allocate_exact_size(egui::Vec2::new(width, height), egui::Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 2.0, egui::Color32::from_black_alpha(160));
        // 0 to 50 ms up the graph, lines at a refresh and two
        let y = |ms: f32| rect.bottom() - (ms / 50.0).min(1.0) * height;
        for (ms, color) in [(1000.0 / 60.0, egui::Color32::from_gray(90)), (2000.0 / 60.0, egui::Color32::from_rgb(110, 70, 70))] {
            painter.hline(rect.x_range(), y(ms), egui::Stroke::new(1.0, color));
        }
        let skip = KEPT - self.marks.len();
        for (i, mark) in self.marks.iter().enumerate() {
            let x = rect.left() + (skip + i) as f32 * 2.0 + 1.0;
            let color = if mark.missed {
                egui::Color32::from_rgb(255, 60, 60)
            } else if mark.skipped > 0 {
                egui::Color32::from_rgb(255, 170, 0)
            } else if mark.between {
                egui::Color32::from_rgb(90, 220, 120)
            } else {
                egui::Color32::from_gray(220)
            };
            painter.vline(x, (y(mark.interval))..=rect.bottom(), egui::Stroke::new(1.5, color));
        }
        let recent: Vec<&Mark> = self.marks.iter().rev().take(60).collect();
        let n = recent.len().max(1) as f32;
        let average = |get: fn(&Mark) -> f32| recent.iter().map(|mark| get(mark)).sum::<f32>() / n;
        let longest = recent.iter().map(|mark| mark.interval).fold(0.0, f32::max);
        let missed = self.marks.iter().filter(|mark| mark.missed).count();
        let skipped: u32 = self.marks.iter().map(|mark| mark.skipped).sum();
        let small = |text: String| egui::RichText::new(text).small().monospace();
        ui.label(small(format!("shown every {:.1} ms, longest {longest:.1}", average(|mark| mark.interval))));
        ui.label(small(format!("no in between: {missed}   unshown: {skipped}   (last {} shown)", self.marks.len())));
        ui.label(small(format!(
            "emulating {:.1} ms   getting ready {:.1} ms   showing {:.1} ms",
            average(|mark| mark.emulating),
            average(|mark| mark.preparing),
            average(|mark| mark.showing)
        )));
        if self.marks.back().is_some_and(|mark| !mark.focused) {
            ui.label(small("the window doesn't have the focus".to_owned()).color(egui::Color32::from_rgb(255, 170, 0)));
        }
        ui.label(small(format!("MetalFX {:.1} ms, waiting for the GPU {:.1} ms", average(|mark| mark.fx), average(|mark| mark.fx_wait))));
    }
}
