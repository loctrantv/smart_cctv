import React from 'react';
import { Columns, Cpu, RotateCw } from 'lucide-react';
import { TechInput, TechSelect } from './TechUI';
import { LENS_TYPE_OPTIONS, getRotationOptions, withLensType } from '../utils/cameraView';

/** AI sub-stream, lens type & default rotation, shared by the add & edit camera forms. */
export default function CameraViewFields({ form, onChange }) {
  return (
    <>
      <TechInput
        label="RTSP luồng phụ cho AI (không bắt buộc)"
        icon={Cpu}
        mono
        placeholder="rtsp://admin:password@192.168.1.100:554/stream2"
        hint="Luồng độ phân giải thấp giúp AI nhẹ hơn nhiều. Xem trực tiếp và ghi hình vẫn dùng luồng chính. Để trống: AI dùng luồng chính."
        value={form.ai_rtsp_url}
        onChange={(e) => onChange({ ...form, ai_rtsp_url: e.target.value })}
      />
      <div className="vms-grid-2">
        <div className="tech-field-group">
          <label className="tech-field-label">Loại camera</label>
          <TechSelect
            icon={Columns}
            value={form.lens_type}
            onChange={(val) => onChange(withLensType(form, val))}
            options={LENS_TYPE_OPTIONS}
            style={{ width: '100%' }}
          />
        </div>
        <div className="tech-field-group">
          <label className="tech-field-label">Hướng xoay mặc định</label>
          <TechSelect
            icon={RotateCw}
            value={form.rotation}
            onChange={(val) => onChange({ ...form, rotation: val })}
            options={getRotationOptions(form.lens_type)}
            style={{ width: '100%' }}
          />
          {form.lens_type === 'dual' && (
            <div className="tech-field-hint">Camera 2 mắt chỉ hỗ trợ 0° hoặc 180°</div>
          )}
        </div>
      </div>
    </>
  );
}
