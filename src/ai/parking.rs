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

/// Without any movement in its box for this long, a "person" or "animal" is a thing or asleep
const LIFELESS_AFTER: Duration = Duration::from_secs(60);
/// Sooner when it is on a parked vehicle: typically a helmet or rain cover on a motorbike
const LIFELESS_ON_VEHICLE_AFTER: Duration = Duration::from_secs(10);
/// Times it has to be found without movement, and since when, for its place to be remembered.
/// From then on, passing headlights do not bring it to life.
const LIFELESS_HITS: u32 = 3;
const LIFELESS_SINCE: Duration = Duration::from_secs(20);
const FORGET_LIFELESS: Duration = Duration::from_secs(5 * 60);
/// Share of a person's box on the vehicle, and size compared with it, to belong to that vehicle.
/// Somebody in front of a car is much smaller than the car.
const ON_VEHICLE_SHARE: f64 = 0.5;
const ON_VEHICLE_SIZE: f64 = 0.25;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stillness {
    Active,
    /// Parked vehicle, or somebody or something that has not moved for long
    Still,
    /// Part of a parked vehicle that was mistaken for a person or an animal
    OnVehicle,
}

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

/// Remembers where vehicles are parked and where motionless things are mistaken for people, so that
/// they do not cause events and recordings for as long as they are there. Whatever else moves in
/// the picture makes no difference.
#[derive(Default)]
pub struct StillObjects {
    places: Vec<Place>,
}

