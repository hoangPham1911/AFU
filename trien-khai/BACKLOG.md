# Backlog triển khai Rust

[Về mục lục](../INDEX.md) · [Checklist](CHECKLIST.md) · [Kiến trúc Rust](../kien-truc/RUST.md) · [Chỉ mục thư mục](../kien-truc/INDEX-TAI-LIEU.md)

Cột **Sau** liệt kê các task cần hoàn thành trước. Dấu gạch ngang nghĩa là có thể bắt đầu ngay. Task trong cùng mốc có thể làm song song khi đã đủ phụ thuộc.

## M0

| Mã | Việc cần làm | Sau | Tiêu chí nghiệm thu |
| --- | --- | --- | --- |
| T01 | Tạo fixture và ca kỳ vọng cho mã lỗi, tài liệu và quyền | — | Có hai phạm vi thử nghiệm, hai dòng máy, tài liệu thay thế, tệp hỏng và bảng kết quả cho ca tra mã, tìm tài liệu, hỏi lại và mâu thuẫn. |
| T02 | Khởi tạo Cargo project, server Axum, worker Tokio và cấu hình môi trường | — | Server có đầu dò sống/sẵn sàng. Worker có lệnh quét và lệnh chạy. Cấu hình sai báo rõ trường lỗi. `cargo fmt --check`, `cargo clippy --all-targets` và `cargo test` chạy được. |
| T03 | Tạo migrations PostgreSQL và sự kiện theo dõi | T02 | Tạo cơ sở dữ liệu từ trống. Cùng một `request_id` nối được câu hỏi, công cụ và phiếu duyệt. Log có cấu trúc và che giá trị bí mật. |
| T04 | Thêm xác thực và kiểm tra vai trò, phạm vi | T03 | Người dùng không tự đổi được phạm vi qua body. Endpoint trả lỗi với danh tính hoặc quyền sai. Tài khoản giả chỉ bật trong môi trường test/dev. |
| T05 | Tạo cấu hình quyền gửi dữ liệu lên cloud và dùng cho huấn luyện | T04 | Hai quyền được kiểm tra độc lập. Test chứng minh đoạn tài liệu bị cấm cloud bị chặn trước khi gửi. Có model giả để chạy test offline. |

## M1

