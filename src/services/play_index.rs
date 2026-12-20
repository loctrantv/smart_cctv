//! Recordings are fragmented MP4 files, so that they survive a power cut, but such files have no
//! table of contents: a browser has to visit every fragment, one HTTP request each, before it shows
//! the first picture. This builds the missing table (a `sidx` box) and inserts it while streaming.
//! The file itself stays untouched.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

const MAX_HEADER_BOX: u64 = 16 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayIndex {
    /// The table goes between the file header and the first fragment, which starts here
    pub split: u64,
    /// End of the last complete fragment; nothing beyond it is streamed
    pub end: u64,
    pub sidx: Vec<u8>,
}

struct VideoTrack {
    id: u32,
    timescale: u32,
    default_duration: u32,
}

struct Fragment {
    start: u64,
    time: u64,
    duration: u64,
}

impl PlayIndex {
    /// `None` when the file is not fragmented or already has a table
    pub fn build(path: &Path) -> io::Result<Option<Self>> {
        let mut file = File::open(path)?;
        let len = file.metadata()?.len();
        let mut track = None;
        let mut split = None;
        let mut end = 0;
        let mut fragments: Vec<Fragment> = Vec::new();
        // Of the fragment whose media data has not been reached yet: (start, time, duration)
        let mut open: Option<(u64, Option<(u64, u64)>)> = None;

        let mut pos = 0;
        while let Some((kind, header, size)) = read_header(&mut file, pos, len)? {
            match &kind {
                b"moov" => {
                    let body = read_body(&mut file, size - header)?;
                    track = find_video_track(&body);
                }
                b"sidx" => return Ok(None),
                b"moof" => {
                    let Some(track) = &track else {
                        return Ok(None);
                    };
                    let body = read_body(&mut file, size - header)?;
                    open = Some((pos, video_timing(&body, track)));
                }
                b"mdat" => {
                    if let Some((start, timing)) = open.take() {
                        split.get_or_insert(start);
                        end = pos + size;
                        // Without video the fragment simply belongs to the previous one
                        if let Some((time, duration)) = timing {
                            let start = if fragments.is_empty() {
                                split.unwrap_or(start)
                            } else {
                                start
                            };
                            fragments.push(Fragment {
                                start,
                                time,
                                duration,
                            });
                        }
                    }
                }
                _ => {}
            }
            pos += size;
        }

        let (Some(track), Some(split)) = (track, split) else {
            return Ok(None);
        };
        Ok(write_sidx(&track, &fragments, end).map(|sidx| Self { split, end, sidx }))
    }

    pub fn total_len(&self) -> u64 {
        self.end + self.sidx.len() as u64
    }

    pub fn to_blob(&self) -> Vec<u8> {
        [
            &self.split.to_be_bytes()[..],
            &self.end.to_be_bytes()[..],
            &self.sidx[..],
        ]
        .concat()
    }

    pub fn from_blob(blob: &[u8]) -> Option<Self> {
        Some(Self {
            split: be64(blob, 0)?,
            end: be64(blob, 8)?,
            sidx: blob.get(16..)?.to_vec(),
        })
    }
}

/// Type, header length and total size of the box at `pos`, unless it is cut off by the end of file
fn read_header(file: &mut File, pos: u64, len: u64) -> io::Result<Option<([u8; 4], u64, u64)>> {
    if pos + 8 > len {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(pos))?;
    let mut head = [0u8; 8];
    file.read_exact(&mut head)?;
    let kind = [head[4], head[5], head[6], head[7]];
    let (header, size) = match be32(&head, 0).unwrap_or(0) {
        0 => (8, len - pos),
        1 if pos + 16 <= len => {
            let mut large = [0u8; 8];
            file.read_exact(&mut large)?;
            (16, u64::from_be_bytes(large))
        }
        size => (8, size as u64),
    };
    let complete = size >= header && pos.checked_add(size).is_some_and(|end| end <= len);
    Ok(complete.then_some((kind, header, size)))
}

