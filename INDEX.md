# Operations Desk

Hệ thống tra cứu mã lỗi, số liệu và tài liệu nội bộ. Backend Rust chọn nguồn dữ liệu, chọn model để trả lời, kiểm tra căn cứ rồi chuyển ca cần xác minh cho chuyên gia. Các mẫu có đáp án đã duyệt và đủ quyền sử dụng được đưa vào quy trình huấn luyện theo đợt.

## Thứ tự đọc

| # | Tài liệu | Nội dung |
| --- | --- | --- |
| 1 | [Luồng nghiệp vụ](nghiep-vu/LUONG-NGHIEP-VU.md) | Vai trò, đầu vào, kết quả và cách xử lý từng tình huống |
| 2 | [Checklist triển khai](trien-khai/CHECKLIST.md) | Điều kiện hoàn thành theo mốc, bắt đầu từ bản thử nghiệm |
| 3 | [Backlog task](trien-khai/BACKLOG.md) | Task nhỏ có mã, phụ thuộc và tiêu chí nghiệm thu |
| 4 | [Kiến trúc Rust](kien-truc/RUST.md) | Thành phần, cấu trúc thư mục mã nguồn, hợp đồng API và luồng dữ liệu |
| 5 | [Thiết kế chỉ mục thư mục](kien-truc/INDEX-TAI-LIEU.md) | Cây thư mục dữ liệu, quản lý phiên bản, truy xuất nguồn và khôi phục |
| 6 | [Chạy thử chat Rust và kết quả kiểm thử](trien-khai/CHAY-THU-FCC.md) | Mã đã triển khai, hướng dẫn chạy local và điều kiện nghiệm thu |
| 7 | [Kết quả kiểm thử](trien-khai/KET-QUA-KIEM-THU.md) | Ca đã chạy và công việc còn lại |

## Lộ trình

| Mốc | Kết quả bàn giao |
| --- | --- |
| M0 | Backend Rust khởi động với PostgreSQL và bộ dữ liệu giả lập |
| M1 | Tra cứu văn bản từ đầu đến cuối, từ mã lỗi và thư mục đến câu trả lời có nguồn hoặc phiếu duyệt |
| M2 | Tìm kiếm ngữ nghĩa, dự phòng model, truy vấn báo cáo và khôi phục dữ liệu |
| M3 | Upload, OCR, giọng nói, kết nối nghiệp vụ qua API và tích hợp MCP |
| M4 | Xuất tập dữ liệu đã duyệt, huấn luyện, đánh giá và phát hành theo phiên bản |

## Ca nghiệm thu xuyên suốt

Người vận hành hỏi “ELT-0005 là gì, có tài liệu hướng dẫn sửa không?”. Backend tra mã lỗi từ dữ liệu nghiệp vụ, tìm hướng dẫn đã xuất bản cho đúng dòng máy, rồi trả lời kèm hai nguồn. Khi có hai hướng dẫn cho hai dòng máy và thiếu thông tin phân biệt, hệ thống hỏi lại. Khi hai nguồn mâu thuẫn và cần xác minh, hệ thống tạo phiếu duyệt. Đáp án đã sửa có thể trở thành mẫu huấn luyện sau khi kiểm tra quyền sử dụng.

## Quyết định triển khai đề xuất

- Bắt đầu bằng chat văn bản và thư mục gồm Markdown, TXT, PDF có lớp chữ. Dùng PostgreSQL cho dữ liệu ứng dụng và tìm theo từ khóa. Bổ sung Qdrant ở M2.
- Backend Rust gồm một ứng dụng web và một tiến trình nền cho tác vụ lập chỉ mục. Với máy cấu hình yếu, có thể để cơ sở dữ liệu, model cloud và tác vụ huấn luyện chạy trên hạ tầng khác.
- Bản thiết kế giả định dữ liệu thuộc một nhóm vận hành với quyền theo phạm vi. Bộ kiểm thử tạo hai phạm vi giả lập để kiểm tra cách ly. Khi dùng dữ liệu thật, cần xác định nguồn nghiệp vụ, quy tắc bên nào được nhận dữ liệu và người chịu trách nhiệm duyệt.
- Nội dung trong hai sơ đồ được dùng làm đầu vào thiết kế. Các thư mục và giao diện kỹ thuật trong bộ tài liệu này mô tả cách triển khai đề xuất.