| Mã | Việc cần làm | Sau | Tiêu chí nghiệm thu |
| --- | --- | --- | --- |
| T06 | Đăng ký root và viết scanner thư mục | T03, T04 | Root gắn phạm vi. Scan đệ quy chỉ lấy tệp hợp lệ trong root. Đường dẫn thoát root, symlink và junction được chặn. Scan lỗi ghi trạng thái riêng. |
| T07 | Lưu quan sát tệp và tạo job có khóa chống trùng | T06 | Quét lặp tệp không đổi không tạo phiên bản mới. Job hết lease được chạy lại. Scan chưa hoàn tất không làm tài liệu biến mất. |
| T08 | Lưu bản gốc theo phiên bản và trích xuất TXT, MD, PDF có lớp chữ | T07 | Checksum khớp bản gốc. TXT/MD theo UTF-8, PDF giữ số trang. PDF scan cần OCR hoặc tệp lỗi đều có trạng thái hiển thị. |
| T09 | Chia đoạn, tạo chỉ mục từ khóa và bảng mã lỗi xuất hiện | T08 | Fixture tìm được `ELT-0005` bằng đối sánh chính xác và cụm tiếng Việt khi gõ có hoặc không dấu. Mỗi đoạn có vị trí trích dẫn. |
| T10 | Công bố, thu hồi và khôi phục phiên bản chỉ mục | T07, T09 | Lỗi xử lý giữ phiên bản trước nếu còn hợp lệ. Job chậm không ghi đè bản mới. Thu hồi ẩn khỏi truy xuất mới. Quay lại bản trước bằng thao tác quản trị có nhật ký. |
| T11 | Tạo đối tượng căn cứ và endpoint mở nguồn | T04, T10 | URL nguồn mở đúng tệp và phiên bản. Kiểm tra lại quyền khi mở. Người ngoài phạm vi bị từ chối kể cả khi có URL. |
| T12 | Tạo công cụ `lookup_error` qua SQL chỉ đọc | T01, T04 | Truy vấn theo mã chuẩn hóa và phạm vi dùng tham số ràng buộc. Trả kết quả định kiểu cùng mã bản ghi và thời điểm tra. |
| T13 | Viết router và bộ thực thi `lookup_error`/`search_docs` | T11, T12 | Router chọn đúng công cụ cho câu chỉ có mã, chỉ tìm tài liệu, câu kết hợp và câu thiếu dòng máy. Gọi song song khi hai công cụ độc lập. |
| T14 | Viết client một model cloud và nối model giả | T05, T13 | Client nhận ngữ cảnh đã lọc, gọi API với timeout và đọc đáp án có cấu trúc. Cùng hợp đồng chạy với model giả trong test. |
| T15 | Kiểm chứng đáp án và tạo phiếu duyệt | T03, T11, T14 | Nguồn ngoài danh sách căn cứ bị chặn. Số liệu định kiểu được trình bày theo kết quả công cụ. Câu mâu thuẫn tạo phiếu chứa nguồn và lý do. |
| T16 | Dựng web chat và các màn hình quản trị tối thiểu | T07, T11, T15 | Người vận hành chat, mở nguồn và báo sai. Chuyên gia sửa/duyệt theo quyền. Quản trị xem trạng thái index. Client có thể xem kết quả cập nhật sau duyệt. |
| T17 | Chạy kiểm thử đầu cuối và ghi mốc chất lượng | T01, T10, T16 | Chạy qua các ca M1 trong checklist, bao gồm lỗi giữa chừng, thu hồi, quyền và thay thế phiên bản. Lưu kết quả kiểm thử và các lỗi còn mở. |

## M2

| Mã | Việc cần làm | Sau | Tiêu chí nghiệm thu |
| --- | --- | --- | --- |
| T18 | Tạo adapter embedding và hồ sơ phiên bản | T05, T09 | Lưu model, chiều vector, cấu hình chia đoạn và kiểu khoảng cách. Giới hạn batch. Dữ liệu cấm ra ngoài chỉ có thể dùng embedding nội bộ được cấu hình hoặc tìm từ khóa. |
| T19 | Thêm Qdrant, khóa point ổn định và đối soát | T10, T18 | Chạy lại batch không nhân bản point. Kết quả vector không phục vụ phiên bản chưa công bố. Dừng Qdrant vẫn tra từ khóa được. Đổi model embedding bằng collection mới và có thể quay lại. |
| T20 | Hợp nhất kết quả mã lỗi, từ khóa và vector | T11, T19 | Mã khớp chính xác được ưu tiên. Kết quả đều qua kiểm tra quyền và phiên bản. Đo khả năng tìm đúng nguồn trên fixture so với chỉ tìm từ khóa. |
| T21 | Thêm tuyến model mạnh và model dự phòng | T14, T15 | Mô phỏng `429` và timeout rồi thử tuyến kế tiếp nếu ngân sách cho phép. Dừng khi hết số lần thử/thời hạn. Tuyến ngoài danh sách cho phép bị chặn. Lưu model và nhà cung cấp đã dùng. |
| T22 | Thêm công cụ báo cáo và lọc số liệu | T12, T13, T15 | Tổng, kỳ, đơn vị và phạm vi khớp với fixture. Bộ lọc thiếu hoặc vượt quyền bị chặn. Nguồn báo cáo đi kèm đáp án. |
| T23 | Tự động quét, đối soát hồ sơ và theo dõi tiến độ | T07, T19, T21 | Có thể lên lịch quét và chạy lại theo root. Phát hiện job tồn, nguồn lỗi, lệch index và lần chuyển model qua trang trạng thái hoặc số liệu vận hành. |
| T24 | Viết và diễn tập sao lưu/khôi phục | T20, T23 | Khôi phục PostgreSQL và tệp gốc trên môi trường khác. Dựng lại Qdrant hoặc khôi phục snapshot rồi đối soát. Mở được nguồn có quyền và trả lại kết quả đúng cho ca chuẩn. |

