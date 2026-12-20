# AeroPulse Widget

Widget theo dõi thông số hệ thống (**CPU, nhiệt độ CPU, RAM, ổ đĩa, tốc độ mạng**) kết hợp **Lịch Âm Dương Việt Nam**, viết hoàn toàn bằng **Rust thuần + Win32 + Direct2D/DirectWrite** — **1 file `.exe` duy nhất (~350 KB), không WebView2, không cài đặt, không cần quyền Admin**.

---

## ⬇️ Tải về & sử dụng ngay

1. Tải trực tiếp file thực thi độc lập:
   👉 **[Tải `AeroPulse.exe` (Bản mới nhất từ Releases)](https://github.com/anhtuan1993th/widget/releases/latest/download/AeroPulse.exe)**
   *(Hoặc clone / tải ZIP repo và chạy thẳng file `AeroPulse.exe` ở thư mục gốc).*
2. Nhấp đúp **`AeroPulse.exe`** để chạy ngay — widget tự động neo ở **góc trên cùng bên phải Desktop** và nằm **dưới tất cả các ứng dụng đang mở** để không che nội dung làm việc.

> **Vì sao chạy được ngay trên mọi máy Windows 10 / Windows 11?**
> - Viết 100% bằng **Native Rust + Win32 + Direct2D/DirectWrite**, chỉ liên kết các DLL chuẩn có sẵn trong `C:\Windows\System32`.
> - Không mở tiến trình nền `msedgewebview2.exe`, chỉ tốn **~28 MB Private RAM** và `< 0.1%` CPU.

---

## ✨ Tính năng chính

- **Không che ứng dụng khác (Mặc định: `Ghim trên Desktop`):**
  - Widget luôn nằm dưới cửa sổ trình duyệt, trình soạn thảo, game..., không bao giờ chắn màn hình khi làm việc.
  - Tự động giữ hiển thị trên màn hình nền ngay cả khi nhấn `Win + D` (Show Desktop).
- **Xem nhanh tức thì (`Alt + Shift + A` hoặc click trái icon khay hệ thống):**
  - Đưa widget nổi tạm thời lên trên cùng để liếc nhanh thông số / lịch âm ngay cả khi đang mở cửa sổ toàn màn hình.
  - Bấm ra ngoài widget, nhấn `Esc`, hoặc nhấn lại `Alt + Shift + A` là widget tự chìm xuống dưới Desktop lại ngay.
- **2 chế độ giao diện Glassmorphism mượt mà:**
  - **Mini Pill (thu gọn):** Thanh con nhộng gọn nhẹ hiển thị nhanh `CPU TEMP`, `CPU %`, `RAM %`, `NET SPEED`, cùng dòng ngày Dương lịch & Âm lịch bên dưới khi thu gọn.
  - **Bảng điều khiển mở rộng:** Đồng hồ vòng tròn phát sáng (`CPU USAGE`, `CPU TEMP`), thanh tiến trình `RAM USAGE`, dung lượng từng phân vùng ổ cứng (`SSD STORAGE`), biểu đồ sóng mạng `DOWNLOAD / UPLOAD` theo thời gian thực và thẻ `LỊCH ÂM DƯƠNG`.
- **Lịch Âm Dương Việt Nam chuẩn xác:** Thuật toán thiên văn Hồ Ngọc Đức (múi giờ GMT+7), hiển thị ngày/tháng Âm lịch (có tháng Nhuận), Can Chi (năm, tháng, ngày, giờ) và 24 Tiết khí.
- **Nhiệt độ CPU thực (không cần quyền Admin):** Đọc trực tiếp từ Windows PDH `Thermal Zone Information`. Nếu phần cứng không xuất cảm biến nhiệt độ, widget hiển thị `--°C` trung thực.
- **Tự lưu tùy chọn:** Ghi nhớ vị trí kéo thả, trạng thái thu gọn/mở rộng và chế độ hiển thị lớp cửa sổ trong Windows Registry (`HKCU\Software\AeroPulseWidget`) mà không sinh thêm file rác cạnh `.exe`.

---

## 🖱️ Cách điều khiển

- **Click trái vào icon khay hệ thống** hoặc nhấn **`Alt + Shift + A`**: **Xem nhanh** (nổi tạm thời lên trên mọi cửa sổ; bấm ra ngoài hoặc nhấn `Esc` để chìm xuống lại).
- **Click vào thanh Mini Pill** (hoặc nút `▲ Thu nhỏ`): Mở rộng / thu gọn widget.
- **Kéo thanh Mini Pill hoặc thanh tiêu đề:** Di chuyển widget tự do (tự động lưu vị trí và giữ trong màn hình).
- **Click phải lên widget / icon khay hệ thống:**
  - Xem nhanh (`Alt + Shift + A`)
  - Ẩn / Hiện widget
  - Thu gọn / Mở rộng
  - Chế độ lớp cửa sổ: **Ghim trên Desktop (Dưới các app)** *(mặc định)* / **Cửa sổ bình thường** / **Luôn ở trên cùng (Nổi trên app)**
  - Khởi động cùng Windows (*Startup*)
  - Đưa về góc trên bên phải
  - Thoát

---

## 🛠️ Tự biên dịch từ mã nguồn

Cần **Rust stable** (MSVC Build Tools hoặc WinLibs MinGW 64-bit UCRT):

```bat
build-release.bat
```

Hoặc chạy trực tiếp bằng Cargo:

```powershell
cargo test
cargo build --release
```
