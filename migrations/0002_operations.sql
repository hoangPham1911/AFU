ALTER TABLE conversations ADD COLUMN workspace text NOT NULL DEFAULT 'demo';
ALTER TABLE conversations ADD COLUMN owner_id text NOT NULL DEFAULT 'operator';
ALTER TABLE conversations ADD COLUMN title text NOT NULL DEFAULT 'Cuộc trò chuyện mới';
ALTER TABLE conversations ADD COLUMN created_at timestamptz NOT NULL DEFAULT now();
CREATE INDEX conversations_owner_idx ON conversations (workspace, owner_id, created_at DESC);

ALTER TABLE turns ADD COLUMN evidence jsonb NOT NULL DEFAULT '[]';
ALTER TABLE turns ADD COLUMN origin text NOT NULL DEFAULT 'legacy';
ALTER TABLE turns ADD COLUMN status text NOT NULL DEFAULT 'answered'
    CHECK (status IN ('answered', 'partial', 'needs_clarification', 'pending_review'));

CREATE TABLE error_catalog (
    workspace text NOT NULL,
    code text NOT NULL,
    machine text NOT NULL,
    description text NOT NULL,
    PRIMARY KEY (workspace, code, machine)
);

CREATE TABLE documents (
    id uuid PRIMARY KEY,
    workspace text NOT NULL,
    path text NOT NULL,
    active_version uuid,
    missing_since timestamptz,
    withdrawn boolean NOT NULL DEFAULT false,
    UNIQUE (workspace, path)
);
CREATE TABLE document_versions (
    id uuid PRIMARY KEY,
    document_id uuid NOT NULL REFERENCES documents(id),
    checksum text NOT NULL,
    bytes bytea NOT NULL,
    UNIQUE (document_id, checksum),
    UNIQUE (document_id, id)
);
ALTER TABLE documents ADD CONSTRAINT active_document_version
    FOREIGN KEY (id, active_version) REFERENCES document_versions(document_id, id);

CREATE TABLE document_chunks (
    version_id uuid NOT NULL REFERENCES document_versions(id),
    ordinal integer NOT NULL,
    page integer,
    content text NOT NULL,
    codes text[] NOT NULL,
    terms tsvector NOT NULL,
    PRIMARY KEY (version_id, ordinal)
);
CREATE INDEX document_chunks_terms_idx ON document_chunks USING gin (terms);
CREATE INDEX document_chunks_codes_idx ON document_chunks USING gin (codes);

CREATE TABLE scan_runs (
    id uuid PRIMARY KEY,
    workspace text NOT NULL,
    scanned integer NOT NULL,
    changed integer NOT NULL,
    missing integer NOT NULL,
    issues jsonb NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX scan_runs_workspace_idx ON scan_runs (workspace, created_at DESC);

CREATE TABLE reviews (
    id uuid PRIMARY KEY,
    workspace text NOT NULL,
    turn_id bigint NOT NULL UNIQUE REFERENCES turns(id),
    reason text NOT NULL,
    status text NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'approved', 'dismissed')),
    reviewer text,
    decision text,
    original_answer text,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX reviews_workspace_idx ON reviews (workspace, status, created_at DESC);
