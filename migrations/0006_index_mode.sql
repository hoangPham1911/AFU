ALTER TABLE document_versions ADD COLUMN index_mode text NOT NULL DEFAULT 'content'
    CHECK (index_mode IN ('content', 'filename'));
