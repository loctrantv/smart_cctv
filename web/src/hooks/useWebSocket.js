import { useState, useEffect, useRef, useCallback, useMemo } from 'react';

export function useWebSocket(token) {
  const [connected, setConnected] = useState(false);
  const wsRef = useRef(null);
  const listenersRef = useRef(new Map());

  useEffect(() => {
    if (!token) {
      setConnected(false);
      return;
    }

    const defaultWsUrl = `${window.location.protocol === 'https:' ? 'wss:' : 'ws:'}//${window.location.host}`;
    const wsBase = (import.meta.env.VITE_WS_URL || defaultWsUrl).replace(/\/+$/, '');
    const wsUrl = `${wsBase}/ws?token=${encodeURIComponent(token)}`;

    let unmounted = false;
    let reconnectTimer = null;

    function connect() {
      if (unmounted) return;
      const ws = new WebSocket(wsUrl);
      wsRef.current = ws;

      ws.onopen = () => {
        if (!unmounted) setConnected(true);
      };
      ws.onclose = () => {
        if (unmounted) return;
        setConnected(false);
        if (localStorage.getItem('smart_cctv_token')) {
          reconnectTimer = setTimeout(connect, 3000);
        }
      };
      ws.onerror = () => ws.close();
      ws.onmessage = (msg) => {
        try {
          const data = JSON.parse(msg.data);
          const listeners = listenersRef.current.get(data.type);
          if (listeners) listeners.forEach((fn) => fn(data));
          const allListeners = listenersRef.current.get('*');
          if (allListeners) allListeners.forEach((fn) => fn(data));
        } catch {}
      };
    }

    connect();
    return () => {
      unmounted = true;
      if (reconnectTimer) clearTimeout(reconnectTimer);
      if (wsRef.current) wsRef.current.close();
    };
  }, [token]);

  const on = useCallback((type, callback) => {
    if (!listenersRef.current.has(type)) {
      listenersRef.current.set(type, new Set());
    }
    listenersRef.current.get(type).add(callback);
    return () => listenersRef.current.get(type)?.delete(callback);
  }, []);

  // Messages arrive many times per second: they go to the listeners only, and the returned object
  // stays the same, so that they neither re-render the app nor make it subscribe again
  return useMemo(() => ({ connected, on }), [connected, on]);
}
