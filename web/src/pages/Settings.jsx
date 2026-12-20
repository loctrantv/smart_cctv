import React, { useState, useEffect, useRef } from 'react';
import {
  getSystemInfo,
  getSettings,
  updateSettings,
  getCameras,
  updateCamera,
  deleteCamera,
  changePassword,
  getAiModels,
  downloadAiModel,
  getSystemLogs,
  clearSystemLogs,
  runAiVideoTest,
  getMediaUrl,
} from '../utils/api';
import { describeCameraView } from '../utils/cameraView';
import { remapAiRegions } from '../utils/regions';
import CameraViewFields from '../components/CameraViewFields';
import { useApp } from '../App';
import {
  TechInput,
  TechNumberInput,
  TechSwitch,
  TechFileDropzone,
  useTechDialog,
} from '../components/TechUI';
import MotionHoursField from '../components/MotionHoursField';
import {
  HardDrive,
  Cpu,
  Save,
  RefreshCw,
  Camera,
  Volume2,
  Activity,
  Trash2,
  Shield,
  Lock,
  Edit3,
  Check,
  X,
  User,
  Link,
  MapPin,
  Terminal,
  Upload,
  Play,
  FlaskConical,
} from 'lucide-react';

export default function SettingsPage() {
  const { confirmDialog, showToast } = useTechDialog();
  const [sysInfo, setSysInfo] = useState(null);
  const [settings, setSettings] = useState({});
  const [cameras, setCameras] = useState([]);
  const [aiModels, setAiModels] = useState([]);
  const [downloadingModel, setDownloadingModel] = useState({});
  const [activeTab, setActiveTab] = useState('general');
  const [saving, setSaving] = useState(false);

  // Inline Camera Edit State
  const [editingCamId, setEditingCamId] = useState(null);
  const [camForm, setCamForm] = useState({
    name: '',
    location: '',
    rtsp_url: '',
    ai_rtsp_url: '',
    lens_type: 'dual',
    rotation: 0,
  });
  const [camSaving, setCamSaving] = useState(false);

  // Password change state
  const { ws, user, onAuthUpdate, refreshGlobalStats, hlsEnabled, setHlsEnabled } = useApp();
  const [pwdForm, setPwdForm] = useState({
    newUsername: user?.username || 'admin',
    currentPassword: '',
    newPassword: '',
    confirmPassword: '',
  });
  const [pwdSaving, setPwdSaving] = useState(false);

  // AI Video Test & Real-Time Log Console state
  const [logs, setLogs] = useState([]);
  const [logFilter, setLogFilter] = useState('ALL');
  const [autoScrollLogs, setAutoScrollLogs] = useState(true);
  const logEndRef = useRef(null);
  const [testFile, setTestFile] = useState(null);
  const [testOpts, setTestOpts] = useState({
    sample_fps: '1',
    max_frames: '10',
    confidence_threshold: '0.35',
  });
  const [testRunning, setTestRunning] = useState(false);
  const [testResult, setTestResult] = useState(null);

  const loadAll = () => {
    getSystemInfo().then(setSysInfo).catch(() => {});
    getSettings().then(setSettings).catch(() => {});
    getCameras().then(setCameras).catch(() => {});
    getAiModels().then(setAiModels).catch(() => {});
    getSystemLogs(200)
      .then((res) => setLogs(res?.logs || []))
      .catch(() => {});
  };

  useEffect(() => {
    loadAll();
  }, []);

  useEffect(() => {
    if (!ws) return;
    return ws.on('system_log', (payload) => {
      if (payload?.log) {
        setLogs((prev) => [...prev.slice(-299), payload.log]);
      }
    });
  }, [ws]);

  useEffect(() => {
    if (activeTab === 'test_logs' && autoScrollLogs && logEndRef.current) {
      logEndRef.current.scrollIntoView({ behavior: 'smooth' });
    }
  }, [logs, activeTab, autoScrollLogs]);

  const handleRunAiTest = async () => {
    if (!testFile) {
      showToast('Vui lòng chọn file video (.mp4/.mov/.mkv) hoặc ảnh (.jpg/.png) để kiểm thử', 'warning');
      return;
    }
    setTestRunning(true);
    setTestResult(null);
    try {
      const fd = new FormData();
      fd.append('file', testFile);
      fd.append('sample_fps', String(testOpts.sample_fps || '1'));
      fd.append('max_frames', String(testOpts.max_frames || '10'));
      fd.append(
        'confidence_threshold',
        String(testOpts.confidence_threshold || settings['detection.confidence_threshold'] || '0.35')
      );
      const res = await runAiVideoTest(fd);
      setTestResult(res);
      showToast(
        `Kiểm thử xong ${res.total_frames} khung hình: ${res.frames_with_detections} khung phát hiện đối tượng!`,
        'success'
      );
    } catch (err) {
      showToast('Lỗi kiểm thử AI: ' + (err.response?.data?.error || err.message), 'error');
    } finally {
      setTestRunning(false);
    }
  };

  const handleClearLogs = async () => {
    try {
      await clearSystemLogs();
      setLogs([]);
    } catch {}
  };

  const handleDownloadModel = async (modelId) => {
    setDownloadingModel((prev) => ({ ...prev, [modelId]: true }));
    try {
      const res = await downloadAiModel(modelId);
      showToast(res.message || 'Đã tải và kích hoạt model AI!', 'success');
      const updated = await getAiModels();
      setAiModels(updated);
    } catch (err) {
      showToast('Lỗi tải model AI: ' + (err.response?.data?.error || err.message), 'error');
    } finally {
      setDownloadingModel((prev) => ({ ...prev, [modelId]: false }));
    }
  };

  const handleSave = async () => {
    setSaving(true);
    try {
      await updateSettings(settings);
      showToast('Đã lưu và áp dụng cài đặt thành công (Hot-Reload)!', 'success');
    } catch (err) {
      showToast('Lỗi: ' + (err.response?.data?.error || err.message), 'error');
    } finally {
      setSaving(false);
    }
  };

  const startEditCamera = (cam) => {
    setEditingCamId(cam.id);
    setCamForm({
      name: cam.name || '',
      location: cam.location || '',
      rtsp_url: '',
      ai_rtsp_url: cam.ai_rtsp_url || '',
      lens_type: cam.lens_type || 'dual',
      rotation: cam.rotation || 0,
    });
  };

  const handleSaveCameraEdit = async (cam) => {
    setCamSaving(true);
    try {
      const payload = {
        name: camForm.name,
        location: camForm.location,
        ai_rtsp_url: camForm.ai_rtsp_url.trim(),
        lens_type: camForm.lens_type,
        rotation: camForm.rotation,
        ...remapAiRegions(cam, camForm.rotation),
      };
      if (camForm.rtsp_url && camForm.rtsp_url.trim()) {
        payload.rtsp_url = camForm.rtsp_url.trim();
      }
      await updateCamera(cam.id, payload);
      setEditingCamId(null);
      const updatedList = await getCameras();
      setCameras(updatedList);
      if (refreshGlobalStats) refreshGlobalStats();
      showToast('Đã cập nhật thông tin kênh camera!', 'success');
    } catch (err) {
      showToast(
        'Không thể cập nhật camera: ' + (err.response?.data?.error || err.message),
        'error'
      );
    } finally {
      setCamSaving(false);
    }
  };

  const handleDeleteCamera = async (id, name) => {
    const ok = await confirmDialog({
      title: 'XÓA KÊNH CAMERA',
      message: `Xóa kênh "${name}"? Toàn bộ bản ghi MP4 và lịch sử sự kiện AI của kênh này sẽ bị xóa vĩnh viễn.`,
      confirmText: 'Xóa kênh',
      cancelText: 'Hủy',
      danger: true,
    });
    if (!ok) return;
    try {
      await deleteCamera(id);
      setCameras(cameras.filter((c) => c.id !== id));
      if (refreshGlobalStats) refreshGlobalStats();
      showToast(`Đã xóa kênh camera "${name}"`, 'success');
    } catch (err) {
      showToast('Lỗi khi xóa camera: ' + (err.response?.data?.error || err.message), 'error');
    }
  };

  const handlePasswordChange = async (e) => {
    e.preventDefault();

    if (!pwdForm.currentPassword || !pwdForm.newPassword) {
      showToast('Vui lòng nhập đầy đủ mật khẩu hiện tại và mật khẩu mới', 'warning');
      return;
    }
    if (pwdForm.newPassword.length < 8) {
      showToast('Mật khẩu mới phải có ít nhất 8 ký tự', 'warning');
      return;
    }
    if (pwdForm.newPassword !== pwdForm.confirmPassword) {
      showToast('Mật khẩu xác nhận không khớp', 'warning');
      return;
    }

    setPwdSaving(true);
    try {
      const res = await changePassword({
        currentPassword: pwdForm.currentPassword,
        newPassword: pwdForm.newPassword,
        newUsername: pwdForm.newUsername,
      });
      if (res.token && res.user && onAuthUpdate) {
        onAuthUpdate(res.token, res.user);
      }
      setPwdForm((prev) => ({
        ...prev,
        currentPassword: '',
        newPassword: '',
        confirmPassword: '',
      }));
      showToast(
        'Đã cập nhật mật khẩu thành công! Các phiên đăng nhập cũ đã bị thu hồi.',
        'success'
      );
    } catch (err) {
      showToast(err.response?.data?.error || 'Không thể đổi mật khẩu', 'error');
    } finally {
      setPwdSaving(false);
    }
  };

  const formatBytes = (bytes) => {
    if (!bytes) return '0 B';
    const k = 1024;
    const sizes = ['B', 'KB', 'MB', 'GB', 'TB'];
    const i = Math.floor(Math.log(bytes) / Math.log(k));
    return parseFloat((bytes / Math.pow(k, i)).toFixed(1)) + ' ' + sizes[i];
  };

  const TABS = [
    { id: 'general', label: 'Kênh Camera' },
    { id: 'storage', label: 'Lưu trữ NVR' },
    { id: 'detection', label: 'Phát hiện AI' },
    { id: 'test_logs', label: 'Kiểm thử & Log' },
    { id: 'sound', label: 'Âm thanh đêm' },
    { id: 'security', label: 'Bảo mật' },
    { id: 'system', label: 'Phần cứng' },
  ];

  const hasSaveButton = ['storage', 'detection', 'sound'].includes(activeTab);

  const maxQuotaBytes =
    (parseInt(settings['storage.max_gb'] || '100', 10) || 100) * 1024 * 1024 * 1024;
  const usedStorageBytes = sysInfo?.app?.totalStorageUsed || 0;
  const usedQuotaPct = Math.min(100, Math.round((usedStorageBytes / maxQuotaBytes) * 100));

  // The three share one model and one switch; older installs may have only some of them on
  const objectsEnabled = ['person', 'vehicle', 'animal'].some(
    (t) => settings[`detection.${t}_enabled`] !== '0'
  );

  return (
    <div className="vms-settings-shell">
      <div className="tabs">
        {TABS.map((tab) => (
          <button
            key={tab.id}
            type="button"
            className={`tab ${activeTab === tab.id ? 'active' : ''}`}
            onClick={() => setActiveTab(tab.id)}
          >
            {tab.label}
          </button>
        ))}
      </div>

      {/* ── General: Camera Channel Management with TechUI Inline Editing ── */}
      {activeTab === 'general' && (
        <div className="flex flex-col gap-3">
          <div className="card">
            <div className="card-header">
              <span className="font-bold flex items-center gap-2">
                <Activity size={16} style={{ color: 'var(--accent)' }} /> Giao Thức Phát Trực Tiếp (Live Stream)
              </span>
            </div>
            <div className="card-body" style={{ padding: 14 }}>
              <TechSwitch
                checked={!hlsEnabled}
                onChange={async (webrtcOnly) => {
                  const nextHls = !webrtcOnly;
                  setHlsEnabled(nextHls);
                  setSettings((prev) => ({
                    ...prev,
                    'stream.hls_enabled': nextHls ? '1' : '0',
                  }));
                  try {
                    await updateSettings({ 'stream.hls_enabled': nextHls ? '1' : '0' });
                    showToast(
                      webrtcOnly
                        ? 'Đã tắt HLS — Chỉ sử dụng WebRTC cho toàn bộ luồng xem trực tiếp'
                        : 'Đã bật luồng dự phòng HLS khi WebRTC gặp sự cố',
                      'success'
                    );
                  } catch (err) {
                    showToast(
                      'Không thể lưu cấu hình luồng: ' + (err.response?.data?.error || err.message),
                      'error'
                    );
                  }
                }}
                label="Chỉ dùng WebRTC (Tắt hoàn toàn HLS Stream)"
                description="Khuyến nghị bật: Luồng xem trực tiếp chỉ chạy WebRTC độ trễ thấp và tự kết nối lại WebRTC nếu rớt mạng, không tự chuyển sang HLS."
              />
            </div>
          </div>

          <div className="card">
          <div className="card-header">
            <span className="font-bold flex items-center gap-2">
              <Camera size={16} style={{ color: 'var(--accent)' }} /> Danh Sách Kênh Camera (
              {cameras.length})
            </span>
          </div>
          <div className="card-body" style={{ padding: 14 }}>
            {cameras.length === 0 ? (
              <p className="text-muted text-center p-4">Chưa có camera nào được cấu hình</p>
            ) : (
              <div className="flex flex-col gap-3">
                {cameras.map((cam, idx) => {
                  const isEditing = editingCamId === cam.id;
                  return (
                    <div
                      key={cam.id}
                      className="card"
                      style={{ background: 'var(--bg-secondary)' }}
                    >
                      <div className="card-body" style={{ padding: '12px 16px' }}>
                        {isEditing ? (
                          <div className="flex flex-col gap-2">
                            <div className="vms-grid-2">
                              <TechInput
                                label="Tên kênh camera"
                                icon={Camera}
                                value={camForm.name}
                                onChange={(e) =>
                                  setCamForm({ ...camForm, name: e.target.value })
                                }
                              />
                              <TechInput
                                label="Vị trí lắp đặt"
                                icon={MapPin}
                                value={camForm.location}
                                onChange={(e) =>
                                  setCamForm({ ...camForm, location: e.target.value })
                                }
                              />
                            </div>
                            <TechInput
                              label={`RTSP URL mới (Để trống nếu giữ nguyên: ${cam.rtsp_url})`}
                              icon={Link}
                              mono
                              placeholder="rtsp://admin:password@192.168.1.100:554/stream1"
                              value={camForm.rtsp_url}
                              onChange={(e) =>
                                setCamForm({ ...camForm, rtsp_url: e.target.value })
                              }
                            />
                            <CameraViewFields form={camForm} onChange={setCamForm} />
                            <div className="flex justify-end gap-2">
                              <button
                                type="button"
                                className="tech-btn tech-btn-ghost"
                                onClick={() => setEditingCamId(null)}
                              >
                                <X size={13} /> Hủy
                              </button>
                              <button
                                type="button"
                                className="tech-btn tech-btn-primary"
                                disabled={camSaving}
                                onClick={() => handleSaveCameraEdit(cam)}
                              >
                                <Check size={13} /> {camSaving ? 'Đang lưu...' : 'Lưu thay đổi'}
                              </button>
                            </div>
                          </div>
                        ) : (
                          <div className="vms-cam-row-item">
                            <div className="min-w-0 flex-1">
                              <div className="flex items-center gap-2">
                                <span className="vms-ch-tag text-mono">
                                  CH{String(idx + 1).padStart(2, '0')}
                                </span>
                                <span className="font-bold text-sm">{cam.name}</span>
                                {cam.location && (
                                  <span className="text-xs text-muted">· {cam.location}</span>
                                )}
                                <span className="text-xs text-muted">
                                  · {describeCameraView(cam)}
                                </span>
                              </div>
                              <div className="text-xs text-muted text-mono mt-1 truncate">
                                {cam.rtsp_url}
                              </div>
                            </div>
                            <div className="flex items-center gap-2 shrink-0">
                              <div className={`status-dot ${cam.enabled ? '' : 'offline'}`} />
                              <span className="text-xs mr-1">
                                {cam.enabled ? 'Online' : 'Offline'}
                              </span>
                              <button
                                type="button"
                                className="btn btn-secondary btn-sm"
                                style={{ height: 30, padding: '0 10px' }}
                                onClick={() => startEditCamera(cam)}
                              >
                                <Edit3 size={13} /> Sửa
                              </button>
                              <button
                                type="button"
                                className="btn btn-danger btn-sm"
                                style={{ height: 30, padding: '0 10px' }}
                                onClick={() => handleDeleteCamera(cam.id, cam.name)}
                                title="Xóa camera"
                              >
                                <Trash2 size={13} />
                              </button>
                            </div>
                          </div>
                        )}
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        </div>
        </div>
      )}

      {/* ── Storage ── */}
      {activeTab === 'storage' && (
        <div className="card">
          <div className="card-header">
            <span className="font-bold flex items-center gap-2">
              <HardDrive size={16} style={{ color: 'var(--accent)' }} /> Quản Lý Lưu Trữ NVR
            </span>
          </div>
          <div className="card-body" style={{ padding: 16 }}>
            {sysInfo && (
              <div className="vms-meter-box mb-4">
                <div className="flex items-center justify-between mb-1">
                  <span className="text-xs font-bold">Dung lượng bản ghi NVR đã dùng</span>
                  <span className="text-xs text-mono">
                    {formatBytes(usedStorageBytes)} / {settings['storage.max_gb'] || '100'} GB (
                    {usedQuotaPct}%)
                  </span>
                </div>
                <div className="vms-meter-rail">
                  <div
                    className="vms-meter-fill"
                    style={{
                      width: `${usedQuotaPct}%`,
                      background:
                        usedQuotaPct > 85
                          ? 'var(--danger)'
                          : usedQuotaPct > 65
                          ? 'var(--warning)'
                          : 'var(--accent)',
                    }}
                  />
                </div>
              </div>
            )}
            <div className="vms-grid-3">
              <TechNumberInput
                label="Hạn mức lưu trữ tối đa"
                value={settings['storage.max_gb'] || '100'}
                min={5}
                max={10000}
                step={10}
                unit="GB"
                onChange={(val) => setSettings({ ...settings, 'storage.max_gb': val })}
              />
              <TechNumberInput
                label="Thời gian xoay vòng xóa cũ"
                value={settings['storage.retention_days'] || '30'}
                min={1}
                max={365}
                step={1}
                unit="NGÀY"
                onChange={(val) => setSettings({ ...settings, 'storage.retention_days': val })}
              />
              <TechNumberInput
                label="Thời lượng mỗi đoạn MP4"
                value={settings['recording.segment_minutes'] || '15'}
                min={1}
                max={120}
                step={5}
                unit="PHÚT"
                onChange={(val) =>
                  setSettings({ ...settings, 'recording.segment_minutes': val })
                }
              />
            </div>
          </div>
        </div>
      )}

      {/* ── Motion & Multi-Tier ONNX AI Detection ── */}
      {activeTab === 'detection' && (
        <div className="flex flex-col gap-3">
          <div className="card">
            <div className="card-header">
              <span className="font-bold flex items-center gap-2">
                <Cpu size={16} style={{ color: 'var(--accent)' }} /> Quản Lý 5 Mô-Đun AI ONNX (Rust
                Engine)
              </span>
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                onClick={() => getAiModels().then(setAiModels)}
              >
                <RefreshCw size={12} /> Kiểm tra
              </button>
            </div>
            <div className="card-body" style={{ padding: 14 }}>
              <p className="text-xs text-muted mb-3">
                Tải và kích hoạt nóng (Hot-load) các mô hình mạng nơ-ron ONNX trực tiếp vào bộ nhớ
                Rust mà không cần khởi động lại máy chủ:
              </p>
              <div className="flex flex-col gap-2">
                {aiModels.map((m) => (
                  <div
                    key={m.id}
                    className="vms-model-card-row"
                  >
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center gap-2">
                        <span className="font-bold text-sm">{m.name}</span>
                        <span className="text-xs text-mono text-muted">({m.size_mb} MB)</span>
                        {m.installed ? (
                          <span className="vms-osd-badge ai">ĐÃ KÍCH HOẠT</span>
                        ) : (
                          <span className="vms-osd-badge rec">CHƯA TẢI</span>
                        )}
                      </div>
                      <div className="text-xs text-muted mt-1">{m.description}</div>
                    </div>
                    <button
                      type="button"
                      className={`tech-btn ${
                        m.installed ? 'tech-btn-ghost' : 'tech-btn-primary'
                      }`}
                      disabled={downloadingModel[m.id]}
                      onClick={() => handleDownloadModel(m.id)}
                    >
                      {downloadingModel[m.id]
                        ? 'Đang tải...'
                        : m.installed
                        ? 'Cập nhật lại'
                        : 'Tải & Kích hoạt'}
                    </button>
                  </div>
                ))}
              </div>
            </div>
          </div>

          <div className="card">
            <div className="card-header">
              <span className="font-bold flex items-center gap-2">
                <Activity size={16} style={{ color: 'var(--success)' }} /> Thông Số Quét & Ghi Hình
                Sự Kiện AI
              </span>
            </div>
            <div className="card-body" style={{ padding: 16 }}>
              <div className="vms-grid-3">
                <TechNumberInput
                  label="Chu kỳ quét khung hình"
                  hint="500 ms = tối đa 2 khung/giây (Khuyến nghị: 500 ms). Chỉ giảm thêm nếu CPU đủ mạnh: tốc độ thật bị giới hạn bởi thời gian chạy YOLO"
                  value={settings['detection.interval_ms'] || '500'}
                  min={200}
                  max={30000}
                  step={100}
                  unit="ms"
                  onChange={(val) =>
                    setSettings({ ...settings, 'detection.interval_ms': val })
                  }
                />

                <TechNumberInput
                  label="Ngưỡng độ tin cậy AI (Confidence)"
                  hint="Phạm vi từ 0.15 đến 0.95 (Khuyến nghị: 0.35 – 0.50)"
                  value={settings['detection.confidence_threshold'] || '0.35'}
                  min={0.15}
                  max={0.95}
                  step={0.05}
                  onChange={(val) =>
                    setSettings({ ...settings, 'detection.confidence_threshold': val })
                  }
                />

                <TechNumberInput
                  label="Giãn cách chống spam sự kiện"
                  hint="Thời gian chờ tối thiểu giữa 2 lần lưu cảnh báo trên cùng 1 camera (Khuyến nghị: 30 – 60 giây)"
                  value={settings['detection.cooldown_seconds'] || '30'}
                  min={5}
                  max={300}
                  step={5}
                  unit="GIÂY"
                  onChange={(val) =>
                    setSettings({ ...settings, 'detection.cooldown_seconds': val })
                  }
                />
              </div>

              <div className="flex flex-col gap-2 mt-3 mb-3">
                <TechSwitch
                  checked={objectsEnabled}
                  onChange={(on) =>
                    setSettings({
                      ...settings,
                      'detection.person_enabled': on ? '1' : '0',
                      'detection.vehicle_enabled': on ? '1' : '0',
                      'detection.animal_enabled': on ? '1' : '0',
                    })
                  }
                  label="AI Nhận diện Người, Phương tiện & Động vật"
                  description="Cùng một model YOLO: khung Cyan cho người, Vàng Amber cho xe, Xanh Neon cho chó, mèo. Chạy cả ngày, bật được cùng lúc với báo chuyển động."
                />

                {objectsEnabled && (
                  <>
                    <TechSwitch
                      checked={settings['detection.face_enabled'] !== '0'}
                      onChange={(on) =>
                        setSettings({ ...settings, 'detection.face_enabled': on ? '1' : '0' })
                      }
                      label="Nhận diện Khuôn mặt (ArcFace)"
                      description="Model riêng, tốn thêm CPU. Khớp người với Thư viện Khuôn mặt."
                    />

                    <TechSwitch
                      checked={settings['detection.plate_enabled'] !== '0'}
                      onChange={(on) =>
                        setSettings({ ...settings, 'detection.plate_enabled': on ? '1' : '0' })
                      }
                      label="Nhận diện Biển số xe (ALPR)"
                      description="Model riêng, tốn thêm CPU. Đọc biển số của xe đã nhận ra."
                    />
                  </>
                )}

                <TechSwitch
                  checked={settings['detection.motion_enabled'] === '1'}
                  onChange={(on) =>
                    setSettings({
                      ...settings,
                      'detection.motion_enabled': on ? '1' : '0',
                    })
                  }
                  label="Báo chuyển động trong vùng (không cần nhận ra đối tượng)"
                  description="Mặc định: TẮT để tránh báo nhầm do cây rung/ánh sáng. Nên chỉ bật riêng cho camera cảnh xa hoặc tối, tại trang xem camera → Vùng & AI."
                />

                {settings['detection.motion_enabled'] === '1' && (
                  <MotionHoursField
                    value={settings['detection.motion_hours'] || ''}
                    onChange={(hours) =>
                      setSettings({ ...settings, 'detection.motion_hours': hours })
                    }
                  />
                )}

                <TechSwitch
                  checked={settings['recording.on_motion_enabled'] === '1'}
                  onChange={(on) =>
                    setSettings({
                      ...settings,
                      'recording.on_motion_enabled': on ? '1' : '0',
                    })
                  }
                  label="Lưu video khi phát hiện đối tượng hoặc chuyển động"
                  description="Khi tắt: chỉ chụp ảnh sự kiện. Khi bật: lưu thêm video MP4. Có thể chọn riêng cho từng camera tại trang xem camera → Vùng & AI."
                />
              </div>

              <TechNumberInput
                label="Chuyển động liên tục tối thiểu"
                hint="Cùng một vật phải di chuyển liên tục đủ lâu mới báo và quay video, giúp giảm báo nhầm (0 = báo ngay). Cần chu kỳ quét 500 ms trở xuống để phản hồi nhanh"
                value={settings['detection.motion_min_seconds'] || '1'}
                min={0}
                max={10}
                step={0.5}
                unit="GIÂY"
                onChange={(val) =>
                  setSettings({ ...settings, 'detection.motion_min_seconds': val })
                }
              />

              <TechNumberInput
                label="Ghi trước khi phát hiện"
                hint="Video có thêm đoạn trước lúc phát hiện, giữ sẵn trong RAM (khoảng 5 MB mỗi camera với luồng 4 Mbps và 10 giây). 0 = tắt"
                value={settings['recording.pre_seconds'] || '10'}
                min={0}
                max={15}
                step={1}
                unit="GIÂY"
                onChange={(val) => setSettings({ ...settings, 'recording.pre_seconds': val })}
              />

              <TechNumberInput
                label="Ghi thêm sau lần phát hiện cuối"
                hint="Video tự kéo dài khi còn đối tượng hoặc chuyển động, rồi ghi thêm khoảng thời gian này. Xe đỗ yên không kéo dài video"
                value={settings['recording.on_motion_duration'] || '30'}
                min={10}
                max={300}
                step={5}
                unit="GIÂY"
                onChange={(val) =>
                  setSettings({ ...settings, 'recording.on_motion_duration': val })
                }
              />
            </div>
          </div>
        </div>
      )}

      {/* ── AI Video Test & Real-Time Log Console ── */}
      {activeTab === 'test_logs' && (
        <div className="flex flex-col gap-3">
          <div className="card">
            <div className="card-header">
              <span className="font-bold flex items-center gap-2">
                <FlaskConical size={16} style={{ color: 'var(--accent)' }} /> Kiểm Thử AI Bằng Video /
                Ảnh Test (YOLOv8n + ArcFace)
              </span>
            </div>
            <div className="card-body" style={{ padding: 16 }}>
              <p className="text-xs text-muted mb-3">
                Tải lên 1 đoạn video test (<code>.mp4</code>, <code>.mov</code>, <code>.mkv</code>,
                tối đa 50MB) hoặc ảnh (<code>.jpg</code>, <code>.png</code>) để chạy trực tiếp qua
                pipeline Rust AI và xem ảnh kết quả vẽ khung Bounding Box + log chi tiết từng khung hình.
              </p>

              <TechFileDropzone
                accept="video/mp4,video/quicktime,video/x-matroska,video/webm,image/jpeg,image/png,image/webp"
                onFileSelect={(f) => setTestFile(f)}
                selectedFileName={
                  testFile
                    ? `${testFile.name} (${(testFile.size / (1024 * 1024)).toFixed(2)} MB)`
                    : ''
                }
                emptyText="Nhấn hoặc kéo thả Video test (.mp4/.mov/.mkv) hoặc Ảnh test (.jpg/.png)"
                hintText="Hỗ trợ: MP4, MOV, MKV, WebM, JPEG, PNG — Tối đa 50MB"
              />

              <div className="vms-grid-3 mb-3">
                <TechNumberInput
                  label="Tốc độ tách khung (FPS)"
                  value={testOpts.sample_fps}
                  min={0.2}
                  max={2}
                  step={0.2}
                  unit="fps"
                  onChange={(val) => setTestOpts({ ...testOpts, sample_fps: val })}
                />
                <TechNumberInput
                  label="Số khung hình tối đa"
                  value={testOpts.max_frames}
                  min={1}
                  max={30}
                  step={1}
                  unit="khung"
                  onChange={(val) => setTestOpts({ ...testOpts, max_frames: val })}
                />
                <TechNumberInput
                  label="Ngưỡng tin cậy (Conf)"
                  value={testOpts.confidence_threshold}
                  min={0.15}
                  max={0.9}
                  step={0.05}
                  onChange={(val) => setTestOpts({ ...testOpts, confidence_threshold: val })}
                />
              </div>

              <button
                type="button"
                className="tech-btn tech-btn-primary w-full"
                disabled={testRunning || !testFile}
                onClick={handleRunAiTest}
              >
                <Play size={14} />{' '}
                {testRunning ? 'Đang chạy suy luận AI trên Rust...' : 'Chạy Kiểm Thử AI Ngay'}
              </button>

              {testResult && (
                <div className="mt-4">
                  <div className="vms-test-summary-pills mb-3">
                    <span className="vms-osd-badge ai">
                      Khung hình: {testResult.frames_with_detections}/{testResult.total_frames}
                    </span>
                    <span className="vms-osd-badge ai">
                      Người: {testResult.counts?.person || 0}
                    </span>
                    <span className="vms-osd-badge ai">
                      Khuôn mặt: {testResult.counts?.face || 0}
                    </span>
                    <span className="vms-osd-badge ai">
                      Phương tiện: {testResult.counts?.vehicle || 0}
                    </span>
                    <span className="vms-osd-badge ai">
                      Động vật: {testResult.counts?.animal || 0}
                    </span>
                    <span className="vms-osd-badge">
                      Thời gian: {testResult.elapsed_ms} ms
                    </span>
                  </div>

                  <div className="vms-test-frames-grid">
                    {(testResult.frames || [])
                      .filter((f) => f.snapshot_path)
                      .map((f) => (
                        <div key={f.frame_index} className="vms-test-frame-card">
                          <a
                            href={getMediaUrl(`snapshots/${f.snapshot_path}`)}
                            target="_blank"
                            rel="noreferrer"
                          >
                            <img
                              src={getMediaUrl(`snapshots/${f.snapshot_path}`)}
                              alt={`Frame ${f.frame_index}`}
                              loading="lazy"
                            />
                          </a>
                          <div className="vms-test-frame-meta">
                            <span className="text-mono font-bold">
                              Frame #{f.frame_index} · {f.inference_ms}ms
                            </span>
                            <div className="text-xs text-muted mt-1">
                              {f.detections.length === 0
                                ? 'Không phát hiện đối tượng'
                                : f.detections
                                    .map((d) => `${d.label} (${Math.round(d.confidence * 100)}%)`)
                                    .join(', ')}
                            </div>
                          </div>
                        </div>
                      ))}
                  </div>
                </div>
              )}
            </div>
          </div>

          <div className="card">
            <div className="card-header" style={{ flexWrap: 'wrap', gap: 8 }}>
              <span className="font-bold flex items-center gap-2">
                <Terminal size={16} style={{ color: 'var(--success)' }} /> Nhật Ký AI & Hệ Thống
                Trực Tiếp ({logs.length})
              </span>
              <div className="flex items-center gap-2" style={{ flexWrap: 'wrap' }}>
                {['ALL', 'TEST', 'AI', 'YOLO', 'FACE', 'STREAM'].map((mod) => (
                  <button
                    key={mod}
                    type="button"
                    className={`vms-strip-btn ${logFilter === mod ? 'active' : ''}`}
                    onClick={() => setLogFilter(mod)}
                  >
                    {mod === 'ALL' ? 'Tất cả' : mod}
                  </button>
                ))}
                <button
                  type="button"
                  className={`vms-strip-btn ${autoScrollLogs ? 'active' : ''}`}
                  onClick={() => setAutoScrollLogs((p) => !p)}
                >
                  Tự cuộn
                </button>
                <button
                  type="button"
                  className="btn btn-secondary btn-sm"
                  onClick={() =>
                    getSystemLogs(200)
                      .then((res) => setLogs(res?.logs || []))
                      .catch(() => {})
                  }
                >
                  <RefreshCw size={12} />
                </button>
                <button
                  type="button"
                  className="btn btn-danger btn-sm"
                  onClick={handleClearLogs}
                  title="Xóa log"
                >
                  <Trash2 size={12} />
                </button>
              </div>
            </div>
            <div className="card-body" style={{ padding: 10 }}>
              <div className="vms-log-console custom-scrollbar">
                {logs.filter((l) => logFilter === 'ALL' || l.module === logFilter).length === 0 ? (
                  <div className="text-xs text-muted text-mono" style={{ padding: 16 }}>
                    Chưa có dòng log nào cho bộ lọc này. Hãy chạy kiểm thử hoặc bật AI trên camera...
                  </div>
                ) : (
                  logs
                    .filter((l) => logFilter === 'ALL' || l.module === logFilter)
                    .map((entry) => {
                      const t = entry.timestamp
                        ? new Date(entry.timestamp).toLocaleTimeString('vi-VN', { hour12: false })
                        : '';
                      return (
                        <div
                          key={entry.id}
                          className={`vms-log-line level-${(entry.level || 'INFO').toLowerCase()}`}
                        >
                          <span className="log-ts">{t}</span>
                          <span className="log-lvl">[{entry.level}]</span>
                          <span className="log-mod">[{entry.module}]</span>
                          <span className="log-msg">{entry.message}</span>
                        </div>
                      );
                    })
                )}
                <div ref={logEndRef} />
              </div>
            </div>
          </div>
        </div>
      )}

      {/* ── Night Sound Detection ── */}
      {activeTab === 'sound' && (
        <div className="card">
          <div className="card-header">
            <span className="font-bold flex items-center gap-2">
              <Volume2 size={16} style={{ color: '#f59e0b' }} />
              Phát Hiện Âm Thanh Bất Thường Ban Đêm (YAMNet AI)
            </span>
          </div>
          <div className="card-body" style={{ padding: 16 }}>
            <div className="mb-4">
              <TechSwitch
                checked={settings['sound.detection_enabled'] === '1'}
                onChange={(on) =>
                  setSettings({
                    ...settings,
                    'sound.detection_enabled': on ? '1' : '0',
                  })
                }
                label="Kích hoạt Giám sát & Phân loại Âm thanh Ban đêm"
                description="Lắng nghe và phân biệt Tiếng kính vỡ, Tiếng la hét, Trẻ em khóc, Chó sủa trong khung giờ trực đêm."
              />
            </div>

            <div className="vms-grid-3">
              <TechNumberInput
                label="Giờ bắt đầu trực đêm"
                value={settings['sound.night_start'] ?? '22'}
                min={0}
                max={23}
                step={1}
                unit="GIỜ"
                onChange={(val) => setSettings({ ...settings, 'sound.night_start': val })}
              />
              <TechNumberInput
                label="Giờ kết thúc trực đêm"
                value={settings['sound.night_end'] ?? '6'}
                min={0}
                max={23}
                step={1}
                unit="GIỜ"
                onChange={(val) => setSettings({ ...settings, 'sound.night_end': val })}
              />
              <TechNumberInput
                label="Ngưỡng âm lượng kích hoạt"
                hint="-30: Nhạy · -20: Vừa · -10: Tiếng rất lớn"
                value={settings['sound.threshold_db'] ?? '-20'}
                min={-60}
                max={0}
                step={2}
                unit="dBFS"
                onChange={(val) => setSettings({ ...settings, 'sound.threshold_db': val })}
              />
            </div>

            <div className="mt-4 mb-3">
              <TechSwitch
                checked={settings['sound.recording_enabled'] !== '0'}
                onChange={(on) =>
                  setSettings({
                    ...settings,
                    'sound.recording_enabled': on ? '1' : '0',
                  })
                }
                label="Tự động quay Video khi phát hiện âm thanh lạ"
                description="Tự động kích hoạt ghi hình kênh camera phát sinh âm thanh vượt ngưỡng."
              />
            </div>

            <TechNumberInput
              label="Ghi thêm sau lần cuối có âm thanh lạ"
              hint="Video tự kéo dài khi âm thanh còn tiếp diễn"
              value={settings['sound.recording_duration'] || '30'}
              min={10}
              max={300}
              step={5}
              unit="GIÂY"
              onChange={(val) =>
                setSettings({ ...settings, 'sound.recording_duration': val })
              }
            />
          </div>
        </div>
      )}

      {/* ── Security / Password Management ── */}
      {activeTab === 'security' && (
        <div className="card">
          <div className="card-header">
            <span className="font-bold flex items-center gap-2">
              <Shield size={16} style={{ color: 'var(--accent)' }} /> Bảo Mật Tài Khoản Quản Trị
            </span>
          </div>
          <div className="card-body" style={{ padding: 16 }}>
            <form onSubmit={handlePasswordChange}>
              <div className="vms-grid-2">
                <TechInput
                  label="Tên đăng nhập quản trị"
                  icon={User}
                  value={pwdForm.newUsername}
                  onChange={(e) => setPwdForm({ ...pwdForm, newUsername: e.target.value })}
                />

                <TechInput
                  label="Mật khẩu hiện tại *"
                  icon={Lock}
                  type="password"
                  placeholder="Nhập mật khẩu hiện tại"
                  value={pwdForm.currentPassword}
                  onChange={(e) => setPwdForm({ ...pwdForm, currentPassword: e.target.value })}
                />

                <TechInput
                  label="Mật khẩu mới * (Tối thiểu 8 ký tự, băm scrypt)"
                  icon={Lock}
                  type="password"
                  placeholder="Nhập mật khẩu mới"
                  value={pwdForm.newPassword}
                  onChange={(e) => setPwdForm({ ...pwdForm, newPassword: e.target.value })}
                />

                <TechInput
                  label="Xác nhận mật khẩu mới *"
                  icon={Lock}
                  type="password"
                  placeholder="Nhập lại mật khẩu mới"
                  value={pwdForm.confirmPassword}
                  onChange={(e) => setPwdForm({ ...pwdForm, confirmPassword: e.target.value })}
                />
              </div>

              <div className="mt-4 flex justify-end">
                <button type="submit" className="tech-btn tech-btn-primary" disabled={pwdSaving}>
                  <Lock size={15} />{' '}
                  {pwdSaving ? 'Đang cập nhật...' : 'Cập nhật thông tin bảo mật'}
                </button>
              </div>
            </form>
          </div>
        </div>
      )}

      {/* ── System Hardware Telemetry ── */}
      {activeTab === 'system' && sysInfo && (
        <div className="card">
          <div className="card-header">
            <span className="font-bold flex items-center gap-2">
              <Cpu size={16} style={{ color: 'var(--accent)' }} /> Giám Sát Tài Nguyên Máy Chủ NVR
            </span>
            <button
              type="button"
              className="btn btn-secondary btn-sm"
              onClick={() => getSystemInfo().then(setSysInfo)}
            >
              <RefreshCw size={12} /> Làm mới
            </button>
          </div>
          <div className="card-body" style={{ padding: 16 }}>
            <div className="vms-meter-box mb-4">
              <div className="flex items-center justify-between mb-1">
                <span className="text-xs font-bold">Bộ nhớ RAM hệ thống</span>
                <span className="text-xs text-mono">
                  {formatBytes(sysInfo.system.usedMemory)} /{' '}
                  {formatBytes(sysInfo.system.totalMemory)} ({sysInfo.system.memoryPercent}%)
                </span>
              </div>
              <div className="vms-meter-rail">
                <div
                  className="vms-meter-fill"
                  style={{
                    width: `${sysInfo.system.memoryPercent}%`,
                    background:
                      sysInfo.system.memoryPercent > 85 ? 'var(--danger)' : 'var(--accent)',
                  }}
                />
              </div>
            </div>

            {sysInfo.disk && sysInfo.disk.total > 0 && (
              <div className="vms-meter-box mb-4">
                <div className="flex items-center justify-between mb-1">
                  <span className="text-xs font-bold">Ổ cứng chứa bản ghi (Disk Partition)</span>
                  <span className="text-xs text-mono">
                    Đã dùng {formatBytes(sysInfo.disk.used)} / Tổng{' '}
                    {formatBytes(sysInfo.disk.total)} (Còn trống {formatBytes(sysInfo.disk.free)})
                  </span>
                </div>
                <div className="vms-meter-rail">
                  <div
                    className="vms-meter-fill"
                    style={{
                      width: `${Math.round((sysInfo.disk.used / sysInfo.disk.total) * 100)}%`,
                      background: 'var(--success)',
                    }}
                  />
                </div>
              </div>
            )}

            <div className="vms-kv-list">
              <div className="vms-kv-row">
                <span className="text-xs text-muted">Core Engine</span>
                <span className="text-xs text-mono font-bold" style={{ color: 'var(--accent)' }}>
                  {sysInfo.system.engine || 'Rust Native AI NVR v2.0'}
                </span>
              </div>
              <div className="vms-kv-row">
                <span className="text-xs text-muted">Tên máy chủ (Hostname)</span>
                <span className="text-xs text-mono font-bold">{sysInfo.system.hostname}</span>
              </div>
              <div className="vms-kv-row">
                <span className="text-xs text-muted">Hệ điều hành</span>
                <span className="text-xs text-mono">
                  {sysInfo.system.platform} ({sysInfo.system.arch})
                </span>
              </div>
              <div className="vms-kv-row">
                <span className="text-xs text-muted">Vi xử lý (CPU)</span>
                <span className="text-xs text-mono">
                  {sysInfo.system.cpuCount} Cores — {sysInfo.system.cpuModel}
                </span>
              </div>
              <div className="vms-kv-row">
                <span className="text-xs text-muted">Thời gian hoạt động OS (Uptime)</span>
                <span className="text-xs text-mono">
                  {Math.floor(sysInfo.system.uptime / 3600)}h{' '}
                  {Math.floor((sysInfo.system.uptime % 3600) / 60)}m
                </span>
              </div>
              <div className="vms-kv-row">
                <span className="text-xs text-muted">Thời gian hoạt động dịch vụ VMS</span>
                <span className="text-xs text-mono">
                  {Math.floor(sysInfo.app.uptime / 3600)}h{' '}
                  {Math.floor((sysInfo.app.uptime % 3600) / 60)}m
                </span>
              </div>
            </div>
          </div>
        </div>
      )}

      {/* ── Save Button ── */}
      {hasSaveButton && (
        <div style={{ marginTop: 16, textAlign: 'right' }}>
          <button
            type="button"
            className="tech-btn tech-btn-primary"
            onClick={handleSave}
            disabled={saving}
            id="save-settings"
          >
            <Save size={15} /> {saving ? 'Đang áp dụng...' : 'Lưu & Áp dụng ngay'}
          </button>
        </div>
      )}
    </div>
  );
}
