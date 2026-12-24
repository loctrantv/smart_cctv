use std::time::{Duration, Instant};

use image::DynamicImage;

use super::yolo::{DetectedObject, LensLayout};

const GRID_W: usize = 160;
const GRID_H: usize = 180;
const CELL: usize = 10;
const COLS: usize = GRID_W / CELL;
const ROWS: usize = GRID_H / CELL;
/// Luma difference with the background for a pixel to count as changed
const PIXEL_DIFF: f32 = 18.0;
/// Changed pixels needed in one 10x10 cell. Low on purpose: a false alarm only costs an inference.
const CELL_HITS: u16 = 8;
/// Time constant (seconds) for a still object to blend into the background
const BACKGROUND_TAU: f32 = 3.0;
/// Smaller difference that already shows that an object is alive: a person who stands around still
/// shifts a little, whereas a helmet on a parked motorbike does not
const ALIVE_DIFF: f32 = 10.0;
/// Changed pixels for an object to be alive: a share of its box, and a minimum for small ones
const ALIVE_SHARE: f32 = 0.03;
const ALIVE_MIN_PIXELS: usize = 4;
/// When more of the picture changes at once, it is the light (IR switch, lamp) and not an object
const LIGHTING_SHARE: f32 = 0.5;

/// Cheap per-lens motion test that decides whether YOLO is worth running. It compares with a slowly
/// adapting background rather than the previous frame, so slow movement is still seen at high FPS.
#[derive(Default)]
pub struct MotionGate {
    background: Vec<f32>,
    /// When each pixel last differed from the background
    changed_at: Vec<Option<Instant>>,
    updated_at: Option<Instant>,
}

impl MotionGate {
    /// Returns, for each lens, whether something moved. The first frame always counts as motion.
    /// `osd_on_sides`: the camera's burnt-in clock runs along the left/right edges (90/270 rotation).
    pub fn update(
        &mut self,
        img: &DynamicImage,
        layout: LensLayout,
        osd_on_sides: bool,
        now: Instant,
    ) -> [bool; 2] {
        let luma = img
            .thumbnail_exact(GRID_W as u32, GRID_H as u32)
            .to_luma8()
            .into_raw();
        self.update_luma(&luma, layout, osd_on_sides, now)
    }

    fn update_luma(
        &mut self,
        luma: &[u8],
        layout: LensLayout,
        osd_on_sides: bool,
        now: Instant,
    ) -> [bool; 2] {
        let Some(previous) = self.updated_at.replace(now) else {
            self.background = luma.iter().map(|&v| v as f32).collect();
            self.changed_at = vec![None; luma.len()];
            return [true, true];
        };
        let dt = now.duration_since(previous).as_secs_f32();
        let alpha = 1.0 - (-dt / BACKGROUND_TAU).exp();

        let changed = luma
            .iter()
            .zip(&self.background)
            .filter(|(&v, &bg)| (v as f32 - bg).abs() > ALIVE_DIFF)
            .count();
        let lighting = changed as f32 > luma.len() as f32 * LIGHTING_SHARE;

        let mut hits = [0u16; COLS * ROWS];
        for (i, (&value, bg)) in luma.iter().zip(self.background.iter_mut()).enumerate() {
            let (x, y) = (i % GRID_W, i / GRID_W);
            let diff = value as f32 - *bg;
            *bg += diff * alpha;
            if diff.abs() > ALIVE_DIFF && !lighting {
                self.changed_at[i] = Some(now);
            }
            let (nx, ny) = (x as f32 / GRID_W as f32, y as f32 / GRID_H as f32);
            if diff.abs() > PIXEL_DIFF && !in_osd_band(nx, ny, layout, osd_on_sides) {
                hits[(y / CELL) * COLS + x / CELL] += 1;
            }
        }

        let mut moved = [false; 2];
        for (i, _) in hits.iter().enumerate().filter(|(_, &n)| n >= CELL_HITS) {
            let second_lens = match layout {
                LensLayout::Single => false,
                LensLayout::Stacked => i / COLS >= ROWS / 2,
                LensLayout::SideBySide => i % COLS >= COLS / 2,
            };
            moved[second_lens as usize] = true;
        }
        moved
    }

