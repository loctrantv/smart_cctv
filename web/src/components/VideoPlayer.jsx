import React, { useRef, useEffect, useState, useCallback } from 'react';
import {
  VideoOff,
  Volume2,
  VolumeX,
  Camera as CameraIcon,
  ZoomIn,
  ZoomOut,
  RotateCcw,
  RefreshCw,
  Columns,
  Rows,
  ArrowUpSquare,
  ArrowDownSquare,
  Scan,
} from 'lucide-react';
import { resolveStreamUrl } from '../utils/api';
import { captureRotatedFrame, getDisplayRatio } from '../utils/cameraView';
import { useApp } from '../App';

/**
 * VMS-grade VideoPlayer component with built-in support for Dual-Lens (8:9 stacked 2x16:9) cameras.
 * View Modes (`lensMode`):
 *   - 'stacked' : Original vertical 8:9 frame showing both Top (Lens 1) and Bottom (Lens 2)
 *   - 'split'   : Side-by-Side horizontal 2x16:9 (Top Lens on Left, Bottom Lens on Right) sharing 1 MediaStream
 *   - 'top'     : Crop & zoom Top Lens (0% - 50% Y) into a standard 16:9 viewport
 *   - 'bottom'  : Crop & zoom Bottom Lens (50% - 100% Y) into a standard 16:9 viewport
 * Cameras with `lensType="single"` ignore `lensMode` and always show their whole frame.
 * `rotation` (clockwise degrees) is applied to the video before any lens cropping.
 */
