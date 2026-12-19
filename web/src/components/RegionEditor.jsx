import React, { useCallback, useEffect, useRef, useState } from 'react';
import { GitCommit, MousePointer2, Pentagon, Square, Trash2, Undo2 } from 'lucide-react';
import { TechNumberInput, TechSelect } from './TechUI';
import {
  MAX_ZONES,
  MAX_ZONE_POINTS,
  boundsOf,
  isUsableZone,
  movePoints,
  rectPoints,
} from '../utils/regions';

const TOOLS = [
  { id: 'edit', icon: MousePointer2, label: 'Chọn / Sửa' },
  { id: 'rect', icon: Square, label: 'Chữ nhật' },
  { id: 'polygon', icon: Pentagon, label: 'Đa giác' },
  { id: 'line', icon: GitCommit, label: 'Hàng rào' },
];

const TOOL_HINTS = {
  edit: 'Bấm vào vùng để chọn. Kéo thân để dời, kéo chấm tròn để chỉnh góc, kéo chấm nhỏ giữa cạnh để thêm góc, bấm đúp vào góc để xóa góc đó.',
  rect: 'Kéo trên hình để vẽ vùng chữ nhật. Vẽ xong có thể kéo các góc để nắn theo mặt đường.',
  polygon: 'Bấm từng điểm quanh khu vực cần theo dõi. Bấm lại điểm đầu (hoặc Enter) để khép vùng, Esc để hủy.',
  line: 'Kéo để kẻ hàng rào ảo từ A (xanh) đến B (đỏ). Báo động khi Người, Xe hoặc Động vật vượt qua; cần bật nhận diện đối tượng tương ứng.',
};

/** Two presses this close (px / ms) are the same spot / a double press */
const SNAP_PX = 12;
const DOUBLE_PRESS_MS = 350;

const linePoints = (l) => [
  [l.x1, l.y1],
  [l.x2, l.y2],
];
const withLinePoints = (l, [[x1, y1], [x2, y2]]) => ({ ...l, x1, y1, x2, y2 });

const getPoints = (doc, { type, index }) =>
  type === 'zone' ? doc.zones[index].points : linePoints(doc.lines[index]);

const setPoints = (doc, { type, index }, points) =>
  type === 'zone'
    ? { ...doc, zones: doc.zones.map((z, i) => (i === index ? { ...z, points } : z)) }
    : { ...doc, lines: doc.lines.map((l, i) => (i === index ? withLinePoints(l, points) : l)) };

