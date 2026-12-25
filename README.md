# Smart CCTV (Native Node.js + go2rtc Docker)

> Hệ thống quản lý camera giám sát mã nguồn mở, chạy hoàn toàn **on-premise**, giao diện web responsive, tối ưu cho server tài nguyên thấp.
> Kiến trúc **Host Native (PM2)** kết hợp **`go2rtc` chạy trong Docker được cô lập nội bộ (`127.0.0.1`)**.

---

## Tính năng

| Tính năng | Mô tả |
|---|---|
| **Xem trực tiếp** | WebRTC độ trễ thấp, HLS fallback tự động (qua Proxy xác thực của Node.js) |
| **Ghi hình** | Liên tục hoặc theo sự kiện, stream copy (`-c:v copy`) — CPU ≈ 0%, tự phục hồi bản ghi khi mất điện |
| **Phát hiện chuyển động** | Snapshot analysis theo vùng quét tùy chọn (multi-zone), tự động quay video khi có chuyển động |
| **Phát hiện âm thanh** | Lắng nghe âm thanh bất thường trong khung giờ ban đêm (tùy chỉnh), tự động quay video |
| **Nhận dạng khuôn mặt** | Đăng ký khuôn mặt (kiểm tra định dạng ảnh Magic Bytes), nhận diện thời gian thực |
| **Xem lại** | Timeline 24h có minimap zoom, tua nhanh, tìm kiếm theo sự kiện |
| **Sự kiện** | Lịch sử toàn bộ sự kiện, lọc theo loại / camera, xóa hàng loạt |
| **Quản lý lưu trữ** | Tự động xóa file cũ theo dung lượng và số ngày lưu |
| **Bảo mật cao** | Băm mật khẩu `scrypt`, HttpOnly Session Cookie, Rate Limit chống Brute-force, ẩn mật khẩu RTSP, chống SSRF/Command Injection |
| **Hot-reload cài đặt** | Thay đổi cài đặt phát hiện chuyển động / âm thanh áp dụng ngay lập tức không cần restart |

---

## Kiến trúc Bảo mật

```
Browser (Desktop / Mobile)
  ├─ HTTPS / WSS (:3001) ──────► Node.js + Express (Chạy trực tiếp trên Host qua PM2)
  │                                ├─ Phục vụ tĩnh React SPA (web/dist)
  │                                ├─ Xác thực HttpOnly Cookie + JWT + Rate Limit
  │                                ├─ SQLite WAL (users, cameras, recordings, events, settings)
  │                                ├─ FFmpeg Native (recording, detection snapshots, audio RMS)
  │                                └─ Authenticated Proxy (/api/cameras/:id/webrtc, /hls, /snapshot)
  │                                      │
  │                                      ▼ (Chỉ kết nối nội bộ 127.0.0.1:1984 & 127.0.0.1:8554)
  └─ WebRTC Media (:8555) ────► Docker: go2rtc (RTSP proxy)
                                         └─ Camera RTSP streams
```

- **Chỉ `go2rtc` chạy trong Docker**: Cổng API (`1984`) và RTSP (`8554`) của `go2rtc` chỉ mở ở `127.0.0.1` trên máy chủ, ngăn chặn hoàn toàn việc người ngoài truy cập trái phép vào dashboard `go2rtc` hoặc lấy cắp mật khẩu RTSP của camera.
- **Node.js & FFmpeg chạy trực tiếp trên Host (quản lý qua PM2)**: Phục vụ đồng thời cả Frontend (`web/dist`) lẫn Backend API/WebSocket trên cùng một cổng (`3001`).

---

## Yêu cầu hệ thống

- **Node.js**: v20+ (khuyến nghị LTS)
- **FFmpeg**: Cài đặt trực tiếp trên máy chủ và có trong `PATH` (`sudo apt install ffmpeg` trên Ubuntu hoặc `winget install Gyan.FFmpeg` trên Windows)
- **Docker**: Chỉ dùng để chạy container `alexxit/go2rtc`
- **PM2**: `npm install -g pm2`

---

## Cài đặt & Triển khai (PM2 + Docker `go2rtc`)

### 1. Cấu hình biến môi trường

```bash
cp .env.example .env
```

Chỉnh sửa file `.env` ở thư mục gốc:

