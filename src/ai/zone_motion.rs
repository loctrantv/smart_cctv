use std::time::{Duration, Instant};

use image::{DynamicImage, GenericImageView};

use super::motion_gate::in_osd_band;
use super::yolo::LensLayout;
use crate::security::DetectionZone;

/// Longest side of the analysed picture. Only the area around the zones is analysed, so a small
/// far-away zone gets (nearly) all the pixels the camera has there.
const MAX_SIDE: f32 = 320.0;
/// Side of the coarse whole-frame picture used to recognise lighting changes
const COARSE: u32 = 40;
/// Time constants (seconds) of the background and of the per-pixel noise level
const BACKGROUND_TAU: f32 = 4.0;
const NOISE_TAU: f32 = 30.0;
const WARMUP: Duration = Duration::from_secs(3);
/// After such a gap the remembered background is worthless
const MAX_GAP: Duration = Duration::from_secs(45);
/// Share of the frame that has to change at once to be a lighting change (IR switch, lamp)
const LIGHTING_SHARE: f32 = 0.4;
/// Pixels this close belong to the same moving object
const JOIN_RADIUS: i32 = 2;
const MAX_BOXES: usize = 5;
/// Furthest an object moves between two frames, as a share of the analysed picture
const MAX_STEP: f32 = 0.25;
/// Share of the frames an object has to be seen in for its movement to be continuous
const MIN_PRESENCE: f32 = 0.7;

#[derive(Debug, Clone, Copy)]
pub struct Sensitivity {
    /// Minimum brightness difference (0-255)
    min_diff: f32,
    /// ...and minimum multiple of the pixel's usual noise (sensor grain, leaves, rain)
    noise_factor: f32,
    /// Minimum changed pixels of one object
    min_area: usize,
    /// How long the same object has to keep moving before it is reported
    min_duration: Duration,
}

impl Sensitivity {
    pub fn parse(level: &str, min_seconds: f32) -> Self {
        let (min_diff, noise_factor, min_area) = match level {
            "low" => (22.0, 4.5, 40),
            "high" => (8.0, 3.2, 6),
            _ => (14.0, 3.8, 16),
        };
        Self {
            min_diff,
            noise_factor,
            min_area,
            min_duration: Duration::from_secs_f32(min_seconds),
        }
    }
}

/// A moving object in frame coordinates (0..1)
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MotionBox {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// 0..1, grows with the size of the object
    pub strength: f64,
}

/// Bounding box in analysed pixels: x1, y1, x2, y2 (inclusive) and the changed pixels inside
type Blob = (usize, usize, usize, usize, usize);

/// An object followed from frame to frame
struct Track {
    center: (f32, f32),
    since: Instant,
    seen_at: Instant,
    /// Frame number at `since`, and in how many frames it was seen from then on
    first_frame: u64,
    frames: u64,
}

/// Finds moving objects inside the zones of a camera without recognising them, so it also works
/// where YOLO does not: objects that are only a few pixels large, or dark, noisy pictures.
#[derive(Default)]
pub struct ZoneMotion {
    /// Zones & frame size the buffers below were built for
    key: String,
    /// Analysed part of the frame: x, y, w, h in pixels
    crop: (u32, u32, u32, u32),
    size: (usize, usize),
    mask: Vec<bool>,
    background: Vec<f32>,
    noise: Vec<f32>,
    coarse_background: Vec<f32>,
    updated_at: Option<Instant>,
    warm_until: Option<Instant>,
    tracks: Vec<Track>,
    frame: u64,
}