## M3

| Mã | Việc cần làm | Sau | Tiêu chí nghiệm thu |
| --- | --- | --- | --- |
| T25 | Thêm upload, xử lý ảnh và OCR PDF scan | T05, T08, T16 | Kiểm tra loại và kích thước tệp. Upload đi qua thư mục chờ. Trang OCR có vị trí và trạng thái chất lượng. Một ca OCR kém đi vào duyệt. |
| T26 | Thêm giọng nói và bước xác nhận bản chép | T05, T16 | Nhận tệp âm thanh có giới hạn, trả bản chép để sửa, chỉ gửi bản đã xác nhận vào router. Lỗi chuyển giọng nói có thể chuyển sang nhập chữ. |
| T27 | Mở công cụ qua MCP bằng adapter Rust | T13, T22 | Client được cấp quyền gọi được tool đã công bố. Đầu vào sai schema hoặc ngoài phạm vi bị chặn. Công cụ dùng cùng logic nghiệp vụ với đường gọi nội bộ. |
| T28 | Kết nối một nguồn API nghiệp vụ thật khi có quyền truy cập | T04, T12, T22 | Nguồn API trả dữ liệu kiểu hóa theo cùng hợp đồng căn cứ. Kiểm thử lỗi timeout, dữ liệu thiếu và truy vấn ngoài phạm vi bằng adapter giả. Kết nối thật xác nhận bằng một ca truy cập được cấp phép. |

## M4

| Mã | Việc cần làm | Sau | Tiêu chí nghiệm thu |
| --- | --- | --- | --- |
| T29 | Tuyển mẫu từ ca đã duyệt và kiểm tra nguồn gốc | T05, T16, T17 | Mỗi mẫu có quyền sử dụng, nhãn, căn cứ, phiên bản đáp án và trạng thái khử định danh. Mẫu chờ duyệt hoặc thiếu quyền không xuất được. |
| T30 | Xuất JSONL và chia bộ dữ liệu theo nhóm | T29 | Có manifest, checksum và phiên bản schema. Các biến thể cùng sự cố hoặc họ tài liệu nằm trong cùng một tập. Có thể tái tạo lần xuất từ bản chốt. |
| T31 | Huấn luyện bộ phân loại định tuyến | T13, T30 | So với router luật trên tập giữ riêng. Báo cáo nhầm lẫn các nhóm và tỷ lệ chọn sai công cụ. Có cấu hình quay về router luật. |
| T32 | Fine-tune một model trả lời nhỏ trên máy có GPU | T30 | Có dữ liệu đã duyệt, phiên bản model gốc, tham số huấn luyện và adapter. Backend Rust nạp phiên bản qua endpoint suy luận đã cấu hình. |
| T33 | Đánh giá bộ phân loại và model trả lời | T21, T31, T32 | Đo đúng công cụ, đúng căn cứ, sai số liệu, tỷ lệ nâng cấp model và độ trễ. Kiểm tra lại các ca phân quyền và ca thiếu dữ liệu trước phát hành. |
| T34 | Đăng ký phiên bản, chạy thử giới hạn và quay lui | T24, T33 | Có cấu hình phiên bản theo phạm vi chạy thử, kết quả so sánh với bản cũ và thao tác rollback đã diễn tập. |

M1 đạt với dữ liệu giả lập. Trước khi dùng dữ liệu thật, cần có root được cấp quyền, nguồn nghiệp vụ chỉ đọc, danh sách dữ liệu đủ quyền gửi lên cloud và người duyệt được chỉ định. M4 bắt đầu tuyển mẫu từ lúc M1 có ca đã duyệt. Thời điểm huấn luyện phụ thuộc vào chất lượng và độ phủ của dữ liệu.
