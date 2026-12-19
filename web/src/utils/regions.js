/**
 * AI regions of a camera: zones (polygons) and tripwires, in 0..1 coordinates of the displayed frame.
 * The API stores each zone as a polygon (`points`) together with its bounding box; zones saved
 * before polygons existed have only the box.
 */
export const MAX_ZONES = 12;
export const MAX_ZONE_POINTS = 24;

const clamp01 = (v) => Math.max(0, Math.min(1, v));

export const rectPoints = (a, b) => [
  [Math.min(a[0], b[0]), Math.min(a[1], b[1])],
  [Math.max(a[0], b[0]), Math.min(a[1], b[1])],
  [Math.max(a[0], b[0]), Math.max(a[1], b[1])],
  [Math.min(a[0], b[0]), Math.max(a[1], b[1])],
];

export const boundsOf = (points) => {
  const xs = points.map((p) => p[0]);
  const ys = points.map((p) => p[1]);
  const x = Math.min(...xs);
  const y = Math.min(...ys);
  return { x, y, w: Math.max(...xs) - x, h: Math.max(...ys) - y };
};

export const isUsableZone = (points) => {
  const { w, h } = boundsOf(points);
  return points.length >= 3 && w >= 0.015 && h >= 0.015;
};

/** Move points together, stopping as a whole at the frame border. */
export const movePoints = (points, dx, dy) => {
  const { x, y, w, h } = boundsOf(points);
  const sx = Math.max(-x, Math.min(1 - x - w, dx));
  const sy = Math.max(-y, Math.min(1 - y - h, dy));
  return points.map(([px, py]) => [clamp01(px + sx), clamp01(py + sy)]);
};

const parseList = (raw) => {
  try {
    const list = JSON.parse(raw);
    return Array.isArray(list) ? list : [];
  } catch {
    return [];
  }
};

const parseZones = (raw) => {
  if (!raw) return [];
  if (raw.startsWith('[')) return parseList(raw);
  const [x, y, w, h] = raw.split(',').map(Number);
  return Number.isFinite(h) ? [{ x, y, w, h }] : [];
};

export const parseRegions = (camera) => ({
  zones: parseZones(camera?.detection_zone).map((z) => ({
    loitering_seconds: z.loitering_seconds || 0,
    points: z.points?.length
      ? z.points
      : rectPoints([z.x, z.y], [clamp01(z.x + z.w), clamp01(z.y + z.h)]),
  })),
  lines: camera?.tripwire_config ? parseList(camera.tripwire_config) : [],
});

/** The camera fields to send to the API. */
export const serializeRegions = ({ zones, lines }) => ({
  detection_zone: JSON.stringify(zones.map((z) => ({ ...boundsOf(z.points), ...z }))),
  tripwire_config: JSON.stringify(lines),
});

/**
 * Re-express saved zones & tripwires when the rotation changes, so they keep covering the
 * same part of the scene. Returns only the fields that need to be sent to the API.
 */
export function remapAiRegions(camera, nextRotation) {
  const delta = (nextRotation - (camera.rotation || 0) + 360) % 360;
  const { zones, lines } = parseRegions(camera);
  if (delta === 0 || (zones.length === 0 && lines.length === 0)) return {};

  const rotate = ([x, y]) => {
    if (delta === 90) return [clamp01(1 - y), clamp01(x)];
    if (delta === 180) return [clamp01(1 - x), clamp01(1 - y)];
    return [clamp01(y), clamp01(1 - x)];
  };
  return serializeRegions({
    zones: zones.map((z) => ({ ...z, points: z.points.map(rotate) })),
    lines: lines.map((l) => {
      const [x1, y1] = rotate([l.x1, l.y1]);
      const [x2, y2] = rotate([l.x2, l.y2]);
      return { ...l, x1, y1, x2, y2 };
    }),
  });
}