impl ZoneMotion {
    /// `zones_key` identifies `zones`; learning restarts when it changes.
    /// Returns the moving objects, largest first.
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        img: &DynamicImage,
        zones: &[DetectionZone],
        zones_key: &str,
        layout: LensLayout,
        osd_on_sides: bool,
        sensitivity: Sensitivity,
        now: Instant,
    ) -> Vec<MotionBox> {
        let (width, height) = img.dimensions();
        let key = format!("{}x{} {}", width, height, zones_key);
        if self.key != key {
            *self = Self::new(key, (width, height), zones, layout, osd_on_sides);
        }

        let (cx, cy, cw, ch) = self.crop;
        let (gw, gh) = self.size;
        let fine = img
            .crop_imm(cx, cy, cw, ch)
            .thumbnail_exact(gw as u32, gh as u32)
            .to_luma8()
            .into_raw();
        let coarse = img.thumbnail_exact(COARSE, COARSE).to_luma8().into_raw();

        let to_x = |v: usize| (cx as f64 + v as f64 / gw as f64 * cw as f64) / width as f64;
        let to_y = |v: usize| (cy as f64 + v as f64 / gh as f64 * ch as f64) / height as f64;
        self.update_luma(&blur(&fine, gw, gh), &coarse, sensitivity, now)
            .into_iter()
            .map(|(x1, y1, x2, y2, area)| MotionBox {
                x: to_x(x1),
                y: to_y(y1),
                w: to_x(x2 + 1) - to_x(x1),
                h: to_y(y2 + 1) - to_y(y1),
                strength: (area as f64 / (sensitivity.min_area * 20) as f64).min(1.0),
            })
            .collect()
    }

    fn new(
        key: String,
        (width, height): (u32, u32),
        zones: &[DetectionZone],
        layout: LensLayout,
        osd_on_sides: bool,
    ) -> Self {
        // Bounding box of all zones along one axis, in pixels: (start, length)
        let extent = |from: fn(&DetectionZone) -> f64, to: fn(&DetectionZone) -> f64, len: u32| {
            let (low, high) = if zones.is_empty() {
                (0.0, 1.0)
            } else {
                (
                    zones.iter().map(from).fold(1.0, f64::min).max(0.0),
                    zones.iter().map(to).fold(0.0, f64::max).min(1.0),
                )
            };
            let start = ((low * len as f64) as u32).min(len.saturating_sub(1));
            let end = ((high * len as f64).ceil() as u32).clamp(start + 1, len.max(start + 1));
            (start, end - start)
        };
        let (cx, cw) = extent(|z| z.x, |z| z.x + z.w, width);
        let (cy, ch) = extent(|z| z.y, |z| z.y + z.h, height);

        let scale = (MAX_SIDE / cw.max(ch) as f32).min(1.0);
        let gw = ((cw as f32 * scale).round() as usize).max(1);
        let gh = ((ch as f32 * scale).round() as usize).max(1);

        let mut mask = Vec::with_capacity(gw * gh);
        for y in 0..gh {
            for x in 0..gw {
                let nx = (cx as f64 + (x as f64 + 0.5) / gw as f64 * cw as f64) / width as f64;
                let ny = (cy as f64 + (y as f64 + 0.5) / gh as f64 * ch as f64) / height as f64;
                let in_zone = zones.is_empty() || zones.iter().any(|z| z.contains(nx, ny));
                mask.push(in_zone && !in_osd_band(nx as f32, ny as f32, layout, osd_on_sides));
            }
        }

        Self {
            key,
            crop: (cx, cy, cw, ch),
            size: (gw, gh),
            mask,
            ..Default::default()
        }
    }

    fn restart(&mut self, fine: &[f32], coarse: &[u8], now: Instant) {
        self.background = fine.to_vec();
        self.noise = vec![2.0; fine.len()];
        self.coarse_background = coarse.iter().map(|&v| v as f32).collect();
        self.warm_until = Some(now + WARMUP);
        self.tracks.clear();
    }

    fn update_luma(
        &mut self,
        fine: &[f32],
        coarse: &[u8],
        sensitivity: Sensitivity,
        now: Instant,
    ) -> Vec<Blob> {
        let gap = match self.updated_at.replace(now) {
            Some(t) if now.duration_since(t) < MAX_GAP => now.duration_since(t),
            _ => {
                self.restart(fine, coarse, now);
                return Vec::new();
            }
        };
        let rate = |tau: f32| 1.0 - (-gap.as_secs_f32() / tau).exp();
        let background_rate = rate(BACKGROUND_TAU);

        // Auto exposure shifts the brightness of the whole picture, which is not motion
        let mut diffs: Vec<f32> = coarse
            .iter()
            .zip(&self.coarse_background)
            .map(|(&v, bg)| v as f32 - bg)
            .collect();
        for (bg, d) in self.coarse_background.iter_mut().zip(&diffs) {
            *bg += d * background_rate;
        }
        let middle = diffs.len() / 2;
        let shift = *diffs.select_nth_unstable_by(middle, f32::total_cmp).1;
        let changed = diffs.iter().filter(|d| (*d - shift).abs() > 20.0).count();
        if shift.abs() > 40.0 || changed as f32 > diffs.len() as f32 * LIGHTING_SHARE {
            self.restart(fine, coarse, now);
            return Vec::new();
        }

        let warming = self.warm_until.is_some_and(|t| now < t);
        let noise_rate = if warming {
            background_rate
        } else {
            rate(NOISE_TAU)
        };
        let mut foreground = vec![false; fine.len()];
        for i in 0..fine.len() {
            let diff = fine[i] - self.background[i];
            let moved_by = (diff - shift).abs();
            let threshold = sensitivity
                .min_diff
                .max(self.noise[i] * sensitivity.noise_factor);
            foreground[i] = self.mask[i] && moved_by > threshold;
            self.background[i] += diff * background_rate;
            // Capped, or every passing car would make its path less sensitive
            self.noise[i] += (moved_by.min(threshold * 1.5) - self.noise[i]) * noise_rate;
        }
        if warming {
            return Vec::new();
        }

        let objects = find_objects(&mut foreground, self.size, sensitivity.min_area);
        self.keep_lasting(objects, sensitivity.min_duration, gap, now)
    }

    /// Follows the objects and returns those that have been moving for long enough. Noise, insects
    /// and flashes do not stay near the same place for several frames.
    fn keep_lasting(
        &mut self,
        mut objects: Vec<Blob>,
        min_duration: Duration,
        gap: Duration,
        now: Instant,
    ) -> Vec<Blob> {
        self.frame += 1;
        let patience = Duration::from_millis(1500).max(gap * 2);
        self.tracks
            .retain(|t| now.duration_since(t.seen_at) <= patience);
        let mut previous = std::mem::take(&mut self.tracks);
        let reach = self.size.0.max(self.size.1) as f32 * MAX_STEP;

        objects.retain(|&(x1, y1, x2, y2, _)| {
            let center = ((x1 + x2) as f32 / 2.0, (y1 + y2) as f32 / 2.0);
            let distance = |t: &Track| (t.center.0 - center.0).hypot(t.center.1 - center.1);
            let nearest = (0..previous.len())
                .min_by(|&a, &b| distance(&previous[a]).total_cmp(&distance(&previous[b])))
                .filter(|&i| distance(&previous[i]) <= reach.max((x2 - x1).max(y2 - y1) as f32));
            let mut track = Track {
                center,
                since: now,
                seen_at: now,
                first_frame: self.frame,
                frames: 1,
            };
            if let Some(old) = nearest.map(|i| previous.swap_remove(i)) {
                let elapsed = self.frame - old.first_frame + 1;
                // Flickering starts over, so it neither counts itself nor delays a real object
                if (old.frames + 1) as f32 >= elapsed as f32 * MIN_PRESENCE {
                    track.since = old.since;
                    track.first_frame = old.first_frame;
                    track.frames = old.frames + 1;
                }
            }
            // Even without a minimum duration one frame is not enough, unless frames are so rare
            // that the object would be gone by the next one
            let enough_frames =
                track.frames >= 2 || (min_duration.is_zero() && gap > Duration::from_secs(1));
            let lasting = enough_frames && now.duration_since(track.since) >= min_duration;
            self.tracks.push(track);
            lasting
        });
        // Objects not seen in this frame may come back within `patience`
        self.tracks.append(&mut previous);
        objects
    }
}

