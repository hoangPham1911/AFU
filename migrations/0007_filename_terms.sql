UPDATE document_chunks c
SET terms = to_tsvector('simple', regexp_replace(lower(d.path), '[^[:alnum:]]+', ' ', 'g'))
FROM document_versions v JOIN documents d ON d.id = v.document_id
WHERE c.version_id = v.id AND v.index_mode = 'filename';
