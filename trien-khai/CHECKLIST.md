# Checklist triển khai

[Về mục lục](../INDEX.md) · [Backlog chi tiết](BACKLOG.md) · [Kết quả kiểm thử](KET-QUA-KIEM-THU.md)

Đánh dấu từng mục khi đạt tiêu chí nghiệm thu của các task tương ứng. Mục **chờ hạ tầng** đã có mã và adapter, chỉ còn thiếu dịch vụ hoặc quyền truy cập thật để nghiệm thu.

## Định tuyến model AI theo độ khó

- [x] Hai tầng model: **mạnh** (GPT, Claude, Gemini) và **nhẹ** (model nhỏ, rẻ hoặc chạy local). Cấu hình bằng `FCC_STRONG_MODELS`, `FCC_LIGHT_MODELS`; mỗi tầng có thể dùng endpoint và khóa riêng (`FCC_STRONG_URL`, `FCC_LIGHT_URL`…).
- [x] Câu hỏi khó đi tầng mạnh: phân tích, so sánh, nguyên nhân, đề xuất, tính toán/tổng/tỷ lệ, nhiều câu hỏi một lượt, nhiều số liệu, câu dài từ 600 ký tự. Câu tra cứu, chào hỏi, câu ngắn đi tầng nhẹ.
- [x] Chuyển model khi gặp `429`, lỗi máy chủ hoặc quá thời gian: thử lần lượt trong tầng, rồi sang tầng còn lại. Tối đa 4 lần thử, tổng 45 giây.
- [x] Trần token ngày cho tầng mạnh (`APP_STRONG_DAILY_TOKENS`). Hết trần thì tầng nhẹ trả lời và ghi lý do.
- [x] Mỗi câu trả lời lưu tầng, model và lý do chọn. Giao diện hiện “AI mạnh/AI nhẹ · model”, rê chuột xem lý do.
- [x] AI viết câu trả lời từ đoạn tài liệu tìm được (`APP_CLOUD_DOCUMENT_CONTEXT=1`) và dẫn nguồn `[n]`.
- [x] Kiểm chứng câu trả lời AI: dẫn nguồn không tồn tại hoặc số liệu không có trong căn cứ thì chuyển **chờ duyệt** và tạo phiếu cho chuyên gia.
- [x] Khi FCC lỗi (503, chưa cấu hình nhà cung cấp): câu có tài liệu vẫn trả bản tóm tắt tại chỗ, câu không có tài liệu trả thông báo rõ thay vì lỗi. Đã thử với FCC thật ngày 08/12/2026.
- [ ] Xác nhận câu trả lời từ FCC thật — FCC đang chạy nhưng mọi model báo `NVIDIA_NIM_API_KEY is not set`; cần thêm khóa nhà cung cấp trong Admin UI của FCC.

## Kiểm tra lát cắt chat qua FCC

- [x] Kiểm tra tĩnh cấu trúc tệp và liên kết nội bộ của bộ bàn giao.
- [x] `cargo fmt --check`, Clippy và 20 test Rust đạt.
- [x] Chạy với PostgreSQL thật và FCC giả lập: token, lịch sử, khởi động lại, định tuyến hai tầng, chuyển dự phòng, kiểm chứng số liệu.
- [ ] Xác nhận số token từ model của FCC thật khi FCC và model đã cấu hình.

## M0 · Nền tảng

- [x] Có dữ liệu giả lập gồm mã `ELT-0005`, hai dòng máy, hai phạm vi truy cập và tài liệu nhiều phiên bản. T01
- [x] Cargo project có server và worker, cấu hình theo môi trường (`.env` + `scripts/run.ps1`), migrations PostgreSQL và mã theo dõi yêu cầu `x-request-id` lưu cùng câu trả lời, phiếu duyệt và log JSON. T02–T03
- [x] Xác thực, quyền theo vai trò/phạm vi, điều khiển gọi cloud bằng cấu hình và model giả lập để kiểm thử. T04–T05

## M1 · Bản thử nghiệm tra cứu văn bản

