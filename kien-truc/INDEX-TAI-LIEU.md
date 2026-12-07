# Thiết kế chỉ mục tài liệu lưu theo thư mục

[Về mục lục](../INDEX.md) · [Kiến trúc Rust](RUST.md) · [Task lập chỉ mục](../trien-khai/BACKLOG.md#m1)

Bản local hiện hỗ trợ lập chỉ mục nội dung Office, PDF và các tệp văn bản. Những định dạng khác có thể được lưu gốc và lập chỉ mục tên. Với bản local, bản gốc theo phiên bản nằm trong PostgreSQL, còn cây thư mục bên dưới mô tả bố trí tệp dự kiến khi mở rộng lưu trữ. [Danh sách định dạng và thao tác tải lên](../trien-khai/CHAY-THU-FCC.md#tài-liệu-và-định-dạng)

## Thư mục dữ liệu

```text
DATA_ROOT/
  documents/<root_slug>/                         # Thư mục nguồn đã đăng ký
    catalog/                                     # Danh mục, mã lỗi tham chiếu
    guides/                                      # Hướng dẫn, quy trình
    reports/                                     # Tài liệu báo cáo tĩnh
  incoming/<upload_id>/                          # Tệp chờ kiểm tra khi có upload
  originals/<workspace_id>/<doc_id>/<version_id>/
    source.<ext>                                 # Bản gốc bất biến theo phiên bản
  extracted/<workspace_id>/<doc_id>/<version_id>/
    blocks.jsonl                                 # Văn bản đã trích với tọa độ nguồn
  quarantine/<job_id>/                           # Tệp lỗi được phép lưu để xử lý
  manifests/index/<export_id>.json                # Danh mục phiên bản để đối soát
  exports/datasets/<dataset_version>/            # Mẫu và manifest đã được duyệt xuất
```

Worker chỉ quét những đường dẫn đã đăng ký bên dưới `documents/`. Các thư mục như `catalog/` và `guides/` giúp quản trị viên tổ chức tệp. Quyền truy cập đến từ cấu hình root và quyền của người dùng trong PostgreSQL. Báo cáo tĩnh nằm trong thư mục tài liệu. Số liệu mới của hệ thống vận hành đi qua công cụ SQL/API.

Tên tệp lưu bản gốc do backend tạo. Đường dẫn tương đối dùng để theo dõi tệp trong một root, còn link gửi cho người dùng dùng mã phiên bản, ví dụ `/v1/sources/{version_id}#page=12` với PDF. Endpoint kiểm tra quyền và tình trạng thu hồi trước khi mở bản gốc. Vị trí cho TXT/Markdown dùng dòng hoặc tiêu đề mục trong phần xem tài liệu.

## Thành phần của chỉ mục

| Nơi lưu | Thông tin |
| --- | --- |
| Thư mục `documents/` | Tệp đầu vào do quản trị viên cập nhật |
| `originals/` và `extracted/` | Bản gốc bất biến, phần trích chữ theo phiên bản và vị trí nguồn |
| PostgreSQL | Trạng thái nguồn, phiên bản đang công bố, quyền, metadata đoạn, chỉ mục từ khóa, mã lỗi chính xác và hàng đợi |
| Qdrant từ M2 | UUID đoạn, vector và payload tối thiểu gồm mã phạm vi, tài liệu và phiên bản |
| Manifest trong `manifests/index/` | Bản xuất theo thời điểm, gồm root, đường dẫn tương đối, phiên bản có hiệu lực, checksum và hồ sơ index để kiểm tra hoặc dựng lại |

PostgreSQL quyết định phiên bản nào được phục vụ và ai có quyền xem. Qdrant trả về ứng viên tìm kiếm, sau đó backend đối chiếu lại với PostgreSQL. Manifest là bản xuất đối soát. [Qdrant Points](https://qdrant.tech/documentation/manage-data/points/) · [Qdrant Filtering](https://qdrant.tech/documentation/search/filtering/)

## Mô hình metadata

| Bảng | Trường và khóa quan trọng |
| --- | --- |
| `source_roots` | `id`, `workspace_id`, đường dẫn đã xác thực, phạm vi site mặc định, chế độ công bố, loại tệp được nhận |
| `documents` | `id`, `root_id`, `relative_key`, tên hiển thị, dòng máy, ngôn ngữ, `active_version_id`, trạng thái, số thứ tự lần quan sát mới nhất. Duy nhất theo root và khóa đường dẫn. |
| `document_versions` | `id`, `document_id`, SHA-256, hồ sơ trích xuất/chia đoạn, đường dẫn bản gốc, ngày hiệu lực, trạng thái xử lý. Khóa chống trùng theo tài liệu, hash và hồ sơ xử lý. |
| `chunks` | `id`, `version_id`, số thứ tự, trang hoặc mục, vị trí trong văn bản trích xuất, đoạn văn gốc, bản chuẩn hóa dùng cho tìm kiếm và `tsvector` |
| `chunk_error_codes` | `chunk_id`, mã lỗi chuẩn hóa để khớp chính xác và đánh chỉ mục theo mã |
| `scan_runs`, `index_jobs` | Root hoặc tài liệu, mã lần quét, số lần thử, trạng thái, hạn lease, thời điểm thử tiếp và lỗi gần nhất |
| `index_profiles`, `vector_builds` (M2) | Hồ sơ embedding, chiều vector, tên collection, trạng thái và kết quả đồng bộ theo phiên bản tài liệu |

Đường dẫn tương đối so sánh theo quy tắc của hệ thống tệp tại root, đồng thời giữ tên gốc để hiển thị. SHA-256 dùng phát hiện thay đổi trong cùng tài liệu. Khi đổi tên qua phần quản trị có thể giữ `doc_id`. Đổi tên trực tiếp trên đĩa được xử lý thành đường dẫn mới xuất hiện và đường dẫn cũ bị mất, để scanner xử lý nhất quán cả khi có hai tệp cùng nội dung.

## Chu trình lập chỉ mục

1. **Quét và đối chiếu.** Worker duyệt root đã đăng ký. Chuẩn hóa và kiểm tra biên đường dẫn, bỏ symlink/junction, áp giới hạn loại và kích thước. Quyền ghi vào thư mục nguồn được giới hạn cho tài khoản quản trị nguồn. File upload do backend ghi trong `incoming/`.
2. **Chụp phiên bản ổn định.** Sao chép tệp vào vùng tạm, tính checksum, kiểm tra tệp có bị thay trong khi đọc hay không. Với tệp đang được ghi thì xếp lịch thử lại. Khi bản sao hoàn chỉnh, chuyển từ tệp tạm sang đường dẫn bản gốc trong cùng vùng lưu trữ rồi mới công bố. Tệp không đổi bỏ qua xử lý lại.
3. **Trích xuất.** M1 xử lý TXT và Markdown UTF-8, PDF có lớp chữ. Giữ tiêu đề mục, trang hoặc khoảng dòng. M3 bổ sung OCR cho ảnh/PDF scan. Ghi thông tin lỗi để quản trị viên xử lý tệp hỏng hoặc định dạng chưa hỗ trợ.
4. **Chia đoạn và lưu căn cứ.** Chia theo mục hoặc trang trước, dùng kích thước cấu hình và độ chồng lấn nhỏ khi đoạn dài. Giữ mã lỗi, tiêu đề và tọa độ gốc cho từng đoạn. Lưu đoạn và chỉ mục SQL ở phiên bản đang chuẩn bị.
5. **Công bố.** Trong một giao dịch PostgreSQL, đối chiếu kết quả với lần quan sát mới nhất và chính sách công bố, rồi cập nhật `active_version_id`. Nếu một job cũ hoàn thành sau job mới, job cũ không được kích hoạt. Nếu phiên bản mới lỗi, bản đã công bố tiếp tục phục vụ khi còn hiệu lực và đủ quyền.
6. **Đồng bộ vector.** Từ M2, lúc công bố ghi job vector trong cùng giao dịch SQL. Worker upsert theo UUID ổn định cho từng đoạn trong collection của hồ sơ. Khi Qdrant chưa sẵn sàng, tìm từ khóa vẫn dùng bản mới. Kết quả vector cũ bị loại bằng phiên bản và quyền trong PostgreSQL, sau đó được dọn theo lịch.

Job có khóa chống trùng, lease có hạn và mã lần nhận việc. Cập nhật hoàn tất chỉ thành công khi mã nhận việc còn hiệu lực. Thử lại lỗi tạm thời với giới hạn. Lỗi trích xuất cố định chờ quản trị viên xử lý hoặc thay tệp.

### Xóa tệp, thu hồi và quay lui

- Một phiên quét đầy đủ ghi danh sách tệp đã thấy. Nếu root không truy cập được hoặc quét lỗi, phiên đó không được dùng để kết luận tệp bị mất.
- Tệp phải vắng trong hai lần quét đầy đủ liên tiếp, cách nhau ít nhất khoảng chờ cấu hình, mới chuyển sang trạng thái mất. Khi đó tài liệu ngừng xuất hiện trong truy xuất mới.
- Quản trị viên có thể thu hồi ngay bằng trạng thái trong PostgreSQL. Lần quét sau giữ trạng thái thu hồi đến khi người có quyền chủ động công bố lại.
- Quay lui chọn một phiên bản còn dữ liệu, còn quyền và hợp lệ về nghiệp vụ, rồi cập nhật con trỏ phiên bản theo nhật ký quản trị. Nếu cần, xếp job dựng lại vector. Việc giữ hoặc xóa các bản gốc cũ theo chính sách lưu trữ.

## Tra cứu

1. Chuẩn hóa mã lỗi riêng và ưu tiên khớp chính xác, ví dụ `elt-0005` thành `ELT-0005`. Với từ khóa, lập chỉ mục từ cả bản có dấu và bản không dấu. Áp dụng cùng quy tắc chuẩn hóa Unicode và đổi `đ` thành `d` cho bản không dấu ở lúc lập index và lúc truy vấn.
2. Dùng PostgreSQL full-text search với cấu hình `simple` và GIN. Lọc ứng viên theo phạm vi, dòng máy, hiệu lực và trạng thái xuất bản. Với câu hỏi kèm mã và hướng dẫn, tra mã trong nguồn nghiệp vụ đồng thời hoặc trước khi tìm tài liệu, tùy thông tin dòng máy đang có. [Chỉ mục tìm toàn văn PostgreSQL](https://www.postgresql.org/docs/current/textsearch-tables.html)
3. Từ M2, tìm vector với cùng hồ sơ embedding đã dùng để lập index. Lọc theo workspace và các điều kiện phù hợp, hợp nhất kết quả với tìm từ khóa, loại đoạn trùng và ưu tiên mã khớp chính xác. Đọc nội dung và xác nhận quyền cùng trạng thái phiên bản trong PostgreSQL trước khi chuyển sang tạo đáp án.
4. Trả danh sách căn cứ gồm tiêu đề, đoạn liên quan, phiên bản, trang hoặc mục, và link nội bộ. Nếu kết quả quá ít sau khi lọc quyền, có thể lấy thêm ứng viên trong giới hạn hoặc báo thiếu căn cứ.

Mỗi root có chính sách về xử lý trên cloud. Với dữ liệu được giữ nội bộ, dùng cấu hình embedding nội bộ được phép hoặc tìm từ khóa. Chính sách áp dụng cho cả nội dung tài liệu đem tạo embedding, truy vấn người dùng và các đoạn gửi cho model trả lời.

## Dựng lại và sao lưu

- Khi đổi model embedding hoặc chiều vector, tạo hồ sơ và collection mới. Dựng từ các phiên bản hiện hành, nạp thay đổi phát sinh trong lúc chạy, đối soát theo số phiên bản và đoạn rồi chuyển hồ sơ đang phục vụ. Giữ hồ sơ cũ trong cửa sổ quay lui. Đối soát lại với các phiên bản hiện hành trước khi quay về hồ sơ cũ. [Qdrant Collections](https://qdrant.tech/documentation/manage-data/collections/)
- Sao lưu PostgreSQL và các bản gốc mà bản sao lưu tham chiếu. Giữ các tệp bất biến cho đến khi xác minh bộ sao lưu hoàn tất. Khi khôi phục, xác nhận checksum và liên kết nguồn. Có thể dựng lại vector từ văn bản trích và hồ sơ embedding hoặc phục hồi snapshot Qdrant rồi đối soát. [Qdrant Snapshots](https://qdrant.tech/documentation/snapshots/)

## Ca kiểm chứng chỉ mục

| Thử nghiệm | Kết quả kỳ vọng |
| --- | --- |
| Quét lại tệp không đổi | Giữ một phiên bản và cùng tập đoạn |
| Sửa cùng tệp hai lần trong lúc worker chạy | Chỉ phiên bản ứng với lần quan sát hợp lệ mới nhất có thể được công bố |
| PDF mới bị lỗi hoặc không có chữ | Có trạng thái lỗi hoặc cần OCR. Bản hợp lệ trước đó tiếp tục phục vụ nếu còn được phép. |
| Mất quyền đọc root khi đang quét | Đánh dấu quét lỗi, giữ nguyên các tài liệu chưa xác minh |
| Thu hồi hoặc mở link ngoài phạm vi | Kết quả mới ẩn tài liệu và endpoint nguồn từ chối truy cập |
| Qdrant ngừng hoạt động | Tìm từ khóa vẫn hoạt động. Khi trở lại, vector được đối soát và cập nhật. |
| Tài liệu có dấu, người dùng gõ không dấu | Vẫn tìm được đoạn tiếng Việt có căn cứ và giữ nguyên dấu khi hiển thị |
| Khôi phục bản sao lưu | Mở đúng phiên bản gốc và tìm được hướng dẫn kèm mã `ELT-0005` |
