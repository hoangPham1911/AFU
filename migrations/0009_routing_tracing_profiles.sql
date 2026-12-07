-- Model tier used for an answer (light/strong) and why, plus the request id
-- that links a question with its tool calls, review ticket and log lines.
ALTER TABLE turns ADD COLUMN route text CHECK (route IN ('light', 'strong'));
ALTER TABLE turns ADD COLUMN route_reason text;
ALTER TABLE turns ADD COLUMN request_id uuid;
CREATE INDEX turns_route_created_idx ON turns (route, created_at) WHERE route IS NOT NULL;
CREATE INDEX turns_request_idx ON turns (request_id) WHERE request_id IS NOT NULL;
ALTER TABLE reviews ADD COLUMN request_id uuid;

-- Embedding profiles: which model, vector size, distance and chunking built a
-- Qdrant collection, so a model change uses a new collection and can roll back.
CREATE TABLE vector_profiles (
    profile text PRIMARY KEY,
    model text NOT NULL,
    dimensions integer NOT NULL,
    distance text NOT NULL,
    chunk_bytes integer NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    last_sync timestamptz
);
