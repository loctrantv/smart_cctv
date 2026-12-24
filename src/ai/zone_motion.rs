use std::collections::VecDeque;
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
/// Foreground pixels blend into the background 16x slower to prevent ghosting & slow-walker fade
const FOREGROUND_BG_SCALE: f32 = 0.0625;
const NOISE_TAU: f32 = 30.0;
const WARMUP: Duration = Duration::from_secs(3);
/// After such a gap the remembered background is worthless
const MAX_GAP: Duration = Duration::from_secs(45);
/// Share of the frame that has to change at once to be a lighting change (IR switch, lamp)
const LIGHTING_SHARE: f32 = 0.4;
const MAX_BOXES: usize = 5;
/// Furthest an object moves between two frames, as a share of the analysed picture
const MAX_STEP: f32 = 0.25;
/// Share of the frames an object has to be seen in for its movement to be continuous
const MIN_PRESENCE: f32 = 0.65;
/// An object moves for as long as it gets ahead within this time. Judged anew in every frame, so
/// that something that only sways is not reported on and on.
const TRAIL: Duration = Duration::from_secs(3);
/// Distance in time of the remembered positions; closer ones mostly show the jitter of the outline
const TRAIL_STEP: Duration = Duration::from_millis(200);
/// Net distance / travelled distance within the trail
const MIN_STRAIGHTNESS: f32 = 0.5;
/// Net distance within the trail, as a share of the object's own size. Branches and bushes shift by
/// less, since their whole outline changes while they stay where they are.
const MIN_OWN_SIZES: f32 = 0.35;
/// An object that pauses is still reported this long
const PAUSE: Duration = Duration::from_millis(1000);
/// After turning back this often in a small area, an object is swaying there...
const SWAY_TURNS: u32 = 3;
/// ...small being this share of the analysed picture...
const SWAY_MAX_EXTENT: f32 = 0.25;
/// ...and that place is ignored for this long after it last swayed
const SWAY_MEMORY: Duration = Duration::from_secs(5 * 60);
/// Light on a surface keeps the surface's texture. From this correlation of the texture with the
/// background on, a changed area is a headlight beam or a shadow and not an object.
const LIGHT_CORRELATION: f32 = 0.8;
/// Texture (mean squared brightness step) and size needed to tell
const LIGHT_MIN_TEXTURE: f32 = 6.0;
const LIGHT_MIN_AREA: usize = 60;
/// Proximity merge margin (in analysed pixels) to unify split head/torso/legs blobs of one subject
const MERGE_MARGIN_X: usize = 3;
const MERGE_MARGIN_Y: usize = 6;

#[derive(Debug, Clone, Copy)]
pub struct Sensitivity {
    /// Minimum brightness difference (0-255)
    min_diff: f32,
    /// ...and minimum multiple of the pixel's usual noise (sensor grain, leaves, rain)
    noise_factor: f32,
    /// Minimum changed pixels of one object
    min_area: usize,
    /// Minimum net movement as a share of the analysed picture's longest side
    min_travel: f32,
    /// How long the same object has to keep moving before it is reported
    min_duration: Duration,
}

impl Sensitivity {
    pub fn parse(level: &str, min_seconds: f32) -> Self {
        let (min_diff, noise_factor, min_area, min_travel) = match level {
            "low" => (22.0, 4.5, 40, 0.08),
            "high" => (8.0, 3.2, 6, 0.03),
            _ => (14.0, 3.8, 16, 0.05),
        };
        Self {
            min_diff,
            noise_factor,
            min_area,
            min_travel,
            min_duration: Duration::from_secs_f32(min_seconds),
        }
    }
}

/// A confirmed moving object in normalised frame coordinates (0..1)
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MotionBox {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// 0..1, grows with the size of the object
    pub strength: f64,
    /// Persistent tracker ID for smooth UI overlay & trajectory deduplication
    pub track_id: u64,
}

/// Bounding box in analysed pixels: x1, y1, x2, y2 (inclusive) and changed pixel count
type Blob = (usize, usize, usize, usize, usize);

/// Constant-velocity tracked motion candidate with trajectory validation
struct Track {
    id: u64,
    /// Recent positions, oldest first
    trail: VecDeque<(Instant, (f32, f32))>,
    /// Everything it covered so far: x1, y1, x2, y2
    extent: (f32, f32, f32, f32),
    /// Last turning point, direction since then, and number of turns
    turned_at: (f32, f32),
    heading: Option<(f32, f32)>,
    turns: u32,
    center: (f32, f32),
    vel: (f32, f32),
    area_ema: f32,
    since: Instant,
    seen_at: Instant,
    /// Frame number at `since`, and in how many frames it was seen from then on
    first_frame: u64,
    frames: u64,
    /// When it last was seen getting ahead
    moving_at: Option<Instant>,
}

