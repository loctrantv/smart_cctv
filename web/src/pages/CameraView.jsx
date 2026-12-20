import React, { useState, useEffect, useCallback } from 'react';
import { useParams, useNavigate } from 'react-router-dom';
import {
  getCamera,
  getCameras,
  updateCamera,
  startRecording,
  stopRecording,
  getEvents,
  getMediaUrl,
} from '../utils/api';
import { describeCameraView, isSingleLens } from '../utils/cameraView';
import { useLensModes } from '../hooks/useLensModes';
import { boundsOf, parseRegions, rectPoints, serializeRegions } from '../utils/regions';
import VideoPlayer from '../components/VideoPlayer';
import { ImageZoomModal } from './Events';
import CameraAiFields from '../components/CameraAiFields';
import { RegionOverlay, RegionPanel, useRegionEditor } from '../components/RegionEditor';
import { TechSelect, useTechDialog } from '../components/TechUI';
import {
  ArrowLeft,
  Video,
  VideoOff,
  Eye,
  EyeOff,
  Settings,
  PlayCircle,
  Columns,
  Rows,
  ArrowUpSquare,
  ArrowDownSquare,
  AlertTriangle,
  Check,
  Camera,
} from 'lucide-react';

const aiConfigOf = (camera) => ({
  ai_tasks: camera?.ai_tasks || '',
  motion_sensitivity: camera?.motion_sensitivity || 'medium',
  event_recording: camera?.event_recording || '',
  motion_hours: camera?.motion_hours || '',
});

