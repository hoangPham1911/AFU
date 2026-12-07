CREATE TABLE vector_builds (
    profile text NOT NULL,
    version_id uuid NOT NULL,
    ordinal integer NOT NULL,
    PRIMARY KEY (profile, version_id, ordinal),
    FOREIGN KEY (version_id, ordinal) REFERENCES document_chunks(version_id, ordinal)
);