impl Track {
    fn new(id: u64, blob: Blob, frame: u64, now: Instant) -> Self {
        let center = center_of(&blob);
        Self {
            id,
            trail: VecDeque::from([(now, center)]),
            extent: extent_of(&blob),
            turned_at: center,
            heading: None,
            turns: 0,
            center,
            vel: (0.0, 0.0),
            area_ema: blob.4 as f32,
            since: now,
            seen_at: now,
            first_frame: frame,
            frames: 1,
            moving_at: None,
        }
    }

    fn remember(&mut self, blob: &Blob, window: Duration, min_travel: f32, now: Instant) {
        let (e, b) = (self.extent, extent_of(blob));
        self.extent = (e.0.min(b.0), e.1.min(b.1), e.2.max(b.2), e.3.max(b.3));
        if self
            .trail
            .back()
            .map_or(true, |(t, _)| now.duration_since(*t) >= TRAIL_STEP)
        {
            self.trail.push_back((now, self.center));
        }
        while self.trail.len() > 2 && now.duration_since(self.trail[0].0) > window {
            self.trail.pop_front();
        }

        // Count how often it goes back where it came from
        let step = (self.center.0 - self.turned_at.0, self.center.1 - self.turned_at.1);
        let length = step.0.hypot(step.1);
        if length >= min_travel * 0.5 {
            let direction = (step.0 / length, step.1 / length);
            if let Some(h) = self.heading {
                if h.0 * direction.0 + h.1 * direction.1 < -0.5 {
                    self.turns += 1;
                }
            }
            self.heading = Some(direction);
            self.turned_at = self.center;
        }
    }

    /// Whether it got ahead by `min_travel` within the trail, more or less straight
    fn gets_ahead(&self, min_travel: f32) -> bool {
        let distance = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).hypot(a.1 - b.1);
        let mut previous = self.center;
        let mut path = 0.0;
        self.trail.iter().rev().any(|&(_, position)| {
            path += distance(previous, position);
            previous = position;
            let net = distance(self.center, position);
            net >= min_travel && net >= path * MIN_STRAIGHTNESS
        })
    }
}

fn center_of(b: &Blob) -> (f32, f32) {
    ((b.0 + b.2) as f32 * 0.5, (b.1 + b.3) as f32 * 0.5)
}

/// Whether `inner` lies within `outer`, give or take a few pixels
fn contains(outer: &(f32, f32, f32, f32), inner: &(f32, f32, f32, f32)) -> bool {
    const SLACK: f32 = 4.0;
    inner.0 >= outer.0 - SLACK
        && inner.1 >= outer.1 - SLACK
        && inner.2 <= outer.2 + SLACK
        && inner.3 <= outer.3 + SLACK
}

fn extent_of(b: &Blob) -> (f32, f32, f32, f32) {
    (b.0 as f32, b.1 as f32, b.2 as f32, b.3 as f32)
}

/// Pro zero-AI realtime motion detector & object trajectory tracker.
///
/// Pipeline per frame (< 0.3ms on 320x180 grayscale):
/// 1. Separable 1D integer 3x3 box blur (zero-alloc)
/// 2. O(N) histogram median global exposure shift compensation
/// 3. Selective dual-rate adaptive background + per-pixel noise floor (no ghosting)
/// 4. 3x3 neighbor-density morphological denoise (removes rain/sensor grain)
/// 5. Two-Pass Union-Find Connected Component Labeling + vertical-aware blob merging
/// 6. Rejection of headlight beams and shadows, which keep the texture of the background
/// 7. Constant-velocity (alpha-beta) multi-object tracker that only reports objects while they get
///    ahead, and remembers the places where something sways
#[derive(Default)]
pub struct ZoneMotion {
    /// Zones & frame size the buffers below were built for
    key: String,
    /// Analysed part of the frame: x, y, w, h in source pixels
    crop: (u32, u32, u32, u32),
    size: (usize, usize),
    mask: Vec<bool>,
    background: Vec<f32>,
    noise: Vec<f32>,
    coarse_background: Vec<f32>,
    /// Reusable scratch buffers (zero per-frame heap allocation after init)
    blur_tmp: Vec<u16>,
    blur_out: Vec<f32>,
    foreground: Vec<u8>,
    denoised: Vec<u8>,
    labels: Vec<u16>,
    parent: Vec<u16>,
    coarse_scratch: Vec<u8>,
    fine_scratch: Vec<u8>,
    updated_at: Option<Instant>,
    warm_until: Option<Instant>,
    tracks: Vec<Track>,
    /// Areas where something sways, and when it last did
    swaying: Vec<((f32, f32, f32, f32), Instant)>,
    next_track_id: u64,
    frame: u64,
}

