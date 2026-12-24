use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::ws::WsHub;

/// Longest side of the raw grayscale stream used for zero-JPEG realtime motion tracking.
const LUMA_MAX_SIDE: u32 = 320;

/// One upright raw 8-bit grayscale frame (`data.len() == width * height`).
pub struct RawGrayFrame {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
    pub received_at: Instant,
}

type LumaSlot = Option<Arc<RawGrayFrame>>;

/// Keeps one lightweight FFmpeg process per camera emitting raw 8-bit grayscale frames at
/// high FPS (e.g. 10 FPS) with ZERO JPEG encode/decode overhead.
/// Exposes only the latest frame via `watch` so a slow consumer never lags behind.
pub struct RawLumaReader {
    pub frames: watch::Receiver<LumaSlot>,
    task: JoinHandle<()>,
}

impl RawLumaReader {
    pub fn spawn(
        camera_name: String,
        urls: Vec<String>,
        fps: u32,
        rotation: i64,
        log: WsHub,
    ) -> Self {
        let (tx, frames) = watch::channel(None);
        let safe_fps = fps.clamp(2, 20);
        let task = tokio::spawn(async move {
            let mut source = 0usize;
            let mut backoff = 3u64;
            let mut main_ratio: Option<f64> = None;

            loop {
                let is_main = source + 1 == urls.len();
                if main_ratio.is_none() {
                    main_ratio = probe_ratio(&urls[urls.len() - 1]).await;
                }
                let ratio = main_ratio.unwrap_or(16.0 / 9.0);
                let (got_frames, reason) = read_luma_until_exit(
                    &urls[source],
                    safe_fps,
                    if is_main { None } else { main_ratio },
                    ratio,
                    rotation,
                    &tx,
                )
                .await;

                if tx.is_closed() {
                    return;
                }

                let mut next_source = "";
                if got_frames {
                    backoff = 3;
                } else {
                    backoff = (backoff * 2).min(60);
                    if urls.len() > 1 {
                        source = (source + 1) % urls.len();
                        next_source = if source == 0 {
                            " bằng luồng phụ"
                        } else {
                            " bằng luồng chính"
                        };
                    }
                }
                log.push_log(
                    "WARN",
                    "MOTION",
                    format!(
                        "Luồng Motion realtime của '{}' bị ngắt ({}). Thử lại sau {}s{}",
                        camera_name, reason, backoff, next_source
                    ),
                );
                tokio::time::sleep(Duration::from_secs(backoff)).await;
            }
        });
        Self { frames, task }
    }
}

