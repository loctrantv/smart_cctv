import axios from 'axios';

const API_HOST = (import.meta.env.VITE_API_URL || '').replace(/\/+$/, '');
const API_BASE = `${API_HOST}/api`;

const api = axios.create({
  baseURL: API_BASE,
  timeout: 10000,
  withCredentials: true, // Send HttpOnly smart_cctv_session cookie automatically
});

// Request interceptor to also attach Authorization header if token exists
api.interceptors.request.use(
  (config) => {
    const token = localStorage.getItem('smart_cctv_token');
    if (token) {
      config.headers.Authorization = `Bearer ${token}`;
    }
    return config;
  },
  (error) => Promise.reject(error)
);

// Response interceptor to clear auth on 401 Unauthorized responses
api.interceptors.response.use(
  (response) => response,
  (error) => {
    if (error.response && error.response.status === 401) {
      const reqUrl = error.config?.url || '';
      if (!reqUrl.includes('/auth/login') && !reqUrl.includes('/auth/password')) {
        localStorage.removeItem('smart_cctv_token');
        localStorage.removeItem('smart_cctv_user');
        window.location.reload();
      }
    }
    return Promise.reject(error);
  }
);

// Authentication
export const login = (username, password) =>
  api.post('/auth/login', { username, password }).then((r) => r.data);
export const logout = () => api.post('/auth/logout').then((r) => r.data);
export const verifyToken = () => api.get('/auth/verify').then((r) => r.data);
export const changePassword = (data) => api.put('/auth/password', data).then((r) => r.data);

// Helper to construct authenticated URLs for videos and images.
// Always includes ?token= fallback so <img> and <video> tags authenticate even if session logged in before HttpOnly cookie upgrade.
export const getMediaUrl = (mediaPath) => {
  const cleanPath = String(mediaPath || '').replace(/^\/+/, '');
  const token = localStorage.getItem('smart_cctv_token');
  const query = token ? `?token=${encodeURIComponent(token)}` : '';
  return `${API_HOST}/media/${cleanPath}${query}`;
};

export const resolveStreamUrl = (streamUrl) => {
  if (!streamUrl) return '';
  if (streamUrl.startsWith('http://') || streamUrl.startsWith('https://')) {
    return streamUrl;
  }
  return `${API_HOST}${streamUrl}`;
};

// Cameras
export const getCameras = () => api.get('/cameras').then((r) => r.data);
export const getCamera = (id) => api.get(`/cameras/${id}`).then((r) => r.data);
export const addCamera = (data) => api.post('/cameras', data).then((r) => r.data);
export const updateCamera = (id, data) => api.put(`/cameras/${id}`, data).then((r) => r.data);
export const deleteCamera = (id) => api.delete(`/cameras/${id}`).then((r) => r.data);
export const startRecording = (id) => api.post(`/cameras/${id}/record/start`).then((r) => r.data);
export const stopRecording = (id) => api.post(`/cameras/${id}/record/stop`).then((r) => r.data);

// Recordings
export const getRecordings = (params) => api.get('/recordings', { params }).then((r) => r.data);
export const getTimeline = (cameraId, date) =>
  api.get(`/recordings/timeline/${cameraId}`, { params: { date } }).then((r) => r.data);
export const getRecordingDates = (cameraId) =>
  api.get(`/recordings/dates/${cameraId}`).then((r) => r.data);
export const deleteRecording = (id) => api.delete(`/recordings/${id}`).then((r) => r.data);
export const getRecordingStreamUrl = (id) => {
  const token = localStorage.getItem('smart_cctv_token');
  const auth = token ? `&token=${encodeURIComponent(token)}` : '';
  // `v` is new each time, so that reopening an unfinished recording shows its latest part
  return `${API_BASE}/recordings/${id}/stream?v=${Date.now()}${auth}`;
};
export const getRecordingThumbUrl = (id) => {
  const token = localStorage.getItem('smart_cctv_token');
  const query = token ? `?token=${encodeURIComponent(token)}` : '';
  return `${API_BASE}/recordings/${id}/thumb${query}`;
};

// Events
export const getEvents = (params) => api.get('/events', { params }).then((r) => r.data);
export const getEventStats = (params) => api.get('/events/stats', { params }).then((r) => r.data);
export const deleteEvent = (id) => api.delete(`/events/${id}`).then((r) => r.data);
export const deleteEvents = (ids) => api.delete('/events', { data: { ids } }).then((r) => r.data);
export const cleanupEvents = (payload) =>
  api.delete('/events', { data: payload }).then((r) => r.data);

// Faces
export const getFaces = () => api.get('/faces').then((r) => r.data);
export const addFace = (formData) =>
  api
    .post('/faces', formData, { headers: { 'Content-Type': 'multipart/form-data' } })
    .then((r) => r.data);
export const updateFace = (id, formData) =>
  api
    .put(`/faces/${id}`, formData, { headers: { 'Content-Type': 'multipart/form-data' } })
    .then((r) => r.data);
export const deleteFace = (id) => api.delete(`/faces/${id}`).then((r) => r.data);

// System & AI Models
export const getSystemInfo = () => api.get('/system/info').then((r) => r.data);
export const getSettings = () => api.get('/system/settings').then((r) => r.data);
export const updateSettings = (data) => api.put('/system/settings', data).then((r) => r.data);
export const getAiModels = () => api.get('/system/models').then((r) => r.data);
export const downloadAiModel = (modelId) =>
  api.post(`/system/models/${encodeURIComponent(modelId)}/download`, {}, { timeout: 300000 }).then((r) => r.data);
export const getSystemLogs = (limit = 150) =>
  api.get('/system/logs', { params: { limit } }).then((r) => r.data);
export const clearSystemLogs = () => api.delete('/system/logs').then((r) => r.data);
export const runAiVideoTest = (formData) =>
  api
    .post('/system/ai-test', formData, {
      headers: { 'Content-Type': 'multipart/form-data' },
      timeout: 180000,
    })
    .then((r) => r.data);

export default api;
