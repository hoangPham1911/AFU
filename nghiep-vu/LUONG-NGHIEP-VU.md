# Luồng nghiệp vụ

[Về mục lục](../INDEX.md) · [Checklist triển khai](../trien-khai/CHECKLIST.md)

## Vai trò

| Vai trò | Việc thực hiện |
| --- | --- |
| Người vận hành | Đặt câu hỏi, bổ sung dòng máy hoặc khoảng thời gian, mở nguồn và báo câu trả lời sai |
| Chuyên gia | Xem căn cứ, sửa hoặc duyệt câu trả lời, xác nhận nhãn định tuyến và chất lượng mẫu |
| Quản trị viên | Quản lý thư mục nguồn, quyền truy cập, chính sách cloud, nhà cung cấp model và phát hành phiên bản |
| Hệ thống | Tiếp nhận câu hỏi, lấy dữ liệu, kiểm chứng, điều phối model, lập chỉ mục và ghi nhận kết quả |

## Từ tiếp nhận đến trả lời

| Mã | Luồng | Cách xử lý | Kết quả mong đợi |
| --- | --- | --- | --- |
| NV-01 | Tiếp nhận câu hỏi | Xác định người dùng và phạm vi truy cập. Chuẩn hóa câu hỏi văn bản. M3 bổ sung ảnh hoặc giọng nói và giữ thông tin nguồn của phần trích xuất. | Câu hỏi có mã theo dõi và ngữ cảnh được phép dùng. Đầu vào chưa rõ thì yêu cầu bổ sung. |
| NV-02 | Nạp hoặc cập nhật tài liệu | Quản trị viên thêm tệp vào thư mục đã đăng ký hoặc upload qua vùng chờ ở M3. Worker phát hiện thay đổi, lưu bản gốc theo phiên bản, trích chữ, lập chỉ mục và công bố phiên bản theo quyền của thư mục nguồn. | Tài liệu hợp lệ tra cứu được. Tệp lỗi có trạng thái xử lý và lý do. Phiên bản đã công bố vẫn phục vụ trong lúc xử lý phiên bản thay thế. |
| NV-03 | Tra mã lỗi | Router nhận diện mã như `ELT-0005` và gọi công cụ tra cứu chính xác với phạm vi được cấp quyền. Nếu mã dùng cho nhiều dòng máy và người dùng chưa chỉ rõ, hệ thống hỏi lại. | Hiện mô tả mã, dòng máy nếu có và nguồn dữ liệu nghiệp vụ. |
| NV-04 | Hỏi tài liệu hoặc quy trình | Tìm tài liệu theo từ khóa, dòng máy, ngôn ngữ và quyền truy cập. M2 bổ sung tìm theo ngữ nghĩa. Model nhận các đoạn đã chọn để trả lời. | Có liên kết tới đúng phiên bản và trang hoặc mục. Khi thiếu căn cứ, yêu cầu thông tin bổ sung hoặc chuyển duyệt tùy tình huống. |
| NV-05 | Tra kết hợp mã lỗi và hướng dẫn | Với “ELT-0005 là gì, có hướng dẫn sửa không?”, gọi tra mã và tìm tài liệu độc lập nếu đã có đủ dòng máy. Nếu cần kết quả tra mã để biết đúng phiên bản thiết bị, tra mã trước rồi mới tìm hướng dẫn. | Trả riêng phần mô tả lỗi và phần hướng dẫn, mỗi phần có nguồn tương ứng. |
| NV-06 | Truy vấn số liệu và báo cáo | Xác nhận cơ sở, khoảng thời gian và bộ lọc. Gọi truy vấn SQL tham số hóa hoặc công cụ API đã cấu hình. Backend giữ giá trị, đơn vị, kỳ báo cáo và thời điểm truy xuất. | Số tổng hợp khớp dữ liệu nguồn. Nếu thiếu kỳ báo cáo hay đơn vị thì hỏi lại trước khi chạy. |
| NV-07 | Nâng cấp model và chuyển dự phòng | Nếu dữ liệu đủ nhưng câu hỏi cần đối chiếu nhiều nguồn hoặc bản nháp không qua kiểm chứng, router gọi một model mạnh. Khi nhà cung cấp quá tải hoặc hết quota, thử tuyến dự phòng đã cấu hình trong giới hạn thời gian và chi phí. | Có câu trả lời vượt kiểm tra, câu trả lời một phần có căn cứ, hoặc trạng thái chờ duyệt. Lưu model thực tế đã dùng. |
| NV-08 | Kiểm chứng, duyệt và phản hồi | Backend kiểm tra nguồn đi kèm, kết quả công cụ và quyền xem. Ca bị gắn cờ tạo phiếu duyệt. Chuyên gia có thể sửa, duyệt, trả lại hoặc yêu cầu bổ sung dữ liệu. Người vận hành có thể báo sai sau khi nhận đáp án. | Trả trạng thái rõ ràng. Các lần duyệt và chỉnh sửa gắn với câu hỏi, người thực hiện và phiên bản căn cứ. |