fn read_body(file: &mut File, size: u64) -> io::Result<Vec<u8>> {
    if size > MAX_HEADER_BOX {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "MP4 box too large"));
    }
    let mut body = vec![0; size as usize];
    file.read_exact(&mut body)?;
    Ok(body)
}

fn be32(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

fn be64(data: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(data.get(at..at + 8)?.try_into().ok()?))
}

/// The boxes directly inside `data` that are of the given type
fn children<'a>(mut data: &'a [u8], kind: &'a [u8; 4]) -> impl Iterator<Item = &'a [u8]> + 'a {
    std::iter::from_fn(move || loop {
        let size = be32(data, 0)? as usize;
        let body = data.get(8..size)?;
        let found = &data[4..8] == kind;
        data = &data[size..];
        if found {
            return Some(body);
        }
    })
}

fn child<'a>(data: &'a [u8], kind: &'a [u8; 4]) -> Option<&'a [u8]> {
    children(data, kind).next()
}

fn find_video_track(moov: &[u8]) -> Option<VideoTrack> {
    let trak = children(moov, b"trak").find(|trak| {
        child(trak, b"mdia")
            .and_then(|mdia| child(mdia, b"hdlr"))
            .and_then(|hdlr| hdlr.get(8..12))
            == Some(b"vide")
    })?;
    let tkhd = child(trak, b"tkhd")?;
    let id = be32(tkhd, if tkhd.first()? == &1 { 20 } else { 12 })?;
    let mdhd = child(child(trak, b"mdia")?, b"mdhd")?;
    let timescale = be32(mdhd, if mdhd.first()? == &1 { 20 } else { 12 })?;
    let default_duration = child(moov, b"mvex")
        .and_then(|mvex| children(mvex, b"trex").find(|trex| be32(trex, 4) == Some(id)))
        .and_then(|trex| be32(trex, 12))
        .unwrap_or(0);
    (timescale > 0).then_some(VideoTrack {
        id,
        timescale,
        default_duration,
    })
}

/// Decode time & duration of the video in one fragment, in units of the track's timescale
fn video_timing(moof: &[u8], track: &VideoTrack) -> Option<(u64, u64)> {
    let traf = children(moof, b"traf")
        .find(|traf| child(traf, b"tfhd").and_then(|b| be32(b, 4)) == Some(track.id))?;

    let tfhd = child(traf, b"tfhd")?;
    let flags = be32(tfhd, 0)?;
    let mut at = 8;
    at += if flags & 0x1 != 0 { 8 } else { 0 }; // base data offset
    at += if flags & 0x2 != 0 { 4 } else { 0 }; // sample description index
    let default_duration = if flags & 0x8 != 0 {
        be32(tfhd, at)?
    } else {
        track.default_duration
    };

    let tfdt = child(traf, b"tfdt")?;
    let time = if tfdt.first()? == &1 {
        be64(tfdt, 4)?
    } else {
        be32(tfdt, 4)? as u64
    };

    let mut duration = 0u64;
    for trun in children(traf, b"trun") {
        let flags = be32(trun, 0)?;
        let count = be32(trun, 4)?;
        if flags & 0x100 == 0 {
            duration += count as u64 * default_duration as u64;
            continue;
        }
        let mut at = 8;
        at += if flags & 0x1 != 0 { 4 } else { 0 }; // data offset
        at += if flags & 0x4 != 0 { 4 } else { 0 }; // first sample flags
        let step = 4 * (flags & 0xF00).count_ones() as usize;
        for i in 0..count as usize {
            duration += be32(trun, at + i * step)? as u64;
        }
    }
    Some((time, duration))
}

