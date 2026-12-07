# Kiến trúc triển khai Rust

[Về mục lục](../INDEX.md) · [Thiết kế chỉ mục thư mục](INDEX-TAI-LIEU.md) · [Backlog](../trien-khai/BACKLOG.md)

## Sơ đồ hệ thống

```mermaid
flowchart LR
    U["Người vận hành"] --> API["Web app và API Axum"]
    API --> ROUTE["Router Rust"]
    ROUTE --> BIZ["Công cụ SQL / API"]
    ROUTE --> FIND["Tra cứu tài liệu"]
    BIZ --> ANSWER["Soạn đáp án và chọn model"]
    FIND --> ANSWER
    ANSWER --> CLOUD["Model cloud được phép"]
    CLOUD --> ANSWER
    ANSWER --> CHECK["Kiểm chứng và dẫn nguồn"]
    CHECK --> API
    CHECK --> REVIEW["Hàng chờ chuyên gia"]
    REVIEW --> API
    REVIEW --> EXPORT["Xuất mẫu đã duyệt"]
    FILES["Thư mục tài liệu"] --> WORKER["Worker Rust"]
    WORKER --> PG["PostgreSQL"]
    WORKER --> Q["Qdrant từ M2"]
    PG --> FIND
    Q --> FIND
```

## Thành phần và nơi chạy

| Thành phần | Lựa chọn | Trách nhiệm |
| --- | --- | --- |
| Server | Rust, Axum, Tokio, Serde | Web app, API JSON, xác thực, truy xuất nguồn, router và màn hình duyệt |
| Worker | Rust, Tokio | Quét tệp, xử lý hàng đợi PostgreSQL, trích xuất/chia đoạn, cập nhật index và xuất dữ liệu |
| Kho nghiệp vụ | PostgreSQL hoặc API hiện có | Cung cấp mã lỗi, trường dữ liệu và báo cáo qua công cụ giao diện rõ ràng. Kết nối SQL dùng tài khoản chỉ đọc. |
| Kho ứng dụng | PostgreSQL, SQLx | Hội thoại, metadata tài liệu, tìm từ khóa, tác vụ lập chỉ mục, phiếu duyệt và cấu hình phát hành |
| Tìm theo ngữ nghĩa | Qdrant từ M2 | Lưu vector và metadata tối thiểu phục vụ tìm kiếm. PostgreSQL xác nhận quyền, phiên bản và lấy nội dung các đoạn được chọn. |
| Client model | Rust, reqwest | Gọi các API model mà dự án có quyền dùng, giới hạn thời gian, ghi nhận tuyến đã thử và chuẩn hóa kết quả |
| Đầu vào đa phương thức | Worker Rust điều phối trình trích xuất, OCR và dịch vụ nhận dạng giọng nói | PDF có chữ ở M1. OCR và giọng nói ở M3. Dịch vụ được chọn theo chính sách xử lý dữ liệu. |
| Huấn luyện | Worker Rust xuất dữ liệu và ghi phiên bản | Tác vụ fine-tune chạy ngoài backend, trên hạ tầng có GPU. Rust gọi endpoint suy luận sau khi đăng ký phiên bản được duyệt. |