/** State shared by the drawing overlay and the side panel. */
export function useRegionEditor() {
  const [doc, setDoc] = useState({ zones: [], lines: [] });
  const [tool, setToolState] = useState('rect');
  const [selected, setSelected] = useState(null); // { type: 'zone' | 'line', index }
  const [draft, setDraft] = useState(null); // shape being drawn: { type, points, cursor }
  const history = useRef([]);
  const [canUndo, setCanUndo] = useState(false);

  const remember = useCallback((previous) => {
    history.current = [...history.current.slice(-49), previous];
    setCanUndo(true);
  }, []);

  const load = useCallback((next) => {
    history.current = [];
    setCanUndo(false);
    setDoc(next);
    setSelected(null);
    setDraft(null);
  }, []);

  const commit = (next) => {
    remember(doc);
    setDoc(next);
  };

  const undo = () => {
    const previous = history.current.pop();
    setCanUndo(history.current.length > 0);
    if (!previous) return;
    setDoc(previous);
    setSelected(null);
  };

  const setTool = (next) => {
    setToolState(next);
    setDraft(null);
  };

  const addZone = (points) => {
    if (doc.zones.length >= MAX_ZONES || !isUsableZone(points)) return;
    commit({ ...doc, zones: [...doc.zones, { points, loitering_seconds: 0 }] });
    setSelected({ type: 'zone', index: doc.zones.length });
  };

  const addLine = (points) => {
    const numbers = doc.lines.map((l) => Number(/#(\d+)$/.exec(l.name)?.[1]) || 0);
    const line = {
      id: `tw_${Date.now()}`,
      name: `Rào ảo #${Math.max(0, ...numbers) + 1}`,
      direction: 'both',
    };
    commit({ ...doc, lines: [...doc.lines, withLinePoints(line, points)] });
    setSelected({ type: 'line', index: doc.lines.length });
  };

  const remove = ({ type, index }) => {
    const key = type === 'zone' ? 'zones' : 'lines';
    commit({ ...doc, [key]: doc[key].filter((_, i) => i !== index) });
    setSelected(null);
  };

  return {
    doc,
    setDoc,
    commit,
    remember,
    load,
    undo,
    canUndo,
    tool,
    setTool,
    selected,
    setSelected,
    draft,
    setDraft,
    addZone,
    addLine,
    remove,
  };
}

/** Drawing surface laid exactly over the video frame. */
export function RegionOverlay({ editor, zoneSuffix }) {
  const { doc, setDoc, tool, selected, setSelected, draft, setDraft } = editor;
  const surfaceRef = useRef(null);
  const drag = useRef(null);
  const lastPress = useRef({ handle: null, at: 0 });

  const positionOf = (e) => {
    const r = surfaceRef.current.getBoundingClientRect();
    return [
      Math.max(0, Math.min(1, (e.clientX - r.left) / r.width)),
      Math.max(0, Math.min(1, (e.clientY - r.top) / r.height)),
    ];
  };

  const isNear = (a, b) => {
    const r = surfaceRef.current.getBoundingClientRect();
    return Math.hypot((a[0] - b[0]) * r.width, (a[1] - b[1]) * r.height) < SNAP_PX;
  };

  const finishPolygon = () => {
    if (draft?.type !== 'polygon') return;
    if (draft.points.length >= 3) editor.addZone(draft.points);
    setDraft(null);
  };

  const pressPolygon = (pos) => {
    const points = draft?.points || [];
    const closes =
      points.length >= 3 && (isNear(pos, points[0]) || isNear(pos, points[points.length - 1]));
    if (closes) {
      finishPolygon();
    } else if (points.length === 0 || !isNear(pos, points[points.length - 1])) {
      if (points.length < MAX_ZONE_POINTS) {
        setDraft({ type: 'polygon', points: [...points, pos], cursor: pos });
      }
    }
  };

  const pressHandle = (id, pos) => {
    const [kind, rawIndex] = id.split(':');
    const pointIndex = Number(rawIndex);
    const points = getPoints(doc, selected);
    const isDouble =
      lastPress.current.handle === id && Date.now() - lastPress.current.at < DOUBLE_PRESS_MS;
    lastPress.current = { handle: id, at: Date.now() };

    if (kind === 'corner' && isDouble && selected.type === 'zone' && points.length > 3) {
      const rest = points.filter((_, i) => i !== pointIndex);
      if (isUsableZone(rest)) editor.commit(setPoints(doc, selected, rest));
      return;
    }
    const base =
      kind === 'middle'
        ? [...points.slice(0, pointIndex + 1), pos, ...points.slice(pointIndex + 1)]
        : points;
    drag.current = {
      target: selected,
      original: doc,
      points: base,
      pointIndex: kind === 'middle' ? pointIndex + 1 : pointIndex,
      start: pos,
      moved: false,
    };
  };

  const handlePointerDown = (e) => {
    if (e.button > 0 || !e.isPrimary) return;
    e.preventDefault();
    document.activeElement?.blur?.();
    surfaceRef.current.setPointerCapture(e.pointerId);
    const pos = positionOf(e);

    if (tool === 'polygon' && draft) {
      pressPolygon(pos);
      return;
    }
    const handle = e.target.closest('[data-handle]');
    if (handle && selected) {
      pressHandle(handle.dataset.handle, pos);
      return;
    }
    if (tool === 'polygon') {
      setSelected(null);
      pressPolygon(pos);
    } else if (tool === 'edit') {
      const shape = e.target.closest('[data-shape]');
      if (!shape) {
        setSelected(null);
        return;
      }
      const [type, index] = shape.dataset.shape.split(':');
      const target = { type, index: Number(index) };
      setSelected(target);
      drag.current = {
        target,
        original: doc,
        points: getPoints(doc, target),
        pointIndex: null,
        start: pos,
        moved: false,
      };
    } else {
      setSelected(null);
      setDraft({ type: tool, points: [pos], cursor: pos });
    }
  };

  const handlePointerMove = (e) => {
    const d = drag.current;
    if (!d && !draft) return;
    const pos = positionOf(e);
    if (!d) {
      setDraft({ ...draft, cursor: pos });
      return;
    }
    if (!d.moved && Math.hypot(pos[0] - d.start[0], pos[1] - d.start[1]) < 0.003) return;
    d.moved = true;
    const points =
      d.pointIndex === null
        ? movePoints(d.points, pos[0] - d.start[0], pos[1] - d.start[1])
        : d.points.map((p, i) => (i === d.pointIndex ? pos : p));
    d.valid = d.target.type === 'line' || isUsableZone(points);
    setDoc(setPoints(d.original, d.target, points));
  };

  const handlePointerUp = () => {
    const d = drag.current;
    drag.current = null;
    if (d) {
      if (!d.moved) return;
      if (d.valid) editor.remember(d.original);
      else setDoc(d.original);
      return;
    }
    if (!draft || draft.type === 'polygon') return;
    const [start] = draft.points;
    if (draft.type === 'rect') {
      editor.addZone(rectPoints(start, draft.cursor));
    } else if (!isNear(start, draft.cursor)) {
      editor.addLine([start, draft.cursor]);
    }
    setDraft(null);
  };

  const handlePointerCancel = () => {
    if (drag.current) setDoc(drag.current.original);
    drag.current = null;
    if (draft?.type !== 'polygon') setDraft(null);
  };

  const handleKey = (e) => {
    if (e.target.closest?.('input, textarea, [contenteditable]') || drag.current) return;
    if (e.key === 'Escape') {
      if (draft) setDraft(null);
      else setSelected(null);
    } else if (e.key === 'Enter' && draft) {
      finishPolygon();
    } else if (e.key === 'Delete' || e.key === 'Backspace') {
      if (draft?.type === 'polygon') {
        const points = draft.points.slice(0, -1);
        setDraft(points.length ? { ...draft, points } : null);
      } else if (selected) {
        editor.remove(selected);
      }
    } else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'z') {
      if (draft) setDraft(null);
      else editor.undo();
    } else {
      return;
    }
    e.preventDefault();
  };
  const keyRef = useRef(handleKey);
  keyRef.current = handleKey;
  useEffect(() => {
    const listener = (e) => keyRef.current(e);
    window.addEventListener('keydown', listener);
    return () => window.removeEventListener('keydown', listener);
  }, []);

  const toSvg = (points) => points.map(([x, y]) => `${x * 100},${y * 100}`).join(' ');
  const at = ([x, y]) => ({ left: `${x * 100}%`, top: `${y * 100}%` });
  const isSelected = (type, index) => selected?.type === type && selected.index === index;
  const selectedPoints = selected ? getPoints(doc, selected) : [];
  let draftPoints = [];
  if (draft) {
    draftPoints =
      draft.type === 'rect'
        ? rectPoints(draft.points[0], draft.cursor)
        : [...draft.points, draft.cursor];
  }

  return (
    <div
      ref={surfaceRef}
      className={`vms-region-surface tool-${tool}`}
      onPointerDown={handlePointerDown}
      onPointerMove={handlePointerMove}
      onPointerUp={handlePointerUp}
      onPointerCancel={handlePointerCancel}
    >
      <svg viewBox="0 0 100 100" preserveAspectRatio="none">
        {doc.zones.length > 0 && (
          <>
            <mask id="vms-region-mask">
              <rect width="100" height="100" fill="#fff" />
              {doc.zones.map((z, i) => (
                <polygon key={i} points={toSvg(z.points)} fill="#000" />
              ))}
            </mask>
            <rect className="vms-region-outside" width="100" height="100" mask="url(#vms-region-mask)" />
          </>
        )}
        {doc.zones.map((z, i) => (
          <polygon
            key={i}
            data-shape={`zone:${i}`}
            className={`vms-region-zone ${isSelected('zone', i) ? 'selected' : ''}`}
            points={toSvg(z.points)}
          />
        ))}
        {doc.lines.map((l, i) => {
          const ends = { x1: l.x1 * 100, y1: l.y1 * 100, x2: l.x2 * 100, y2: l.y2 * 100 };
          return (
            <g key={l.id} data-shape={`line:${i}`}>
              <line className="vms-region-line-hit" {...ends} />
              <line
                className={`vms-region-line ${isSelected('line', i) ? 'selected' : ''}`}
                {...ends}
              />
            </g>
          );
        })}
        {draft && <polyline className="vms-region-draft" points={toSvg(draftPoints)} />}
      </svg>

      {doc.zones.map((z, i) => {
        const b = boundsOf(z.points);
        return (
          <span key={i} className="vms-zone-label" style={at([b.x + b.w / 2, b.y + b.h / 2])}>
            Vùng #{i + 1}
            {zoneSuffix(z)}
            {z.loitering_seconds > 0 ? ` · Lảng vảng ${z.loitering_seconds}s` : ''}
          </span>
        );
      })}
      {doc.lines.map((l) =>
        linePoints(l).map((p, i) => (
          <span key={`${l.id}:${i}`} className={`vms-region-end ${i ? 'b' : 'a'}`} style={at(p)}>
            {i ? 'B' : 'A'}
          </span>
        ))
      )}
      {draft?.type === 'polygon' &&
        draft.points.map((p, i) => (
          <span key={i} className={`vms-region-handle ${i === 0 ? 'first' : ''}`} style={at(p)} />
        ))}

      {!draft && selected?.type === 'zone' && selectedPoints.length < MAX_ZONE_POINTS &&
        selectedPoints.map((p, i) => {
          const next = selectedPoints[(i + 1) % selectedPoints.length];
          return (
            <span
              key={`m${i}`}
              data-handle={`middle:${i}`}
              className="vms-region-handle middle"
              style={at([(p[0] + next[0]) / 2, (p[1] + next[1]) / 2])}
            />
          );
        })}
      {!draft &&
        selectedPoints.map((p, i) => (
          <span
            key={`c${i}`}
            data-handle={`corner:${i}`}
            className="vms-region-handle"
            style={at(p)}
          />
        ))}
    </div>
  );
}

/** Tools and the list of zones & tripwires for the side panel. */
export function RegionPanel({ editor, zoneSuffix, presets }) {
  const { doc, commit, tool, setTool, selected, setSelected } = editor;

  const row = (type, index, content) => {
    const active = selected?.type === type && selected.index === index;
    return (
      <div
        key={`${type}${index}`}
        className={`vms-region-row ${active ? 'active' : ''}`}
        onClick={() => {
          setTool('edit');
          setSelected({ type, index });
        }}
      >
        {content}
        <button
          type="button"
          className="btn-icon"
          style={{ width: 22, height: 22, color: 'var(--danger)' }}
          title="Xóa"
          onClick={(e) => {
            e.stopPropagation();
            editor.remove({ type, index });
          }}
        >
          <Trash2 size={12} />
        </button>
      </div>
    );
  };

  return (
    <>
      <div className="vms-region-tools mb-2">
        {TOOLS.map(({ id, icon: Icon, label }) => (
          <button
            key={id}
            type="button"
            className={`vms-strip-btn ${tool === id ? 'active' : ''}`}
            onClick={() => setTool(id)}
          >
            <Icon size={13} /> <span>{label}</span>
          </button>
        ))}
      </div>
      <p className="text-xs text-muted mb-2">{TOOL_HINTS[tool]}</p>

      <div className="flex gap-2 vms-region-section">
        {presets.map(({ label, points }) => (
          <button
            key={label}
            type="button"
            className="btn btn-secondary btn-sm flex-1"
            onClick={() => editor.addZone(points)}
          >
            + Trọn {label}
          </button>
        ))}
        <button
          type="button"
          className="btn btn-secondary btn-sm"
          disabled={!editor.canUndo}
          title="Hoàn tác (Ctrl+Z)"
          onClick={editor.undo}
        >
          <Undo2 size={13} />
        </button>
      </div>

      <div className="text-xs font-bold mb-2">
        Vùng giám sát ({doc.zones.length}/{MAX_ZONES})
      </div>
      {doc.zones.length === 0 ? (
        <p className="text-xs text-muted mb-3">Chưa vẽ vùng: AI theo dõi toàn khung hình.</p>
      ) : (
        <p className="text-xs text-muted mb-2">
          Ô số giây là thời gian <strong>lảng vảng</strong>: đối tượng ở trong vùng lâu hơn sẽ báo
          Xâm nhập (0 = tắt).
        </p>
      )}
      <div className="flex flex-col gap-2 vms-region-section">
        {doc.zones.map((z, i) =>
          row(
            'zone',
            i,
            <>
              <span className="text-xs font-bold flex-1">
                Vùng #{i + 1}
                {zoneSuffix(z)}
              </span>
              <div style={{ width: 130 }} onClick={(e) => e.stopPropagation()}>
                <TechNumberInput
                  size="sm"
                  value={z.loitering_seconds || 0}
                  min={0}
                  max={600}
                  step={5}
                  unit="s"
                  onChange={(val) =>
                    commit({
                      ...doc,
                      zones: doc.zones.map((item, k) =>
                        k === i ? { ...item, loitering_seconds: parseInt(val, 10) || 0 } : item
                      ),
                    })
                  }
                />
              </div>
            </>
          )
        )}
      </div>

      {doc.lines.length > 0 && (
        <div className="text-xs font-bold mb-2">Hàng rào ảo ({doc.lines.length})</div>
      )}
      <div className="flex flex-col gap-2">
        {doc.lines.map((l, i) =>
          row(
            'line',
            i,
            <>
              <span className="text-xs font-bold flex-1" style={{ color: 'var(--success)' }}>
                {l.name}
              </span>
              <div onClick={(e) => e.stopPropagation()}>
                <TechSelect
                  size="sm"
                  value={l.direction}
                  onChange={(direction) =>
                    commit({
                      ...doc,
                      lines: doc.lines.map((item, k) => (k === i ? { ...item, direction } : item)),
                    })
                  }
                  options={[
                    { value: 'both', label: 'Cả 2 chiều' },
                    { value: 'a_to_b', label: 'Chiều A → B' },
                    { value: 'b_to_a', label: 'Chiều B → A' },
                  ]}
                />
              </div>
            </>
          )
        )}
      </div>
    </>
  );
}
