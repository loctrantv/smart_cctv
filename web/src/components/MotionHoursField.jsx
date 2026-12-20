import React from 'react';
import { TechSwitch } from './TechUI';

const DEFAULT_HOURS = '18:00-06:00';

/** Daily window of the motion detection: "HH:MM-HH:MM", '' = not limited here. */
export default function MotionHoursField({ value, onChange, offMeaning = 'cả ngày' }) {
  const [from, to] = value.split('-');
  // A cleared time input reports '', which is no valid window
  const set = (nextFrom, nextTo) => nextFrom && nextTo && onChange(`${nextFrom}-${nextTo}`);

  return (
    <>
      <TechSwitch
        checked={value !== ''}
        onChange={(on) => onChange(on ? DEFAULT_HOURS : '')}
        label="Chỉ báo chuyển động trong khung giờ"
        description={`Tắt = ${offMeaning}. Nhận dạng AI không bị ảnh hưởng.`}
      />
      {value !== '' && (
        <>
          <div className="flex items-center gap-2">
            <input
              type="time"
              className="form-input"
              aria-label="Giờ bắt đầu"
              value={from}
              onChange={(e) => set(e.target.value, to)}
            />
            <span className="text-xs">đến</span>
            <input
              type="time"
              className="form-input"
              aria-label="Giờ kết thúc"
              value={to}
              onChange={(e) => set(from, e.target.value)}
            />
          </div>
          <p className="text-xs text-muted">
            Theo giờ của máy chủ{from > to ? ', kết thúc vào hôm sau' : ''}.
          </p>
        </>
      )}
    </>
  );
}
