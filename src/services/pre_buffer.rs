use std::collections::VecDeque;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{ChildStdin, Command};
use tokio::sync::broadcast;
use tokio::task::JoinHandle;

/// MPEG-TS packet size and the stream ids FFmpeg is told to use
const PACKET: usize = 188;
const PID_PAT: u16 = 0;
const PID_VIDEO: u16 = 0x100;
const PID_PMT: u16 = 0x1000;
/// Per camera, in case of an extreme bitrate or a camera that sends hardly any keyframes
const MAX_BYTES: usize = 64 * 1024 * 1024;
const STALL_LIMIT: Duration = Duration::from_secs(20);

type Chunk = Arc<Vec<u8>>;

/// Keeps the last seconds of a camera's main stream in RAM, so that an event clip can start before
/// the event. The video is copied, not decoded: this costs memory (bitrate x seconds) but hardly
/// any CPU. Dropping it ends its FFmpeg process.
pub struct PreBuffer {
    ring: Arc<Mutex<Ring>>,
    task: JoinHandle<()>,
}

impl PreBuffer {
    pub fn spawn(camera_name: String, rtsp_url: String, seconds: u64) -> Self {
        let ring = Arc::new(Mutex::new(Ring::new(Duration::from_secs(seconds))));
        let shared = ring.clone();
        let task = tokio::spawn(async move {
            let mut backoff = 3u64;
            loop {
                let got_data = read_until_exit(&rtsp_url, &shared).await;
                // The next connection has other timestamps: end the clips fed by this one
                lock(&shared).reset();
                backoff = if got_data { 3 } else { (backoff * 2).min(60) };
                tracing::warn!(
                    "[REC] Pre-record buffer of '{}' interrupted, retrying in {}s",
                    camera_name,
                    backoff
                );
                tokio::time::sleep(Duration::from_secs(backoff)).await;
            }
        });
        Self { ring, task }
    }

    /// The buffered video plus everything that follows, or `None` when nothing is buffered yet.
    /// `not_before`: end of the previous clip, which need not be recorded twice.
    pub fn open(self: &Arc<Self>, not_before: Option<Instant>) -> Option<Preroll> {
        let (head, starts_at, live) = lock(&self.ring).open(not_before)?;
        Some(Preroll {
            length: starts_at.elapsed(),
            head,
            live,
            _source: self.clone(),
        })
    }
}

impl Drop for PreBuffer {
    fn drop(&mut self) {
        self.task.abort(); // drops the child process, which is spawned with kill_on_drop
    }
}

/// MPEG-TS stream that starts in the past and continues live
pub struct Preroll {
    /// How far back it starts
    pub length: Duration,
    head: Vec<Chunk>,
    live: broadcast::Receiver<Chunk>,
    /// Keeps the buffer running while the clip needs it
    _source: Arc<PreBuffer>,
}

impl Preroll {
    /// Returns, closing `stdin`, when the camera connection or the reading process ends.
    pub async fn feed(mut self, mut stdin: ChildStdin) {
        for chunk in std::mem::take(&mut self.head) {
            if stdin.write_all(&chunk).await.is_err() {
                return;
            }
        }
        while let Ok(chunk) = self.live.recv().await {
            if stdin.write_all(&chunk).await.is_err() {
                return;
            }
        }
    }
}

fn lock(ring: &Mutex<Ring>) -> std::sync::MutexGuard<'_, Ring> {
    ring.lock().unwrap_or_else(|e| e.into_inner())
}

