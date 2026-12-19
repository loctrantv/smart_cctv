use crate::db::{CameraRow, Database};

const ALL: [&str; 6] = ["person", "face", "vehicle", "plate", "animal", "motion"];
/// Column default from before per-camera tasks existed; it never had any effect
pub const LEGACY_DEFAULT: &str = "motion,person,face,plate,sound";

/// What to look for on one camera
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AiTasks {
    pub person: bool,
    /// Needs `person`
    pub face: bool,
    pub vehicle: bool,
    /// Needs `vehicle`
    pub plate: bool,
    pub animal: bool,
    /// Pixel motion inside the zones, without recognising what moves
    pub motion: bool,
}

impl AiTasks {
    /// The camera's own list, or the global settings when it has none
    pub fn for_camera(db: &Database, camera: &CameraRow) -> Self {
        if !camera.ai_tasks.is_empty() {
            return Self::from_fn(|task| camera.ai_tasks.split(',').any(|t| t == task));
        }
        Self::from_fn(|task| {
            let default = if task == "motion" { "0" } else { "1" };
            db.get_setting(&format!("detection.{}_enabled", task), default) == "1"
        })
    }

    fn from_fn(on: impl Fn(&str) -> bool) -> Self {
        Self {
            person: on("person"),
            face: on("face"),
            vehicle: on("vehicle"),
            plate: on("plate"),
            animal: on("animal"),
            motion: on("motion"),
        }
    }

    /// Whether YOLO is needed at all
    pub fn any_object(self) -> bool {
        self.person || self.vehicle || self.animal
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
    if (has("face") && !has("person")) || (has("plate") && !has("vehicle")) {
        return Err("Khuôn mặt cần bật Người, biển số cần bật Phương tiện".to_string());
    }
    let ordered: Vec<&str> = ALL.into_iter().filter(|t| has(t)).collect();
    Ok(ordered.join(","))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_task_lists() {
        assert_eq!(validate_ai_tasks(LEGACY_DEFAULT).unwrap(), "");
        assert_eq!(validate_ai_tasks(" motion, person ").unwrap(), "person,motion");
        assert!(validate_ai_tasks("face").is_err());
        assert!(validate_ai_tasks("person,ufo").is_err());
    }
}
