import React from 'react';
import { Columns, RotateCw } from 'lucide-react';
import { TechSelect } from './TechUI';
import { LENS_TYPE_OPTIONS, getRotationOptions, withLensType } from '../utils/cameraView';

/** Lens type + default rotation selects, shared by the add & edit camera forms. */
export default function CameraViewFields({ form, onChange }) {
  return (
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
  );
}