```env
PORT=3001
NODE_ENV=production

ADMIN_USERNAME=admin
ADMIN_PASSWORD=MatKhauManhCuaBan_2026!
JWT_SECRET=chuoi_ngau_nhien_64_ky_tu_hex_de_ky_token

GO2RTC_URL=http://127.0.0.1:1984
GO2RTC_RTSP_URL=rtsp://127.0.0.1:8554
```

### 2. Khởi chạy `go2rtc` bằng Docker

```bash
docker compose up -d
```

### 3. Cài đặt thư viện & Build giao diện Web

```bash
# Cài đặt & build Frontend (React -> web/dist)
cd web
npm install
npm run build

# Cài đặt Backend
cd ../server
npm install
cd ..
```

### 4. Khởi chạy với PM2

Từ thư mục gốc của dự án (nơi có sẵn file `ecosystem.config.js`):

```bash
pm2 start ecosystem.config.js
pm2 save
pm2 startup
```

Truy cập hệ thống tại: **`http://<server-ip>:3001`** (hoặc cấu hình Nginx/Cloudflare Tunnel trỏ vào `http://127.0.0.1:3001`).

> [!IMPORTANT]
> Sau khi đăng nhập lần đầu, hãy vào mục **Cài đặt → Bảo mật** trên giao diện Web để đổi mật khẩu quản trị. Mật khẩu sẽ được băm an toàn bằng thuật toán `scrypt` trong cơ sở dữ liệu SQLite.

### 5. Giảm tải CPU cho nhận diện AI (backend Rust)

- **Luồng phụ cho AI**: trong form thêm/sửa camera, nhập **RTSP luồng phụ** (sub-stream độ phân giải thấp của camera, cần cùng góc nhìn với luồng chính; hình bị nén sang tỷ lệ khác như 704×576 được tự kéo lại đúng tỷ lệ, và luồng phụ đã được camera xoay sẵn 90° cũng được nhận ra). AI đọc luồng phụ, còn xem trực tiếp và ghi hình vẫn dùng luồng chính. Nếu luồng phụ lỗi, AI tự chuyển sang luồng chính.
- **Chu kỳ quét**: chỉnh tại **Cài đặt → Phát hiện AI**, khuyến nghị `500` ms. Từ `2000` ms trở lên, FFmpeg chỉ giải mã keyframe nên nhẹ hơn nhưng phản hồi chậm hơn.
- YOLO chỉ chạy khi có chuyển động (riêng từng mắt với camera 2 mắt), kèm quét định kỳ 5–10 giây/lần.
- **Ghi hình theo sự kiện**: video tự kéo dài khi đối tượng còn trong khung hình, rồi ghi thêm khoảng thời gian đã cài. Video dài hơn thời lượng phân đoạn sẽ được tách sang file tiếp theo. Xe đứng yên quá 5 giây được coi là đang đỗ: không tạo sự kiện và không kéo dài video cho đến khi chạy đi (cảnh báo lảng vảng chỉ báo một lần). "Người" hoặc "động vật" không hề nhúc nhích trong 60 giây (10 giây nếu nằm trên xe đang đỗ, ví dụ nón bảo hiểm trên xe máy) cũng không tạo sự kiện.
- **Khung nhận dạng khớp với hình**: AI cần thời gian xử lý, nên trình duyệt giữ hình WebRTC lại đúng bằng khoảng đó (tối đa 2 giây, chỉ ở camera đang có khung). Cần xem hình tức thời thì tắt nút hiện khung AI trên video.

> Backend Node.js (`server/`) chưa hỗ trợ các tính năng này; nếu dùng nó, hãy giữ chu kỳ quét khoảng `3000` ms.

### 6. Vùng giám sát & loại nhận diện theo từng camera (backend Rust)

Mở camera → **Vùng & AI**:

