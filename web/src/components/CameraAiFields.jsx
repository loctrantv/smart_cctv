import React from 'react';
import { Activity } from 'lucide-react';
import { TechCheckbox, TechSelect, TechSwitch } from './TechUI';

// One YOLO model finds all three, so they are a single choice; face & plate are extra models
const OBJECTS = ['person', 'vehicle', 'animal'];
const TASKS = [
  { id: 'object', label: 'Người, phương tiện, động vật' },
  { id: 'face', label: 'Khuôn mặt (model riêng)', needs: 'object' },
  { id: 'plate', label: 'Biển số (model riêng)', needs: 'object' },
  { id: 'motion', label: 'Chuyển động' },
];

const parseTasks = (raw) => {
  const saved = raw.split(',');
  return TASKS.map((t) => t.id).filter((id) =>
    id === 'object' ? OBJECTS.some((o) => saved.includes(o)) : saved.includes(id)
  );
};

const SENSITIVITY_OPTIONS = [
  { value: 'low', label: 'Thấp (ít báo nhầm)' },
  { value: 'medium', label: 'Vừa' },
  { value: 'high', label: 'Cao (cảnh xa, tối)' },
];

const RECORDING_OPTIONS = [
  { value: '', label: 'Theo cài đặt chung' },
  { value: 'on', label: 'Có, lưu video' },
  { value: 'off', label: 'Không, chỉ chụp ảnh' },
];

const DEFAULT_MOTION_HOURS = '18:00-06:00';

/**
 * What the AI looks for on one camera. `value.ai_tasks` is a comma-separated list,
 * '' = follow the global settings.
 */
export default function CameraAiFields({ value, onChange, hasZones }) {
  const isGlobal = value.ai_tasks === '';
  const tasks = parseTasks(value.ai_tasks);
  const setTasks = (list) =>
    onChange({
      ...value,
      ai_tasks: list.flatMap((t) => (t === 'object' ? OBJECTS : t)).join(',') || 'none',
    });

  const [motionFrom, motionTo] = value.motion_hours.split('-');
  // A cleared time input reports '', which is no valid window
  const setMotionHours = (from, to) =>
    from && to && onChange({ ...value, motion_hours: `${from}-${to}` });

  const toggle = ({ id, needs }, on) => {
    if (on) {
      setTasks([...new Set([...tasks, id, ...(needs ? [needs] : [])])]);
    } else {
      const dependents = TASKS.filter((t) => t.needs === id).map((t) => t.id);
      setTasks(tasks.filter((t) => t !== id && !dependents.includes(t)));
    }
  };

  return (
    <div className="flex flex-col gap-2 vms-region-section">
      <button
        type="button"
        className="btn btn-secondary btn-sm"
        onClick={() => onChange({ ...value, ai_tasks: 'motion', motion_sensitivity: 'high' })}
      >
        <Activity size={13} /> Cảnh xa / tối: chỉ báo chuyển động
      </button>

      <TechSwitch
        checked={isGlobal}
        onChange={(on) => onChange({ ...value, ai_tasks: on ? '' : OBJECTS.join(',') })}
        label="Dùng cài đặt chung"
        description="Theo Cài đặt → Phát hiện AI. Tắt để chọn riêng cho camera này."
      />

      {!isGlobal && (
        <div className="vms-ai-task-grid">
          {TASKS.map((t) => (
            <TechCheckbox
              key={t.id}
              checked={tasks.includes(t.id)}
              onChange={(on) => toggle(t, on)}
              label={t.label}
            />
          ))}
        </div>
      )}
      {!isGlobal && tasks.length === 0 && (
        <p className="text-xs" style={{ color: 'var(--danger)' }}>
          Chọn ít nhất một mục, hoặc dùng nút Tắt AI của camera.
        </p>
      )}

      {(isGlobal || tasks.includes('motion')) && (
        <>
          <div className="text-xs font-bold">Độ nhạy chuyển động</div>
          <TechSelect
            size="sm"
            value={value.motion_sensitivity}
            onChange={(motion_sensitivity) => onChange({ ...value, motion_sensitivity })}
            options={SENSITIVITY_OPTIONS}
            style={{ width: '100%' }}
          />
          <TechSwitch
            checked={value.motion_hours !== ''}
            onChange={(on) => onChange({ ...value, motion_hours: on ? DEFAULT_MOTION_HOURS : '' })}
            label="Chỉ báo chuyển động trong khung giờ"
            description="Tắt = cả ngày. Không ảnh hưởng nhận diện Người, Phương tiện, Động vật."
          />
          {value.motion_hours !== '' && (
            <>
              <div className="flex items-center gap-2">
                <input
                  type="time"
                  className="form-input"
                  aria-label="Giờ bắt đầu"
                  value={motionFrom}
                  onChange={(e) => setMotionHours(e.target.value, motionTo)}
                />
                <span className="text-xs">đến</span>
                <input
                  type="time"
                  className="form-input"
                  aria-label="Giờ kết thúc"
                  value={motionTo}
                  onChange={(e) => setMotionHours(motionFrom, e.target.value)}
                />
              </div>
              <p className="text-xs text-muted">
                Theo giờ của máy chủ{motionFrom > motionTo ? ', kết thúc vào hôm sau' : ''}.
              </p>
            </>
          )}
        </>
      )}
      {tasks.includes('motion') && !hasZones && (
        <p className="text-xs" style={{ color: 'var(--warning)' }}>
          Nên vẽ vùng sát khu vực cần theo dõi: vùng càng gọn, vật ở xa càng dễ được phát hiện và ít
          báo nhầm do cây hoặc ánh sáng.
        </p>
      )}

      <div className="text-xs font-bold">Lưu video khi phát hiện (kể cả chuyển động)</div>
      <TechSelect
        size="sm"
        value={value.event_recording}
        onChange={(event_recording) => onChange({ ...value, event_recording })}
        options={RECORDING_OPTIONS}
        style={{ width: '100%' }}
      />
      <p className="text-xs text-muted">
        Video kéo dài đến khi hết phát hiện. Xem tại Xem lại NVR; thời gian ghi thêm chỉnh ở Cài đặt →
        Phát hiện AI.
      </p>
    </div>
  );
}
