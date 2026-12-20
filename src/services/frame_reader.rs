use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::ws::WsHub;

type Frame = Option<Arc<Vec<u8>>>;

/// From this interval on, decoding keyframes only is enough and costs a fraction of the CPU
const KEYFRAME_ONLY_FROM_MS: u64 = 2000;
const MAX_FRAME_BYTES: usize = 32 * 1024 * 1024;

/// Keeps one FFmpeg process per camera open and exposes only its most recent JPEG frame, so a slow
/// consumer skips frames instead of lagging behind. Dropping the reader kills FFmpeg.
pub struct FrameReader {
    pub frames: watch::Receiver<Frame>,
    task: JoinHandle<()>,
}

impl FrameReader {
    /// `urls` are tried in turn: the next one is used whenever the current one yields no frame.
    pub fn spawn(camera_name: String, urls: Vec<String>, interval_ms: u64, log: WsHub) -> Self {
        let (tx, frames) = watch::channel(None);
        let task = tokio::spawn(async move {
            let mut source = 0usize;
            let mut backoff = 3u64;
            loop {
                let (got_frames, reason) = read_until_exit(&urls[source], interval_ms, &tx).await;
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
                    "STREAM",
                    format!(
                        "Luồng AI của '{}' bị ngắt ({}). Thử lại sau {}s{}",
                        camera_name, reason, backoff, next_source
                    ),
                );
                tokio::time::sleep(Duration::from_secs(backoff)).await;
            }
        });
        Self { frames, task }
    }
}

impl Drop for FrameReader {
    fn drop(&mut self) {
        self.task.abort(); // drops the child process, which is spawned with kill_on_drop
    }
}

/// Returns whether at least one frame was received, and why the stream ended.
async fn read_until_exit(
    url: &str,
    interval_ms: u64,
    tx: &watch::Sender<Frame>,
) -> (bool, String) {
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error"]);
    if interval_ms >= KEYFRAME_ONLY_FROM_MS {
        cmd.args(["-skip_frame", "nokey"]);
    }
    // Some cameras flag their stream as rotated. Browsers ignore that flag, so the AI must too:
    // FFmpeg would otherwise turn the picture before the camera's configured rotation is applied.
    cmd.arg("-noautorotate");
    cmd.args(["-rtsp_transport", "tcp", "-i", url, "-an", "-vf"])
        .arg(format!("fps=1000/{}", interval_ms))
        .args([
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
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return (false, format!("không chạy được FFmpeg: {}", e)),
    };
    let (Some(mut stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        return (false, "không đọc được FFmpeg".to_string());
    };
    // Always drain stderr: a full pipe would block FFmpeg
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

    let stall_limit = Duration::from_millis(20_000 + interval_ms * 2);
    let mut last_frame_at = tokio::time::Instant::now();
    let mut splitter = JpegSplitter::default();
    let mut chunk = vec![0u8; 64 * 1024];
    let mut got_frames = false;

    loop {
        match tokio::time::timeout_at(last_frame_at + stall_limit, stdout.read(&mut chunk)).await {
            Err(_) => {
                let _ = child.kill().await;
                return (got_frames, "không nhận được khung hình mới".to_string());
            }
            Ok(Ok(0)) | Ok(Err(_)) => break,
            Ok(Ok(n)) => {
                splitter.push(&chunk[..n]);
                while let Some(jpeg) = splitter.next_frame() {
                    got_frames = true;
                    last_frame_at = tokio::time::Instant::now();
                    if tx.send(Some(Arc::new(jpeg))).is_err() {
                        return (got_frames, String::new());
                    }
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

/// Splits a concatenated MJPEG byte stream into individual JPEG images.
#[derive(Default)]
struct JpegSplitter {
    buf: Vec<u8>,
    scanned: usize,
}

impl JpegSplitter {
    fn push(&mut self, data: &[u8]) {
        if self.buf.len() > MAX_FRAME_BYTES {
            self.buf.clear();
            self.scanned = 0;
        }
        self.buf.extend_from_slice(data);
    }

    fn next_frame(&mut self) -> Option<Vec<u8>> {
        // FF D9 (end of image) cannot occur inside entropy-coded data, where FF is stuffed as FF 00
        let Some(pos) = self.buf[self.scanned..]
            .windows(2)
            .position(|w| w == [0xFF, 0xD9])
        else {
            self.scanned = self.buf.len().saturating_sub(1);
            return None;
        };
        let rest = self.buf.split_off(self.scanned + pos + 2);
        self.scanned = 0;
        Some(std::mem::replace(&mut self.buf, rest))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_frames_across_arbitrary_chunks() {
        let a = vec![0xFF, 0xD8, 1, 0xFF, 0x00, 2, 0xFF, 0xD9];
        let b = vec![0xFF, 0xD8, 3, 4, 0xFF, 0xD9];
        let stream = [a.clone(), b.clone()].concat();
        for size in 1..=stream.len() {
            let mut splitter = JpegSplitter::default();
            let mut out = Vec::new();
            for chunk in stream.chunks(size) {
                splitter.push(chunk);
                while let Some(frame) = splitter.next_frame() {
                    out.push(frame);
                }
            }
            assert_eq!(out, vec![a.clone(), b.clone()], "chunk size {}", size);
        }
    }
}
