use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::Local;
use rusqlite::params;
use serde_json::json;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::sync::watch;
use tokio::time::Instant;
use uuid::Uuid;

use crate::db::{CameraRow, Database};
use crate::security::resolve_safe_path;
use crate::services::play_index::PlayIndex;
use crate::services::pre_buffer::{PreBuffer, Preroll};
use crate::ws::WsHub;

/// When a recording ends; `None` = continuous, until stopped
type RecordUntil = Option<Instant>;

/// Must outlast the 5s between two checks of a motionless object (plus inference queueing),
/// otherwise the clip would end while the object is still there
const MIN_EVENT_TAIL_SECS: u64 = 10;

struct ActiveRecSession {
    id: Uuid,
    until: watch::Sender<RecordUntil>,
}

/// A running pre-record buffer and the (RTSP URL, seconds) it was started for
struct CameraBuffer {
    source: (String, u64),
    buffer: Arc<PreBuffer>,
}

/// Remembers the index of a finished file; `None` = it can be streamed without
pub fn store_play_index(db: &Database, recording_id: &str, index: Option<&PlayIndex>) {
    let blob = index.map(PlayIndex::to_blob).unwrap_or_default();
    db.with_conn(|conn| {
        let _ = conn.execute(
            "UPDATE recordings SET play_index = ?1 WHERE id = ?2",
            params![blob, recording_id],
        );
    });
}

#[derive(Clone)]
pub struct RecordingManager {
    db: Database,
    recordings_path: PathBuf,
    go2rtc_rtsp_url: String,
    ws_hub: WsHub,
    sessions: Arc<Mutex<HashMap<String, ActiveRecSession>>>,
    buffers: Arc<Mutex<HashMap<String, CameraBuffer>>>,
    /// When the latest file of each camera ended
    last_ends: Arc<Mutex<HashMap<String, std::time::Instant>>>,
}

