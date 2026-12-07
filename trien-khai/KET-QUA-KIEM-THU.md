# Kết quả kiểm thử Operations Desk

[Mục lục](../INDEX.md) · [Chạy local](CHAY-THU-FCC.md) · [Checklist](CHECKLIST.md) · [Backlog](BACKLOG.md)

## Đã xác minh trên máy local

| Hạng mục | Kết quả |
| --- | --- |
| PostgreSQL 17.12 | Tạo và đăng nhập được vào `ai_van_hanh` bằng user `admin` tại `127.0.0.1:55432`. Backend áp migration và ghi/đọc hội thoại. |
| Rust và JavaScript | `cargo fmt --check`, `cargo test` (21 test đạt), `cargo clippy --all-targets`, build Rust và kiểm tra cú pháp JS đạt. |
| Giao diện | Edge chạy trên kích thước desktop và điện thoại. Đã thử đăng nhập, quét tệp, hỏi `ELT-0005`, thấy căn cứ, báo sai, sửa và duyệt câu trả lời. |
| Phân quyền | Người vận hành bị chặn quét và xem phiếu duyệt. Tài khoản phạm vi khác bị chặn khi mở hội thoại hoặc nguồn tài liệu. |
| Chỉ mục SQL | Đã thử Markdown, TXT và PDF có lớp chữ qua Poppler. Ca PDF trả đúng trang 1 và link tải bản gốc. Bản tệp thay thế có ID mới. Khôi phục nội dung cũ dùng lại bản cũ. Tệp lỗi giữ phiên bản hợp lệ. |
| Định dạng Office và tệp khác | Đã tải lên và tra nội dung DOCX, XLSX, PPTX và CSV. Excel trả đúng giá trị `C1=42`, PowerPoint dẫn slide 1. Đã thử tệp DWG và BIN theo tên, trạng thái chỉ mục trên UI và tải lại bản gốc đúng từng byte. |
| Excel lớn | Tệp `Kho_Hang_BigData_2026.xlsx` có dung lượng 4.155.544 byte và sheet lớn bung ra 37.356.555 byte XML. Đã thử tải, quét trong phạm vi local riêng và tải lại đúng từng byte. PostgreSQL lưu 13.877 đoạn và tìm được cả ô `A50001` lẫn `O50001`. Lần quét thử mất khoảng 34 giây. |
| Tải thư mục | Edge tải ba tệp trong cây nhiều cấp, báo riêng tệp rỗng, giữ hai tệp trùng tên trong hai nhánh khác nhau, quét một lượt và tải lại đúng nội dung. Yêu cầu ghi đè trong cùng lượt trả lỗi 409. |
| Hội thoại và token | FCC giả lập nhận lịch sử đúng thứ tự. Hai lượt trả `12/5` và `32/9` token. Báo lỗi `429` giữ nguyên lịch sử. Sau khi khởi động lại app, lịch sử và số token vẫn đọc được. |
| Router FCC | Ca giả lập `429` ở model chính chuyển sang model dự phòng. Câu hỏi dạng so sánh dùng model mạnh đã cấu hình. |
| FCC thật (08/12/2026) | FCC chạy ở `127.0.0.1:8082`, `/v1/models` liệt kê Claude Fable/Opus/Sonnet/Haiku. Mọi model trả `503 NVIDIA_NIM_API_KEY is not set`, tức FCC chưa có khóa nhà cung cấp. App thử đủ model hai tầng rồi trả bản tóm tắt tài liệu tại chỗ; câu không có tài liệu nhận thông báo rõ, HTTP 200. Chưa xác nhận được token thật. |
| Qdrant | Qdrant 1.20.3 thật, kết hợp với embedding giả lập có 3 chiều. Đã ghi điểm vào collection, tìm được nguồn bằng vector và cập nhật lặp lại không chèn trùng. Sau khi tắt Qdrant, PostgreSQL vẫn tìm đúng tài liệu với câu tiếng Việt không dấu. |
| OCR và giọng nói | Adapter đã chạy với dịch vụ giả lập. Upload ảnh hợp lệ được lập chỉ mục và trả trang nguồn. Kết quả OCR độ tin cậy thấp bị chặn. Trên UI có thể chỉnh bản chép trước khi gửi, và số token từ lượt gửi tiếp theo xuất hiện đúng. |
| Sao lưu | `pg_dump` và `pg_restore` khôi phục thành công sang database thử riêng. Đã đọc được hội thoại và hồ sơ phiên bản tệp sau khôi phục. Worker lập chỉ mục chạy một lượt thành công. |
| MCP | Đã thử bắt tay stdio, liệt kê tool, tra mã có schema và từ chối yêu cầu sai hoặc thiếu quyền qua backend thật. |
| Tập dữ liệu | Reviewer phê duyệt và gắn quyền huấn luyện, admin xuất bản JSONL theo phiên bản. Đã xác minh SHA-256 của ba tệp và quyền truy cập bản xuất. |
| Huấn luyện router | CLI Rust học từ 4 mẫu giả lập và dự đoán đúng 2 mẫu kiểm thử. Ca thử xác nhận luồng huấn luyện và đánh giá chạy được. |
| Định tuyến AI hai tầng (12/2026) | FCC giả lập ba model. Câu tra cứu đi tầng nhẹ; câu tính tổng, phân tích đi tầng mạnh. Model mạnh trả 429 thì chuyển model mạnh kế tiếp. Số liệu AI tự đặt ra bị chuyển chờ duyệt. Mỗi yêu cầu có `x-request-id`. |
| Báo cáo và trạng thái | `/v1/tools/report` trả đúng 1 bản ghi máy B, từ chối body có trường `workspace` (422). Trang trạng thái chặn operator (403), hiện token theo tầng. |
| Đánh giá `ops-eval` | `tests/eval/demo.jsonl` 7/7 ca đạt ở chế độ local, p95 338 ms. |
| Sao lưu/khôi phục | Sao lưu DB và thư mục nguồn, khôi phục sang database và thư mục mới. Số bản ghi các bảng và 37/37 tệp khớp. |
| PDF | Đọc được bằng `pdftotext` bản Xpdf (Git for Windows) và Poppler. 30 PDF đang ở chế độ chỉ tên tệp được đọc lại nội dung ở lần quét kế tiếp. |

