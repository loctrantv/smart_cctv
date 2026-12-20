use std::collections::HashMap;
use std::fs;
use std::io::{Cursor, SeekFrom};
use std::path::Path as FsPath;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::{
    body::Body,
    extract::{Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use rusqlite::{params, types::Value as SqlValue, OptionalExtension};
use serde_json::json;
use tokio::fs::File;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncSeekExt};
use tokio::process::Command;
use tokio_util::io::ReaderStream;

use crate::{
    db::RecordingRow,
    security::resolve_safe_path,
    services::{play_index::PlayIndex, recording::store_play_index},
    AppState,
};

pub async fn list_recordings_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<HashMap<String, String>>,
) -> impl IntoResponse {
    let limit = query
        .get("limit")
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(100)
        .clamp(1, 500);
    let offset = query
        .get("offset")
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(0)
        .max(0);

    let mut where_clauses = vec!["1=1".to_string()];
    let mut sql_params: Vec<SqlValue> = Vec::new();

    if let Some(cid) = query.get("camera_id").filter(|s| !s.is_empty()) {
        where_clauses.push("r.camera_id = ?".to_string());
        sql_params.push(SqlValue::Text(cid.clone()));
    }
    if let Some(d) = query.get("date").filter(|s| !s.is_empty()) {
        where_clauses.push("date(r.start_time) = ?".to_string());
        sql_params.push(SqlValue::Text(d.clone()));
    }
    if let Some(st) = query.get("start").filter(|s| !s.is_empty()) {
        where_clauses.push("r.start_time >= ?".to_string());
        sql_params.push(SqlValue::Text(st.clone()));
    }
    if let Some(en) = query.get("end").filter(|s| !s.is_empty()) {
        where_clauses.push("r.start_time <= ?".to_string());
        sql_params.push(SqlValue::Text(en.clone()));
    }
    if let Some(status) = query.get("status").filter(|s| !s.is_empty()) {
        where_clauses.push("r.status = ?".to_string());
        sql_params.push(SqlValue::Text(status.clone()));
    }

    let where_sql = where_clauses.join(" AND ");

    let (recordings, total) = state.db.with_conn(|conn| {
        let count_sql = format!("SELECT COUNT(*) FROM recordings r WHERE {}", where_sql);
        let total: i64 = conn
            .query_row(
                &count_sql,
                rusqlite::params_from_iter(sql_params.iter()),
                |r| r.get(0),
            )
            .unwrap_or(0);

        let mut list_params = sql_params.clone();
        list_params.push(SqlValue::Integer(limit));
        list_params.push(SqlValue::Integer(offset));

        let list_sql = format!(
            r#"
            SELECT r.id, r.camera_id, r.file_path, r.file_name, r.start_time, r.end_time,
                   r.duration_seconds, r.size_bytes, r.status, r.created_at,
                   c.name as camera_name, c.stream_id
            FROM recordings r
            JOIN cameras c ON r.camera_id = c.id
            WHERE {}
            ORDER BY r.start_time DESC
            LIMIT ? OFFSET ?
            "#,
            where_sql
        );

        let mut list = Vec::new();
        if let Ok(mut stmt) = conn.prepare(&list_sql) {
            if let Ok(rows) =
                stmt.query_map(rusqlite::params_from_iter(list_params.iter()), |r| {
                    Ok(RecordingRow {
                        id: r.get(0)?,
                        camera_id: r.get(1)?,
                        file_path: r.get(2)?,
                        file_name: r.get(3)?,
                        start_time: r.get(4)?,
                        end_time: r.get(5)?,
                        duration_seconds: r.get(6)?,
                        size_bytes: r.get(7)?,
                        status: r.get(8)?,
                        created_at: r.get(9)?,
                        camera_name: r.get(10)?,
                        stream_id: r.get(11)?,
                    })
                })
            {
                for item in rows.flatten() {
                    list.push(item);
                }
            }
        }
        (list, total)
    });

    Json(json!({
        "recordings": recordings,
        "total": total,
        "limit": limit,
        "offset": offset
    }))
}