/// 3x3 box blur against sensor noise
fn blur(src: &[u8], w: usize, h: usize) -> Vec<f32> {
    let mut out = Vec::with_capacity(src.len());
    for y in 0..h {
        for x in 0..w {
            let (mut sum, mut n) = (0u32, 0u32);
            for yy in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for xx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    sum += src[yy * w + xx] as u32;
                    n += 1;
                }
            }
            out.push(sum as f32 / n as f32);
        }
    }
    out
}

/// Groups neighbouring foreground pixels (clearing them) into blobs, largest first
fn find_objects(foreground: &mut [bool], (w, h): (usize, usize), min_area: usize) -> Vec<Blob> {
    let mut objects = Vec::new();
    let mut stack = Vec::new();
    for start in 0..foreground.len() {
        if !std::mem::take(&mut foreground[start]) {
            continue;
        }
        let (mut x1, mut y1, mut x2, mut y2, mut area) = (w, h, 0, 0, 0);
        stack.push(start);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            (x1, y1, x2, y2) = (x1.min(x), y1.min(y), x2.max(x), y2.max(y));
            area += 1;
            for dy in -JOIN_RADIUS..=JOIN_RADIUS {
                for dx in -JOIN_RADIUS..=JOIN_RADIUS {
                    let (nx, ny) = (x as i32 + dx, y as i32 + dy);
                    if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
                        continue;
                    }
                    let n = ny as usize * w + nx as usize;
                    if std::mem::take(&mut foreground[n]) {
                        stack.push(n);
                    }
                }
            }
        }
        if area >= min_area {
            objects.push((x1, y1, x2, y2, area));
        }
    }
    objects.sort_by_key(|o| std::cmp::Reverse(o.4));
    objects.truncate(MAX_BOXES);
    objects
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{GrayImage, Luma};

    /// Triangle covering the upper-left half of its bounding box
    fn zone() -> Vec<DetectionZone> {
        vec![DetectionZone {
            x: 0.5,
            y: 0.1,
            w: 0.4,
            h: 0.8,
            loitering_seconds: 0,
            points: vec![[0.5, 0.1], [0.9, 0.1], [0.5, 0.9]],
        }]
    }

    struct Scene {
        motion: ZoneMotion,
        frame: u32,
        t0: Instant,
    }

    impl Scene {
        /// Plays noisy 1280x720 frames, 500ms apart, with a small dim car at `car(frame)`
        fn play(
            &mut self,
            frames: u32,
            level: u8,
            car: impl Fn(u32) -> Option<(u32, u32)>,
        ) -> Vec<Vec<MotionBox>> {
            let mut results = Vec::new();
            for i in 0..frames {
                self.frame += 1;
                let mut seed = self.frame.wrapping_mul(2_654_435_761) | 1;
                let pos = car(i);
                let img = GrayImage::from_fn(1280, 720, |x, y| {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    let on_car = pos.is_some_and(|(cx, cy)| {
                        (cx..cx + 24).contains(&x) && (cy..cy + 14).contains(&y)
                    });
                    Luma([level + (seed % 13) as u8 + if on_car { 30 } else { 0 }])
                });
                results.push(self.motion.update(
                    &DynamicImage::ImageLuma8(img),
                    &zone(),
                    "z",
                    LensLayout::Single,
                    false,
                    Sensitivity::parse("high", 1.0),
                    self.t0 + Duration::from_millis(500) * self.frame,
                ));
            }
            results
        }

        fn is_quiet(
            &mut self,
            frames: u32,
            level: u8,
            car: impl Fn(u32) -> Option<(u32, u32)>,
        ) -> bool {
            self.play(frames, level, car).iter().all(|b| b.is_empty())
        }
    }

    #[test]
    fn finds_small_dark_objects_only_inside_the_zone() {
        let mut scene = Scene {
            motion: ZoneMotion::default(),
            frame: 0,
            t0: Instant::now(),
        };
        assert!(scene.is_quiet(20, 20, |_| None), "sensor noise");
        assert!(
            scene.is_quiet(5, 20, |i| Some((900 + i * 30, 560))),
            "outside the triangle, inside its bounding box"
        );
        assert!(scene.is_quiet(20, 20, |_| None));

        let hits = scene.play(4, 20, |i| Some((680 + i * 40, 200)));
        assert!(hits[0].is_empty() && hits[1].is_empty(), "under 1s");
        let last = hits[2].first().expect("motion in the zone");
        assert!((last.y - 200.0 / 720.0).abs() < 0.03, "{:?}", last);

        scene.play(20, 20, |_| None);
        let spots = [(660, 100), (900, 100), (660, 400), (900, 100), (660, 100)];
        assert!(
            scene.is_quiet(5, 20, |i| Some(spots[i as usize])),
            "flashes at changing places"
        );
        scene.play(20, 20, |_| None);
        assert!(scene.is_quiet(10, 120, |_| None), "lights switched on");
    }
}