Server và worker có thể cùng chạy trên một máy nhỏ. Khi triển khai nhiều máy, worker và endpoint mở tài liệu cần cùng truy cập được kho bản gốc theo phiên bản. Model lớn, PostgreSQL và Qdrant có thể chạy ngoài máy người dùng. [Axum Router](https://docs.rs/axum/latest/axum/struct.Router.html) · [SQLx](https://docs.rs/sqlx/latest/sqlx/) · [Qdrant Points](https://qdrant.tech/documentation/manage-data/points/)

## Thư mục mã nguồn dự kiến

```text
ai-van-hanh/
  Cargo.toml
  src/
    lib.rs
    bin/
      server.rs            # Khởi động API và web
      worker.rs            # Chạy worker và lệnh quét theo root
    http/                  # Endpoint, phiên đăng nhập và middleware
    authorization/         # Vai trò, phạm vi và chính sách dữ liệu
    questions/             # Lập kế hoạch, thực thi và kiểm chứng câu hỏi
    tools/                 # Tra mã lỗi, tài liệu, báo cáo và adapter MCP
    documents/             # Scanner, phiên bản, parser và tìm kiếm
    models/                # Client model, định tuyến và fallback
    reviews/               # Phiếu duyệt và đáp án đã sửa
    datasets/              # Tuyển chọn và xuất tập huấn luyện ở M4
  migrations/
  web/
  tests/
    fixtures/
```

Khởi đầu với một Cargo package, hai binary dùng chung thư viện trong package. Các thư mục trên được tạo khi có task tương ứng. `APP_DATABASE_URL`, `BUSINESS_DATABASE_URL`, `DATA_ROOT`, cấu hình model và khóa API được nạp từ môi trường triển khai. M2 bổ sung cấu hình Qdrant và hồ sơ embedding.

## Luồng xử lý một yêu cầu

1. API xác thực người dùng và gán phạm vi truy cập, mã yêu cầu và cuộc hội thoại. Phạm vi được suy ra từ phiên đăng nhập và quyền đã cấp.
2. Router tạo kế hoạch gồm loại câu hỏi, trường còn thiếu và các công cụ được phép. M1 dùng luật theo mã lỗi, ý định và tham số đã có. Bộ phân loại học từ dữ liệu duyệt xuất hiện ở M4.
3. Backend kiểm tra tham số rồi thực thi công cụ. Kết quả có kiểu dữ liệu cụ thể và mã căn cứ. Khi hai tool độc lập có thể gọi song song.
4. Câu tra cứu đơn giản có thể trình bày trực tiếp từ kết quả đã định kiểu. Với câu tổng hợp, model nhỏ soạn bản nháp từ các căn cứ được phép gửi. Khi bản nháp thiếu liên kết với nguồn hoặc cần suy luận qua nhiều điều kiện, thử model mạnh trong giới hạn cấu hình. Thiếu thông tin đầu vào quan trọng thì hỏi lại.
5. Bộ kiểm chứng đối chiếu mã nguồn mà model gắn vào câu trả lời, trạng thái tài liệu và quyền xem. Các số, đơn vị và kỳ báo cáo được kết xuất từ trường dữ liệu đã định kiểu. Với các nhận định tổng hợp còn mâu thuẫn hoặc khó kiểm chứng, chuyển chuyên gia.
6. API trả kết quả và lý do khi chỉ trả được một phần hoặc cần duyệt. Mọi lần nâng cấp model, chuyển dự phòng hoặc duyệt được ghi cùng mã yêu cầu. Nội dung nhạy cảm trong log tuân theo chính sách lưu trữ.

### Ba quyết định của router

| Quyết định | Tín hiệu | Hành động |
| --- | --- | --- |
| Chọn nguồn | Mã lỗi, loại số liệu, câu hỏi quy trình, dòng máy, ngôn ngữ | Chọn SQL/API, tìm tài liệu, cả hai, hoặc hỏi thêm tham số |
| Chọn năng lực xử lý | Số nguồn cần tổng hợp, kết quả kiểm chứng, mức độ đủ dữ liệu | Dùng kết quả công cụ trực tiếp, model nhỏ, model mạnh hoặc chuyên gia |
| Chọn tuyến dự phòng | Timeout, lỗi tạm thời, giới hạn tốc độ hoặc quota | Chuyển tới tuyến còn khả dụng theo ngân sách và quyền dữ liệu |

Lưu cấu hình model bằng mã API đã xác minh khi tích hợp, cùng nhà cung cấp, tính năng, giá và phạm vi dữ liệu được phép. Với ca khó có thể cấu hình GPT-6.2 Astra, Claude Opus, Gemini hoặc Qwen 35B nếu tài khoản có quyền dùng. Free Claude Code là một cổng API tùy chọn cho các tuyến tương thích. Khi dùng cổng, cấu hình dự phòng của cổng phải giữ được quyền dữ liệu và trần chi phí của route. Backend ghi model thực tế nếu tuyến trả về thông tin đó, và ghi không xác định nếu thiếu provenance. [Danh mục OpenAI API](https://developers.openai.com/api/docs/models) · [Free Claude Code API](https://github.com/free-claude-code-app/free-claude-code#use-the-api-directly)

Mỗi yêu cầu có thời hạn tổng, số lần thử tối đa và trần chi phí theo cấu hình. Với `429`, ghi cooldown theo phạm vi quota của nhà cung cấp và thời gian reset họ trả về nếu có. Khi một quota dùng chung đã hết, thử nhà cung cấp có quota riêng. Khi mọi tuyến đều hết, trả phần đã kiểm chứng nếu có hoặc báo cần thử lại/chuyển duyệt. Giá và giới hạn được lấy từ cấu hình của từng tuyến.

## Hợp đồng công cụ

| Công cụ | Đầu vào nghiệp vụ | Dữ liệu trả về |
| --- | --- | --- |
| `lookup_error` | Mã lỗi chuẩn hóa, dòng máy nếu có | Mã bản ghi, mô tả, dòng máy, thời điểm truy xuất |
| `search_docs` | Câu truy vấn, mã lỗi, bộ lọc tài liệu phù hợp | Các đoạn từ phiên bản có hiệu lực, trang/mục và mã căn cứ |
| `get_report` | Loại báo cáo đã định nghĩa, khoảng thời gian, bộ lọc | Giá trị có kiểu, đơn vị, kỳ, thời điểm và mã nguồn |

Backend gắn phạm vi từ danh tính và kiểm tra lại tại công cụ. SQL đi qua truy vấn có tham số, tài khoản đọc, giới hạn dòng và thời gian thực thi. API nghiệp vụ gọi các đích đã cấu hình. Tài liệu và kết quả công cụ được truyền cho model như dữ liệu tham khảo. Từ M3, adapter MCP công bố các công cụ có schema, dùng chung quyền truy cập và logic thực thi với router. [Đặc tả công cụ MCP](https://modelcontextprotocol.io/specification/latest/server/tools)

## API nội bộ đề xuất

| Endpoint | Kết quả |
| --- | --- |
| `POST /v1/questions` | Tạo yêu cầu, nhận `request_id` và trạng thái/đáp án nếu đã sẵn sàng |
| `GET /v1/questions/{request_id}` | Đọc trạng thái, đáp án đang có hiệu lực và căn cứ trong phạm vi của người gọi |
| `GET /v1/sources/{version_id}` | Mở bản nguồn theo phiên bản đã dẫn, áp dụng lại quyền và tình trạng thu hồi |
| `GET /v1/evidence/{evidence_id}` | Xem giá trị đã trích từ SQL/API, bộ lọc và thời điểm tra cứu nếu còn quyền xem |
| `POST /v1/answers/{answer_id}/feedback` | Báo sai hoặc đánh dấu hữu ích, có khả năng liên kết tới phiếu duyệt |
| `GET /v1/reviews`, `POST /v1/reviews/{id}/decision` | Chuyên gia xem phiếu, sửa/duyệt/yêu cầu bổ sung. Mỗi quyết định tạo một bản ghi kèm phiên bản. |
| `POST /v1/admin/roots/{id}/scan`, `GET /v1/admin/index-jobs` | Quản trị viên yêu cầu quét và xem kết quả xử lý theo nguồn |

Trạng thái trả lời gồm `received`, `processing`, `answered`, `partial`, `needs_clarification`, `pending_review` và `failed`. Với `pending_review`, người vận hành thấy trạng thái và phần đã kiểm chứng nếu có. Chuyên gia có quyền xem bản nháp và các căn cứ cần đối chiếu. Một căn cứ có loại nguồn, tiêu đề, mã phiên bản hoặc bản ghi, vị trí và link nội bộ. Kết quả từ SQL/API có thể thêm thời điểm truy xuất, tham số lọc đã áp dụng và đơn vị.

## Dữ liệu cho model nhỏ

Câu đã duyệt được lưu cùng nhãn công cụ, căn cứ, đáp án chuẩn, phiên bản nguồn và quyền sử dụng. Tập huấn luyện chỉ nhận mẫu đủ điều kiện và đã khử định danh khi cần. Tách theo nhóm sự cố hoặc họ tài liệu trước khi chia train/validation/test. Đo đúng tuyến, tỷ lệ hỏi lại đúng lúc, sai số liệu, trích dẫn sai và tỷ lệ gọi model mạnh.

Mỗi dòng JSONL có `sample_id`, `group_id`, `task_type`, câu hỏi đã xử lý và nhãn mong đợi. Mẫu để train model trả lời có thêm ngữ cảnh được phép dùng, căn cứ tham chiếu và đáp án chuẩn. Manifest lưu phiên bản dataset, schema và checksum của từng tệp. Hồ sơ nội bộ giữ nguồn gốc, quyền dùng và liên kết tới phiếu duyệt.

Ưu tiên huấn luyện bộ phân loại bằng nhãn do chuyên gia xác nhận. Với model sinh câu trả lời, ưu tiên mẫu do chuyên gia viết hoặc từ nguồn cho phép huấn luyện. Bản nháp được chuyên gia sửa vẫn giữ nguồn gốc. Đầu ra từ API thương mại cần được kiểm tra theo điều khoản áp dụng cho tài khoản và mục đích sử dụng trước khi xuất mẫu. [OpenAI Services Agreement](https://openai.com/policies/services-agreement/) · [Anthropic Commercial Terms](https://www.anthropic.com/legal/commercial-terms) · [Điều khoản Gemini API](https://ai.google.dev/gemini-api/terms)