/// Days are those of the timeline in the web UI, which shows Vietnam time (UTC+7)
pub async fn timeline_handler(
    State(state): State<Arc<AppState>>,
    Path(camera_id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let Some(date) = query.get("date").filter(|d| d.len() == 10) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Tham số date không hợp lệ (YYYY-MM-DD)" })),
        )
            .into_response();
    };

    let (recordings, events) = state.db.with_conn(|conn| {
        let mut recs = Vec::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT id, start_time, end_time, duration_seconds, status FROM recordings WHERE camera_id = ?1 AND date(start_time, '+7 hours') = ?2 ORDER BY start_time ASC",
        ) {
            if let Ok(rows) = stmt.query_map(params![camera_id, date], |r| {
                Ok(json!({
                    "id": r.get::<_, String>(0)?,
                    "start_time": r.get::<_, String>(1)?,
                    "end_time": r.get::<_, Option<String>>(2)?,
                    "duration_seconds": r.get::<_, i64>(3)?,
                    "status": r.get::<_, String>(4)?
                }))
            }) {
                for row in rows.flatten() {
                    recs.push(row);
                }
            }
        }

        let mut evts = Vec::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT id, type, label, confidence, timestamp, snapshot_path FROM events WHERE camera_id = ?1 AND date(timestamp, '+7 hours') = ?2 ORDER BY timestamp ASC",
        ) {
            if let Ok(rows) = stmt.query_map(params![camera_id, date], |r| {
                Ok(json!({
                    "id": r.get::<_, String>(0)?,
                    "type": r.get::<_, String>(1)?,
                    "label": r.get::<_, String>(2)?,
                    "confidence": r.get::<_, f64>(3)?,
                    "timestamp": r.get::<_, String>(4)?,
                    "snapshot_path": r.get::<_, Option<String>>(5)?
                }))
            }) {
                for row in rows.flatten() {
                    evts.push(row);
                }
            }
        }
        (recs, evts)
    });

    Json(json!({
        "recordings": recordings,
        "events": events,
        "date": date
    }))
    .into_response()
}

pub async fn recording_dates_handler(
    State(state): State<Arc<AppState>>,
    Path(camera_id): Path<String>,
) -> impl IntoResponse {
    let dates = state.db.with_conn(|conn| {
        let mut list = Vec::new();
        if let Ok(mut stmt) = conn.prepare(
            r#"
            SELECT DISTINCT date(start_time, '+7 hours') as date,
              COUNT(*) as recording_count,
              SUM(duration_seconds) as total_seconds
            FROM recordings
            WHERE camera_id = ?1
            GROUP BY date(start_time, '+7 hours')
            ORDER BY date DESC
            LIMIT 90
            "#,
        ) {
            if let Ok(rows) = stmt.query_map(params![camera_id], |r| {
                Ok(json!({
                    "date": r.get::<_, String>(0)?,
                    "recording_count": r.get::<_, i64>(1)?,
                    "total_seconds": r.get::<_, Option<i64>>(2)?.unwrap_or(0)
                }))
            }) {
                for item in rows.flatten() {
                    list.push(item);
                }
            }
        }
        list
    });

    Json(dates)
}

/// How long a viewing of an unfinished recording keeps seeing the same file contents
const LIVE_INDEX_TTL: Duration = Duration::from_secs(3600);

/// The index to stream a recording with, `None` if the file can be streamed as it is.
/// `viewing` tells apart the times the player was opened: all requests of one have to get the same
/// bytes, although an unfinished file keeps growing.
async fn play_index(
    state: &AppState,
    id: &str,
    viewing: &str,
    full_path: &FsPath,
    finished: bool,
    stored: Option<Vec<u8>>,
) -> Option<Arc<PlayIndex>> {
    if let Some(blob) = stored {
        return PlayIndex::from_blob(&blob).map(Arc::new);
    }
    let key = format!("{}/{}", id, viewing);
    if !finished {
        let mut live = state.live_indexes.lock().unwrap_or_else(|e| e.into_inner());
        live.retain(|_, (used, _)| used.elapsed() < LIVE_INDEX_TTL);
        if let Some((used, index)) = live.get_mut(&key) {
            *used = Instant::now();
            return index.clone();
        }
    }

    let path = full_path.to_path_buf();
    let built = tokio::task::spawn_blocking(move || PlayIndex::build(&path)).await;
    let index = match built {
        Ok(Ok(index)) => index,
        Ok(Err(e)) => {
            tracing::warn!("[REC] Cannot index {:?}: {}", full_path, e);
            return None;
        }
        Err(_) => return None,
    };
    if finished {
        store_play_index(&state.db, id, index.as_ref());
        return index.map(Arc::new);
    }
    let index = index.map(Arc::new);
    let mut live = state.live_indexes.lock().unwrap_or_else(|e| e.into_inner());
    // A simultaneous request may have been faster; both have to use the same index
    live.entry(key).or_insert((Instant::now(), index)).1.clone()
}

/// First and last byte of a `Range` header; `Err` if it lies outside the file
fn parse_range(header: Option<&str>, size: u64) -> Result<Option<(u64, u64)>, ()> {
    let Some((from, to)) = header
        .and_then(|h| h.strip_prefix("bytes="))
        .and_then(|r| r.split_once('-'))
    else {
        return Ok(None);
    };
    let last = size - 1;
    let (start, end) = match (from.trim().parse::<u64>(), to.trim().parse::<u64>()) {
        (Ok(start), Ok(end)) => (start, end.min(last)),
        (Ok(start), Err(_)) => (start, last),
        (Err(_), Ok(count)) if count > 0 => (size.saturating_sub(count), last),
        _ => return Ok(None),
    };
    if start > end {
        return Err(());
    }
    Ok(Some((start, end)))
}

