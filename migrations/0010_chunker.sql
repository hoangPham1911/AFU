-- Which chunker produced the chunks of a version. Scans re-chunk versions
-- made by an older chunker without needing a changed file.
ALTER TABLE document_versions ADD COLUMN chunker text NOT NULL DEFAULT 'v1';
