# AFU

Operations Desk: tra cứu mã lỗi, số liệu và tài liệu nội bộ. Backend Rust (Axum + PostgreSQL) tìm theo mã lỗi, tên tệp, nội dung và vector; câu hỏi khó được gửi tới model AI mạnh (GPT, Claude, Gemini), câu dễ tới model nhẹ; câu trả lời có nguồn và được kiểm chứng trước khi hiển thị.

## Chạy nhanh (Windows)

```powershell
Copy-Item .env.example .env   # rồi điền APP_DB_PASSWORD và tên model
./scripts/run.ps1
```

Mở http://127.0.0.1:3000 và đăng nhập bằng `demo-admin` (chế độ demo).

## Tài liệu

- [Mục lục](INDEX.md)
- [Hướng dẫn chạy](trien-khai/CHAY-THU-FCC.md)
- [Checklist](trien-khai/CHECKLIST.md) · [Kết quả kiểm thử](trien-khai/KET-QUA-KIEM-THU.md)

## Kiểm thử

```powershell
cargo test
node tests/e2e.mjs                      # cần app đang chạy với APP_DEMO=1
cargo run --release --bin ops-eval -- tests/eval/demo.jsonl
```