/// Bytes `start..=end` of the file with the index inserted
async fn open_indexed(
    path: &FsPath,
    index: Option<&PlayIndex>,
    start: u64,
    end: u64,
) -> std::io::Result<impl AsyncRead> {
    let (split, table) = index.map_or((0, &[][..]), |i| (i.split, &i.sidx[..]));
    let table_end = split + table.len() as u64;
    // The requested part of one of the three sections, relative to the start of that section
    let part = |from: u64, to: u64| {
        let a = start.clamp(from, to);
        let b = (end + 1).clamp(from, to);
        (a - from, b.saturating_sub(a))
    };

    let (head_at, head_len) = part(0, split);
    let mut head = File::open(path).await?;
    head.seek(SeekFrom::Start(head_at)).await?;

    let (table_at, table_len) = part(split, table_end);
    let table = table[table_at as usize..(table_at + table_len) as usize].to_vec();

    let (tail_at, tail_len) = part(table_end, u64::MAX);
    let mut tail = File::open(path).await?;
    tail.seek(SeekFrom::Start(split + tail_at)).await?;

    Ok(head
        .take(head_len)
        .chain(Cursor::new(table))
        .chain(tail.take(tail_len)))
}

/// HTTP 206 Byte-Range Video Streaming with `Accept-Ranges: bytes` & `X-Accel-Buffering: no`
pub async fn stream_recording_handler(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let row: Option<(String, String, Option<Vec<u8>>)> = state.db.with_conn(|conn| {
        conn.query_row(
            "SELECT file_path, status, play_index FROM recordings WHERE id = ?1",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .unwrap_or(None)
    });

    let Some((rel_path, status, stored)) = row else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Không tìm thấy bản ghi" })),
        )
            .into_response();
    };

    let Some(full_path) = resolve_safe_path(&state.config.recordings_path, &rel_path) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Đường dẫn video không hợp lệ" })),
        )
            .into_response();
    };

    let Ok(meta) = tokio::fs::metadata(&full_path).await else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Không tìm thấy file video trên ổ đĩa" })),
        )
            .into_response();
    };

    if meta.len() == 0 {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "File video rỗng" })),
        )
            .into_response();
    }

    let viewing = query.get("v").map_or("", |v| v.as_str());
    let finished = status != "recording";
    let index = play_index(&state, &id, viewing, &full_path, finished, stored).await;
    let size = index.as_ref().map_or(meta.len(), |i| i.total_len());

    let range_header = headers.get(header::RANGE).and_then(|v| v.to_str().ok());
    let Ok(range) = parse_range(range_header, size) else {
        return (
            StatusCode::RANGE_NOT_SATISFIABLE,
            [
                (header::CONTENT_RANGE, format!("bytes */{}", size)),
                (header::ACCEPT_RANGES, "bytes".to_string()),
            ],
            Body::empty(),
        )
            .into_response();
    };

    let (start, end) = range.unwrap_or((0, size - 1));
    let Ok(reader) = open_indexed(&full_path, index.as_deref(), start, end).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let mut response = (
        [
            (header::ACCEPT_RANGES, "bytes".to_string()),
            (header::CONTENT_LENGTH, (end - start + 1).to_string()),
            (header::CONTENT_TYPE, "video/mp4".to_string()),
            (
                header::HeaderName::from_static("x-accel-buffering"),
                "no".to_string(),
            ),
        ],
        Body::from_stream(ReaderStream::with_capacity(reader, 64 * 1024)),
    )
        .into_response();
    if range.is_some() {
        *response.status_mut() = StatusCode::PARTIAL_CONTENT;
        if let Ok(value) = format!("bytes {}-{}/{}", start, end, size).parse() {
            response.headers_mut().insert(header::CONTENT_RANGE, value);
        }
    }
    response
}