impl Drop for RawLumaReader {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Captures a single full-resolution upright JPEG frame on-demand when a confirmed motion event
/// needs to save an annotated evidence snapshot to disk.
pub async fn capture_snapshot_jpeg(urls: &[String], rotation: i64) -> Option<Vec<u8>> {
    // Prefer main stream (last URL) for sharpest evidence snapshot, fallback to sub-stream
    for url in urls.iter().rev() {
        let mut cmd = Command::new("ffmpeg");
        cmd.args(["-hide_banner", "-loglevel", "error", "-noautorotate"])
            .args(["-rtsp_transport", "tcp", "-i", url, "-an", "-frames:v", "1"]);
        if let Some(rot_vf) = rotation_filter(rotation) {
            cmd.args(["-vf", rot_vf]);
        }
        cmd.args([
            "-c:v",
            "mjpeg",
            "-strict",
            "-1",
            "-pix_fmt",
            "yuvj420p",
            "-q:v",
            "4",
            "-f",
            "image2pipe",
            "-",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);

        if let Ok(Ok(out)) =
            tokio::time::timeout(Duration::from_secs(6), cmd.output()).await
        {
            if out.status.success() && out.stdout.len() > 1024 {
                return Some(out.stdout);
            }
        }
    }
    None
}

fn rotation_filter(rotation: i64) -> Option<&'static str> {
    match rotation {
        90 => Some("transpose=1"),
        180 => Some("hflip,vflip"),
        270 => Some("transpose=2"),
        _ => None,
    }
}

/// Computes even target `(width, height)` with longest side `LUMA_MAX_SIDE` after rotation.
fn target_luma_dims(raw_ratio: f64, rotation: i64) -> (u32, u32) {
    let upright_ratio = if rotation % 180 != 0 {
        1.0 / raw_ratio.max(0.1)
    } else {
        raw_ratio.max(0.1)
    };
    let (w, h) = if upright_ratio >= 1.0 {
        let w = LUMA_MAX_SIDE;
        let h = ((LUMA_MAX_SIDE as f64 / upright_ratio).round() as u32).clamp(32, LUMA_MAX_SIDE);
        (w, h)
    } else {
        let h = LUMA_MAX_SIDE;
        let w = ((LUMA_MAX_SIDE as f64 * upright_ratio).round() as u32).clamp(32, LUMA_MAX_SIDE);
        (w, h)
    };
    // Round to even numbers for FFmpeg scale filter safety
    ((w & !1).max(32), (h & !1).max(32))
}

async fn probe_ratio(url: &str) -> Option<f64> {
    let mut cmd = Command::new("ffprobe");
    cmd.args([
        "-v",
        "error",
        "-rtsp_transport",
        "tcp",
        "-select_streams",
        "v:0",
    ])
    .args(["-show_entries", "stream=width,height,sample_aspect_ratio"])
    .args(["-of", "csv=p=0", url])
    .stdin(Stdio::null())
    .kill_on_drop(true);
    let output = tokio::time::timeout(Duration::from_secs(12), cmd.output()).await;
    let text = String::from_utf8_lossy(&output.ok()?.ok()?.stdout).to_string();
    let mut fields = text.lines().next()?.trim().split(',');
    let width: f64 = fields.next()?.parse().ok()?;
    let height: f64 = fields.next()?.parse().ok()?;
    let sar = fields
        .next()
        .and_then(|s| s.split_once(':'))
        .and_then(|(n, d)| Some(n.parse::<f64>().ok()? / d.parse::<f64>().ok()?))
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(1.0);
    (width > 0.0 && height > 0.0).then(|| width * sar / height)
}

async fn read_luma_until_exit(
    url: &str,
    fps: u32,
    sub_main_ratio: Option<f64>,
    raw_ratio: f64,
    rotation: i64,
    tx: &watch::Sender<LumaSlot>,
) -> (bool, String) {
    let (tw, th) = target_luma_dims(raw_ratio, rotation);
    let frame_bytes = (tw as usize) * (th as usize);

    // Build FFmpeg filter chain: sample FPS -> undo sub-stream auto-rotate if needed ->
    // apply configured rotation -> fast bilinear scale to exact (tw, th) -> gray
    let mut vf_parts = vec![format!("fps={}", fps)];
    if let Some(r) = sub_main_ratio {
        if rotation == 90 {
            let pass = if r > 1.0 { "landscape" } else { "portrait" };
            vf_parts.push(format!("transpose=cclock:passthrough={}", pass));
        } else if rotation == 270 {
            let pass = if r > 1.0 { "landscape" } else { "portrait" };
            vf_parts.push(format!("transpose=clock:passthrough={}", pass));
        }
    }
    if let Some(rot_vf) = rotation_filter(rotation) {
        vf_parts.push(rot_vf.to_string());
    }
    vf_parts.push(format!("scale={}:{}:flags=fast_bilinear,format=gray", tw, th));
    let vf = vf_parts.join(",");

    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error", "-noautorotate"])
        // More decoder threads would each hold back a frame
        .args(["-threads", "2", "-rtsp_transport", "tcp", "-i", url, "-an", "-vf", &vf])
        .args(["-pix_fmt", "gray", "-f", "rawvideo", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return (false, format!("không chạy được FFmpeg: {}", e)),
    };
    let (Some(mut stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        return (false, "không đọc được FFmpeg".to_string());
    };

    let last_error = tokio::spawn(async move {
        let mut lines = BufReader::new(stderr).lines();
        let mut last = String::new();
        while let Ok(Some(line)) = lines.next_line().await {
            if !line.trim().is_empty() {
                last = line.trim().to_string();
            }
        }
        last
    });

    let stall_limit = Duration::from_secs(15);
    let mut got_frames = false;

    loop {
        let mut buf = vec![0u8; frame_bytes];
        match tokio::time::timeout(stall_limit, stdout.read_exact(&mut buf)).await {
            Err(_) => {
                let _ = child.kill().await;
                return (got_frames, "không nhận được khung hình raw gray".to_string());
            }
            Ok(Err(_)) => break,
            Ok(Ok(_)) => {
                got_frames = true;
                let frame = Arc::new(RawGrayFrame {
                    width: tw,
                    height: th,
                    data: buf,
                    received_at: Instant::now(),
                });
                if tx.send(Some(frame)).is_err() {
                    return (got_frames, String::new());
                }
            }
        }
    }

    let _ = child.kill().await;
    let reason = last_error.await.unwrap_or_default();
    if reason.is_empty() {
        (got_frames, "FFmpeg đã thoát".to_string())
    } else {
        (got_frames, reason.chars().take(200).collect())
    }
}