- [x] Quét thư mục ghi từng tệp trong giao dịch ngắn, bỏ qua bản trùng, lượt bị ngắt giữ phần đã xong và chạy lại tiếp được. T06–T07
- [x] Trích xuất TXT, Markdown và PDF có chữ (Poppler hoặc Xpdf). Kiểm tra mã lỗi, chuẩn hóa tiếng Việt và dẫn nguồn PDF theo trang. T08–T09
- [x] Tải, tra nội dung và tải lại bản gốc Word, Excel, PowerPoint và CSV. Tệp DWG/BIN tìm được theo tên và UI ghi rõ chế độ chỉ mục.
- [x] Tải và lập chỉ mục workbook Excel 4 MB có sheet 50.001 dòng.
- [x] Tải thư mục trên trình duyệt, tự lập chỉ mục sau khi tải.
- [x] Công bố theo phiên bản, giữ 2 bản cũ mỗi tệp, thu hồi đúng quyền và mở nguồn qua backend. T10–T11
- [x] Mọi câu hỏi đều được tìm trong tài liệu theo tên tệp và nội dung; tra mã bằng SQL và tìm tài liệu chạy song song. T12–T13
- [x] Kết nối model qua API, kiểm tra nguồn và số liệu của câu trả lời, tạo phiếu cho ca cần chuyên gia. T14–T15
- [x] Web app cho phép chat, mở nguồn, duyệt và báo sai. T16–T17

## M2 · Tìm kiếm ngữ nghĩa và vận hành

- [x] Hồ sơ embedding (model, số chiều, khoảng cách, cỡ đoạn) lưu trong `vector_profiles`; đổi model tạo collection mới. Đồng bộ nhiều batch một lượt, xóa điểm của bản bị thu hồi/thay thế khỏi Qdrant. T18–T19
- [x] Hợp nhất mã lỗi, từ khóa và vector; câu hỏi chung chỉ dùng vector đạt ngưỡng `APP_SEMANTIC_MIN_SCORE`. T20
- [x] Embedding (chuyển văn bản thành vector) lấy được từ dịch vụ local **hoặc API cloud** (`APP_CLOUD_EMBEDDINGS=1`, `APP_EMBEDDINGS_TOKEN`). Không cần GPU. T20
- [ ] Đo chất lượng vector với embedding thật và bộ câu hỏi thật — cần khóa API embedding và Qdrant chạy local (Docker). T20
- [x] Chuyển model khi chạm quota hoặc quá thời gian, trong trần token ngày. T21
- [x] Công cụ báo cáo `/v1/tools/report` (và MCP `catalog_report`): lọc theo dòng máy, luôn trong phạm vi tài khoản, trả đơn vị, thời điểm và tổng. T22
- [x] Trang trạng thái vận hành cho quản trị: tài liệu, lần quét, độ trễ vector, model và token theo tầng, số lần chuyển dự phòng, phiếu chờ. Worker quét định kỳ. T23
- [x] Sao lưu PostgreSQL + thư mục nguồn và khôi phục sang database/thư mục mới; đã diễn tập, số bản ghi và 37/37 tệp khớp. T24

## M3 · Đầu vào và công cụ mở rộng

- [x] Upload qua vùng chờ `.incoming-*`, kiểm tra loại và kích thước, tự lập chỉ mục; OCR có trang nguồn và chặn kết quả độ tin cậy thấp. T25
- [ ] Nghiệm thu OCR và giọng nói với dịch vụ local thật — **chờ hạ tầng**. T25–T26
- [x] Giọng nói chuyển thành bản chép có thể sửa trước khi gửi (dịch vụ giả lập). T26
- [x] MCP dùng cùng logic và quyền với API; đầu vào lạ (ví dụ trường `workspace`) bị từ chối. T27
- [ ] API nghiệp vụ thật — **chờ quyền truy cập**; adapter và kiểm tra dữ liệu đã có. T28

## M4 · Dữ liệu và huấn luyện

- [x] Xuất mẫu đã duyệt có quyền huấn luyện; email, đường dẫn và dãy số dài được thay bằng nhãn, mỗi mẫu ghi trạng thái khử định danh. T29
- [x] Tập dữ liệu có phiên bản, manifest SHA-256 và chia tập theo nhóm mã sự cố. T30
- [x] `ops-train-router` so router học được với router luật trên tập giữ riêng: độ chính xác, tỷ lệ chọn sai công cụ, ma trận nhầm lẫn và khuyến nghị dùng hay không. T31
- [ ] *(Tùy chọn)* Fine-tune model nhỏ tự host — cần GPU. Không bắt buộc: tầng nhẹ đã dùng model cloud rẻ (ví dụ Haiku). Chỉ làm khi muốn chạy hoàn toàn nội bộ hoặc giảm chi phí. T32
- [x] `ops-eval` chạy bộ câu hỏi qua backend thật: trạng thái, nguồn, tầng model, nội dung, độ trễ p50/p95. Bộ mẫu `tests/eval/demo.jsonl` đạt 7/7. T33
- [ ] Chạy thử giới hạn phiên bản model mới và diễn tập quay lui — cần model thật để so sánh. Quay lui hiện tại: đổi lại danh sách model trong `.env` hoặc bỏ `APP_ROUTER_MODEL_PATH`, rồi khởi động lại. T34