pub async fn recording_thumbnail_handler(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Response {
    let row_opt: Option<(String, i64)> = state.db.with_conn(|conn| {
        conn.query_row(
            "SELECT r.file_path, c.rotation FROM recordings r JOIN cameras c ON r.camera_id = c.id WHERE r.id = ?1",
            params![id],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1).unwrap_or(0))),
        )
        .optional()
        .unwrap_or(None)
    });

    let Some((rel_path, rotation)) = row_opt else {
        return (StatusCode::NOT_FOUND, "Not found").into_response();
    };

    let Some(video_path) = resolve_safe_path(&state.config.recordings_path, &rel_path) else {
        return (StatusCode::NOT_FOUND, "Not found").into_response();
    };
    if !video_path.exists() {
        return (StatusCode::NOT_FOUND, "Not found").into_response();
    }

    // Serve from disk cache if already extracted
    let thumb_dir = state.config.snapshots_path.join("_rec_thumbs");
    let safe_id: String = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    let cache_path = thumb_dir.join(format!("{}.jpg", safe_id));

    if let Ok(bytes) = tokio::fs::read(&cache_path).await {
        if bytes.len() > 256 {
            return (
                StatusCode::OK,
                [
                    (header::CONTENT_TYPE, "image/jpeg"),
                    (header::CACHE_CONTROL, "public, max-age=604800"),
                ],
                bytes,
            )
                .into_response();
        }
    }

    // Extract a lightweight 320px JPEG thumbnail on-demand from the MP4 clip
    let mut vf_parts = Vec::new();
    match rotation {
        90 => vf_parts.push("transpose=1"),
        180 => vf_parts.push("hflip,vflip"),
        270 => vf_parts.push("transpose=2"),
        _ => {}
    }
    vf_parts.push("scale=320:-2:flags=fast_bilinear");
    let vf = vf_parts.join(",");

    let mut extracted: Option<Vec<u8>> = None;
    for seek in ["1", "0"] {
        let mut cmd = Command::new("ffmpeg");
        cmd.args(["-hide_banner", "-loglevel", "error", "-noautorotate"])
            .args(["-ss", seek, "-i"])
            .arg(&video_path)
            .args([
                "-an",
                "-frames:v",
                "1",
                "-vf",
                &vf,
                "-c:v",
                "mjpeg",
                "-strict",
                "-1",
                "-pix_fmt",
                "yuvj420p",
                "-q:v",
                "6",
                "-f",
                "image2pipe",
                "-",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);

        if let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(6), cmd.output()).await {
            if out.status.success() && out.stdout.len() > 256 {
                extracted = Some(out.stdout);
                break;
            }
        }
    }

    let Some(bytes) = extracted else {
        return (StatusCode::NOT_FOUND, "Thumbnail unavailable").into_response();
    };

    if fs::create_dir_all(&thumb_dir).is_ok() {
        let _ = tokio::fs::write(&cache_path, &bytes).await;
    }

    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "image/jpeg"),
            (header::CACHE_CONTROL, "public, max-age=604800"),
        ],
        bytes,
    )
        .into_response()
}

pub async fn delete_recording_handler(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Response {
    let rel_path_opt: Option<String> = state.db.with_conn(|conn| {
        conn.query_row(
            "SELECT file_path FROM recordings WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )
        .optional()
        .unwrap_or(None)
    });

    let Some(rel_path) = rel_path_opt else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Không tìm thấy bản ghi" })),
        )
            .into_response();
    };

    if let Some(full) = resolve_safe_path(&state.config.recordings_path, &rel_path) {
        let _ = fs::remove_file(full);
    }

    let safe_id: String = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    let _ = fs::remove_file(
        state
            .config
            .snapshots_path
            .join("_rec_thumbs")
            .join(format!("{}.jpg", safe_id)),
    );

    state.db.with_conn(|conn| {
        let _ = conn.execute("DELETE FROM recordings WHERE id = ?1", params![id]);
    });

    Json(json!({ "message": "Đã xóa bản ghi" })).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_byte_ranges() {
        assert_eq!(parse_range(None, 100), Ok(None));
        assert_eq!(parse_range(Some("bytes=0-"), 100), Ok(Some((0, 99))));
        assert_eq!(parse_range(Some("bytes=10-500"), 100), Ok(Some((10, 99))));
        assert_eq!(parse_range(Some("bytes=-30"), 100), Ok(Some((70, 99))));
        assert_eq!(parse_range(Some("bytes=100-"), 100), Err(()));
    }

    #[tokio::test]
    async fn inserts_the_index_at_any_range() {
        let path = std::env::temp_dir().join(format!("{}.bin", uuid::Uuid::new_v4()));
        fs::write(&path, b"HEADfragments+trailer").unwrap();
        let index = PlayIndex {
            split: 4,
            end: 13,
            sidx: b"[table]".to_vec(),
        };
        let whole = b"HEAD[table]fragments";
        assert_eq!(index.total_len(), whole.len() as u64);
        for start in 0..whole.len() {
            for end in start..whole.len() {
                let reader = open_indexed(&path, Some(&index), start as u64, end as u64).await;
                let mut out = Vec::new();
                Box::pin(reader.unwrap()).read_to_end(&mut out).await.unwrap();
                assert_eq!(out, &whole[start..=end], "{}-{}", start, end);
            }
        }
        fs::remove_file(&path).unwrap();
    }
}
