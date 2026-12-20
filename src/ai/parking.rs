use std::time::{Duration, Instant};

use super::yolo::{iou, DetectedObject};

/// A vehicle that stays in place this long is parked
const PARKED_AFTER: Duration = Duration::from_secs(5);
/// Overlap with a place for a vehicle to be standing there; detected boxes wobble a little
const SAME_PLACE_IOU: f64 = 0.5;
/// Share of the inferences a vehicle has to be found in. On a busy road different vehicles keep
/// passing through the same place, but not in nearly every picture.
const MIN_PRESENCE: f32 = 0.7;
/// Recognition of a parked vehicle may fail for a while, e.g. at night or behind a passer-by
const REMEMBER: Duration = Duration::from_secs(30 * 60);
/// Longer than the pause between two inferences on a motionless picture
const FORGET_UNCONFIRMED: Duration = Duration::from_secs(15);

struct Place {
    at: DetectedObject,
    since: Instant,
    seen_at: Instant,
    /// Inferences since the place was first taken, and in how many of them it was
    inferences: u32,
    hits: u32,
    parked: bool,
    loitering_reported: bool,
}

/// Remembers where vehicles are parked, so that they do not cause events and recordings for as long
/// as they stand there. Whatever else moves in the picture makes no difference.
#[derive(Default)]
pub struct ParkedVehicles {
    places: Vec<Place>,
}

impl ParkedVehicles {
    /// To be called with everything found by one inference on the given lenses
    pub fn update(&mut self, detections: &[DetectedObject], lens_ids: &[u8], now: Instant) {
        for place in &mut self.places {
            if lens_ids.contains(&place.at.lens) {
                place.inferences += 1;
            }
        }
        let mut taken = vec![false; self.places.len()];
        for vehicle in detections.iter().filter(|d| d.category == "vehicle") {
            match self.find(vehicle) {
                Some(i) => {
                    let place = &mut self.places[i];
                    place.seen_at = now;
                    if !std::mem::replace(&mut taken[i], true) {
                        place.hits += 1;
                    }
                }
                None => {
                    self.places.push(Place {
                        at: vehicle.clone(),
                        since: now,
                        seen_at: now,
                        inferences: 1,
                        hits: 1,
                        parked: false,
                        loitering_reported: false,
                    });
                    taken.push(true);
                }
            }
        }
        self.places.retain_mut(|p| {
            let present = p.hits as f32 >= p.inferences as f32 * MIN_PRESENCE;
            p.parked |= present && p.hits >= 2 && now.duration_since(p.since) >= PARKED_AFTER;
            let unseen = now.duration_since(p.seen_at);
            if p.parked {
                unseen < REMEMBER
            } else {
                // One missed picture is no reason to start over
                unseen < FORGET_UNCONFIRMED && (present || p.inferences - p.hits <= 1)
            }
        });
    }

    fn find(&self, vehicle: &DetectedObject) -> Option<usize> {
        self.places
            .iter()
            .enumerate()
            .map(|(i, p)| (i, iou(&p.at, vehicle)))
            .filter(|(_, overlap)| *overlap >= SAME_PLACE_IOU)
            // A vehicle standing at a known parking place is parked, even if it fits another better
            .max_by(|a, b| {
                let rank = |&(i, overlap): &(usize, f64)| (self.places[i].parked, overlap);
                let ((parked_a, iou_a), (parked_b, iou_b)) = (rank(a), rank(b));
                parked_a.cmp(&parked_b).then(iou_a.total_cmp(&iou_b))
            })
            .map(|(i, _)| i)
    }

    pub fn is_parked(&self, object: &DetectedObject) -> bool {
        object.category == "vehicle" && self.find(object).is_some_and(|i| self.places[i].parked)
    }

    /// Whether to report that this parked vehicle stays too long: once per stay
    pub fn report_loitering(&mut self, vehicle: &DetectedObject) -> bool {
        self.find(vehicle)
            .is_some_and(|i| !std::mem::replace(&mut self.places[i].loitering_reported, true))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn car(x: f64) -> DetectedObject {
        DetectedObject {
            class_id: 2,
            category: "vehicle".to_string(),
            label: "car".to_string(),
            confidence: 0.8,
            x,
            y: 0.5,
            w: 0.2,
            h: 0.15,
            lens: 0,
        }
    }

    /// Runs one inference every 500ms and returns, for each, whether the first car is parked
    fn play(
        parking: &mut ParkedVehicles,
        start: Instant,
        frames: u32,
        cars: impl Fn(u32) -> Vec<DetectedObject>,
    ) -> Vec<bool> {
        (0..frames)
            .map(|i| {
                let found = cars(i);
                parking.update(&found, &[0], start + Duration::from_millis(500) * i);
                found.first().is_some_and(|c| parking.is_parked(c))
            })
            .collect()
    }

    #[test]
    fn a_car_is_parked_until_it_drives_off() {
        let mut parking = ParkedVehicles::default();
        let t0 = Instant::now();
        let wobble = |i: u32| vec![car(0.4 + (i % 3) as f64 * 0.01)];
        let parked = play(&mut parking, t0, 20, wobble);
        assert!(!parked[0] && !parked[8] && parked[10..].iter().all(|p| *p));

        // Not recognised for five minutes, then found again
        let later = t0 + Duration::from_secs(300);
        play(&mut parking, t0 + Duration::from_secs(10), 580, |_| vec![]);
        assert_eq!(play(&mut parking, later, 2, wobble), [true, true]);

        assert!(parking.report_loitering(&car(0.4)));
        assert!(!parking.report_loitering(&car(0.4)), "only once");

        let off = later + Duration::from_secs(1);
        let leaving = play(&mut parking, off, 6, |i| vec![car(0.4 + (i + 1) as f64 * 0.08)]);
        assert!(leaving[1..].iter().all(|p| !p), "{:?}", leaving);
    }

    #[test]
    fn traffic_is_never_parked() {
        let mut parking = ParkedVehicles::default();
        // A new car every 2 seconds, always through the same places
        let cars = |i: u32| vec![car((i % 4) as f64 * 0.2)];
        let parked = play(&mut parking, Instant::now(), 200, cars);
        assert!(parked.iter().all(|p| !p));
    }
}