impl StillObjects {
    /// To be called with everything found by one inference on the given lenses.
    /// `moved`: whether anything moved inside the box of an object within the given time.
    /// Returns the stillness of each detection.
    pub fn update(
        &mut self,
        detections: &[DetectedObject],
        lens_ids: &[u8],
        moved: impl Fn(&DetectedObject, Duration) -> bool,
        now: Instant,
    ) -> Vec<Stillness> {
        for place in &mut self.places {
            if lens_ids.contains(&place.at.lens) {
                place.inferences += 1;
            }
        }
        let mut taken = vec![false; self.places.len()];
        for object in detections {
            // A place of a person only counts the times it was found there without moving
            if !is_vehicle(object) && moved(object, LIFELESS_ON_VEHICLE_AFTER) {
                continue;
            }
            match self.find(object) {
                Some(i) => {
                    let place = &mut self.places[i];
                    place.seen_at = now;
                    if !std::mem::replace(&mut taken[i], true) {
                        place.hits += 1;
                    }
                }
                None => {
                    self.places.push(Place {
                        at: object.clone(),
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
            if !is_vehicle(&p.at) {
                p.parked |=
                    p.hits >= LIFELESS_HITS && p.seen_at.duration_since(p.since) >= LIFELESS_SINCE;
                let limit = if p.parked { REMEMBER } else { FORGET_LIFELESS };
                return now.duration_since(p.seen_at) < limit;
            }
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
        detections.iter().map(|d| self.stillness(d, &moved)).collect()
    }

    fn stillness(
        &self,
        object: &DetectedObject,
        moved: impl Fn(&DetectedObject, Duration) -> bool,
    ) -> Stillness {
        let known = self.find(object).is_some_and(|i| self.places[i].parked);
        if is_vehicle(object) {
            return if known { Stillness::Still } else { Stillness::Active };
        }
        let on_vehicle = self
            .places
            .iter()
            .any(|p| p.parked && is_vehicle(&p.at) && belongs_to(object, &p.at));
        if on_vehicle && (known || !moved(object, LIFELESS_ON_VEHICLE_AFTER)) {
            Stillness::OnVehicle
        } else if known || !moved(object, LIFELESS_AFTER) {
            Stillness::Still
        } else {
            Stillness::Active
        }
    }

    /// The known place of this vehicle, or of this person or animal
    fn find(&self, object: &DetectedObject) -> Option<usize> {
        self.places
            .iter()
            .enumerate()
            .filter(|(_, p)| is_vehicle(&p.at) == is_vehicle(object))
            .map(|(i, p)| (i, iou(&p.at, object)))
            .filter(|(_, overlap)| *overlap >= SAME_PLACE_IOU)
            // A vehicle standing at a known parking place is parked, even if it fits another better
            .max_by(|a, b| {
                let rank = |&(i, overlap): &(usize, f64)| (self.places[i].parked, overlap);
                let ((parked_a, iou_a), (parked_b, iou_b)) = (rank(a), rank(b));
                parked_a.cmp(&parked_b).then(iou_a.total_cmp(&iou_b))
            })
            .map(|(i, _)| i)
    }

    /// Whether to report that this still object stays too long: once per stay
    pub fn report_loitering(&mut self, object: &DetectedObject) -> bool {
        self.find(object)
            .is_some_and(|i| !std::mem::replace(&mut self.places[i].loitering_reported, true))
    }
}

fn is_vehicle(object: &DetectedObject) -> bool {
    object.category == "vehicle"
}

fn belongs_to(object: &DetectedObject, vehicle: &DetectedObject) -> bool {
    let overlap = |a: f64, a_len: f64, b: f64, b_len: f64| {
        ((a + a_len).min(b + b_len) - a.max(b)).max(0.0)
    };
    let shared = overlap(object.x, object.w, vehicle.x, vehicle.w)
        * overlap(object.y, object.h, vehicle.y, vehicle.h);
    let area = object.w * object.h;
    shared >= area * ON_VEHICLE_SHARE && area >= vehicle.w * vehicle.h * ON_VEHICLE_SIZE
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
        parking: &mut StillObjects,
        start: Instant,
        frames: u32,
        cars: impl Fn(u32) -> Vec<DetectedObject>,
    ) -> Vec<bool> {
        (0..frames)
            .map(|i| {
                let found = cars(i);
                let at = start + Duration::from_millis(500) * i;
                let still = parking.update(&found, &[0], |_, _| true, at);
                still.first() == Some(&Stillness::Still)
            })
            .collect()
    }

    #[test]
    fn a_car_is_parked_until_it_drives_off() {
        let mut parking = StillObjects::default();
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
        let mut parking = StillObjects::default();
        // A new car every 2 seconds, always through the same places
        let cars = |i: u32| vec![car((i % 4) as f64 * 0.2)];
        let parked = play(&mut parking, Instant::now(), 200, cars);
        assert!(parked.iter().all(|p| !p));
    }

    fn person(x: f64, y: f64, w: f64, h: f64) -> DetectedObject {
        DetectedObject {
            class_id: 0,
            category: "person".to_string(),
            label: "person".to_string(),
            confidence: 0.5,
            x,
            y,
            w,
            h,
            lens: 0,
        }
    }

    #[test]
    fn a_helmet_on_a_parked_motorbike_is_not_a_person() {
        let mut still = StillObjects::default();
        let t0 = Instant::now();
        let at = |i: u32| t0 + Duration::from_millis(500) * i;
        let bike = car(0.4);
        let helmet = person(0.42, 0.45, 0.14, 0.18);
        for i in 0..60 {
            still.update(&[bike.clone()], &[0], |_, _| false, at(i));
        }
        // Mistaken for a person every now and then
        for i in 60..180 {
            let found = [helmet.clone()];
            let found = if i % 5 == 0 { &found[..] } else { &[] };
            let result = still.update(found, &[0], |_, _| false, at(i));
            assert!(result.iter().all(|s| *s == Stillness::OnVehicle));
        }
        // Headlights sweep over it: the pixels change, but the place is known
        let result = still.update(&[helmet], &[0], |_, _| true, at(181));
        assert_eq!(result, [Stillness::OnVehicle]);

        // The owner comes, and somebody walks past
        let owner = person(0.35, 0.3, 0.08, 0.35);
        let result = still.update(&[owner], &[0], |_, _| true, at(182));
        assert_eq!(result, [Stillness::Active]);
    }

    #[test]
    fn people_count_unless_they_never_move() {
        let mut still = StillObjects::default();
        let t0 = Instant::now();
        let at = |i: u32| t0 + Duration::from_millis(500) * i;
        // Stands at the gate for a minute, shifting now and then
        let visitor = [person(0.1, 0.3, 0.1, 0.4)];
        for i in 0..120 {
            let moved = |_: &DetectedObject, within: Duration| i % 16 == 0 || within.as_secs() >= 8;
            assert_eq!(still.update(&visitor, &[0], moved, at(i)), [Stillness::Active]);
        }
        // A coat on a rack
        let coat = [person(0.7, 0.3, 0.1, 0.4)];
        assert_eq!(still.update(&coat, &[0], |_, _| false, at(121)), [Stillness::Still]);
    }
}
