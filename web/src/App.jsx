import React, { useState, createContext, useContext, useEffect, useCallback } from 'react';
import { Routes, Route, NavLink, useLocation } from 'react-router-dom';
import { useWebSocket } from './hooks/useWebSocket';
import { logout as apiLogout, getCameras, getSettings } from './utils/api';
import { TechDialogProvider, useTechDialog } from './components/TechUI';
import {
  LayoutGrid,
  PlayCircle,
  AlertTriangle,
  Users,
  Settings,
  Menu,
  X,
  Wifi,
  WifiOff,
  Shield,
  LogOut,
  Sun,
  Moon,
  ChevronLeft,
  ChevronRight,
  Maximize,
  Minimize,
  Camera,
  Video,
  Eye,
  Smartphone,
} from 'lucide-react';

import Dashboard from './pages/Dashboard';
import CameraView from './pages/CameraView';
import Playback from './pages/Playback';
import Events from './pages/Events';
import FaceLibrary from './pages/FaceLibrary';
import SettingsPage from './pages/Settings';
import Login from './pages/Login';

// Context
export const AppContext = createContext();
export const useApp = () => useContext(AppContext);

export default function App() {
  return (
    <TechDialogProvider>
      <AppInner />
    </TechDialogProvider>
  );
}

function AppInner() {
  const { confirmDialog, showToast } = useTechDialog();
  const [token, setToken] = useState(localStorage.getItem('smart_cctv_token') || '');
  const [user, setUser] = useState(() => {
    try {
      const u = localStorage.getItem('smart_cctv_user');
      return u ? JSON.parse(u) : null;
    } catch {
      return null;
    }
  });
  const [sidebarOpen, setSidebarOpen] = useState(false);
  const [sidebarCollapsed, setSidebarCollapsed] = useState(
    localStorage.getItem('smart_cctv_sidebar_collapsed') === '1'
  );
  const [tvMode, setTvMode] = useState(false);
  const [theme, setTheme] = useState(localStorage.getItem('smart_cctv_theme') || 'dark');
  const [hlsEnabled, setHlsEnabledState] = useState(
    localStorage.getItem('smart_cctv_hls_enabled') === '1'
  );
  const [installPrompt, setInstallPrompt] = useState(null);
  const [isStandalone, setIsStandalone] = useState(() =>
    typeof window !== 'undefined'
      ? window.matchMedia?.('(display-mode: standalone)').matches ||
        window.navigator.standalone === true
      : false
  );
  const [clock, setClock] = useState(() => new Date());

  useEffect(() => {
    const onBeforeInstall = (e) => {
      e.preventDefault();
      setInstallPrompt(e);
    };
    const onInstalled = () => {
      setInstallPrompt(null);
      setIsStandalone(true);
      showToast('Đã cài đặt Smart CCTV thành ứng dụng PWA!', 'success');
    };
    window.addEventListener('beforeinstallprompt', onBeforeInstall);
    window.addEventListener('appinstalled', onInstalled);
    return () => {
      window.removeEventListener('beforeinstallprompt', onBeforeInstall);
      window.removeEventListener('appinstalled', onInstalled);
    };
  }, [showToast]);

  const handleInstallPwa = async () => {
    if (installPrompt) {
      installPrompt.prompt();
      try {
        const res = await installPrompt.userChoice;
        if (res?.outcome === 'accepted') {
          setInstallPrompt(null);
        }
      } catch {}
      return;
    }
    const isIos = /iphone|ipad|ipod/i.test(navigator.userAgent);
    await confirmDialog({
      title: 'CÀI ĐẶT ỨNG DỤNG SMART CCTV (PWA)',
      message: isIos
        ? 'Trên iPhone/Safari: Nhấn nút Chia sẻ (Share ⬆️) ở thanh dưới cùng → chọn "Thêm vào MH chính" (Add to Home Screen) → nhấn "Thêm".'
        : 'Trên trình duyệt: Mở menu trình duyệt (⋮) → chọn "Cài đặt ứng dụng" hoặc "Thêm vào Màn hình chính" (Add to Home Screen).',
      confirmText: 'Đã hiểu',
      cancelText: 'Đóng',
    });
  };

  const setHlsEnabled = useCallback((enabled) => {
    const next = Boolean(enabled);
    setHlsEnabledState(next);
    localStorage.setItem('smart_cctv_hls_enabled', next ? '1' : '0');
  }, []);
  const [globalStats, setGlobalStats] = useState({
    totalCameras: 0,
    recordingCount: 0,
    detectingCount: 0,
    eventsToday: 0,
  });

  const ws = useWebSocket(token);
  const location = useLocation();

  useEffect(() => {
    const timer = setInterval(() => setClock(new Date()), 1000);
    return () => clearInterval(timer);
  }, []);

  useEffect(() => {
    document.documentElement.setAttribute('data-theme', theme);
    localStorage.setItem('smart_cctv_theme', theme);
  }, [theme]);

  const toggleSidebarCollapse = () => {
    setSidebarCollapsed((prev) => {
      const next = !prev;
      localStorage.setItem('smart_cctv_sidebar_collapsed', next ? '1' : '0');
      return next;
    });
  };

  const refreshGlobalStats = useCallback(async () => {
    if (!token) return;
    try {
      const cams = await getCameras();
      setGlobalStats({
        totalCameras: cams.length,
        recordingCount: cams.filter((c) => c.record_enabled).length,
        detectingCount: cams.filter((c) => c.detection_enabled).length,
        eventsToday: cams.reduce((sum, c) => sum + (c.events_today || 0), 0),
      });
    } catch {}
  }, [token]);

  useEffect(() => {
    if (!token) return;
    getSettings()
      .then((s) => {
        if (s && s['stream.hls_enabled'] !== undefined) {
          setHlsEnabled(s['stream.hls_enabled'] === '1');
        }
      })
      .catch(() => {});
  }, [token, setHlsEnabled]);

  useEffect(() => {
    refreshGlobalStats();
  }, [refreshGlobalStats, location.pathname]);

  useEffect(() => {
    if (!ws) return;
    const u1 = ws.on('camera_added', refreshGlobalStats);
    const u2 = ws.on('camera_updated', refreshGlobalStats);
    const u3 = ws.on('camera_removed', refreshGlobalStats);
    const u4 = ws.on('detection_event', refreshGlobalStats);
    const u5 = ws.on('recording_started', refreshGlobalStats);
    const u6 = ws.on('recording_completed', refreshGlobalStats);
    return () => {
      u1();
      u2();
      u3();
      u4();
      u5();
      u6();
    };
  }, [ws, refreshGlobalStats]);

  const toggleTvMode = () => {
    if (!tvMode) {
      setTvMode(true);
      if (document.documentElement.requestFullscreen) {
        document.documentElement.requestFullscreen().catch(() => {});
      }
    } else {
      setTvMode(false);
      if (document.fullscreenElement && document.exitFullscreen) {
        document.exitFullscreen().catch(() => {});
      }
    }
  };

  useEffect(() => {
    const onFsChange = () => {
      if (!document.fullscreenElement && tvMode) {
        setTvMode(false);
      }
    };
    document.addEventListener('fullscreenchange', onFsChange);
    return () => document.removeEventListener('fullscreenchange', onFsChange);
  }, [tvMode]);

  const toggleTheme = () => {
    setTheme((prev) => (prev === 'dark' ? 'light' : 'dark'));
  };

  const handleLoginSuccess = (newToken, newUser) => {
    localStorage.setItem('smart_cctv_token', newToken);
    localStorage.setItem('smart_cctv_user', JSON.stringify(newUser));
    setToken(newToken);
    setUser(newUser);
    showToast(`Xin chào ${newUser?.username || 'Admin'}, đã kết nối trung tâm VMS!`, 'success');
  };

  const handleLogout = async () => {
    const ok = await confirmDialog({
      title: 'ĐĂNG XUẤT HỆ THỐNG',
      message: 'Bạn có chắc chắn muốn kết thúc phiên vận hành giám sát hiện tại?',
      confirmText: 'Đăng xuất',
      cancelText: 'Ở lại',
      danger: true,
    });
    if (ok) {
      try {
        await apiLogout();
      } catch {}
      localStorage.removeItem('smart_cctv_token');
      localStorage.removeItem('smart_cctv_user');
      setToken('');
      setUser(null);
    }
  };

  if (!token) {
    return <Login onLoginSuccess={handleLoginSuccess} />;
  }

  const navItems = [
    { path: '/', icon: LayoutGrid, label: 'Live Matrix', shortLabel: 'Live' },
    { path: '/playback', icon: PlayCircle, label: 'Xem lại NVR', shortLabel: 'Xem lại' },
    { path: '/events', icon: AlertTriangle, label: 'Sự kiện AI', shortLabel: 'Sự kiện' },
    { path: '/faces', icon: Users, label: 'Khuôn mặt', shortLabel: 'Khuôn mặt' },
    { path: '/settings', icon: Settings, label: 'Cài đặt', shortLabel: 'Cài đặt' },
  ];

  const pageTitle =
    navItems.find((n) => n.path === location.pathname)?.label || 'Trạm Giám Sát Kênh';

  return (
    <AppContext.Provider
      value={{
        ws,
        theme,
        toggleTheme,
        user,
        onAuthUpdate: handleLoginSuccess,
        globalStats,
        refreshGlobalStats,
        tvMode,
        toggleTvMode,
        hlsEnabled,
        setHlsEnabled,
      }}
    >
      <div className={`app-layout ${tvMode ? 'tv-wall-mode' : ''}`}>
        {sidebarOpen && (
          <div className="sidebar-backdrop" onClick={() => setSidebarOpen(false)} />
        )}

        {!tvMode && (
          <aside
            className={`sidebar ${sidebarOpen ? 'open' : ''} ${
              sidebarCollapsed ? 'collapsed' : ''
            }`}
          >
            <div className="sidebar-logo">
              <div className="logo-icon" title="Smart CCTV VMS">
                <Shield size={18} />
              </div>
              {!sidebarCollapsed && (
                <div className="logo-text-block">
                  <h1>SMART VMS</h1>
                  <span className="logo-sub">RUST AI NVR 2.0</span>
                </div>
              )}
              <button
                type="button"
                className="sidebar-collapse-btn"
                onClick={toggleSidebarCollapse}
                title={sidebarCollapsed ? 'Mở rộng thanh điều hướng' : 'Thu gọn thanh điều hướng'}
              >
                {sidebarCollapsed ? <ChevronRight size={15} /> : <ChevronLeft size={15} />}
              </button>
            </div>

            <nav className="sidebar-nav">
              {!sidebarCollapsed && <div className="sidebar-section">TRUNG TÂM ĐIỀU KHIỂN</div>}
              {navItems.map((item) => (
                <NavLink
                  key={item.path}
                  to={item.path}
                  end={item.path === '/'}
                  title={item.label}
                  className={({ isActive }) => (isActive ? 'active' : '')}
                  onClick={() => setSidebarOpen(false)}
                >
                  <item.icon className="nav-icon" size={18} />
                  {!sidebarCollapsed && <span>{item.label}</span>}
                </NavLink>
              ))}

              <button
                type="button"
                onClick={handleLogout}
                title="Đăng xuất"
                className="sidebar-logout-btn"
              >
                <LogOut className="nav-icon" size={18} />
                {!sidebarCollapsed && <span>Đăng xuất</span>}
              </button>
            </nav>

            <div className="sidebar-footer">
              <div
                className="flex items-center gap-2"
                title={ws.connected ? 'WebSocket Online' : 'WebSocket Offline'}
              >
                {ws.connected ? (
                  <>
                    <Wifi size={13} style={{ color: 'var(--success)', flexShrink: 0 }} />
                    {!sidebarCollapsed && <span className="text-mono">WS ONLINE</span>}
                  </>
                ) : (
                  <>
                    <WifiOff size={13} style={{ color: 'var(--danger)', flexShrink: 0 }} />
                    {!sidebarCollapsed && <span className="text-mono">MẤT KẾT NỐI</span>}
                  </>
                )}
              </div>
            </div>
          </aside>
        )}

        <div className="main-content">
          {!tvMode && (
            <header className="header vms-topbar">
              <div className="header-left">
                <button
                  className="header-btn menu-toggle"
                  onClick={() => setSidebarOpen(!sidebarOpen)}
                  id="menu-toggle"
                >
                  {sidebarOpen ? <X size={18} /> : <Menu size={18} />}
                </button>
                <h2 className="header-title">{pageTitle}</h2>
              </div>

              <div className="vms-telemetry-strip">
                <div className="vms-stat-pill" title="Tổng số camera kết nối">
                  <Camera size={13} style={{ color: 'var(--accent)' }} />
                  <span className="pill-label">KÊNH:</span>
                  <strong className="pill-val">{globalStats.totalCameras}</strong>
                </div>

                <div
                  className={`vms-stat-pill ${globalStats.recordingCount > 0 ? 'is-rec' : ''}`}
                  title="Số kênh đang ghi hình"
                >
                  <Video size={13} style={{ color: 'var(--danger)' }} />
                  <span className="pill-label">REC:</span>
                  <strong className="pill-val">{globalStats.recordingCount}</strong>
                </div>

                <div className="vms-stat-pill" title="Số kênh đang bật giám sát AI">
                  <Eye size={13} style={{ color: 'var(--success)' }} />
                  <span className="pill-label">AI:</span>
                  <strong className="pill-val">{globalStats.detectingCount}</strong>
                </div>

                <div className="vms-stat-pill" title="Tổng sự kiện phát hiện trong 24h qua">
                  <AlertTriangle size={13} style={{ color: 'var(--warning)' }} />
                  <span className="pill-label">24H:</span>
                  <strong className="pill-val">{globalStats.eventsToday}</strong>
                </div>
              </div>

              <div className="header-right">
                <div
                  className={`mobile-ws-pill ${ws.connected ? 'online' : 'offline'}`}
                  title={ws.connected ? 'WebSocket Online' : 'Mất kết nối WebSocket'}
                >
                  <span className={`status-dot ${ws.connected ? '' : 'offline'}`} />
                  <span className="text-mono">{ws.connected ? 'LIVE' : 'OFF'}</span>
                </div>

                <div className="vms-digital-clock text-mono">
                  <span className="clock-time">
                    {clock.toLocaleTimeString('vi-VN', { hour12: false })}
                  </span>
                  <span className="clock-date">{clock.toLocaleDateString('vi-VN')}</span>
                </div>

                <button
                  type="button"
                  onClick={toggleTvMode}
                  className="header-btn desktop-only-btn"
                  title="Chế độ TV Wall (Toàn màn hình không viền)"
                >
                  <Maximize size={16} />
                </button>

                {!isStandalone && (installPrompt || /iphone|ipad|ipod|android/i.test(navigator.userAgent)) && (
                  <button
                    type="button"
                    onClick={handleInstallPwa}
                    className="header-btn"
                    title="Cài đặt ứng dụng Smart CCTV lên màn hình chính (PWA)"
                    style={{
                      width: 'auto',
                      padding: '0 8px',
                      gap: 4,
                      fontSize: '0.72rem',
                      fontWeight: 700,
                      color: 'var(--accent)',
                      borderColor: 'rgba(0, 212, 255, 0.35)',
                    }}
                  >
                    <Smartphone size={14} />
                    <span>Cài App</span>
                  </button>
                )}

                <button
                  type="button"
                  onClick={toggleTheme}
                  className="header-btn"
                  title="Chuyển giao diện Sáng / Tối"
                >
                  {theme === 'dark' ? <Sun size={16} /> : <Moon size={16} />}
                </button>
              </div>
            </header>
          )}

          {tvMode && (
            <button
              type="button"
              className="vms-exit-tv-btn"
              onClick={toggleTvMode}
              title="Thoát chế độ TV Wall (ESC)"
            >
              <Minimize size={14} /> Thoát TV Wall
            </button>
          )}

          <div
            className={`page-content ${
              location.pathname === '/' || location.pathname.startsWith('/camera/')
                ? 'vms-edge-page'
                : ''
            }`}
          >
            <Routes>
              <Route path="/" element={<Dashboard />} />
              <Route path="/camera/:id" element={<CameraView />} />
              <Route path="/playback" element={<Playback />} />
              <Route path="/events" element={<Events />} />
              <Route path="/faces" element={<FaceLibrary />} />
              <Route path="/settings" element={<SettingsPage />} />
            </Routes>
          </div>

          {!tvMode && (
            <nav className="mobile-bottom-nav" aria-label="Điều hướng di động">
              {navItems.map((item) => (
                <NavLink
                  key={item.path}
                  to={item.path}
                  end={item.path === '/'}
                  className={({ isActive }) => `mobile-bottom-item ${isActive ? 'active' : ''}`}
                >
                  <div className="mobile-bottom-icon-wrap">
                    <item.icon size={19} />
                    {item.path === '/events' && globalStats.eventsToday > 0 && (
                      <span className="mobile-bottom-badge">
                        {globalStats.eventsToday > 99 ? '99+' : globalStats.eventsToday}
                      </span>
                    )}
                  </div>
                  <span>{item.shortLabel}</span>
                </NavLink>
              ))}
            </nav>
          )}
        </div>
      </div>
    </AppContext.Provider>
  );
}