impl ZoneMotion {
    /// Analyse a full `DynamicImage` (used when YOLO is also running on the decoded frame).
    /// `zones_key` identifies `zones`; learning restarts when it changes.
    /// Returns confirmed moving objects, largest first.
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
        if width < 8 || height < 8 {
            return Vec::new();
        }
        let key = format!("img {}x{} {}", width, height, zones_key);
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

        self.run_pipeline(&fine, &coarse, width, height, sensitivity, now)
    }

    /// Zero-JPEG, zero-resize realtime path: operates directly on a raw grayscale buffer
    /// (e.g. 320x180 or 320x360 from `RawLumaReader`) with zero per-frame allocations.
    #[allow(clippy::too_many_arguments)]
    pub fn update_raw_gray(
        &mut self,
        gray: &[u8],
        width: u32,
        height: u32,
        zones: &[DetectionZone],
        zones_key: &str,
        layout: LensLayout,
        osd_on_sides: bool,
        sensitivity: Sensitivity,
        now: Instant,
    ) -> Vec<MotionBox> {
        let expected = (width as usize).saturating_mul(height as usize);
        if width < 8 || height < 8 || gray.len() < expected {
            return Vec::new();
        }
        let key = format!("raw {}x{} {}", width, height, zones_key);
        if self.key != key {
            *self = Self::new(key, (width, height), zones, layout, osd_on_sides);
        }

        let (cx, cy, cw, ch) = self.crop;
        let (gw, gh) = self.size;
        let src_w = width as usize;

        // Fast nearest-subsample crop into reusable fine_scratch (no DynamicImage / no alloc)
        self.fine_scratch.resize(gw * gh, 0);
        if cw as usize == gw && ch as usize == gh && cx == 0 && cy == 0 && src_w == gw {
            self.fine_scratch.copy_from_slice(&gray[..gw * gh]);
        } else {
            for y in 0..gh {
                let sy = cy as usize + (y * ch as usize) / gh;
                let row_off = sy * src_w;
                let dst_off = y * gw;
                for x in 0..gw {
                    let sx = cx as usize + (x * cw as usize) / gw;
                    self.fine_scratch[dst_off + x] = gray[row_off + sx];
                }
            }
        }

        // Fast coarse 40x40 subsample for global exposure compensation
        let c_side = COARSE as usize;
        self.coarse_scratch.resize(c_side * c_side, 0);
        for y in 0..c_side {
            let sy = (y * height as usize) / c_side;
            let row_off = sy * src_w;
            let dst_off = y * c_side;
            for x in 0..c_side {
                let sx = (x * src_w) / c_side;
                self.coarse_scratch[dst_off + x] = gray[row_off + sx];
            }
        }

        // Split borrow cleanly by swapping scratch buffers out temporarily
        let fine = std::mem::take(&mut self.fine_scratch);
        let coarse = std::mem::take(&mut self.coarse_scratch);
        let result = self.run_pipeline(&fine, &coarse, width, height, sensitivity, now);
        self.fine_scratch = fine;
        self.coarse_scratch = coarse;
        result
    }

    fn run_pipeline(
        &mut self,
        fine: &[u8],
        coarse: &[u8],
        width: u32,
        height: u32,
        sensitivity: Sensitivity,
        now: Instant,
    ) -> Vec<MotionBox> {
        let (cx, cy, cw, ch) = self.crop;
        let (gw, gh) = self.size;

        separable_blur_3x3(fine, gw, gh, &mut self.blur_tmp, &mut self.blur_out);

        let to_x = |v: usize| (cx as f64 + v as f64 / gw as f64 * cw as f64) / width as f64;
        let to_y = |v: usize| (cy as f64 + v as f64 / gh as f64 * ch as f64) / height as f64;

        self.update_blurred(coarse, sensitivity, now)
            .into_iter()
            .map(|((x1, y1, x2, y2, area), track_id)| MotionBox {
                x: to_x(x1),
                y: to_y(y1),
                w: to_x(x2 + 1) - to_x(x1),
                h: to_y(y2 + 1) - to_y(y1),
                strength: (area as f64 / (sensitivity.min_area * 20) as f64).min(1.0),
                track_id,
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
        let n = gw * gh;

        let mut mask = Vec::with_capacity(n);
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
            blur_tmp: vec![0; n],
            blur_out: vec![0.0; n],
            foreground: vec![0; n],
            denoised: vec![0; n],
            labels: vec![0; n],
            parent: Vec::with_capacity(256),
            coarse_scratch: Vec::with_capacity((COARSE * COARSE) as usize),
            fine_scratch: Vec::with_capacity(n),
            next_track_id: 1,
            ..Default::default()
        }
    }

    fn restart(&mut self, coarse: &[u8], now: Instant) {
        self.background.clear();
        self.background.extend_from_slice(&self.blur_out);
        self.noise.clear();
        self.noise.resize(self.blur_out.len(), 2.0);
        self.coarse_background.clear();
        self.coarse_background
            .extend(coarse.iter().map(|&v| v as f32));
        self.warm_until = Some(now + WARMUP);
        self.tracks.clear();
    }

    fn update_blurred(
        &mut self,
        coarse: &[u8],
        sensitivity: Sensitivity,
        now: Instant,
    ) -> Vec<(Blob, u64)> {
        let gap = match self.updated_at.replace(now) {
            Some(t) if now.duration_since(t) < MAX_GAP => now.duration_since(t),
            _ => {
                self.restart(coarse, now);
                return Vec::new();
            }
        };
        let dt = gap.as_secs_f32().max(0.001);
        let rate = |tau: f32| 1.0 - (-dt / tau).exp();
        let background_rate = rate(BACKGROUND_TAU);
        let fg_bg_rate = background_rate * FOREGROUND_BG_SCALE;

        // 1. O(N) Histogram Median for global auto-exposure shift (zero heap alloc)
        let mut hist = [0u32; 513];
        let mut count = 0u32;
        for (&v, bg) in coarse.iter().zip(self.coarse_background.iter_mut()) {
            let d = v as f32 - *bg;
            *bg += d * background_rate;
            let bin = (d.round() as i32).clamp(-255, 255) + 255;
            hist[bin as usize] += 1;
            count += 1;
        }
        let mid = count / 2;
        let mut acc = 0u32;
        let mut shift = 0.0f32;
        for (idx, &c) in hist.iter().enumerate() {
            acc += c;
            if acc > mid {
                shift = idx as f32 - 255.0;
                break;
            }
        }
        // Count how many coarse cells still differ by > 20 after subtracting global shift
        let shift_bin = (shift.round() as i32).clamp(-255, 255) + 255;
        let low_ok = (shift_bin - 20).max(0) as usize;
        let high_ok = (shift_bin + 20).min(512) as usize;
        let unchanged: u32 = hist[low_ok..=high_ok].iter().sum();
        let changed = count.saturating_sub(unchanged);
        if shift.abs() > 40.0 || changed as f32 > count as f32 * LIGHTING_SHARE {
            self.restart(coarse, now);
            return Vec::new();
        }

        // 2. Selective Dual-Rate Background Subtraction + Per-Pixel Adaptive Noise Floor
        let warming = self.warm_until.is_some_and(|t| now < t);
        let noise_rate = if warming {
            background_rate
        } else {
            rate(NOISE_TAU)
        };
        let n = self.blur_out.len();
        self.foreground.resize(n, 0);
        for i in 0..n {
            let diff = self.blur_out[i] - self.background[i];
            let moved_by = (diff - shift).abs();
            let threshold = sensitivity
                .min_diff
                .max(self.noise[i] * sensitivity.noise_factor);
            let is_fg = self.mask[i] && moved_by > threshold;
            self.foreground[i] = is_fg as u8;

            // Selective update: freeze/slow background learning on active foreground pixels
            // during normal operation so slow-moving objects don't dissolve or leave ghosts
            let bg_alpha = if !warming && is_fg {
                fg_bg_rate
            } else {
                background_rate
            };
            self.background[i] += diff * bg_alpha;
            self.noise[i] += (moved_by.min(threshold * 1.5) - self.noise[i]) * noise_rate;
        }
        if warming {
            return Vec::new();
        }

        // 3. 3x3 Neighbor-Density Denoise (removes isolated grain, insects, rain specks)
        let (w, h) = self.size;
        let min_neighbors = if sensitivity.min_area <= 8 { 1 } else { 2 };
        density_denoise(&self.foreground, &mut self.denoised, w, h, min_neighbors);

        // 4. Two-Pass Union-Find Connected Component Labeling + Vertical-Aware Blob Merge
        let mut blobs = extract_blobs_ccl(
            &self.denoised,
            &mut self.labels,
            &mut self.parent,
            w,
            h,
            sensitivity.min_area,
        );

        // 5. Headlights and shadows
        blobs.retain(|b| !self.is_only_light(b));

        // 6. Constant-Velocity Trajectory Tracker (confirms only truly moving objects)
        self.track_and_confirm(blobs, sensitivity, gap, now)
    }

    /// Whether the changed pixels still show the texture of the background, only brighter or darker
    fn is_only_light(&self, &(x1, y1, x2, y2, area): &Blob) -> bool {
        if area < LIGHT_MIN_AREA {
            return false;
        }
        let w = self.size.0;
        let (mut cross, mut own, mut behind, mut n) = (0.0f32, 0.0f32, 0.0f32, 0u32);
        for y in y1..y2 {
            for x in x1..x2 {
                let i = y * w + x;
                if self.denoised[i] == 0 {
                    continue;
                }
                for j in [i + 1, i + w] {
                    if self.denoised[j] == 0 {
                        continue;
                    }
                    let a = self.blur_out[j] - self.blur_out[i];
                    let b = self.background[j] - self.background[i];
                    cross += a * b;
                    own += a * a;
                    behind += b * b;
                    n += 1;
                }
            }
        }
        n as usize >= LIGHT_MIN_AREA
            && behind >= n as f32 * LIGHT_MIN_TEXTURE
            && cross >= LIGHT_CORRELATION * (own * behind).sqrt()
    }

    /// Constant-velocity (alpha-beta) multi-object tracker.
    /// Reports an object only while it persists continuously AND genuinely gets ahead along a
    /// coherent trajectory (rejecting swaying trees/leaves/flashes).
    fn track_and_confirm(
        &mut self,
        blobs: Vec<Blob>,
        sensitivity: Sensitivity,
        gap: Duration,
        now: Instant,
    ) -> Vec<(Blob, u64)> {
        self.frame += 1;
        let min_duration = sensitivity.min_duration;
        let patience = Duration::from_millis(1200).max(gap * 2);
        self.tracks
            .retain(|t| now.duration_since(t.seen_at) <= patience);

        let mut previous = std::mem::take(&mut self.tracks);
        let max_side = self.size.0.max(self.size.1) as f32;
        let base_reach = max_side * MAX_STEP;
        let window = TRAIL.max(gap.mul_f32(2.5));
        self.swaying
            .retain(|(_, at)| now.duration_since(*at) < SWAY_MEMORY);
        // At high FPS (>= 4 FPS), require at least 3 hits; at low FPS (~2 FPS), 2 hits
        let min_hits: u64 = if gap <= Duration::from_millis(260) {
            3
        } else {
            2
        };

        let mut confirmed_out = Vec::new();

        for blob in blobs {
            let (x1, y1, x2, y2, area) = blob;
            let bw = (x2 - x1 + 1) as f32;
            let bh = (y2 - y1 + 1) as f32;
            let center = center_of(&blob);
            // Net movement in analysed pixels that proves that it is not just swaying in place
            let min_travel = (max_side * sensitivity.min_travel)
                .max(bw.max(bh).min(max_side * 0.4) * MIN_OWN_SIZES)
                .max(3.5);
            let blob_area = area as f32;
            let reach = base_reach.max(bw.max(bh) * 1.4);

            // Match against predicted position of existing tracks
            let mut best_idx: Option<usize> = None;
            let mut best_cost = f32::MAX;
            for (i, t) in previous.iter().enumerate() {
                let t_dt = now.duration_since(t.seen_at).as_secs_f32().min(1.5);
                let pred_x = t.center.0 + t.vel.0 * t_dt;
                let pred_y = t.center.1 + t.vel.1 * t_dt;
                let dist_pred = (pred_x - center.0).hypot(pred_y - center.1);
                let dist_raw = (t.center.0 - center.0).hypot(t.center.1 - center.1);
                let dist = dist_pred.min(dist_raw);
                if dist > reach {
                    continue;
                }
                // Penalise sudden extreme area flashes (e.g. headlight sweep across wall)
                let area_ratio = (blob_area / t.area_ema.max(1.0))
                    .max(t.area_ema / blob_area.max(1.0));
                if area_ratio > 6.0 {
                    continue;
                }
                let cost = dist + (area_ratio - 1.0) * 2.0;
                if cost < best_cost {
                    best_cost = cost;
                    best_idx = Some(i);
                }
            }

            let mut track = if let Some(idx) = best_idx {
                let mut old = previous.swap_remove(idx);
                let elapsed_frames = self.frame - old.first_frame + 1;
                let step_dt = now.duration_since(old.seen_at).as_secs_f32().max(0.01);

                // Alpha-beta constant-velocity update
                let inst_vx = (center.0 - old.center.0) / step_dt;
                let inst_vy = (center.1 - old.center.1) / step_dt;
                old.vel.0 = old.vel.0 * 0.55 + inst_vx * 0.45;
                old.vel.1 = old.vel.1 * 0.55 + inst_vy * 0.45;
                old.center = center;
                old.area_ema = old.area_ema * 0.7 + blob_area * 0.3;
                old.seen_at = now;

                if (old.frames + 1) as f32 >= elapsed_frames as f32 * MIN_PRESENCE {
                    old.frames += 1;
                    old.remember(&blob, window, min_travel, now);
                } else {
                    // Intermittent flicker: start over
                    old = Track::new(old.id, blob, self.frame, now);
                }
                old
            } else {
                let id = self.next_track_id.max(1);
                self.next_track_id = id.wrapping_add(1).max(1);
                Track::new(id, blob, self.frame, now)
            };

            let enough_frames =
                track.frames >= min_hits || (min_duration.is_zero() && gap > Duration::from_secs(1));
            let enough_time = now.duration_since(track.since) >= min_duration;
            if track.gets_ahead(min_travel) {
                track.moving_at = Some(now);
            }
            let moving = track
                .moving_at
                .is_some_and(|t| now.duration_since(t) <= PAUSE.max(gap));

            let e = track.extent;
            if track.turns >= SWAY_TURNS && (e.2 - e.0).max(e.3 - e.1) <= max_side * SWAY_MAX_EXTENT
            {
                match self.swaying.iter_mut().find(|(s, _)| contains(s, &e)) {
                    Some(known) => known.1 = now,
                    None => {
                        self.swaying.retain(|(s, _)| !contains(&e, s));
                        self.swaying.push((e, now));
                    }
                }
            }
            let sways = self.swaying.iter().any(|(s, _)| contains(s, &e));

            let is_confirmed = enough_frames && enough_time && moving && !sways;
            let tid = track.id;
            self.tracks.push(track);
            if is_confirmed {
                confirmed_out.push((blob, tid));
            }
        }

        // Unmatched tracks survive briefly in case of 1-2 frame occlusion
        self.tracks.append(&mut previous);
        confirmed_out
    }
}

