use chrono::{Local, Timelike};

use crate::db::{CameraRow, Database};

const ALL: [&str; 6] = ["person", "face", "vehicle", "plate", "animal", "motion"];
const OBJECTS: [&str; 3] = ["person", "vehicle", "animal"];
/// Column default from before per-camera tasks existed; it never had any effect
pub const LEGACY_DEFAULT: &str = "motion,person,face,plate,sound";

/// What to look for on one camera
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AiTasks {
    /// People, vehicles and animals: one YOLO model finds them all, so they go together
    pub object: bool,
    /// Extra model, needs `object`
    pub face: bool,
    /// Extra model, needs `object`
    pub plate: bool,
    /// Pixel motion inside the zones, without recognising what moves
    pub motion: bool,
}

impl AiTasks {
    /// What to run on the camera right now: motion only counts during its daily window
    pub fn for_camera(db: &Database, camera: &CameraRow) -> Self {
        let mut tasks = Self::configured(db, camera);
        let now = Local::now();
        let hours = if camera.motion_hours.is_empty() && camera.ai_tasks.is_empty() {
            db.get_setting("detection.motion_hours", "")
        } else {
            camera.motion_hours.clone()
        };
        tasks.motion &= is_in_hours(&hours, now.hour() * 60 + now.minute());
        tasks
    }

    /// The camera's own list, or the global settings when it has none
    fn configured(db: &Database, camera: &CameraRow) -> Self {
        if !camera.ai_tasks.is_empty() {
            return Self::from_fn(|task| camera.ai_tasks.split(',').any(|t| t == task));
        }
        Self::from_fn(|task| {
            let default = if task == "motion" { "0" } else { "1" };
            db.get_setting(&format!("detection.{}_enabled", task), default) == "1"
        })
    }

    fn from_fn(on: impl Fn(&str) -> bool) -> Self {
        // Configurations saved while the three were separate switches may name only some of them
        let object = OBJECTS.iter().any(|t| on(t));
        Self {
            object,
            face: object && on("face"),
            plate: object && on("plate"),
            motion: on("motion"),
        }
    }

    /// For the log
    pub fn describe(self) -> String {
        let names = [
            (self.object, "Người, Phương tiện, Động vật"),
            (self.face, "Khuôn mặt"),
            (self.plate, "Biển số"),
            (self.motion, "Chuyển động"),
        ];
        let on: Vec<&str> = names.iter().filter(|n| n.0).map(|n| n.1).collect();
        on.join(", ")
    }
}

/// "HH:MM-HH:MM" as minutes since midnight
fn parse_hours(raw: &str) -> Option<(u32, u32)> {
    let minutes = |s: &str| {
        let (h, m) = s.trim().split_once(':')?;
        let (h, m) = (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?);
        (h < 24 && m < 60).then_some(h * 60 + m)
    };
    let (from, to) = raw.split_once('-')?;
    Some((minutes(from)?, minutes(to)?))
}

/// The end is exclusive and may lie on the next day. No (valid) window means all day.
fn is_in_hours(raw: &str, minute: u32) -> bool {
    match parse_hours(raw) {
        Some((from, to)) if from < to => (from..to).contains(&minute),
        Some((from, to)) if from > to => minute >= from || minute < to,
        _ => true,
    }
}

/// Validates a daily window; '' = all day
pub fn validate_motion_hours(raw: &str) -> Result<String, String> {
    if raw.trim().is_empty() {
        return Ok(String::new());
    }
    match parse_hours(raw) {
        Some((from, to)) if from != to => Ok(format!(
            "{:02}:{:02}-{:02}:{:02}",
            from / 60,
            from % 60,
            to / 60,
            to % 60
        )),
        Some(_) => Err("Giờ bắt đầu và kết thúc phải khác nhau".to_string()),
        None => Err("Khung giờ phải có dạng HH:MM-HH:MM".to_string()),
    }
}

/// Validates a camera's task list; '' = follow the global settings
pub fn validate_ai_tasks(raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    if raw.is_empty() || raw == LEGACY_DEFAULT {
        return Ok(String::new());
    }
    let wanted: Vec<&str> = raw.split(',').map(str::trim).collect();
    if let Some(unknown) = wanted.iter().find(|t| !ALL.contains(t)) {
        return Err(format!("Loại nhận diện không hợp lệ: '{}'", unknown));
    }
    let has = |t: &str| wanted.contains(&t);
    let object = OBJECTS.iter().any(|t| has(t));
    if !object && (has("face") || has("plate")) {
        return Err("Khuôn mặt và biển số cần bật nhận diện đối tượng".to_string());
    }
    let ordered: Vec<&str> = ALL
        .into_iter()
        .filter(|t| has(t) || (object && OBJECTS.contains(t)))
        .collect();
    Ok(ordered.join(","))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn motion_hours_may_cross_midnight() {
        let night = validate_motion_hours("18:30-6:00").unwrap();
        assert_eq!(night, "18:30-06:00");
        let active = |h: u32, m: u32| is_in_hours(&night, h * 60 + m);
        assert!(active(18, 30) && active(0, 0) && active(5, 59));
        assert!(!active(6, 0) && !active(12, 0) && !active(18, 29));
        assert!(is_in_hours("08:00-17:00", 600) && !is_in_hours("08:00-17:00", 1200));
        assert!(is_in_hours("", 0));
        for bad in ["24:00-06:00", "18:00", "abc", "06:00-06:00"] {
            assert!(validate_motion_hours(bad).is_err(), "{}", bad);
        }
    }

    #[test]
    fn people_vehicles_and_animals_go_together() {
        let only_animals = AiTasks::from_fn(|t| t == "animal" || t == "face");
        assert!(only_animals.object && only_animals.face && !only_animals.plate);
        let motion = AiTasks::from_fn(|t| t == "motion" || t == "face");
        assert!(motion.motion && !motion.object && !motion.face);
    }

    #[test]
    fn validates_task_lists() {
        assert_eq!(validate_ai_tasks(LEGACY_DEFAULT).unwrap(), "");
        assert_eq!(validate_ai_tasks(" motion, person ").unwrap(), "person,vehicle,animal,motion");
        assert!(validate_ai_tasks("face").is_err());
        assert!(validate_ai_tasks("person,ufo").is_err());
    }
}
