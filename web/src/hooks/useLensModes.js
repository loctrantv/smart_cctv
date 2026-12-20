import { useCallback, useState } from 'react';

const STORAGE_KEY = 'smart_cctv_lens_modes';
const MODES = ['stacked', 'split', 'top', 'bottom'];
const DEFAULT_MODE = 'stacked';

const readSaved = () => {
  try {
    const saved = JSON.parse(localStorage.getItem(STORAGE_KEY));
    return saved && typeof saved === 'object' ? saved : {};
  } catch {
    return {};
  }
};

/**
 * How to show each dual-lens camera. The choice is remembered per camera in this browser and
 * shared by the live wall, the camera page and playback.
 */
export function useLensModes() {
  const [modes, setModes] = useState(readSaved);

  const lensModeOf = (cameraId) =>
    MODES.includes(modes[cameraId]) ? modes[cameraId] : DEFAULT_MODE;

  const setLensModeOf = useCallback((cameraIds, mode) => {
    const changes = Object.fromEntries([cameraIds].flat().map((id) => [id, mode]));
    // Read again, as another tab may have saved something in the meantime
    const next = { ...readSaved(), ...changes };
    localStorage.setItem(STORAGE_KEY, JSON.stringify(next));
    setModes(next);
  }, []);

  return { lensModeOf, setLensModeOf };
}
