# AeroPulse Widget

Widget theo dõi thông số hệ thống (**CPU, nhiệt độ CPU, RAM, ổ đĩa, tốc độ mạng**) kết hợp **Lịch Âm Dương Việt Nam**, viết hoàn toàn bằng **Rust thuần + Win32 + Direct2D/DirectWrite** — **1 file `.exe` duy nhất, không WebView2, không cài đặt, không cần quyền Admin**.

---

## ⬇️ Tải về & sử dụng ngay

1. Tải trực tiếp file thực thi độc lập:
   👉 **[Tải `AeroPulse.exe` (Bản mới nhất từ Releases)](https://github.com/anhtuan1993th/widget/releases/latest/download/AeroPulse.exe)**
   *(Hoặc clone / tải ZIP repo và chạy thẳng file `AeroPulse.exe` ở thư mục gốc).*
2. Nhấp đúp **`AeroPulse.exe`** để chạy ngay — widget tự động neo ở **góc trên cùng bên phải màn hình**.

> **Vì sao bản mới chạy được ngay trên mọi máy Windows 10 / Windows 11?**
> - Phiên bản trước dùng Tauri/WebView2 nên phụ thuộc `WebView2Loader.dll` và ngốn ~210–420 MB RAM do mở tới 6 tiến trình `msedgewebview2.exe`.
> - Phiên bản mới viết lại 100% bằng **Native Rust + Win32 + Direct2D/DirectWrite**, chỉ liên kết các DLL chuẩn có sẵn trong `C:\Windows\System32`, dung lượng file nhỏ hơn **1 MB**, chỉ tốn **~6–15 MB RAM** và `< 0.1%` CPU.

---

## ✨ Tính năng chính

- **2 chế độ giao diện Glassmorphism mượt mà:**
  - **Mini Pill (thu gọn):** Thanh con nhộng gọn nhẹ hiển thị nhanh `CPU TEMP`, `CPU %`, `RAM %`, `NET SPEED` cùng dòng ngày Dương lịch & Âm lịch.
  - **Bảng điều khiển mở rộng:** Đồng hồ vòng tròn phát sáng (`CPU USAGE`, `CPU TEMP`), thanh tiến trình `RAM USAGE`, dung lượng từng phân vùng ổ cứng (`SSD STORAGE`), biểu đồ sóng mạng `DOWNLOAD / UPLOAD` theo thời gian thực và thẻ `LỊCH ÂM DƯƠNG`.
- **Lịch Âm Dương Việt Nam chuẩn xác:** Thuật toán thiên văn Hồ Ngọc Đức (múi giờ GMT+7), hiển thị ngày/tháng Âm lịch (có tháng Nhuận), Can Chi (năm, tháng, ngày, giờ) và 24 Tiết khí.
- **Nhiệt độ CPU thực (không cần quyền Admin):** Đọc trực tiếp từ Windows PDH `Thermal Zone Information`. Nếu phần cứng không xuất cảm biến nhiệt độ, widget hiển thị `--°C` trung thực.
- **Nhẹ tối đa & gọn gàng:** Không hiện trên Taskbar (`WS_EX_TOOLWINDOW`), điều khiển qua biểu tượng khay hệ thống (System Tray) hoặc chuột phải lên widget.

---

## 🖱️ Cách điều khiển

- **Click vào thanh Mini Pill** (hoặc nút `▲ Thu nhỏ`): Mở rộng / thu gọn widget.
- **Kéo thanh Mini Pill hoặc thanh tiêu đề:** Di chuyển widget tự do (tự động giữ trong vùng làm việc màn hình).
- **Click phải lên widget / biểu tượng khay hệ thống:**
  - Ẩn / Hiện widget (hoặc click trái vào icon khay hệ thống)
  - Thu gọn / Mở rộng
  - Luôn ở trên cùng (*Always on Top*)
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