    /// Whether anything moved inside the box of this object during the last `within`
    pub fn moved_in(&self, object: &DetectedObject, within: Duration, now: Instant) -> bool {
        let range = |from: f64, len: f64, side: usize| {
            let start = ((from * side as f64) as usize).min(side - 1);
            let end = (((from + len) * side as f64).ceil() as usize).clamp(start + 1, side);
            start..end
        };
        let (columns, rows) = (
            range(object.x, object.w, GRID_W),
            range(object.y, object.h, GRID_H),
        );
        let area = columns.len() * rows.len();
        let changed = rows
            .flat_map(|y| columns.clone().map(move |x| y * GRID_W + x))
            .filter_map(|i| self.changed_at.get(i).copied().flatten())
            .filter(|&at| now.duration_since(at) <= within)
            .count();
        changed >= ALIVE_MIN_PIXELS.max((area as f32 * ALIVE_SHARE) as usize)
    }
}

/// Clock and title bars change every second and must not count as motion. `x`, `y`: 0..1
pub fn in_osd_band(x: f32, y: f32, layout: LensLayout, osd_on_sides: bool) -> bool {
    let pos = if osd_on_sides { x } else { y };
    !(0.06..=0.95).contains(&pos) || (layout == LensLayout::Stacked && pos > 0.45 && pos < 0.56)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn scene(block: Option<(usize, usize)>) -> Vec<u8> {
        let mut v = vec![100u8; GRID_W * GRID_H];
        if let Some((bx, by)) = block {
            for y in by..by + 8 {
                for x in bx..bx + 4 {
                    v[y * GRID_W + x] = 200;
                }
            }
        }
        v
    }

    #[test]
    fn reports_the_moving_lens_and_absorbs_still_objects() {
        let t0 = Instant::now();
        let mut gate = MotionGate::default();
        let mut step = |block, ms| {
            let at = t0 + Duration::from_millis(ms);
            gate.update_luma(&scene(block), LensLayout::Stacked, false, at)
        };
        let object = Some((51, 131));
        assert_eq!(step(None, 0), [true, true]);
        assert_eq!(step(None, 500), [false, false]);
        assert_eq!(step(object, 1000), [false, true]);
        for i in 0..20 {
            step(object, 1500 + i * 500);
        }
        assert_eq!(step(object, 11500), [false, false]);
        // Leaving is motion too
        assert_eq!(step(None, 12000), [false, true]);
    }

    #[test]
    fn knows_which_objects_are_alive() {
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        let mut gate = MotionGate::default();
        for i in 0..4u64 {
            let block = Some((40 + i as usize * 6, 60));
            gate.update_luma(&scene(block), LensLayout::Single, false, at(i * 500));
        }
        let object = |x: f64, y: f64| DetectedObject {
            class_id: 0,
            category: "person".to_string(),
            label: "person".to_string(),
            confidence: 0.6,
            x,
            y,
            w: 0.15,
            h: 0.15,
            lens: 0,
        };
        let recent = Duration::from_secs(5);
        assert!(gate.moved_in(&object(0.25, 0.3), recent, at(2000)));
        assert!(!gate.moved_in(&object(0.7, 0.7), recent, at(2000)), "elsewhere");
        assert!(!gate.moved_in(&object(0.25, 0.3), recent, at(9000)), "long ago");

        // The camera switches to infrared: everything changes, nothing moved
        gate.update_luma(&vec![160; GRID_W * GRID_H], LensLayout::Single, false, at(9500));
        assert!(!gate.moved_in(&object(0.7, 0.7), recent, at(9500)));
    }

    #[test]
    fn ignores_the_clock_band() {
        let t0 = Instant::now();
        let later = t0 + Duration::from_millis(500);
        let mut gate = MotionGate::default();
        gate.update_luma(&scene(None), LensLayout::Single, false, t0);
        let moved = gate.update_luma(&scene(Some((20, 2))), LensLayout::Single, false, later);
        assert_eq!(moved, [false, false]);
    }
}