/// Returns whether any data was received
async fn read_until_exit(url: &str, ring: &Mutex<Ring>) -> bool {
    let child = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error"])
        .args(["-fflags", "+genpts+discardcorrupt"])
        .args(["-rtsp_transport", "tcp", "-i", url])
        .args(["-map", "0:v:0", "-map", "0:a:0?"])
        .args(["-c:v", "copy", "-c:a", "aac", "-ar", "16000"])
        .args(["-mpegts_start_pid", &PID_VIDEO.to_string()])
        .args(["-mpegts_pmt_start_pid", &PID_PMT.to_string()])
        .args(["-muxdelay", "0", "-muxpreload", "0"])
        .args(["-flush_packets", "1", "-f", "mpegts", "pipe:1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn();
    let Ok(mut child) = child else {
        return false;
    };
    let Some(mut stdout) = child.stdout.take() else {
        return false;
    };

    let mut got_data = false;
    let mut pending = Vec::new();
    let mut chunk = vec![0u8; 64 * 1024];
    while let Ok(Ok(n)) = tokio::time::timeout(STALL_LIMIT, stdout.read(&mut chunk)).await {
        if n == 0 {
            break;
        }
        got_data = true;
        pending.extend_from_slice(&chunk[..n]);
        let complete = pending.len() - pending.len() % PACKET;
        lock(ring).push(&pending[..complete], Instant::now());
        pending.drain(..complete);
    }
    let _ = child.kill().await;
    got_data
}

/// Video from one keyframe up to the next
struct Gop {
    at: Instant,
    chunks: Vec<Chunk>,
}

struct Ring {
    keep: Duration,
    gops: VecDeque<Gop>,
    bytes: usize,
    /// Latest stream tables; a decoder needs them in front of the first keyframe
    pat: Vec<u8>,
    pmt: Vec<u8>,
    live: broadcast::Sender<Chunk>,
}

impl Ring {
    fn new(keep: Duration) -> Self {
        Self {
            keep,
            gops: VecDeque::new(),
            bytes: 0,
            pat: Vec::new(),
            pmt: Vec::new(),
            live: broadcast::channel(2048).0,
        }
    }

    /// Forgets everything; whoever reads the live data gets to its end
    fn reset(&mut self) {
        *self = Self::new(self.keep);
    }

    /// `packets`: whole MPEG-TS packets
    fn push(&mut self, packets: &[u8], now: Instant) {
        let mut start = 0;
        for (i, packet) in packets.chunks_exact(PACKET).enumerate() {
            match pid(packet) {
                PID_PAT => self.pat = packet.to_vec(),
                PID_PMT => self.pmt = packet.to_vec(),
                PID_VIDEO if starts_keyframe(packet) => {
                    self.append(&packets[start..i * PACKET]);
                    start = i * PACKET;
                    self.gops.push_back(Gop {
                        at: now,
                        chunks: Vec::new(),
                    });
                }
                _ => {}
            }
        }
        self.append(&packets[start..]);

        // The oldest part may go once the next one reaches back far enough on its own
        while self.bytes > MAX_BYTES
            || (self.gops.len() > 1 && now.duration_since(self.gops[1].at) >= self.keep)
        {
            let Some(old) = self.gops.pop_front() else {
                break;
            };
            self.bytes -= old.chunks.iter().map(|c| c.len()).sum::<usize>();
        }
    }

    fn append(&mut self, data: &[u8]) {
        if data.is_empty() {
            return;
        }
        let chunk = Arc::new(data.to_vec());
        let _ = self.live.send(chunk.clone());
        if let Some(gop) = self.gops.back_mut() {
            self.bytes += chunk.len();
            gop.chunks.push(chunk);
        }
    }

    fn open(
        &self,
        not_before: Option<Instant>,
    ) -> Option<(Vec<Chunk>, Instant, broadcast::Receiver<Chunk>)> {
        if self.pat.is_empty() || self.pmt.is_empty() || self.gops.is_empty() {
            return None;
        }
        let first = self
            .gops
            .iter()
            .position(|g| not_before.map_or(true, |t| g.at >= t))
            .unwrap_or(self.gops.len() - 1);
        let mut head = vec![Arc::new([&self.pat[..], &self.pmt[..]].concat())];
        for gop in self.gops.iter().skip(first) {
            head.extend(gop.chunks.iter().cloned());
        }
        Some((head, self.gops[first].at, self.live.subscribe()))
    }
}

fn pid(packet: &[u8]) -> u16 {
    ((packet[1] as u16 & 0x1F) << 8) | packet[2] as u16
}

/// First packet of a frame, flagged as a random access point
fn starts_keyframe(packet: &[u8]) -> bool {
    let is_first = packet[1] & 0x40 != 0;
    let has_flags = packet[3] & 0x20 != 0 && packet[4] > 0;
    is_first && has_flags && packet[5] & 0x40 != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(pid: u16, keyframe: bool, tag: u8) -> Vec<u8> {
        let mut p = vec![0u8; PACKET];
        p[0] = 0x47;
        p[1] = (pid >> 8) as u8 | if keyframe { 0x40 } else { 0 };
        p[2] = pid as u8;
        if keyframe {
            (p[3], p[4], p[5]) = (0x30, 1, 0x40);
        }
        p[PACKET - 1] = tag;
        p
    }

    /// Tags of the packets in a stream
    fn tags(chunks: &[Chunk]) -> Vec<u8> {
        let all = chunks.iter().flat_map(|c| c.iter().copied()).collect::<Vec<_>>();
        all.chunks(PACKET).map(|p| p[PACKET - 1]).collect()
    }

    #[test]
    fn starts_at_a_keyframe_and_keeps_only_the_wanted_seconds() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let mut ring = Ring::new(Duration::from_secs(5));
        let tables = [packet(PID_PAT, false, 1), packet(PID_PMT, false, 2)].concat();

        ring.push(&[tables, packet(PID_VIDEO, false, 3)].concat(), at(0));
        assert!(ring.open(None).is_none(), "no keyframe yet");

        // A keyframe every 2s, each followed by another frame
        for i in 0..6u8 {
            let frames = [
                packet(PID_VIDEO, true, 10 + i * 2),
                packet(PID_VIDEO, false, 11 + i * 2),
            ];
            ring.push(&frames.concat(), at(i as u64 * 2));
        }
        // At 10s: the keyframes of 4s (6s ago, covers the 5s), 6s, 8s and 10s are left
        let (head, starts_at, mut live) = ring.open(None).unwrap();
        assert_eq!(starts_at, at(4));
        assert_eq!(tags(&head), [1, 2, 14, 15, 16, 17, 18, 19, 20, 21]);

        // Nothing is repeated from the previous clip
        let (head, ..) = ring.open(Some(at(7))).unwrap();
        assert_eq!(tags(&head), [1, 2, 18, 19, 20, 21]);

        // New data follows without a gap; a lost connection ends the clip
        ring.push(&packet(PID_VIDEO, false, 99), at(11));
        assert_eq!(tags(&[live.try_recv().unwrap()]), [99]);
        ring.reset();
        assert!(matches!(
            live.try_recv(),
            Err(broadcast::error::TryRecvError::Closed)
        ));
    }
}