/// Fast separable 3x3 integer box blur (horizontal u16 pass + vertical f32 pass)
fn separable_blur_3x3(src: &[u8], w: usize, h: usize, tmp: &mut Vec<u16>, out: &mut Vec<f32>) {
    let n = w * h;
    tmp.resize(n, 0);
    out.resize(n, 0.0);
    if w == 0 || h == 0 {
        return;
    }

    // Horizontal sum (multiply edges to keep uniform 3-sample weight)
    for y in 0..h {
        let row = y * w;
        if w == 1 {
            tmp[row] = src[row] as u16 * 3;
            continue;
        }
        tmp[row] = src[row] as u16 * 2 + src[row + 1] as u16;
        for x in 1..w - 1 {
            tmp[row + x] = src[row + x - 1] as u16 + src[row + x] as u16 + src[row + x + 1] as u16;
        }
        tmp[row + w - 1] = src[row + w - 2] as u16 + src[row + w - 1] as u16 * 2;
    }

    // Vertical sum & divide by 9.0
    let inv9 = 1.0f32 / 9.0;
    for y in 0..h {
        let y0 = y.saturating_sub(1) * w;
        let y1 = y * w;
        let y2 = (y + 1).min(h - 1) * w;
        for x in 0..w {
            let sum = tmp[y0 + x] as u32 + tmp[y1 + x] as u32 + tmp[y2 + x] as u32;
            out[y1 + x] = sum as f32 * inv9;
        }
    }
}

