import React, { useEffect, useState } from 'react';

const REFRESH_MS = 80;

const signature = (boxes) =>
  boxes
    .map((b) => `${b.id}${b.label}${[b.x, b.y, b.w, b.h].map((v) => v.toFixed(3))}`)
    .join('|');

/**
 * Overlay with the AI boxes of the picture on the screen. A component of its own, so that moving
 * boxes do not re-render the whole player.
 * `view`: 'top' / 'bottom' show one half of the frame, everything else shows all of it.
 */
export default function LiveAiBoxes({ boxesNow, view }) {
  const [boxes, setBoxes] = useState([]);

  useEffect(() => {
    let shown = '';
    const update = () => {
      const next = boxesNow().filter((b) => b && b.w && b.h);
      const key = signature(next);
      if (key === shown) return;
      shown = key;
      setBoxes(next);
    };
    const timer = setInterval(update, REFRESH_MS);
    return () => clearInterval(timer);
  }, [boxesNow]);

  return boxes.map((b) => {
    let { y, h } = b;
    if (view === 'top') {
      if (b.y + b.h * 0.5 > 0.52) return null; // Belongs to the bottom lens
      y = b.y * 2;
      h = b.h * 2;
    } else if (view === 'bottom') {
      if (b.y + b.h * 0.5 < 0.48) return null; // Belongs to the top lens
      y = (b.y - 0.5) * 2;
      h = b.h * 2;
    }

    const left = Math.max(0, Math.min(98, b.x * 100));
    const top = Math.max(0, Math.min(98, y * 100));
    const width = Math.max(2, Math.min(100 - left, b.w * 100));
    const height = Math.max(2, Math.min(100 - top, h * 100));

    return (
      <div
        key={b.id}
        className={`vms-live-ai-box type-${b.type || 'person'}`}
        style={{ left: `${left}%`, top: `${top}%`, width: `${width}%`, height: `${height}%` }}
      >
        <span className="vms-live-ai-label">
          {b.label || b.type} {b.confidence ? `${Math.round(b.confidence * 100)}%` : ''}
        </span>
      </div>
    );
  });
}
