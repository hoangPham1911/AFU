-- Version age, used to keep only the newest inactive versions of a file.
ALTER TABLE document_versions ADD COLUMN created_at timestamptz NOT NULL DEFAULT now();
CREATE INDEX document_versions_document_idx ON document_versions (document_id, created_at DESC);

-- Content-indexed chunks also carry the words of their file path, so a file
-- can be found by its name. New scans add these words in Rust; this backfills
-- chunks stored before the change (Vietnamese letters mapped to plain ASCII).
UPDATE document_chunks c
SET terms = c.terms || to_tsvector('simple', regexp_replace(translate(d.path, 'àÀáÁạẠảẢãÃâÂầẦấẤậẬẩẨẫẪăĂằẰắẮặẶẳẲẵẴèÈéÉẹẸẻẺẽẼêÊềỀếẾệỆểỂễỄìÌíÍịỊỉỈĩĨòÒóÓọỌỏỎõÕôÔồỒốỐộỘổỔỗỖơƠờỜớỚợỢởỞỡỠùÙúÚụỤủỦũŨưƯừỪứỨựỰửỬữỮỳỲýÝỵỴỷỶỹỸđĐABCDEFGHIJKLMNOPQRSTUVWXYZ', 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaeeeeeeeeeeeeeeeeeeeeeeiiiiiiiiiioooooooooooooooooooooooooooooooooouuuuuuuuuuuuuuuuuuuuuuyyyyyyyyyyddabcdefghijklmnopqrstuvwxyz'), '[^a-z0-9]+', ' ', 'g'))
FROM document_versions v JOIN documents d ON d.id = v.document_id
WHERE c.version_id = v.id AND v.index_mode = 'content';
