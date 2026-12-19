/**
 * Per-camera view settings: lens layout (`lens_type`) and clockwise stream rotation (`rotation`).
 * Zones, tripwires and AI boxes are all expressed on the frame AFTER rotation, i.e. as displayed.
 */
export const LENS_TYPE_OPTIONS = [
  { value: 'single', label: '1 mắt (thường)' },
  { value: 'dual', label: '2 mắt (khung ghép)' },
];

const ROTATION_OPTIONS = [
  { value: 0, label: '0° (giữ nguyên)' },
  { value: 90, label: '90° (xoay phải)' },
  { value: 180, label: '180° (lật ngược)' },
  { value: 270, label: '270° (xoay trái)' },
];

// A quarter turn would break the split between the two lenses, so dual-lens only supports 0/180
export const getRotationOptions = (lensType) =>
  lensType === 'dual' ? ROTATION_OPTIONS.filter((o) => o.value % 180 === 0) : ROTATION_OPTIONS;

export const isSingleLens = (camera) => camera?.lens_type === 'single';

/** Switch lens type, dropping a rotation the new type does not support. */
export const withLensType = (form, lensType) => ({
  ...form,
  lens_type: lensType,
  rotation: getRotationOptions(lensType).some((o) => o.value === form.rotation)
    ? form.rotation
    : 0,
});

export const describeCameraView = (camera) => {
  const lens = isSingleLens(camera) ? '1 mắt' : '2 mắt';
  return camera?.rotation ? `${lens} · xoay ${camera.rotation}°` : lens;
};

/** Width / height ratio of a raw video frame once rotated. */
export const getDisplayRatio = (width, height, rotation = 0) =>
  rotation % 180 === 0 ? width / height : height / width;

/** Draw the current video frame, rotated as displayed, on a new canvas. */
export function captureRotatedFrame(video, rotation = 0) {
  const vw = video.videoWidth;
  const vh = video.videoHeight;
  const quarterTurn = rotation % 180 !== 0;
  const canvas = document.createElement('canvas');
  canvas.width = quarterTurn ? vh : vw;
  canvas.height = quarterTurn ? vw : vh;
  const ctx = canvas.getContext('2d');
  ctx.translate(canvas.width / 2, canvas.height / 2);
  ctx.rotate((rotation * Math.PI) / 180);
  ctx.drawImage(video, -vw / 2, -vh / 2);
  return canvas;
}