- **Cần phát hiện gì**: dùng cài đặt chung, hoặc chọn riêng cho camera đó. Người, phương tiện và động vật là một lựa chọn chung (cùng model YOLO); Khuôn mặt và Biển số bật riêng vì dùng thêm model; Chuyển động không cần model.
- **Lưu video khi phát hiện**: áp dụng cho cả đối tượng AI lẫn chuyển động; chọn riêng cho từng camera hoặc theo công tắc chung trong **Cài đặt → Phát hiện AI**.
- **Ghi trước khi phát hiện**: camera có lưu video sự kiện giữ sẵn 10 giây gần nhất trong RAM (0–15 giây, chỉnh trong **Cài đặt → Phát hiện AI**) và ghép vào đầu video. Video được sao chép, không giải mã, nên hầu như không tốn CPU.
- **Chuyển động liên tục tối thiểu**: cùng một vật phải di chuyển liên tục 1 giây (chỉnh được) mới báo và quay video. Vật chỉ lay tại chỗ (cành cây), vệt đèn xe và bóng đổ được bỏ qua.
- **AI và chuyển động độc lập**: bật được cùng lúc, mỗi bên có giãn cách chống spam riêng. Chuyển động của đối tượng AI đã nhận ra không báo lặp lại. AI luôn chạy cả ngày.
- **Khung giờ báo chuyển động**: chọn chung trong Cài đặt hoặc riêng cho từng camera, có thể qua đêm (ví dụ `18:00`–`06:00`), theo giờ của máy chủ (kiểm tra bằng `timedatectl`). Ngoài khung giờ, camera chỉ bật Chuyển động sẽ ngừng giải mã luồng.
- **Vùng giám sát**: vẽ chữ nhật hoặc đa giác (tối đa 24 góc), sau đó kéo để dời, chỉnh, thêm hoặc xóa góc. `Ctrl+Z` hoàn tác, `Delete` xóa, `Esc` hủy.
- **Camera nhìn đường xa hoặc tối**: bật **Báo chuyển động** với độ nhạy **Cao** rồi vẽ vùng sát mặt đường. Nếu tắt Nhận dạng AI thì không chạy YOLO nên rất nhẹ. Vật ở xa cần nhiều điểm ảnh, vì vậy nên dùng luồng chính hoặc luồng phụ độ phân giải cao. Dải 5–6% sát mép trên/dưới (nơi camera in đồng hồ) luôn được bỏ qua.

> Hàng rào ảo và lảng vảng cần nhận diện đối tượng (Người, Phương tiện hoặc Động vật).

---

## Phát triển (Development)

```bash
# Terminal 1: Chạy go2rtc trong Docker
docker compose up -d

# Terminal 2: Chạy Backend với hot-reload (cổng 3001)
cd server
npm run dev

# Terminal 3: Chạy Frontend Vite dev server (cổng 5173, tự động proxy /api, /media, /ws sang 3001)
cd web
npm run dev
```

---

## API Overview

| Method | Endpoint | Mô tả |
|---|---|---|
| `POST` | `/api/auth/login` | Đăng nhập (có Rate Limit), cấp HttpOnly Cookie & JWT |
| `POST` | `/api/auth/logout` | Đăng xuất, xóa HttpOnly Cookie |
| `PUT` | `/api/auth/password` | Đổi mật khẩu quản trị & thu hồi toàn bộ phiên cũ |
| `GET` | `/api/cameras` | Danh sách camera (mật khẩu RTSP đã được ẩn `******`) |
| `POST` | `/api/cameras` | Thêm camera (kiểm tra giao thức `rtsp://`, chống SSRF). `lens_type`: `single`/`dual`, `rotation`: `0`/`90`/`180`/`270` (camera `dual` chỉ `0`/`180`) |
| `PUT` | `/api/cameras/:id` | Cập nhật camera (gồm `lens_type`, `rotation`) & vùng phát hiện chuyển động |
| `DELETE` | `/api/cameras/:id` | Xóa camera |
| `POST` | `/api/cameras/:id/webrtc` | Proxy bắt tay WebRTC SDP có xác thực tới `go2rtc` |
| `GET` | `/api/cameras/:id/hls/:file` | Proxy phát luồng HLS có xác thực tới `go2rtc` |
| `GET` | `/api/cameras/:id/snapshot` | Proxy chụp ảnh nhanh có xác thực tới `go2rtc` |
| `GET` | `/api/recordings` | Danh sách bản ghi |
| `GET` | `/api/events` | Danh sách sự kiện (filter: type, camera, time) |
| `DELETE` | `/api/events` | Xóa hàng loạt sự kiện |
| `GET` | `/api/system/settings` | Đọc cài đặt hệ thống |
| `PUT` | `/api/system/settings` | Cập nhật & áp dụng ngay cài đặt (Hot-reload) |
| `GET` | `/api/health` | Health check |

---

## License

MIT © 2026