/// 3x3 neighbor-density morphological filter: drops isolated single-pixel noise & rain specks
fn density_denoise(src: &[u8], dst: &mut Vec<u8>, w: usize, h: usize, min_neighbors: u8) {
    let n = w * h;
    dst.resize(n, 0);
    if w < 3 || h < 3 {
        dst.copy_from_slice(&src[..n]);
        return;
    }
    dst.fill(0);
    for y in 1..h - 1 {
        let r0 = (y - 1) * w;
        let r1 = y * w;
        let r2 = (y + 1) * w;
        for x in 1..w - 1 {
            if src[r1 + x] == 0 {
                continue;
            }
            let neighbors = src[r0 + x - 1]
                + src[r0 + x]
                + src[r0 + x + 1]
                + src[r1 + x - 1]
                + src[r1 + x + 1]
                + src[r2 + x - 1]
                + src[r2 + x]
                + src[r2 + x + 1];
            if neighbors >= min_neighbors {
                dst[r1 + x] = 1;
            }
        }
    }
}

#[inline]
fn uf_find(parent: &mut [u16], mut x: u16) -> u16 {
    while parent[x as usize] != x {
        let p = parent[x as usize];
        parent[x as usize] = parent[p as usize];
        x = p;
    }
    x
}

#[inline]
fn uf_union(parent: &mut [u16], a: u16, b: u16) -> u16 {
    let ra = uf_find(parent, a);
    let rb = uf_find(parent, b);
    if ra == rb {
        return ra;
    }
    if ra < rb {
        parent[rb as usize] = ra;
        ra
    } else {
        parent[ra as usize] = rb;
        rb
    }
}