export default function CameraView() {
  const { id } = useParams();
  const navigate = useNavigate();
  const { showToast, confirmDialog } = useTechDialog();
  const [camera, setCamera] = useState(null);
  const [allCameras, setAllCameras] = useState([]);
  const [cameraEvents, setCameraEvents] = useState([]);
  const [zoomEvent, setZoomEvent] = useState(null);
  const [loading, setLoading] = useState(true);

  const { lensModeOf, setLensModeOf } = useLensModes();
  const lensMode = lensModeOf(id);
  const setLensMode = (mode) => setLensModeOf(id, mode);
  const [showZoneConfig, setShowZoneConfig] = useState(false);
  const regionEditor = useRegionEditor();
  const [aiConfig, setAiConfig] = useState(aiConfigOf(null));
  const [aspectRatio, setAspectRatio] = useState(8 / 9);

  const fetchCameraData = useCallback(async () => {
    try {
      const [data, list, evts] = await Promise.all([
        getCamera(id),
        getCameras(),
        getEvents({ camera_id: id, limit: 12 }),
      ]);
      setCamera(data);
      // Playback opened from the menu starts with the camera viewed last
      localStorage.setItem('smart_cctv_last_camera_id', String(data.id));
      setAllCameras(list || []);
      setCameraEvents(evts?.events || []);
      setShowZoneConfig(false);
    } catch {
      navigate('/');
    } finally {
      setLoading(false);
    }
  }, [id, navigate]);

  useEffect(() => {
    fetchCameraData();
  }, [fetchCameraData]);

  const loadRegions = regionEditor.load;
  useEffect(() => {
    loadRegions(parseRegions(camera));
    setAiConfig(aiConfigOf(camera));
    // Only when another camera is shown or its saved configuration changes, not on every refresh
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [
    loadRegions,
    camera?.id,
    camera?.detection_zone,
    camera?.tripwire_config,
    camera?.ai_tasks,
    camera?.motion_sensitivity,
    camera?.event_recording,
    camera?.motion_hours,
  ]);

  const currentAiPayload = { ...serializeRegions(regionEditor.doc), ...aiConfig };
  const isAiConfigDirty =
    JSON.stringify(currentAiPayload) !==
    JSON.stringify({ ...serializeRegions(parseRegions(camera)), ...aiConfigOf(camera) });

  const closeAiConfig = async () => {
    if (isAiConfigDirty) {
      const ok = await confirmDialog({
        title: 'BỎ THAY ĐỔI',
        message: 'Các vùng và tùy chọn AI vừa sửa chưa được lưu. Bỏ các thay đổi này?',
        confirmText: 'Bỏ thay đổi',
        cancelText: 'Tiếp tục sửa',
      });
      if (!ok) return;
    }
    regionEditor.load(parseRegions(camera));
    setAiConfig(aiConfigOf(camera));
    setShowZoneConfig(false);
  };

  const saveAiConfig = async () => {
    try {
      await updateCamera(camera.id, currentAiPayload);
      setCamera(await getCamera(id));
      setShowZoneConfig(false);
      showToast('Đã lưu vùng giám sát & tùy chọn AI của camera!', 'success');
    } catch (err) {
      showToast(
        'Không thể lưu cấu hình AI: ' + (err.response?.data?.error || err.message),
        'error'
      );
    }
  };

  const openPlayback = (evt) => {
    const query = new URLSearchParams({ camera_id: camera.id, at: evt.timestamp });
    navigate(`/playback?${query}`);
  };

  const toggleRecording = async () => {
    if (camera.record_enabled) {
      await stopRecording(camera.id);
    } else {
      await startRecording(camera.id);
    }
    const updated = await getCamera(id);
    setCamera(updated);
  };

  const toggleDetection = async () => {
    await updateCamera(camera.id, { detection_enabled: camera.detection_enabled ? 0 : 1 });
    const updated = await getCamera(id);
    setCamera(updated);
  };

  if (loading || !camera) {
    return (
      <div className="empty-state">
        <p>Đang tải trạm điều khiển camera...</p>
      </div>
    );
  }

  const isSingle = isSingleLens(camera);
  const zoneLensSuffix = (z) => {
    if (isSingle) return '';
    const { y, h } = boundsOf(z.points);
    return ` (${y + h / 2 < 0.5 ? 'Mắt 1' : 'Mắt 2'})`;
  };
  const zonePresets = isSingle
    ? [{ label: 'khung hình', points: rectPoints([0, 0], [1, 1]) }]
    : [
        { label: 'Mắt 1', points: rectPoints([0, 0], [1, 0.5]) },
        { label: 'Mắt 2', points: rectPoints([0, 0.5], [1, 1]) },
      ];

  return (
    <div className="vms-workstation">
      {/* Top Workstation Toolbar */}
      <div className="vms-control-strip vms-camview-strip">
        <div className="vms-strip-left">
          <button
            type="button"
            className="vms-strip-btn"
            onClick={() => navigate('/')}
            title="Quay lại bảng Live Matrix"
          >
            <ArrowLeft size={15} />
            <span>Matrix</span>
          </button>

          <div className="vms-divider desktop-only-inline" />

          <div
            className={`flex items-center gap-2 ${
              allCameras.length > 1 ? 'desktop-only-inline' : ''
            }`}
          >
            <span className={`status-pulse-dot ${camera.enabled ? 'online' : 'offline'}`} />
            <strong className="text-sm">{camera.name}</strong>
            {camera.location && (
              <span className="text-xs text-muted">({camera.location})</span>
            )}
          </div>

          {allCameras.length > 1 && (
            <TechSelect
              size="sm"
              icon={Camera}
              value={camera.id}
              onChange={(val) => navigate(`/camera/${val}`)}
              options={allCameras.map((c) => ({
                value: c.id,
                label: `Kênh: ${c.name}`,
              }))}
            />
          )}
        </div>

        {/* Dual-Lens View Selector & Action Buttons */}
        <div className="vms-strip-right">
          {!showZoneConfig && !isSingle && (
            <div className="vms-btn-group desktop-only-group">
              <button
                type="button"
                className={`vms-strip-btn ${lensMode === 'split' ? 'active' : ''}`}
                onClick={() => setLensMode('split')}
              >
                <Columns size={13} /> <span>Tách Ngang 2 Mắt</span>
              </button>
              <button
                type="button"
                className={`vms-strip-btn ${lensMode === 'stacked' ? 'active' : ''}`}
                onClick={() => setLensMode('stacked')}
              >
                <Rows size={13} /> <span>Kép Dọc (8:9)</span>
              </button>
              <button
                type="button"
                className={`vms-strip-btn ${lensMode === 'top' ? 'active' : ''}`}
                onClick={() => setLensMode('top')}
              >
                <ArrowUpSquare size={13} /> <span>Mắt 1 (Trên)</span>
              </button>
              <button
                type="button"
                className={`vms-strip-btn ${lensMode === 'bottom' ? 'active' : ''}`}
                onClick={() => setLensMode('bottom')}
              >
                <ArrowDownSquare size={13} /> <span>Mắt 2 (Dưới)</span>
              </button>
            </div>
          )}

          <button
            type="button"
            className={`btn btn-sm ${camera.record_enabled ? 'btn-danger' : 'btn-secondary'}`}
            onClick={toggleRecording}
            id="toggle-recording"
          >
            {camera.record_enabled ? (
              <>
                <VideoOff size={14} /> Dừng ghi
              </>
            ) : (
              <>
                <Video size={14} /> Ghi hình
              </>
            )}
          </button>

          <button
            type="button"
            className={`btn btn-sm ${camera.detection_enabled ? 'btn-primary' : 'btn-secondary'}`}
            onClick={toggleDetection}
            id="toggle-detection"
          >
            {camera.detection_enabled ? (
              <>
                <EyeOff size={14} /> Tắt AI
              </>
            ) : (
              <>
                <Eye size={14} /> Bật AI
              </>
            )}
          </button>

          <button
            type="button"
            className={`btn btn-sm ${showZoneConfig ? 'btn-danger' : 'btn-secondary'}`}
            onClick={() => (showZoneConfig ? closeAiConfig() : setShowZoneConfig(true))}
            id="toggle-zone-config"
          >
            <Settings size={14} />{' '}
            {showZoneConfig ? 'Đóng Vùng & AI' : 'Vùng & AI'}
          </button>

          <button
            type="button"
            className="btn btn-sm btn-secondary"
            onClick={() => navigate(`/playback?camera_id=${encodeURIComponent(camera.id)}`)}
          >
            <PlayCircle size={14} /> Xem lại
          </button>
        </div>
      </div>

      {/* Two-Column Workstation Content */}
      <div className="vms-workstation-body">
        <div className={`vms-workstation-stage ${isSingle ? 'is-single' : ''}`}>
          <div
            className={`vms-stage-frame ${
              showZoneConfig ? 'zone-drawing-locked' : `mode-${isSingle ? 'single' : lensMode}`
            }`}
            style={
              isSingle
                ? { '--vms-frame-ar': aspectRatio }
                : showZoneConfig || lensMode === 'stacked'
                ? { aspectRatio: `${aspectRatio}` }
                : undefined
            }
          >
            <VideoPlayer
              cameraId={camera.id}
              streamId={camera.stream_id}
              streams={camera.streams}
              cameraName={camera.name}
              lensType={camera.lens_type}
              rotation={camera.rotation}
              autoPlay
              muted={false}
              lensMode={lensMode}
              onLensModeChange={setLensMode}
              lockStacked={showZoneConfig}
              onAspectRatioChange={setAspectRatio}
            />

            {/* Zone & tripwire drawing overlay */}
            {showZoneConfig && (
              <>
                {!isSingle && (
                  <div className="vms-zone-lens-boundary">
                    <span className="lens-guide-top">▲ MẮT 1 (KHUNG TRÊN: 0% – 50%)</span>
                    <span className="lens-guide-bottom">▼ MẮT 2 (KHUNG DƯỚI: 50% – 100%)</span>
                  </div>
                )}

                <RegionOverlay editor={regionEditor} zoneSuffix={zoneLensSuffix} />
              </>
            )}
          </div>
        </div>

        {/* Right Side Inspector Panel */}
        <aside className="vms-workstation-sidebar custom-scrollbar">
          {showZoneConfig ? (
            <div className="card mb-3" style={{ borderColor: 'var(--accent)' }}>
              <div className="card-header">
                <span className="font-bold text-sm" style={{ color: 'var(--accent)' }}>
                  Vùng Giám Sát & AI Của Camera
                </span>
              </div>
              <div className="card-body" style={{ padding: 14 }}>
                {!camera.detection_enabled && (
                  <p className="text-xs mb-3" style={{ color: 'var(--warning)' }}>
                    AI của camera này đang tắt. Bấm <strong>Bật AI</strong> để cấu hình có hiệu lực.
                  </p>
                )}
                <div className="text-xs font-bold mb-2">Cần phát hiện gì?</div>
                <CameraAiFields
                  value={aiConfig}
                  onChange={setAiConfig}
                  hasZones={regionEditor.doc.zones.length > 0}
                />
                <div className="text-xs font-bold mb-2">Khu vực giám sát</div>
                <RegionPanel
                  editor={regionEditor}
                  zoneSuffix={zoneLensSuffix}
                  presets={zonePresets}
                />

                <div className="mt-4 flex justify-end gap-2">
                  <button
                    type="button"
                    className="btn btn-secondary btn-sm"
                    onClick={closeAiConfig}
                  >
                    Hủy
                  </button>
                  <button
                    type="button"
                    className="btn btn-primary btn-sm"
                    onClick={saveAiConfig}
                    disabled={aiConfig.ai_tasks === 'none' || Boolean(regionEditor.draft)}
                    id="save-zone-btn"
                  >
                    <Check size={14} /> Lưu cấu hình AI
                  </button>
                </div>
              </div>
            </div>
          ) : null}

          {/* Technical Channel Details Card */}
          <div className="card mb-3">
            <div className="card-header">
              <span className="font-bold text-sm">Thông Số Kênh & AI</span>
            </div>
            <div className="card-body" style={{ padding: 14 }}>
              <div className="vms-kv-list">
                <div className="vms-kv-row">
                  <span className="text-xs text-muted">Mã luồng</span>
                  <span className="text-xs text-mono">{camera.stream_id}</span>
                </div>
                <div className="vms-kv-row">
                  <span className="text-xs text-muted">Cấu trúc khung</span>
                  <span className="text-xs text-mono">{describeCameraView(camera)}</span>
                </div>
                <div className="vms-kv-row">
                  <span className="text-xs text-muted">Vùng cấm / Hàng rào ảo</span>
                  <span className="text-xs font-bold">
                    {regionEditor.doc.zones.length} vùng · {regionEditor.doc.lines.length} rào ảo
                  </span>
                </div>
                <div className="vms-kv-row">
                  <span className="text-xs text-muted">Sự kiện 24h</span>
                  <span className="text-xs font-bold">{camera.events_today || 0}</span>
                </div>
              </div>
            </div>
          </div>

          {/* Recent Events of This Camera */}
          <div className="card">
            <div className="card-header">
              <span className="font-bold text-sm flex items-center gap-2">
                <AlertTriangle size={14} style={{ color: 'var(--warning)' }} />
                Sự Kiện Gần Đây Của Kênh
              </span>
            </div>
            <div className="card-body" style={{ padding: 10 }}>
              {cameraEvents.length === 0 ? (
                <p className="text-xs text-muted text-center p-4">
                  Chưa có sự kiện nào trên kênh này
                </p>
              ) : (
                <div className="flex flex-col gap-2">
                  {cameraEvents.map((evt) => (
                    <div
                      key={evt.id}
                      className="vms-drawer-item"
                      title={evt.snapshot_path ? 'Phóng to ảnh' : 'Xem video lúc này'}
                      onClick={() => (evt.snapshot_path ? setZoomEvent(evt) : openPlayback(evt))}
                    >
                      <div className="vms-drawer-thumb">
                        {evt.snapshot_path ? (
                          <img
                            src={getMediaUrl(`snapshots/${evt.snapshot_path}`)}
                            alt="snapshot"
                            loading="lazy"
                          />
                        ) : (
                          <div className="video-placeholder">
                            <AlertTriangle size={14} />
                          </div>
                        )}
                      </div>
                      <div className="vms-drawer-meta">
                        <span className={`event-type ${evt.type}`}>{evt.type}</span>
                        <div className="text-xs font-bold truncate mt-0.5">{evt.label}</div>
                        <div className="text-xs text-mono text-muted">
                          {evt.timestamp
                            ? new Date(
                                evt.timestamp.includes('Z')
                                  ? evt.timestamp
                                  : evt.timestamp.replace(' ', 'T') + 'Z'
                              ).toLocaleString('vi-VN', { hour12: false })
                            : ''}
                        </div>
                      </div>
                    </div>
                  ))}
                </div>
              )}
            </div>
          </div>
        </aside>
      </div>

      {zoomEvent && (
        <ImageZoomModal
          src={getMediaUrl(`snapshots/${zoomEvent.snapshot_path}`)}
          title={zoomEvent.label}
          onClose={() => setZoomEvent(null)}
          onPlayback={() => openPlayback(zoomEvent)}
        />
      )}
    </div>
  );
}