fn write_sidx(track: &VideoTrack, fragments: &[Fragment], end: u64) -> Option<Vec<u8>> {
    let first = fragments.first()?;
    let count = u16::try_from(fragments.len()).ok()?;
    let mut out = Vec::with_capacity(40 + 12 * fragments.len());
    out.extend((40 + 12 * count as u32).to_be_bytes());
    out.extend(b"sidx");
    out.extend((1u32 << 24).to_be_bytes()); // version 1: 64-bit times
    out.extend(track.id.to_be_bytes());
    out.extend(track.timescale.to_be_bytes());
    out.extend(first.time.to_be_bytes());
    out.extend(0u64.to_be_bytes()); // the first fragment follows immediately
    out.extend(0u16.to_be_bytes());
    out.extend(count.to_be_bytes());
    for (i, f) in fragments.iter().enumerate() {
        let next = fragments.get(i + 1);
        let size = next.map_or(end, |n| n.start) - f.start;
        // Up to the next fragment, so that gaps in the stream do not shift everything after them
        let duration = next
            .and_then(|n| n.time.checked_sub(f.time))
            .filter(|d| *d > 0)
            .unwrap_or(f.duration);
        if size >= 1 << 31 {
            return None;
        }
        out.extend((size as u32).to_be_bytes());
        out.extend(u32::try_from(duration).ok()?.to_be_bytes());
        out.extend(0x9000_0000u32.to_be_bytes()); // starts with a keyframe
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mp4_box(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let size = (body.len() as u32 + 8).to_be_bytes();
        [&size[..], kind, body].concat()
    }

    fn words(values: &[u32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_be_bytes()).collect()
    }

    fn fragment(time: u32, samples: u32, data: usize) -> Vec<u8> {
        let traf = [
            mp4_box(b"tfhd", &words(&[0x8, 1, 500])),
            mp4_box(b"tfdt", &words(&[0, time])),
            mp4_box(b"trun", &words(&[0, samples])),
        ]
        .concat();
        let moof = mp4_box(b"moof", &mp4_box(b"traf", &traf));
        [moof, mp4_box(b"mdat", &vec![0; data])].concat()
    }

    #[test]
    fn indexes_complete_fragments_only() {
        let hdlr = [words(&[0, 0]), b"vide".to_vec()].concat();
        let mdia = [
            mp4_box(b"mdhd", &words(&[0, 0, 0, 1000])),
            mp4_box(b"hdlr", &hdlr),
        ]
        .concat();
        let trak = [
            mp4_box(b"tkhd", &words(&[0, 0, 0, 1])),
            mp4_box(b"mdia", &mdia),
        ]
        .concat();
        let header = [
            mp4_box(b"ftyp", b"isom"),
            mp4_box(b"moov", &mp4_box(b"trak", &trak)),
        ]
        .concat();
        // 2 s of samples but 3 s until the next fragment; the last one is cut off by a power cut
        let (a, b, c) = (fragment(0, 4, 100), fragment(3000, 2, 50), fragment(4000, 2, 70));
        let file = [&header[..], &a, &b, &c[..c.len() - 1]].concat();

        let path = std::env::temp_dir().join(format!("{}.mp4", uuid::Uuid::new_v4()));
        std::fs::write(&path, &file).unwrap();
        let index = PlayIndex::build(&path).unwrap().unwrap();
        std::fs::write(&path, &header).unwrap();
        let no_fragments = PlayIndex::build(&path).unwrap();
        std::fs::remove_file(&path).unwrap();

        assert!(no_fragments.is_none());
        assert_eq!(index.split, header.len() as u64);
        assert_eq!(index.end, (header.len() + a.len() + b.len()) as u64);
        assert_eq!(be32(&index.sidx, 0), Some(index.sidx.len() as u32));
        let entry = |i: usize| {
            let at = 40 + 12 * i;
            (be32(&index.sidx, at).unwrap(), be32(&index.sidx, at + 4).unwrap())
        };
        assert_eq!(entry(0), (a.len() as u32, 3000));
        assert_eq!(entry(1), (b.len() as u32, 1000));
        assert_eq!(PlayIndex::from_blob(&index.to_blob()), Some(index));
    }
}
