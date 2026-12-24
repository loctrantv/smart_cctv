import { useCallback, useEffect, useRef } from 'react';

// Pictures reach the AI through FFmpeg slightly later than the browser gets them
const DECODE_MS = 200;
// How long boxes stay without an update from the server
const HOLD_MS = 4500;
// Between results further apart, nobody knows how the object moved
const MAX_GLIDE_MS = 1600;
const MAX_VIDEO_DELAY_MS = 2000;

const centerDistance = (a, b) =>
  Math.hypot(a.x + a.w / 2 - b.x - b.w / 2, a.y + a.h / 2 - b.y - b.h / 2);

/** Gives the boxes of the same object in successive results the same `id` */
function linkBoxes(boxes, previous, nextId) {
  const free = [...previous];
  return boxes.map((box) => {
    if (box.track_id) return { ...box, id: `${box.type}-${box.track_id}` };
    let best = -1;
    let bestDistance = Infinity;
    free.forEach((old, i) => {
      if (old.type !== box.type || (old.lens || 0) !== (box.lens || 0)) return;
      const distance = centerDistance(old, box);
      if (distance < bestDistance && distance < Math.max(0.12, old.w, box.w)) {
        best = i;
        bestDistance = distance;
      }
    });
    const id = best >= 0 ? free.splice(best, 1)[0].id : nextId();
    return { ...box, id };
  });
}

/**
 * Shows AI boxes together with the picture they were computed from.
 *
 * Recognition takes a moment, so its boxes always belong to a picture from the past. The WebRTC
 * video is therefore held back just as long (only for cameras that send boxes, and only while
 * `enabled`), and `boxesNow()` returns the boxes for the picture that is on the screen, moving
 * smoothly from one result to the next.
 */
export function useBoxTimeline({ ws, cameraId, enabled, videoRef, pcRef, hlsRef }) {
  const entries = useRef([]);
  const lastId = useRef(0);
  const lag = useRef({ ms: 0, asked: 0 });
  const wanted = useRef({ delay: 0, applied: null, pc: null });

  // Hold the video back until the boxes for it have arrived
  const applyDelay = useCallback(
    (delay) => {
      const pc = pcRef.current;
      const w = wanted.current;
      if (!pc || (w.pc === pc && w.applied === delay)) return;
      const receivers = pc.getReceivers?.() || [];
      if (receivers.length === 0) return;
      receivers.forEach((receiver) => {
        try {
          if ('jitterBufferTarget' in receiver) receiver.jitterBufferTarget = delay || null;
          else if ('playoutDelayHint' in receiver) receiver.playoutDelayHint = delay ? delay / 1000 : null;
        } catch {
          // The browser does not support it: the boxes come a little late, as they would anyway
        }
      });
      w.pc = pc;
      w.applied = delay;
    },
    [pcRef]
  );

  useEffect(() => {
    entries.current = [];
    wanted.current.delay = 0;
    if (!ws) return undefined;
    let lastDetections = -Infinity;

    const add = (boxes, age) => {
      const now = performance.now();
      const at = now - age - DECODE_MS;
      const list = entries.current;
      const last = list[list.length - 1];
      const linked = linkBoxes(boxes, last ? last.boxes : [], () => ++lastId.current);
      // Two messages about the same picture: the second one is more complete
      if (last && at - last.at < 40) {
        last.boxes = linked;
        last.received = now;
        return;
      }
      list.push({ at, boxes: linked, received: now });
      while (list.length > 2 && list[1].at < now - 15000) list.shift();

      // To move smoothly towards the next result, that one has to be there in time as well
      if (last && boxes.length > 0 && at - last.at < MAX_GLIDE_MS) {
        const needed = Math.min(MAX_VIDEO_DELAY_MS, age + DECODE_MS + (at - last.at));
        // Changing the delay makes the video speed up or slow down briefly, so do it rarely
        if (needed > wanted.current.delay) wanted.current.delay = Math.ceil(needed / 250) * 250;
      }
    };

    const offDetections = ws.on('ai_detections', (payload) => {
      if (cameraId && payload.camera_id !== cameraId) return;
      if (!Array.isArray(payload.boxes)) return;
      lastDetections = performance.now();
      add(payload.boxes, Number(payload.age_ms) || 0);
    });

    // Only for detectors that send no live boxes: events are saved later and less often
    const offEvents = ws.on('detection_event', (payload) => {
      const evt = payload?.event;
      if (!evt || (cameraId && evt.camera_id !== cameraId)) return;
      if (performance.now() - lastDetections < 60000) return;
      if (!(evt.bbox_w > 0.01 && evt.bbox_h > 0.01)) return;
      const box = { type: evt.type, label: evt.label, confidence: evt.confidence };
      add([{ ...box, x: evt.bbox_x, y: evt.bbox_y, w: evt.bbox_w, h: evt.bbox_h }], 0);
    });

    return () => {
      offDetections();
      offEvents();
    };
  }, [ws, cameraId]);

  useEffect(() => {
    const update = () => applyDelay(enabled ? wanted.current.delay : 0);
    update();
    const timer = setInterval(update, 500);
    return () => clearInterval(timer);
  }, [enabled, applyDelay]);

  /** Milliseconds between a picture's arrival in the browser and its display */
  const videoLag = useCallback(() => {
    const hls = hlsRef.current;
    if (hls) return Number.isFinite(hls.latency) ? Math.min(12000, hls.latency * 1000) : 0;
    const video = videoRef.current;
    const now = performance.now();
    if (video?.requestVideoFrameCallback && now - lag.current.asked > 400) {
      lag.current.asked = now;
      video.requestVideoFrameCallback((_, frame) => {
        if (frame.receiveTime) {
          lag.current.ms = Math.max(0, frame.expectedDisplayTime - frame.receiveTime);
          lag.current.measured = true;
        }
      });
    }
    return lag.current.ms;
  }, [videoRef, hlsRef]);

  return useCallback(() => {
    const list = entries.current;
    if (list.length === 0) return [];
    const now = performance.now();
    const shown = now - videoLag();
    let i = list.length - 1;
    while (i >= 0 && list[i].at > shown) i--;
    if (i < 0) return [];
    const from = list[i];
    const to = list[i + 1];
    if (!to) return shown - from.at < HOLD_MS ? from.boxes : [];
    const span = to.at - from.at;
    if (span > MAX_GLIDE_MS) return shown - from.at < HOLD_MS ? from.boxes : [];
    const share = Math.min(1, Math.max(0, (shown - from.at) / span));
    return from.boxes.map((box) => {
      const next = to.boxes.find((b) => b.id === box.id);
      if (!next) return box;
      const mix = (k) => box[k] + (next[k] - box[k]) * share;
      return { ...box, x: mix('x'), y: mix('y'), w: mix('w'), h: mix('h') };
    });
  }, [videoLag]);
}
