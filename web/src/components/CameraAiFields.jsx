import React from 'react';
import { TechCheckbox, TechSelect, TechSwitch } from './TechUI';
import MotionHoursField from './MotionHoursField';

// One YOLO model finds all three, so they are a single choice; face & plate are extra models
const OBJECTS = ['person', 'vehicle', 'animal'];
const EXTRA_MODELS = [
  { id: 'face', label: 'Khuôn mặt (model riêng)' },
  { id: 'plate', label: 'Biển số (model riêng)' },
];

const parseTasks = (raw) => {
  const saved = raw.split(',');
  const has = (id) => saved.includes(id);
  return { object: OBJECTS.some(has), face: has('face'), plate: has('plate'), motion: has('motion') };
};

/** '' would mean "follow the global settings", hence 'none' */
const formatTasks = ({ object, face, plate, motion }) =>
  [...(object ? OBJECTS : []), object && face && 'face', object && plate && 'plate', motion && 'motion']
    .filter(Boolean)
    .join(',') || 'none';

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

/**
 * What the AI looks for on one camera. `value.ai_tasks` is a comma-separated list,
 * '' = follow the global settings.
 */
export default function CameraAiFields({ value, onChange, hasZones }) {
  const isGlobal = value.ai_tasks === '';
  const tasks = parseTasks(value.ai_tasks);
  const setTasks = (change) =>
    onChange({ ...value, ai_tasks: formatTasks({ ...tasks, ...change }) });

  return (
    <div className="flex flex-col gap-2 vms-region-section">
      <TechSwitch
        checked={isGlobal}
        onChange={(on) => onChange({ ...value, ai_tasks: on ? '' : OBJECTS.join(',') })}
        label="Dùng cài đặt chung"
        description="Theo Cài đặt → Phát hiện AI. Tắt để bật/tắt AI và chuyển động riêng cho camera này."
      />

      {!isGlobal && (
        <TechSwitch
          checked={tasks.object}
          onChange={(object) => setTasks({ object })}
          label="Nhận dạng AI: người, phương tiện, động vật"
          description="Chạy cả ngày, độc lập với báo chuyển động."
        />
      )}
      {!isGlobal && tasks.object && (
        <div className="vms-ai-task-grid">
          {EXTRA_MODELS.map(({ id, label }) => (
            <TechCheckbox
              key={id}
              checked={tasks[id]}
              onChange={(on) => setTasks({ [id]: on })}
              label={label}
            />
          ))}
        </div>
      )}
      {!isGlobal && (
        <TechSwitch
          checked={tasks.motion}
          onChange={(motion) => setTasks({ motion })}
          label="Báo chuyển động"
          description="Không cần nhận ra đối tượng, hợp với cảnh xa hoặc tối (nên đặt độ nhạy Cao)."
        />
      )}
      {!isGlobal && !tasks.object && !tasks.motion && (
        <p className="text-xs" style={{ color: 'var(--danger)' }}>
          Bật ít nhất một mục, hoặc dùng nút Tắt AI của camera.
        </p>
      )}

      {(isGlobal || tasks.motion) && (
        <>
          <div className="text-xs font-bold">Độ nhạy chuyển động</div>
          <TechSelect
            size="sm"
            value={value.motion_sensitivity}
            onChange={(motion_sensitivity) => onChange({ ...value, motion_sensitivity })}
            options={SENSITIVITY_OPTIONS}
            style={{ width: '100%' }}
          />
          <MotionHoursField
            value={value.motion_hours}
            onChange={(motion_hours) => onChange({ ...value, motion_hours })}
            offMeaning={isGlobal ? 'theo cài đặt chung' : 'cả ngày'}
          />
        </>
      )}
      {tasks.motion && !hasZones && (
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