## Phần cần hoàn tất trước triển khai thật

| Backlog | Trạng thái còn lại |
| --- | --- |
| T02–T03, T06–T07 | App và worker chạy được. Còn thiếu mã truy vết xuyên suốt các công cụ và hàng đợi lưu bền vững có lease. |
| T12–T15 | Luồng SQL + tài liệu và duyệt đã chạy. Tra cứu nhiều nguồn hiện tuần tự trong giao dịch. Route FCC thật cần một instance FCC đang chạy với model đã đăng nhập. |
| T18–T24 | Chờ embedding thật và bộ câu hỏi để đo chất lượng. Model fallback hiện giới hạn lượt thử, token trả lời và thời gian. Còn thiếu trần chi phí theo tiền, báo cáo theo kỳ nghiệp vụ và đối soát vận hành tự động đầy đủ. |
| T25–T28 | OCR và giọng nói cần dịch vụ local thật để xác nhận chất lượng. Tệp OCR kém hiện báo ở màn hình quét. API nghiệp vụ cần địa chỉ, schema và quyền truy cập hệ thống thật. |
| T29–T34 | Quyền huấn luyện có xác nhận của reviewer và trình lọc sơ bộ. Cần dữ liệu thật đã duyệt, quy trình khử định danh đầy đủ và bộ đánh giá đại diện. Chưa fine-tune model sinh văn bản, đánh giá phiên bản đó hoặc phát hành canary. |

Các ca tích hợp chính nằm trong `tests/e2e.mjs`. Bản đang phục vụ trên cổng 3000 dùng dữ liệu mẫu và chế độ local. Các phép thử mô phỏng không gọi nhà cung cấp cloud và không phát sinh token trả phí.