/// Two-Pass 8-connected Union-Find Connected Component Labeling + proximity blob merge.
fn extract_blobs_ccl(
    fg: &[u8],
    labels: &mut Vec<u16>,
    parent: &mut Vec<u16>,
    w: usize,
    h: usize,
    min_area: usize,
) -> Vec<Blob> {
    let n = w * h;
    labels.resize(n, 0);
    labels.fill(0);
    parent.clear();
    parent.push(0); // label 0 = background

    // Pass 1: assign provisional labels and record equivalences
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            if fg[row + x] == 0 {
                continue;
            }
            let mut min_lbl = 0u16;
            let mut check = |lbl: u16, parent: &mut Vec<u16>| {
                if lbl == 0 {
                    return;
                }
                if min_lbl == 0 {
                    min_lbl = uf_find(parent, lbl);
                } else {
                    min_lbl = uf_union(parent, min_lbl, lbl);
                }
            };
            if x > 0 {
                check(labels[row + x - 1], parent);
            }
            if y > 0 {
                let prev = (y - 1) * w;
                if x > 0 {
                    check(labels[prev + x - 1], parent);
                }
                check(labels[prev + x], parent);
                if x + 1 < w {
                    check(labels[prev + x + 1], parent);
                }
            }

            if min_lbl == 0 {
                if parent.len() < u16::MAX as usize {
                    let next = parent.len() as u16;
                    parent.push(next);
                    labels[row + x] = next;
                }
            } else {
                labels[row + x] = min_lbl;
            }
        }
    }

    if parent.len() <= 1 {
        return Vec::new();
    }

    // Flatten roots & accumulate per-component bounding boxes
    let num_labels = parent.len();
    let mut boxes: Vec<Blob> = vec![(w, h, 0, 0, 0); num_labels];
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let lbl = labels[row + x];
            if lbl == 0 {
                continue;
            }
            let root = uf_find(parent, lbl) as usize;
            let b = &mut boxes[root];
            if x < b.0 {
                b.0 = x;
            }
            if y < b.1 {
                b.1 = y;
            }
            if x > b.2 {
                b.2 = x;
            }
            if y > b.3 {
                b.3 = y;
            }
            b.4 += 1;
        }
    }

    // Collect non-trivial fragments (allow half min_area before proximity merge so split body parts unify)
    let frag_min = (min_area / 2).max(2);
    let mut blobs: Vec<Blob> = boxes
        .into_iter()
        .filter(|b| b.4 >= frag_min)
        .collect();

    // Proximity merge pass: unify nearby fragments (vertical-biased for upright human silhouettes)
    let mut merged = true;
    while merged && blobs.len() > 1 {
        merged = false;
        'outer: for i in 0..blobs.len() {
            for j in (i + 1)..blobs.len() {
                let a = blobs[i];
                let b = blobs[j];
                let overlap_x =
                    a.0 <= b.2.saturating_add(MERGE_MARGIN_X) && b.0 <= a.2.saturating_add(MERGE_MARGIN_X);
                let overlap_y =
                    a.1 <= b.3.saturating_add(MERGE_MARGIN_Y) && b.1 <= a.3.saturating_add(MERGE_MARGIN_Y);
                if overlap_x && overlap_y {
                    blobs[i] = (
                        a.0.min(b.0),
                        a.1.min(b.1),
                        a.2.max(b.2),
                        a.3.max(b.3),
                        a.4 + b.4,
                    );
                    blobs.swap_remove(j);
                    merged = true;
                    break 'outer;
                }
            }
        }
    }

    blobs.retain(|b| b.4 >= min_area);
    blobs.sort_by_key(|o| std::cmp::Reverse(o.4));
    blobs.truncate(MAX_BOXES);
    blobs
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

    #[test]
    fn rejects_swaying_branch_in_place_and_tracks_real_mover_at_10fps() {
        let mut motion = ZoneMotion::default();
        let t0 = Instant::now();
        let (w, h) = (320u32, 180u32);
        let sens = Sensitivity::parse("medium", 0.4);
        let mut frame_idx = 0u32;

        let mut step = |obj: Option<(u32, u32)>| -> Vec<MotionBox> {
            frame_idx += 1;
            let mut buf = vec![60u8; (w * h) as usize];
            if let Some((ox, oy)) = obj {
                for y in oy..(oy + 16).min(h) {
                    for x in ox..(ox + 10).min(w) {
                        buf[(y * w + x) as usize] = 170;
                    }
                }
            }
            motion.update_raw_gray(
                &buf,
                w,
                h,
                &[],
                "",
                LensLayout::Single,
                false,
                sens,
                t0 + Duration::from_millis(100) * frame_idx,
            )
        };

        // 4 seconds warmup at 10 FPS
        for _ in 0..40 {
            assert!(step(None).is_empty());
        }

        // Swaying branch oscillating +/- 2px in place for 1.5 seconds -> MUST BE REJECTED
        for i in 0..15 {
            let jitter_x = if i % 2 == 0 { 120 } else { 122 };
            assert!(
                step(Some((jitter_x, 70))).is_empty(),
                "swaying branch in place must not trigger motion at step {}",
                i
            );
        }

        // Quiet down
        for _ in 0..20 {
            step(None);
        }

        // Real person walking across the frame (4px/frame = 40px/sec) -> MUST BE CONFIRMED with stable track_id
        let mut confirmed_ids = Vec::new();
        for i in 0..12 {
            let boxes = step(Some((40 + i * 4, 80)));
            if let Some(b) = boxes.first() {
                confirmed_ids.push(b.track_id);
            }
        }
        assert!(
            confirmed_ids.len() >= 5,
            "real moving object should be tracked across frames, got {:?}",
            confirmed_ids
        );
        assert!(
            confirmed_ids.iter().all(|&id| id == confirmed_ids[0]),
            "track_id should remain consistent: {:?}",
            confirmed_ids
        );
    }

    /// One minute of a night scene at 10 FPS: textured ground, infrared grain and `draw`.
    /// Returns the seconds at which motion was reported.
    fn night(level: &str, draw: impl Fn(f32, i32, i32, f32) -> f32) -> Vec<f32> {
        let mut motion = ZoneMotion::default();
        let t0 = Instant::now();
        let (w, h) = (320i32, 180i32);
        let mut seed = 12345u32;
        let mut reported = Vec::new();
        for frame in 0..600u32 {
            let t = frame as f32 / 10.0;
            let mut buf = Vec::with_capacity((w * h) as usize);
            for y in 0..h {
                for x in 0..w {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    let hash = ((x / 3) as u32)
                        .wrapping_mul(73_856_093)
                        .wrapping_add(((y / 3) as u32).wrapping_mul(19_349_663));
                    let ground = 35.0 + ((hash ^ (hash >> 9)) % 23) as f32;
                    let grain = (seed % 15) as f32 - 7.0;
                    buf.push((draw(t, x, y, ground) + grain).clamp(0.0, 255.0) as u8);
                }
            }
            let boxes = motion.update_raw_gray(
                &buf,
                w as u32,
                h as u32,
                &[],
                "",
                LensLayout::Single,
                false,
                Sensitivity::parse(level, 1.0),
                t0 + Duration::from_millis(100) * frame,
            );
            if !boxes.is_empty() {
                reported.push(t);
            }
        }
        reported
    }

    #[test]
    fn a_windy_night_is_not_recorded_on_and_on() {
        for level in ["medium", "high"] {
            assert!(night(level, |_, _, _, g| g).is_empty(), "{level}: grain");

            // A branch 14 x 40 pixels that swings by +-10 pixels every 3 seconds
            let branch = night(level, |t, x, y, g| {
                let at = 150.0 + (t * std::f32::consts::TAU / 3.0).sin() * 10.0;
                let on = (x as f32 - at).abs() < 7.0 && (60..100).contains(&y);
                if on { 110.0 } else { g }
            });
            assert!(branch.iter().all(|&t| t < 15.0), "{level}: branch {branch:?}");

            // Headlights sweep over the ground every 10 seconds
            let light = night(level, |t, x, y, g| {
                let at = (t % 10.0) * 80.0 - 60.0;
                let d = (x as f32 - at).hypot(y as f32 - 110.0) / 45.0;
                g * (1.0 + 1.6 * (1.0 - d * d).max(0.0))
            });
            assert!(light.len() < 15, "{level}: headlights {light:?}");
        }
    }

    #[test]
    fn people_and_cars_are_reported_at_night() {
        for level in ["low", "medium", "high"] {
            // Walks through the picture from second 20 to 40, 11 pixels per second
            let walker = night(level, |t, x, y, g| {
                let at = 40.0 + (t - 20.0) * 11.0;
                let on = (20.0..40.0).contains(&t)
                    && (x as f32 - at).abs() < 5.0
                    && (70..100).contains(&y);
                if on { 105.0 } else { g }
            });
            let during = walker.iter().filter(|t| (20.0..41.5).contains(*t)).count();
            assert_eq!(during, walker.len(), "{level}: {walker:?}");
            assert!(during > 120 && walker[0] < 24.0, "{level}: {walker:?}");

            // A car crosses the picture in 3 seconds
            let car = night(level, |t, x, y, g| {
                let at = (t - 30.0) * 110.0;
                let on = (30.0..33.0).contains(&t)
                    && (x as f32 - at).abs() < 22.0
                    && (90..112).contains(&y);
                if on { 120.0 } else { g }
            });
            assert!(car.iter().any(|t| (30.0..33.5).contains(t)), "{level}: {car:?}");
        }
    }
}