impl RecordingManager {
    pub fn new(
        db: Database,
        recordings_path: PathBuf,
        ws_hub: WsHub,
        go2rtc_rtsp_url: String,
    ) -> Self {
        Self {
            db,
            recordings_path,
            go2rtc_rtsp_url: go2rtc_rtsp_url.trim_end_matches('/').to_string(),
            ws_hub,
            sessions: Arc::new(Mutex::new(HashMap::new())),
            buffers: Arc::new(Mutex::new(HashMap::new())),
            last_ends: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Recover orphaned recordings left in 'recording' status after an abrupt power loss or restart
    pub fn recover_orphaned_recordings(&self) {
        let orphaned: Vec<(String, String)> = self.db.with_conn(|conn| {
            let mut list = Vec::new();
            if let Ok(mut stmt) =
                conn.prepare("SELECT id, file_path FROM recordings WHERE status = 'recording'")
            {
                if let Ok(rows) = stmt.query_map([], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                }) {
                    for item in rows.flatten() {
                        list.push(item);
                    }
                }
            }
            list
        });

        if orphaned.is_empty() {
            return;
        }

        let mut recovered = 0;
        for (rec_id, rel_path) in orphaned {
            let full_path = resolve_safe_path(&self.recordings_path, &rel_path);
            let size = full_path
                .as_ref()
                .and_then(|p| fs::metadata(p).ok())
                .map(|m| m.len() as i64)
                .unwrap_or(0);

            if size > 0 {
                self.db.with_conn(|conn| {
                    let _ = conn.execute(
                        "UPDATE recordings SET end_time = COALESCE(end_time, datetime('now')), size_bytes = ?1, status = 'completed' WHERE id = ?2",
                        params![size, rec_id],
                    );
                });
                recovered += 1;
            } else {
                if let Some(p) = full_path {
                    let _ = fs::remove_file(p);
                }
                self.db.with_conn(|conn| {
                    let _ = conn.execute("DELETE FROM recordings WHERE id = ?1", params![rec_id]);
                });
            }
        }
        tracing::info!("[REC] Recovered {} orphaned recording(s)", recovered);
    }

    pub fn is_recording(&self, camera_id: &str) -> bool {
        self.sessions.lock().unwrap().contains_key(camera_id)
    }

    /// Whether detections on this camera are recorded as video
    pub fn records_events(&self, camera: &CameraRow) -> bool {
        match camera.event_recording.as_str() {
            "on" => true,
            "off" => false,
            _ => self.db.get_setting("recording.on_motion_enabled", "0") == "1",
        }
    }

    /// Starts, restarts or stops the pre-record buffer of a camera according to its settings.
    /// Cheap when nothing changed; called regularly by the detection worker.
    pub fn sync_buffer(&self, camera: &CameraRow) {
        let is_on = |key: &str, default: &str| self.db.get_setting(key, default) == "1";
        let seconds = self
            .db
            .get_setting("recording.pre_seconds", "10")
            .parse::<u64>()
            .unwrap_or(10)
            .min(15);
        let records_sound =
            is_on("sound.detection_enabled", "0") && is_on("sound.recording_enabled", "1");
        // A continuous recording already contains the time before the event
        let wanted = seconds > 0
            && camera.record_enabled == 0
            && (records_sound || self.records_events(camera));
        if !wanted {
            self.drop_buffer(&camera.id);
            return;
        }

        let source = (camera.rtsp_url.clone(), seconds);
        let mut buffers = self.buffers.lock().unwrap();
        if buffers.get(&camera.id).map(|b| &b.source) != Some(&source) {
            let url = format!("{}/{}", self.go2rtc_rtsp_url, camera.stream_id);
            let buffer = Arc::new(PreBuffer::spawn(camera.name.clone(), url, seconds));
            buffers.insert(camera.id.clone(), CameraBuffer { source, buffer });
        }
    }

    /// A clip that is being recorded from the buffer keeps it alive until the file is finished
    pub fn drop_buffer(&self, camera_id: &str) {
        self.buffers.lock().unwrap().remove(camera_id);
    }

    fn open_preroll(&self, camera_id: &str) -> Option<Preroll> {
        let buffer = self.buffers.lock().unwrap().get(camera_id)?.buffer.clone();
        let last_end = self.last_ends.lock().unwrap().get(camera_id).copied();
        buffer.open(last_end)
    }

    /// Records until stopped. A running event clip carries on as a continuous recording.
    pub fn start_recording(&self, camera: CameraRow) {
        self.start_or_extend(camera, None);
    }

    /// Records until `duration_secs` after the last call: every call made while the event lasts
    /// pushes the end of the clip further back.
    pub fn start_event_recording(&self, camera: CameraRow, duration_secs: u64) {
        let tail = Duration::from_secs(duration_secs.clamp(MIN_EVENT_TAIL_SECS, 300));
        self.start_or_extend(camera, Some(Instant::now() + tail));
    }

    fn start_or_extend(&self, camera: CameraRow, until: RecordUntil) {
        let (session_id, until_rx) = {
            let mut guard = self.sessions.lock().unwrap();
            if let Some(session) = guard.get(&camera.id) {
                session.until.send_if_modified(|current| {
                    let next = match (*current, until) {
                        (Some(a), Some(b)) => Some(a.max(b)),
                        _ => None, // continuous wins over any event
                    };
                    std::mem::replace(current, next) != next
                });
                return;
            }
            let (until_tx, until_rx) = watch::channel(until);
            let id = Uuid::new_v4();
            guard.insert(
                camera.id.clone(),
                ActiveRecSession {
                    id,
                    until: until_tx,
                },
            );
            (id, until_rx)
        };
        self.spawn_worker(camera, session_id, until_rx);
    }

    /// Ends the session if its time is up. Checked under the lock, so a trigger arriving at the
    /// same moment either extends this session or starts a new one, but is never lost.
    fn end_if_expired(&self, camera_id: &str, session_id: Uuid) -> bool {
        let mut guard = self.sessions.lock().unwrap();
        match guard.get(camera_id) {
            Some(s) if s.id == session_id => {
                let expired = s.until.borrow().is_some_and(|t| Instant::now() >= t);
                if expired {
                    guard.remove(camera_id);
                }
                expired
            }
            _ => true,
        }
    }

    fn spawn_worker(
        &self,
        camera: CameraRow,
        session_id: Uuid,
        mut until_rx: watch::Receiver<RecordUntil>,
    ) {
        let mgr = self.clone();

        tokio::spawn(async move {
            // Only the first file reaches back in time, later ones follow on from it
            let mut preroll = mgr.open_preroll(&camera.id);
            loop {
                if mgr.end_if_expired(&camera.id, session_id) {
                    break;
                }

                // Upper limit of one file; a longer recording continues in the next file
                let seg_duration = 60
                    * mgr
                        .db
                        .get_setting("recording.segment_minutes", "15")
                        .parse::<u64>()
                        .unwrap_or(15)
                        .clamp(1, 120);

                let cam_dir = mgr.recordings_path.join(&camera.id);
                let _ = fs::create_dir_all(&cam_dir);

                let preroll = preroll.take();
                let from_buffer = preroll.is_some();
                let preroll_secs = preroll.as_ref().map_or(0, |p| p.length.as_secs() as i64);
                let start = Local::now() - chrono::Duration::seconds(preroll_secs);
                let file_name = format!("{}.mp4", start.format("%Y-%m-%d_%H-%M-%S"));
                let rel_path = format!("{}/{}", camera.id, file_name);
                let full_path = cam_dir.join(&file_name);

                let segment_rec_id = Uuid::new_v4().to_string();
                mgr.db.with_conn(|conn| {
                    let _ = conn.execute(
                        "INSERT INTO recordings (id, camera_id, file_path, file_name, start_time, status) VALUES (?1, ?2, ?3, ?4, datetime('now', ?5), 'recording')",
                        params![
                            segment_rec_id,
                            camera.id,
                            rel_path,
                            file_name,
                            format!("-{} seconds", preroll_secs)
                        ],
                    );
                });

                mgr.ws_hub.broadcast(json!({
                    "type": "recording_started",
                    "cameraId": camera.id,
                    "recordingId": segment_rec_id
                }));

                let rtsp_input = format!("{}/{}", mgr.go2rtc_rtsp_url, camera.stream_id);
                let start_instant = Instant::now();

                mgr.ws_hub.push_log(
                    "INFO",
                    "REC",
                    format!("Bắt đầu ghi hình '{}' -> {}", camera.name, file_name),
                );

                // Use Fragmented MP4 (`+frag_keyframe+empty_moov+default_base_moof`) so the `moov`
                // atom is written at the start and every keyframe commits a self-contained playable
                // fragment — preventing unplayable MP4 files when stopping mid-recording or on SIGKILL!
                let mut cmd = Command::new("ffmpeg");
                cmd.args(["-hide_banner", "-loglevel", "error", "-y"]);
                if from_buffer {
                    // Already remuxed & with AAC audio. The header has to wait for the first
                    // packets (`delay_moov`), which carry the audio configuration.
                    cmd.args(["-f", "mpegts", "-i", "pipe:0"])
                        .args(["-map", "0:v:0", "-map", "0:a:0?", "-c", "copy"])
                        .args(["-bsf:a", "aac_adtstoasc"])
                        .args(["-movflags", "+frag_keyframe+delay_moov+default_base_moof"]);
                } else {
                    cmd.args(["-fflags", "+genpts+discardcorrupt"])
                        .args(["-rtsp_transport", "tcp", "-i", &rtsp_input])
                        .args(["-map", "0:v:0", "-map", "0:a:0?"])
                        .args(["-c:v", "copy", "-c:a", "aac", "-ar", "16000"])
                        .args(["-movflags", "+frag_keyframe+empty_moov+default_base_moof"]);
                }
                let mut child_res = cmd
                    .args(["-t", &seg_duration.to_string()])
                    .arg(&full_path)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .kill_on_drop(true)
                    .spawn();

                let mut finished = false;

                if let Ok(ref mut child) = child_res {
                    // Taken out of `child`, because `wait()` closes the stdin it finds there
                    let mut stdin = child.stdin.take();
                    let feeder = preroll
                        .zip(stdin.take_if(|_| from_buffer))
                        .map(|(preroll, stdin)| tokio::spawn(preroll.feed(stdin)));
                    tokio::select! {
                        _ = child.wait() => {},
                        _ = mgr.wait_for_end(&camera.id, session_id, &mut until_rx) => {
                            finished = true;
                        }
                    }
                    if let Some(feeder) = feeder {
                        feeder.abort(); // closes stdin, on which FFmpeg completes the file
                    }
                    if finished {
                        if let Some(mut stdin) = stdin {
                            let _ = stdin.write_all(b"q\n").await;
                            let _ = stdin.flush().await;
                            drop(stdin);
                        }
                        if tokio::time::timeout(Duration::from_secs(6), child.wait())
                            .await
                            .is_err()
                        {
                            let _ = child.kill().await;
                            let _ = child.wait().await;
                        }
                    }
                } else {
                    mgr.ws_hub.push_log(
                        "ERROR",
                        "REC",
                        format!("Không thể khởi chạy FFmpeg ghi hình cho '{}'", camera.name),
                    );
                    finished = true;
                }

                // Finalize segment metadata in SQLite
                let elapsed_secs = start_instant.elapsed().as_secs() as i64 + preroll_secs;
                mgr.last_ends
                    .lock()
                    .unwrap()
                    .insert(camera.id.clone(), std::time::Instant::now());
                let size_bytes = fs::metadata(&full_path)
                    .map(|m| m.len() as i64)
                    .unwrap_or(0);

                if size_bytes > 0 {
                    mgr.db.with_conn(|conn| {
                        let _ = conn.execute(
                            "UPDATE recordings SET end_time = datetime('now'), duration_seconds = ?1, size_bytes = ?2, status = 'completed' WHERE id = ?3",
                            params![elapsed_secs, size_bytes, segment_rec_id],
                        );
                    });
                    // Now, while the file is still in the disk cache, rather than on first playback
                    let (db, id, path) = (mgr.db.clone(), segment_rec_id.clone(), full_path.clone());
                    tokio::task::spawn_blocking(move || {
                        if let Ok(index) = PlayIndex::build(&path) {
                            store_play_index(&db, &id, index.as_ref());
                        }
                    });
                } else {
                    let _ = fs::remove_file(&full_path);
                    mgr.db.with_conn(|conn| {
                        let _ = conn.execute(
                            "DELETE FROM recordings WHERE id = ?1",
                            params![segment_rec_id],
                        );
                    });
                }

                mgr.ws_hub.broadcast(json!({
                    "type": "recording_completed",
                    "cameraId": camera.id,
                    "recordingId": segment_rec_id
                }));

                if finished {
                    break;
                }

                if !from_buffer && start_instant.elapsed() < Duration::from_secs(8) {
                    tracing::warn!(
                        "[REC] FFmpeg for {} exited quickly. Retrying in 10s...",
                        camera.name
                    );
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_secs(10)) => {},
                        _ = mgr.wait_for_end(&camera.id, session_id, &mut until_rx) => { break; }
                    }
                }
            }

            // A newer session of the same camera must survive
            let mut guard = mgr.sessions.lock().unwrap();
            if guard.get(&camera.id).is_some_and(|s| s.id == session_id) {
                guard.remove(&camera.id);
            }
        });
    }

    /// Returns once the session was stopped or ran out of time, however often it gets extended
    async fn wait_for_end(
        &self,
        camera_id: &str,
        session_id: Uuid,
        until_rx: &mut watch::Receiver<RecordUntil>,
    ) {
        loop {
            let until = *until_rx.borrow_and_update();
            let time_up = async {
                match until {
                    Some(t) => tokio::time::sleep_until(t).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                // Fails when the session was removed, i.e. stopped
                changed = until_rx.changed() => if changed.is_err() {
                    return;
                },
                _ = time_up => if self.end_if_expired(camera_id, session_id) {
                    return;
                },
            }
        }
    }

    pub fn stop_recording(&self, camera_id: &str) {
        let mut guard = self.sessions.lock().unwrap();
        // Dropping the session tells its worker to finish the file
        if guard.remove(camera_id).is_some() {
            tracing::info!("[REC] Stopping recording for camera: {}", camera_id);
        }
    }

    pub fn stop_all(&self) {
        let ids: Vec<String> = self.sessions.lock().unwrap().keys().cloned().collect();
        for id in ids {
            self.stop_recording(&id);
        }
    }
}