## Từ duy trì dữ liệu đến cải thiện model

| Mã | Luồng | Cách xử lý | Kết quả mong đợi |
| --- | --- | --- | --- |
| NV-09 | Thu hồi hoặc cập nhật quyền tài liệu | Quản trị viên thu hồi tài liệu hoặc đổi quyền. Worker cũng phát hiện tệp bị mất sau các lần quét xác nhận. Backend áp dụng trạng thái và quyền mới khi tìm và khi mở nguồn. | Tài liệu đã thu hồi biến mất khỏi kết quả mới. Nguồn cũ chỉ mở được nếu trạng thái và chính sách lưu trữ còn cho phép. |
| NV-10 | Tuyển chọn mẫu huấn luyện | Lấy ca đã duyệt, xác minh quyền sử dụng và khử định danh theo chính sách. Chọn cả ca dễ, ca dùng nhiều công cụ, ca hỏi lại và ca model từng xử lý sai. Ghi nguồn, nhãn và phiên bản đáp án. | Có tập dữ liệu được chốt theo phiên bản, đủ căn cứ để kiểm tra từng mẫu. |
| NV-11 | Huấn luyện và phát hành | Huấn luyện bộ phân loại luồng trước. Khi có đủ mẫu, fine-tune model trả lời nhỏ. So với bản đang chạy trên tập kiểm thử giữ riêng, chạy thử giới hạn rồi mới mở rộng. | Có báo cáo đánh giá, mã phiên bản model, cấu hình đang dùng và phương án quay lui. |
| NV-12 | Vận hành và khôi phục | Theo dõi lỗi API, lượt chuyển model, chi phí, độ trễ, tiến độ lập chỉ mục, phiếu duyệt và số bản cập nhật chưa xử lý. Sao lưu tệp, metadata và các bản dữ liệu đã xuất theo chính sách. | Có thể tìm nguyên nhân lỗi theo mã theo dõi, chạy lại tác vụ và khôi phục dữ liệu bằng quy trình đã thử. |

## Quy tắc quyết định ban đầu

| Tình huống | Quyết định |
| --- | --- |
| Chỉ có một kết quả tra mã chính xác | Dùng kết quả nghiệp vụ và dẫn nguồn ngay |
| Thiếu dòng máy, cơ sở hoặc thời gian làm thay đổi kết quả | Hỏi một câu ngắn để lấy thông tin còn thiếu |
| Một trong hai nguồn tạm thời lỗi | Hiện phần đã xác minh nếu có ích và báo phần đang thiếu |
| Có đủ nguồn nhưng cần tổng hợp nhiều điều kiện | Gọi model mạnh đã được phép xử lý dữ liệu đó |
| Nguồn mâu thuẫn hoặc hướng dẫn cần thẩm định theo quy định | Tạo phiếu duyệt và giữ căn cứ đi kèm |
| Câu trả lời đã duyệt chứa dữ liệu nhạy cảm hoặc chưa rõ quyền huấn luyện | Giữ trong luồng vận hành theo quyền truy cập và chặn xuất mẫu |

Ví dụ trong tài liệu là dữ liệu giả lập. Với dữ liệu thật, chủ sở hữu nghiệp vụ xác nhận trường bắt buộc, thứ tự ưu tiên của nguồn và loại câu trả lời cần chuyên gia duyệt.