export default function VideoPlayer({
  cameraId,
  streamId,
  streams,
  cameraName = '',
  lensType = 'dual',
  rotation = 0,
  autoPlay = true,
  muted: initialMuted = true,
  compact = false,
  lensMode: controlledLensMode,
  onLensModeChange,
  defaultLensMode = 'stacked',
  showOsd = true,
  showControls = true,
  lockStacked = false, // Used when drawing AI detection zones on raw 8:9 coordinates
  onAspectRatioChange,
  onHudVisibilityChange,
  autoHideMs = 10000,
}) {
  const { ws, hlsEnabled = false } = useApp() || {};
  const videoRef = useRef(null);
  const secondaryVideoRef = useRef(null);
  const pcRef = useRef(null);
  const hlsRef = useRef(null);
  const mediaStreamRef = useRef(null);
  const firstFrameReceivedRef = useRef(false);

  const webrtcStreamPath = streams?.webrtc || '';
  const hlsStreamPath = streams?.hls || '';

  const [mode, setMode] = useState('webrtc'); // webrtc | hls | error
  const [connected, setConnected] = useState(false);
  const [retryKey, setRetryKey] = useState(0);
  const [isMuted, setIsMuted] = useState(initialMuted);
  const [videoMeta, setVideoMeta] = useState({
    width: 0,
    height: 0,
    isDualLens: true,
    dualOrientation: 'vertical', // 'vertical' (8:9) | 'horizontal' (32:9)
  });
  const [showAiBoxes, setShowAiBoxes] = useState(true);
  const [liveBoxes, setLiveBoxes] = useState([]);
  const [hudVisible, setHudVisible] = useState(true);
  const hudTimerRef = useRef(null);
  const lastMoveRef = useRef(0);
  const onHudVisibilityChangeRef = useRef(onHudVisibilityChange);
  onHudVisibilityChangeRef.current = onHudVisibilityChange;

  const revealHud = useCallback(() => {
    setHudVisible(true);
    if (onHudVisibilityChangeRef.current) onHudVisibilityChangeRef.current(true);
    if (hudTimerRef.current) clearTimeout(hudTimerRef.current);
    if (autoHideMs > 0) {
      hudTimerRef.current = setTimeout(() => {
        setHudVisible(false);
        if (onHudVisibilityChangeRef.current) onHudVisibilityChangeRef.current(false);
      }, autoHideMs);
    }
  }, [autoHideMs]);

  useEffect(() => {
    revealHud();
    return () => {
      if (hudTimerRef.current) clearTimeout(hudTimerRef.current);
    };
  }, [revealHud]);

  const handleRootMouseMove = (e) => {
    handlePanMouseMove(e);
    const now = Date.now();
    if (now - lastMoveRef.current > 400 || !hudVisible) {
      lastMoveRef.current = now;
      revealHud();
    }
  };

  // Subscribe to real-time WebSocket AI bounding boxes (`ai_detections` and `detection_event`)
  useEffect(() => {
    if (!ws) return;
    let clearTimer = null;

    const scheduleClear = () => {
      if (clearTimer) clearTimeout(clearTimer);
      clearTimer = setTimeout(() => setLiveBoxes([]), 4500);
    };

    const unsub1 = ws.on('ai_detections', (payload) => {
      if (cameraId && payload.camera_id !== cameraId) return;
      if (Array.isArray(payload.boxes)) {
        setLiveBoxes(payload.boxes);
        scheduleClear();
      }
    });

    const unsub2 = ws.on('detection_event', (payload) => {
      const evt = payload?.event;
      if (!evt) return;
      if (cameraId && evt.camera_id !== cameraId) return;
      if (evt.bbox_w > 0.01 && evt.bbox_h > 0.01) {
        setLiveBoxes([
          {
            type: evt.type,
            label: evt.label,
            confidence: evt.confidence,
            x: evt.bbox_x,
            y: evt.bbox_y,
            w: evt.bbox_w,
            h: evt.bbox_h,
          },
        ]);
        scheduleClear();
      }
    });

    return () => {
      if (clearTimer) clearTimeout(clearTimer);
      unsub1();
      unsub2();
    };
  }, [ws, cameraId]);

  // Uncontrolled or controlled lensMode
  const [internalLensMode, setInternalLensMode] = useState(defaultLensMode);
  const isSingle = lensType === 'single';
  const activeLensMode = isSingle
    ? 'single'
    : lockStacked
    ? 'stacked'
    : controlledLensMode !== undefined
    ? controlledLensMode
    : internalLensMode;

  const setLensMode = (nextMode) => {
    if (lockStacked) return;
    setInternalLensMode(nextMode);
    if (onLensModeChange) onLensModeChange(nextMode);
    // Reset digital zoom when switching lens mode
    setZoom(1);
    setPan({ x: 0, y: 0 });
  };

  // Digital Zoom & Pan state
  const [zoom, setZoom] = useState(1);
  const [pan, setPan] = useState({ x: 0, y: 0 });
  const isPanningRef = useRef(false);
  const panStartRef = useRef({ x: 0, y: 0 });

  useEffect(() => {
    setIsMuted(initialMuted);
  }, [initialMuted]);

  // Re-attach live WebRTC MediaStream or HLS instance whenever lensMode remounts <video> elements
  const syncVideos = useCallback(() => {
    const primary = videoRef.current;
    const secondary = secondaryVideoRef.current;

    if (mediaStreamRef.current) {
      if (primary && primary.srcObject !== mediaStreamRef.current) {
        primary.srcObject = mediaStreamRef.current;
        primary.play().catch(() => {});
      }
      if (activeLensMode === 'split' && secondary && secondary.srcObject !== mediaStreamRef.current) {
        secondary.srcObject = mediaStreamRef.current;
        secondary.play().catch(() => {});
      }
      return;
    }

    // HLS mode: re-attach hls.js instance to the newly mounted primary <video>
    if (hlsRef.current && primary) {
      if (hlsRef.current.media !== primary) {
        try {
          hlsRef.current.detachMedia();
          hlsRef.current.attachMedia(primary);
          primary.play().catch(() => {});
        } catch {}
      }
      if (activeLensMode === 'split' && secondary) {
        try {
          const captured =
            typeof primary.captureStream === 'function'
              ? primary.captureStream()
              : typeof primary.mozCaptureStream === 'function'
              ? primary.mozCaptureStream()
              : null;
          if (captured && secondary.srcObject !== captured) {
            secondary.srcObject = captured;
            secondary.play().catch(() => {});
          }
        } catch {}
      }
      return;
    }

    // Native Safari HLS fallback
    if (mode === 'hls' && hlsStreamPath && primary) {
      const hlsUrl = resolveStreamUrl(hlsStreamPath);
      if (!primary.src) {
        primary.src = hlsUrl;
        primary.play().catch(() => {});
      }
      if (activeLensMode === 'split' && secondary && !secondary.src) {
        secondary.src = hlsUrl;
        secondary.play().catch(() => {});
      }
    }
  }, [activeLensMode, mode, hlsStreamPath]);

  useEffect(() => {
    syncVideos();
    // Schedule one more sync tick after HLS media attaches so captureStream() has active tracks
    const t = setTimeout(syncVideos, 250);
    return () => clearTimeout(t);
  }, [activeLensMode, connected, syncVideos]);

  const handleLoadedMetadata = (e) => {
    const video = e.target;
    if (video.videoWidth && video.videoHeight) {
      firstFrameReceivedRef.current = true;
      setConnected(true);
      const ratio = video.videoWidth / video.videoHeight;
      // Dual-lens cameras stack two 16:9 frames vertically (ratio < 1.15) or horizontally (ratio > 2.6)
      const isHorizontalDual = ratio > 2.6;
      const isVerticalDual = ratio < 1.15;
      setVideoMeta({
        width: video.videoWidth,
        height: video.videoHeight,
        isDualLens: isVerticalDual || isHorizontalDual,
        dualOrientation: isHorizontalDual ? 'horizontal' : 'vertical',
      });
    }
    syncVideos();
  };

  // Ratio of the frame as displayed; also re-reported when the rotation is changed live
  const displayRatio =
    videoMeta.width > 0 ? getDisplayRatio(videoMeta.width, videoMeta.height, rotation) : null;
  useEffect(() => {
    if (displayRatio && onAspectRatioChange) onAspectRatioChange(displayRatio);
  }, [displayRatio, onAspectRatioChange]);

  // If user disables HLS globally, immediately switch back to WebRTC
  useEffect(() => {
    if (!hlsEnabled && mode === 'hls') {
      setMode('webrtc');
    }
  }, [hlsEnabled, mode]);

  useEffect(() => {
    if (!webrtcStreamPath || !streamId) return;

    let cancelled = false;
    firstFrameReceivedRef.current = false;
    let fallbackTimer = null;
    setConnected(false);

    const handleWebRtcFailure = (reason) => {
      if (cancelled || firstFrameReceivedRef.current) return;
      if (pcRef.current) {
        try {
          pcRef.current.close();
        } catch {}
        pcRef.current = null;
      }
      setConnected(false);

      if (hlsEnabled && hlsStreamPath) {
        console.warn(`[VideoPlayer] Switching ${streamId} to HLS fallback (${reason})`);
        setMode('hls');
      } else {
        console.warn(`[VideoPlayer] WebRTC failed for ${streamId} (${reason}), HLS disabled`);
        setMode('error');
      }
    };

    async function connectWebRTC() {
      try {
        const pc = new RTCPeerConnection({
          iceServers: [{ urls: 'stun:stun.l.google.com:19302' }],
        });
        pcRef.current = pc;

        pc.addTransceiver('video', { direction: 'recvonly' });
        pc.addTransceiver('audio', { direction: 'recvonly' });

        pc.ontrack = (event) => {
          const stream =
            (event.streams && event.streams[0]) ||
            (event.track ? new MediaStream([event.track]) : null);
          if (stream) {
            mediaStreamRef.current = stream;
            if (videoRef.current && videoRef.current.srcObject !== stream) {
              videoRef.current.srcObject = stream;
              videoRef.current.play().catch(() => {});
            }
            if (secondaryVideoRef.current && secondaryVideoRef.current.srcObject !== stream) {
              secondaryVideoRef.current.srcObject = stream;
              secondaryVideoRef.current.play().catch(() => {});
            }
          }
        };

        pc.oniceconnectionstatechange = () => {
          const state = pc.iceConnectionState;
          if (state === 'failed' || state === 'disconnected' || state === 'closed') {
            handleWebRtcFailure(`ICE ${state}`);
          }
        };

        pc.onconnectionstatechange = () => {
          const state = pc.connectionState;
          if (state === 'failed' || state === 'disconnected') {
            handleWebRtcFailure(`PeerConnection ${state}`);
          }
        };

        // Watchdog: If WebRTC SDP handshake succeeds (200 OK) but media fails to decode any frame,
        // either fall back to HLS (if enabled) or show reconnect button (WebRTC-only mode).
        fallbackTimer = setTimeout(() => {
          const v = videoRef.current;
          if (!v || !v.videoWidth || v.readyState < 2) {
            handleWebRtcFailure('No decoded video frame within timeout');
          }
        }, hlsEnabled ? 6000 : 10000);

        const offer = await pc.createOffer();
        await pc.setLocalDescription(offer);

        await new Promise((resolve) => {
          if (pc.iceGatheringState === 'complete') {
            resolve();
          } else {
            const check = () => {
              if (pc.iceGatheringState === 'complete') {
                pc.removeEventListener('icegatheringstatechange', check);
                resolve();
              }
            };
            pc.addEventListener('icegatheringstatechange', check);
            setTimeout(resolve, 2500);
          }
        });

        if (cancelled) return;

        const token = localStorage.getItem('smart_cctv_token');
        const headers = { 'Content-Type': 'application/sdp' };
        if (token) {
          headers.Authorization = `Bearer ${token}`;
        }

        const response = await fetch(resolveStreamUrl(webrtcStreamPath), {
          method: 'POST',
          headers,
          credentials: 'include',
          body: pc.localDescription.sdp,
        });

        if (!response.ok) throw new Error('WebRTC handshake failed');

        const sdp = await response.text();
        await pc.setRemoteDescription(
          new RTCSessionDescription({
            type: 'answer',
            sdp,
          })
        );
      } catch (err) {
        handleWebRtcFailure(err.message);
      }
    }

    async function connectHLS() {
      try {
        mediaStreamRef.current = null;
        if (videoRef.current && videoRef.current.srcObject) {
          videoRef.current.srcObject = null;
        }
        if (secondaryVideoRef.current && secondaryVideoRef.current.srcObject) {
          secondaryVideoRef.current.srcObject = null;
        }

        const Hls = (await import('hls.js')).default;
        const hlsUrl = resolveStreamUrl(hlsStreamPath);

        if (!Hls.isSupported()) {
          if (videoRef.current?.canPlayType('application/vnd.apple.mpegurl')) {
            videoRef.current.src = hlsUrl;
            if (autoPlay) videoRef.current.play().catch(() => {});
            return;
          }
          throw new Error('HLS not supported');
        }

        const token = localStorage.getItem('smart_cctv_token');
        const hls = new Hls({
          enableWorker: true,
          lowLatencyMode: true,
          maxBufferLength: 5,
          maxMaxBufferLength: 10,
          xhrSetup: (xhr) => {
            xhr.withCredentials = true;
            if (token) {
              xhr.setRequestHeader('Authorization', `Bearer ${token}`);
            }
          },
        });
        hlsRef.current = hls;

        hls.loadSource(hlsUrl);
        if (videoRef.current) {
          hls.attachMedia(videoRef.current);
        }

        hls.on(Hls.Events.MANIFEST_PARSED, () => {
          if (autoPlay && videoRef.current) videoRef.current.play().catch(() => {});
        });

        hls.on(Hls.Events.ERROR, (event, data) => {
          if (data.fatal) {
            console.error('[VideoPlayer] HLS fatal error:', data.details);
            if (!cancelled) setMode('error');
          }
        });

        return () => {
          if (hlsRef.current === hls) hlsRef.current = null;
          hls.destroy();
        };
      } catch (err) {
        console.error('[VideoPlayer] HLS failed:', err.message);
        if (!cancelled) setMode('error');
      }
    }

    let hlsCleanup = null;
    if (mode === 'webrtc') {
      connectWebRTC();
    } else if (mode === 'hls' && hlsEnabled && hlsStreamPath) {
      connectHLS().then((cleanup) => {
        hlsCleanup = cleanup;
      });
    }

    return () => {
      cancelled = true;
      if (fallbackTimer) clearTimeout(fallbackTimer);
      if (typeof hlsCleanup === 'function') hlsCleanup();
      mediaStreamRef.current = null;
      if (pcRef.current) {
        pcRef.current.close();
        pcRef.current = null;
      }
    };
  }, [streamId, webrtcStreamPath, hlsStreamPath, mode, autoPlay, retryKey, hlsEnabled]);

  // Instant Frame Snapshot to PNG (respects active lens mode: full 8:9, top lens, or bottom lens)
  const handleSnapshot = (e) => {
    e.stopPropagation();
    const video = videoRef.current;
    if (!video || !video.videoWidth || !video.videoHeight) return;

    const canvas = document.createElement('canvas');
    const ctx = canvas.getContext('2d');
    const frame = captureRotatedFrame(video, rotation);
    const vw = frame.width;
    const vh = frame.height;

    if (activeLensMode === 'top') {
      canvas.width = vw;
      canvas.height = Math.floor(vh / 2);
      ctx.drawImage(frame, 0, 0, vw, Math.floor(vh / 2), 0, 0, canvas.width, canvas.height);
    } else if (activeLensMode === 'bottom') {
      canvas.width = vw;
      canvas.height = Math.floor(vh / 2);
      ctx.drawImage(
        frame,
        0,
        Math.floor(vh / 2),
        vw,
        Math.floor(vh / 2),
        0,
        0,
        canvas.width,
        canvas.height
      );
    } else if (activeLensMode === 'split') {
      // Export side-by-side 32:9 composite
      const halfH = Math.floor(vh / 2);
      canvas.width = vw * 2;
      canvas.height = halfH;
      ctx.drawImage(frame, 0, 0, vw, halfH, 0, 0, vw, halfH);
      ctx.drawImage(frame, 0, halfH, vw, halfH, vw, 0, vw, halfH);
    } else {
      canvas.width = vw;
      canvas.height = vh;
      ctx.drawImage(frame, 0, 0, vw, vh);
    }

    // Watermark timestamp
    const stamp = new Date().toLocaleString('vi-VN');
    ctx.fillStyle = 'rgba(0, 0, 0, 0.6)';
    ctx.fillRect(12, canvas.height - 38, 360, 28);
    ctx.fillStyle = '#00d4ff';
    ctx.font = 'bold 14px monospace';
    ctx.fillText(`${cameraName || streamId} • ${stamp}`, 20, canvas.height - 19);

    const link = document.createElement('a');
    link.download = `snapshot_${streamId}_${activeLensMode}_${Date.now()}.png`;
    link.href = canvas.toDataURL('image/png');
    link.click();
  };

  const handleToggleMute = (e) => {
    e.stopPropagation();
    setIsMuted((prev) => !prev);
  };

  const handleRetry = (e) => {
    e.stopPropagation();
    setMode('webrtc');
    setRetryKey((k) => k + 1);
  };

  const handleZoomChange = (e, delta) => {
    e.stopPropagation();
    setZoom((prev) => {
      const next = Math.max(1, Math.min(5, Number((prev + delta).toFixed(1))));
      if (next === 1) setPan({ x: 0, y: 0 });
      return next;
    });
  };

  const handleWheelZoom = (e) => {
    if (compact || lockStacked) return;
    if (!e.ctrlKey && zoom === 1) return;
    e.preventDefault();
    const delta = e.deltaY < 0 ? 0.25 : -0.25;
    setZoom((prev) => {
      const next = Math.max(1, Math.min(5, Number((prev + delta).toFixed(2))));
      if (next === 1) setPan({ x: 0, y: 0 });
      return next;
    });
  };

  const handlePanMouseDown = (e) => {
    if (zoom <= 1 || lockStacked) return;
    e.stopPropagation();
    isPanningRef.current = true;
    panStartRef.current = { x: e.clientX - pan.x, y: e.clientY - pan.y };
  };

  const handlePanMouseMove = (e) => {
    if (!isPanningRef.current || zoom <= 1) return;
    e.stopPropagation();
    const maxOffset = (zoom - 1) * 180;
    const nx = Math.max(-maxOffset, Math.min(maxOffset, e.clientX - panStartRef.current.x));
    const ny = Math.max(-maxOffset, Math.min(maxOffset, e.clientY - panStartRef.current.y));
    setPan({ x: nx, y: ny });
  };

  const handlePanMouseUp = () => {
    isPanningRef.current = false;
  };

  if (!streams) {
    return (
      <div className="vms-player-root">
        <div className="video-placeholder">
          <VideoOff size={compact ? 20 : 32} />
          {!compact && <p>Không có luồng camera</p>}
        </div>
      </div>
    );
  }

  if (mode === 'error') {
    return (
      <div className="vms-player-root">
        <div className="video-placeholder">
          <VideoOff size={compact ? 22 : 32} style={{ color: 'var(--danger)' }} />
          <p className="text-xs">Mất tín hiệu camera</p>
          <button type="button" className="vms-retry-btn" onClick={handleRetry}>
            <RefreshCw size={12} /> Kết nối lại
          </button>
        </div>
      </div>
    );
  }

  const zoomTransform =
    zoom > 1
      ? `scale(${zoom}) translate(${pan.x / zoom}px, ${pan.y / zoom}px)`
      : undefined;

  const renderLiveAiBoxes = (targetView) => {
    if (!showAiBoxes || !liveBoxes || liveBoxes.length === 0) return null;
    // targetView: 'stacked' / 'single' (full 0..1 Y), 'top' (0..0.5 Y mapped to 0..1), 'bottom' (0.5..1.0 Y mapped to 0..1)
    return liveBoxes
      .map((b, idx) => {
        if (!b || !b.w || !b.h) return null;
        let rx = b.x;
        let ry = b.y;
        let rw = b.w;
        let rh = b.h;

        if (targetView === 'top') {
          if (b.y + b.h * 0.5 > 0.52) return null; // Belongs to bottom lens
          ry = b.y * 2;
          rh = b.h * 2;
        } else if (targetView === 'bottom') {
          if (b.y + b.h * 0.5 < 0.48) return null; // Belongs to top lens
          ry = (b.y - 0.5) * 2;
          rh = b.h * 2;
        }

        const pctX = Math.max(0, Math.min(98, rx * 100));
        const pctY = Math.max(0, Math.min(98, ry * 100));
        const pctW = Math.max(2, Math.min(100 - pctX, rw * 100));
        const pctH = Math.max(2, Math.min(100 - pctY, rh * 100));

        return (
          <div
            key={b.track_id ? `${b.type || 'motion'}-${b.track_id}` : idx}
            className={`vms-live-ai-box type-${b.type || 'person'}`}
            style={{
              left: `${pctX}%`,
              top: `${pctY}%`,
              width: `${pctW}%`,
              height: `${pctH}%`,
            }}
          >
            <span className="vms-live-ai-label">
              {b.label || b.type}{' '}
              {b.confidence ? `${Math.round(b.confidence * 100)}%` : ''}
            </span>
          </div>
        );
      })
      .filter(Boolean);
  };

  return (
    <div
      className={`vms-player-root lens-mode-${activeLensMode} rot-${rotation} ${zoom > 1 ? 'is-zoomed' : ''} ${
        hudVisible ? 'hud-visible' : 'hud-hidden'
      }`}
      style={displayRatio ? { '--vms-frame-ar': displayRatio } : undefined}
      onWheel={handleWheelZoom}
      onMouseEnter={revealHud}
      onMouseMove={handleRootMouseMove}
      onClick={revealHud}
      onTouchStart={revealHud}
      onMouseDown={handlePanMouseDown}
      onMouseUp={handlePanMouseUp}
      onMouseLeave={handlePanMouseUp}
    >
      {/* Top-Right Technical OSD Badge (Clickable Protocol Toggle + Resolution) */}
      {showOsd && connected && (
        <div className="vms-osd-tech" style={{ pointerEvents: 'auto' }}>
          <button
            type="button"
            className={`vms-proto-tag ${mode}`}
            style={{ cursor: 'pointer' }}
            onClick={(e) => {
              e.stopPropagation();
              if (hlsEnabled) {
                setMode((prev) => (prev === 'webrtc' ? 'hls' : 'webrtc'));
              } else {
                handleRetry(e);
              }
            }}
            title={
              hlsEnabled
                ? 'Nhấn để chuyển đổi giữa WebRTC và HLS'
                : 'Chỉ dùng WebRTC — Nhấn để làm mới kết nối WebRTC'
            }
          >
            {hlsEnabled ? `${mode.toUpperCase()} ⇄` : 'WEBRTC'}
          </button>
          {videoMeta.width > 0 && (
            <span className="vms-res-tag">
              {videoMeta.width}×{videoMeta.height}
            </span>
          )}
          {zoom > 1 && <span className="vms-zoom-tag">{zoom.toFixed(1)}x</span>}
        </div>
      )}

      {/* Viewport Rendering */}
      {isSingle ? (
        <div
          className="vms-single-frame-stage"
          style={{ transform: zoomTransform, transformOrigin: 'center center' }}
        >
          <div className="vms-single-frame">
            <video
              ref={videoRef}
              autoPlay={autoPlay}
              muted={isMuted}
              playsInline
              onLoadedMetadata={handleLoadedMetadata}
            />
            {renderLiveAiBoxes('single')}
          </div>
        </div>
      ) : activeLensMode === 'split' ? (
        <div
          className="vms-dual-split-grid"
          style={{ transform: zoomTransform, transformOrigin: 'center center' }}
        >
          {/* Left Pane: Lens 1 (Top 0-50% Y or Left 0-50% X) */}
          <div className="vms-split-pane">
            <span className="vms-lens-tag">MẮT 1</span>
            <div
              className={`vms-crop-box ${
                videoMeta.dualOrientation === 'horizontal' ? 'crop-left' : 'crop-top'
              }`}
            >
              <video
                ref={videoRef}
                autoPlay={autoPlay}
                muted={isMuted}
                playsInline
                onLoadedMetadata={handleLoadedMetadata}
              />
              {renderLiveAiBoxes('top')}
            </div>
          </div>

          {/* Right Pane: Lens 2 (Bottom 50-100% Y or Right 50-100% X) */}
          <div className="vms-split-pane">
            <span className="vms-lens-tag">MẮT 2</span>
            <div
              className={`vms-crop-box ${
                videoMeta.dualOrientation === 'horizontal' ? 'crop-right' : 'crop-bottom'
              }`}
            >
              <video
                ref={secondaryVideoRef}
                autoPlay={autoPlay}
                muted
                playsInline
              />
              {renderLiveAiBoxes('bottom')}
            </div>
          </div>
        </div>
      ) : activeLensMode === 'top' || activeLensMode === 'bottom' ? (
        <div
          className="vms-single-lens-stage"
          style={{ transform: zoomTransform, transformOrigin: 'center center' }}
        >
          <span className="vms-lens-tag">
            {activeLensMode === 'top' ? 'MẮT 1 (16:9)' : 'MẮT 2 (16:9)'}
          </span>
          <div
            className={`vms-crop-box ${
              videoMeta.dualOrientation === 'horizontal'
                ? activeLensMode === 'top'
                  ? 'crop-left'
                  : 'crop-right'
                : activeLensMode === 'top'
                ? 'crop-top'
                : 'crop-bottom'
            }`}
          >
            <video
              ref={videoRef}
              autoPlay={autoPlay}
              muted={isMuted}
              playsInline
              onLoadedMetadata={handleLoadedMetadata}
            />
            {renderLiveAiBoxes(activeLensMode)}
          </div>
        </div>
      ) : (
        /* Default 'stacked' mode: Full 8:9 dual frame */
        <div
          className="vms-stacked-stage"
          style={{ transform: zoomTransform, transformOrigin: 'center center' }}
        >
          <video
            ref={videoRef}
            autoPlay={autoPlay}
            muted={isMuted}
            playsInline
            onLoadedMetadata={handleLoadedMetadata}
          />
          {renderLiveAiBoxes('stacked')}
          {videoMeta.isDualLens && connected && (
            <div className="vms-dual-divider" title="Ranh giới 2 khung hình 16:9 (50%)" />
          )}
        </div>
      )}

      {/* Floating Bottom-Left Lens Switcher & Quick Media Controls */}
      {showControls && !lockStacked && (
        <div className="vms-player-hud-bar" onClick={(e) => e.stopPropagation()}>
          {/* 4 Dual-Lens Mode Buttons */}
          {!isSingle && (
            <div className="vms-lens-switcher" title="Chế độ hiển thị Camera 2 mắt">
              <button
                type="button"
                className={`vms-hud-btn ${activeLensMode === 'stacked' ? 'active' : ''}`}
                onClick={() => setLensMode('stacked')}
                title="Kép Dọc (Xem cả 2 mắt trên/dưới 8:9)"
              >
                <Rows size={13} />
                {!compact && (
                  <>
                    <span className="hud-lbl-full">2 Mắt Dọc</span>
                    <span className="hud-lbl-short">Dọc</span>
                  </>
                )}
              </button>
              <button
                type="button"
                className={`vms-hud-btn ${activeLensMode === 'split' ? 'active' : ''}`}
                onClick={() => setLensMode('split')}
                title="Tách Ngang (Mắt trên bên trái, Mắt dưới bên phải - 2x16:9)"
              >
                <Columns size={13} />
                {!compact && (
                  <>
                    <span className="hud-lbl-full">Tách Ngang</span>
                    <span className="hud-lbl-short">Ngang</span>
                  </>
                )}
              </button>
              <button
                type="button"
                className={`vms-hud-btn ${activeLensMode === 'top' ? 'active' : ''}`}
                onClick={() => setLensMode('top')}
                title="Chỉ xem Mắt 1 (Khung trên 16:9)"
              >
                <ArrowUpSquare size={13} />
                <span className="hud-lbl-full">Mắt 1</span>
                <span className="hud-lbl-short">M1</span>
              </button>
              <button
                type="button"
                className={`vms-hud-btn ${activeLensMode === 'bottom' ? 'active' : ''}`}
                onClick={() => setLensMode('bottom')}
                title="Chỉ xem Mắt 2 (Khung dưới 16:9)"
              >
                <ArrowDownSquare size={13} />
                <span className="hud-lbl-full">Mắt 2</span>
                <span className="hud-lbl-short">M2</span>
              </button>
            </div>
          )}

          {/* Audio, Live AI Bounding Box HUD Toggle, Snapshot & Digital Zoom Controls */}
          <div className="vms-media-tools">
            <button
              type="button"
              className={`vms-hud-icon-btn ${showAiBoxes ? 'active' : ''}`}
              onClick={(e) => {
                e.stopPropagation();
                setShowAiBoxes((prev) => !prev);
              }}
              title={showAiBoxes ? 'Đang bật hiển thị khung nhận diện AI trên Live Stream' : 'Bật hiển thị khung nhận diện AI trên Live Stream'}
            >
              <Scan size={13} />
            </button>

            <button
              type="button"
              className={`vms-hud-icon-btn ${!isMuted ? 'active' : ''}`}
              onClick={handleToggleMute}
              title={isMuted ? 'Bật âm thanh' : 'Tắt âm thanh'}
            >
              {isMuted ? <VolumeX size={13} /> : <Volume2 size={13} />}
            </button>

            <button
              type="button"
              className="vms-hud-icon-btn"
              onClick={handleSnapshot}
              title="Chụp ảnh nhanh (Lưu PNG)"
            >
              <CameraIcon size={13} />
            </button>

            {!compact && (
              <>
                <button
                  type="button"
                  className="vms-hud-icon-btn"
                  onClick={(e) => handleZoomChange(e, 0.5)}
                  title="Phóng to kỹ thuật số (Digital Zoom In)"
                >
                  <ZoomIn size={13} />
                </button>
                {zoom > 1 && (
                  <>
                    <button
                      type="button"
                      className="vms-hud-icon-btn"
                      onClick={(e) => handleZoomChange(e, -0.5)}
                      title="Thu nhỏ (Zoom Out)"
                    >
                      <ZoomOut size={13} />
                    </button>
                    <button
                      type="button"
                      className="vms-hud-icon-btn"
                      onClick={(e) => {
                        e.stopPropagation();
                        setZoom(1);
                        setPan({ x: 0, y: 0 });
                      }}
                      title="Khôi phục góc nhìn 1.0x"
                    >
                      <RotateCcw size={13} />
                    </button>
                  </>
                )}
              </>
            )}
          </div>
        </div>
      )}

      {/* Connecting State Overlay */}
      {!connected && (
        <div
          className="video-placeholder"
          style={{
            position: 'absolute',
            inset: 0,
            background: 'rgba(6, 7, 12, 0.85)',
            zIndex: 5,
          }}
        >
          <div className="status-dot" />
          <p className="text-xs text-mono">ĐANG KẾT NỐI LUỒNG...</p>
        </div>
      )}
    </div>
  );
}
