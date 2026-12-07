# Operations Desk

[Mục lục](../INDEX.md) · [Checklist](CHECKLIST.md) · [Kết quả kiểm thử](KET-QUA-KIEM-THU.md)

## Mở ứng dụng local

Mở [Operations Desk](http://127.0.0.1:3000) khi backend đang chạy. Bản demo dùng dữ liệu giả lập và có ba vai trò chính.

| Vai trò | Mã truy cập UI | Tác vụ |
| --- | --- | --- |
| Người vận hành | `demo-operator` | Tra cứu, xem nguồn, xem hội thoại và báo sai |
| Chuyên gia | `demo-reviewer` | Xem căn cứ, sửa đáp án và duyệt |
| Quản trị | `demo-admin` | Quét thư mục, upload, thu hồi, duyệt và xuất bộ dữ liệu |
| Người vận hành ở phạm vi kiểm thử khác | `demo-other` | Kiểm tra cách ly dữ liệu giữa hai phạm vi |

Đăng nhập bằng `demo-admin`, chọn **Tài liệu → Quét thư mục**, rồi hỏi **ELT-0005 là gì, có hướng dẫn không?**. Trả lời **Máy B** khi hệ thống hỏi thêm. Hai nguồn sẽ xuất hiện cạnh đáp án.

PostgreSQL local đã tạo database `ai_van_hanh`, user `admin`, tại `127.0.0.1:55432`. Cổng 55432 được chọn vì Windows từ chối bind 5432. Dùng mật khẩu DB bạn đã đặt. Mã truy cập trên giao diện dùng cấu hình của app. Dữ liệu phiên bản tệp đã lập chỉ mục được giữ trong PostgreSQL, còn thư mục `data/<workspace>/` chứa tệp nguồn.

## Khởi động lại trên Windows

Cách nhanh: sao chép `.env.example` thành `.env`, điền `APP_DB_PASSWORD`, rồi chạy `./scripts/run.ps1`. Script đọc `.env`, tự bật PostgreSQL nếu chưa chạy, thêm `pdftotext` vào PATH, build và mở app. Tệp `.env` không được đưa vào git.

Cách chạy từng bước:

Chạy trong thư mục dự án có `Cargo.toml`. Đường dẫn mặc định dưới đây trỏ vào bộ PostgreSQL portable đã chuẩn bị trong thư mục `work` cạnh `outputs`.

```powershell
$env:APP_DB_PASSWORD = Read-Host 'Mật khẩu PostgreSQL local'
./scripts/start-postgres.ps1 -PgBin ../../work/postgres-bin/pgsql/bin -DataDirectory ../../work/postgres-local-data
$encoded = [Uri]::EscapeDataString($env:APP_DB_PASSWORD)
$env:APP_DATABASE_URL = 'postgresql://admin:{0}@127.0.0.1:55432/ai_van_hanh' -f $encoded
$env:APP_DEMO = '1'
cargo run --locked
```

Nếu dùng bộ Rust portable đã cài riêng trong workspace, có thể chạy binary đã build bằng `& ../../work/ai-target/debug/ai-van-hanh.exe` sau khi đặt các biến môi trường ở trên. Với PostgreSQL đã chạy, lệnh setup sẽ kiểm tra database hiện có. Backend tự áp migration khi khởi động. Để đọc PDF bằng bộ Poppler đã cài trong workspace, thêm `../../work/poppler/poppler-26.09.0/Library/bin` vào PATH của tiến trình backend.

## Tài liệu và định dạng

Trong **Tài liệu**, quản trị viên có thể dùng **Thêm tệp** để chọn nhiều tệp hoặc **Thêm thư mục** để chọn cả cây thư mục. Giới hạn là **8 MiB/tệp**. Khi tải thư mục, app giữ tên tệp và cấu trúc thư mục con, tạo một thư mục gốc riêng cho mỗi lượt tải và báo riêng các tệp lỗi. Khi tải xong, chọn **Quét thư mục** một lần để lập chỉ mục. Ô **Tìm tên tệp** tra cứu toàn bộ tệp đã công bố trong phạm vi tài khoản.

| Định dạng | Cách lập chỉ mục |
| --- | --- |
| Word `.docx`, `.docm` | Trích văn bản trong nội dung tài liệu |
| Excel `.xlsx`, `.xlsm` | Đọc tuần tự từng dòng, giữ tên sheet, dòng và địa chỉ ô. Công thức dùng giá trị đệm trong tệp khi có. Giới hạn XML trích từ một workbook là 128 MiB và văn bản để lập chỉ mục là 64 MiB. |
| PowerPoint `.pptx`, `.pptm` | Trích văn bản theo thứ tự slide |
| OpenDocument `.odt`, `.ods`, `.odp` | Trích văn bản từ phần nội dung |
| PDF | Đọc lớp chữ bằng Poppler và dẫn số trang. Dùng OCR local đã cấu hình khi cần. |
| TXT, Markdown, CSV, TSV, JSON, XML, YAML, INI, LOG | Đọc văn bản UTF-8 |
| PNG, JPEG | Đọc nội dung khi có OCR local |
| Định dạng khác, gồm Office cũ `.doc`, `.xls`, `.ppt` | Giữ nguyên tệp, lập chỉ mục tên và cho tải bản gốc theo quyền |

UI phân biệt **Đã lập chỉ mục nội dung** và **Chỉ lập chỉ mục tên tệp**. Chỉ mục tên hữu ích để tìm và tải tài liệu. App không lấy metadata của một định dạng chưa đọc được làm căn cứ về nội dung. Tệp Office hỏng hoặc khóa mật khẩu báo lỗi khi trích xuất.

## Kết nối Free Claude Code

Bản demo local dùng SQL và chỉ mục để trả lời các câu nghiệp vụ. Để gửi câu chat chung tới FCC, khởi động FCC, chọn model đã cấu hình và đặt các biến dưới đây trước khi chạy backend.

```powershell
$env:APP_ALLOW_CLOUD = '1'
$env:FCC_MODEL = '<model-id-trong-fcc>'
# Tùy chọn với câu khó hoặc khi tuyến chính hết quota.
$env:FCC_STRONG_MODEL = '<model-manh-trong-fcc>'
$env:FCC_FALLBACK_MODELS = '<model-du-phong-1>,<model-du-phong-2>'
```

Mặc định FCC nhận Chat Completions ở `http://127.0.0.1:8082/v1/chat/completions`. Dùng `FCC_CHAT_URL` nếu khác. Nếu đã bật Proxy Authentication, cấp `FCC_PROXY_TOKEN` qua môi trường. App chọn tối đa ba model cho một yêu cầu. Cấu hình một model có thời hạn 25 giây. Khi có nhiều model, mỗi lần thử có thời hạn 8 giây và có thể chuyển tiếp khi nhận lỗi quota, quá thời gian hoặc lỗi máy chủ.

Mỗi lượt trả lời hiển thị **Input … tokens** và **Output … tokens**, lưu cùng tin nhắn. Số liệu lấy từ `usage` của phản hồi FCC cuối cùng. Với một lượt chỉ dùng tra cứu và mẫu trả lời local, cả hai là 0 token sinh văn bản. UI hiện `—` khi nguồn không trả trường tương ứng. Token của các lần gọi thất bại hoặc của embedding không được cộng vào các số này.

## Tích hợp tùy chọn

| Tính năng | Cấu hình |
| --- | --- |
| Lập chỉ mục định kỳ | `APP_INDEX_TOKEN` dùng mã quản trị. `APP_INDEX_INTERVAL_SECONDS` từ 60 trở lên. Chạy `cargo run --bin ops-index-worker`. Khi bỏ biến thời gian, worker quét một lần. |
| Tìm kiếm vector | `APP_QDRANT_URL`, `APP_EMBEDDINGS_URL`, `APP_EMBEDDINGS_MODEL`, `APP_EMBEDDINGS_DIM` trỏ đến dịch vụ local. Dùng nút **Cập nhật vector** sau khi quét. `APP_SEMANTIC_MIN_SCORE` (mặc định 0.5) là điểm tương đồng tối thiểu khi câu hỏi không có mã lỗi hay từ khóa hướng dẫn. |
| Tra cứu tài liệu chung | Mọi câu hỏi đều được tìm trong tài liệu đã lập chỉ mục, theo cả tên tệp lẫn nội dung. Kết quả chỉ được dùng khi khớp ít nhất 60% từ khóa. Tải tệp lên giao diện sẽ tự quét. Mỗi tệp giữ tối đa hai phiên bản cũ. |
| AI viết câu trả lời từ tài liệu | Bật `APP_ALLOW_CLOUD=1` và `APP_CLOUD_DOCUMENT_CONTEXT=1`. Model FCC nhận các đoạn tài liệu tìm được và trả lời kèm nguồn. Khi bật, nội dung tài liệu nội bộ được gửi tới model cloud. Nếu model lỗi, app trả đoạn tài liệu gốc. |
| PDF có chữ | Đặt `pdftotext` trong PATH. Với PDF cần OCR, app có thể dùng endpoint OCR local đã cấu hình. |
| OCR ảnh/PDF | `APP_OCR_URL` nhận tệp raw với media type, trả mảng JSON gồm `page`, `text`, `confidence` từ 0 đến 1. Tệp độ tin cậy thấp vào danh sách sự cố quét. |
| Giọng nói | `APP_TRANSCRIBE_URL` trỏ đến endpoint tương thích Whisper trên loopback. Có thể sửa bản chép trước khi gửi. `APP_TRANSCRIBE_MODEL` cho phép chọn model. |
| MCP | Chạy binary `ops-mcp` bằng stdio. `APP_MCP_TOKEN` xác định phạm vi và quyền khi gọi các công cụ đọc. |
| API nghiệp vụ | `APP_BUSINESS_API_URL` nhận GET với `workspace`, `code`, `machine` tùy chọn. Trả danh sách gồm `workspace`, `code`, `machine`, `description`. Có thể dùng `APP_BUSINESS_API_TOKEN`. Với HTTPS ngoài máy, bật `APP_ALLOW_BUSINESS_NETWORK=1` sau khi xác định đích được phép. |
| Huấn luyện router Rust | Tải `train.jsonl` và `test.jsonl` đã duyệt. Chạy `ops-train-router train.jsonl test.jsonl router-candidate.json`. Có thể giới hạn router mới ở một workspace qua `APP_ROUTER_MODEL_PATH` và `APP_ROUTER_WORKSPACE`. Bỏ hai biến và khởi động lại để quay về router luật. |

Chế độ `APP_DEMO=1` chỉ dành cho dữ liệu mẫu trên máy. Với dữ liệu thật, cấu hình vai trò, không gian, ID và token riêng bằng `APP_ACCOUNTS_JSON`, rồi bỏ biến `APP_DEMO`. Các khóa nhà cung cấp và thông tin đăng nhập được đọc từ môi trường.
