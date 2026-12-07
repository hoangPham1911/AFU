ALTER TABLE reviews ADD COLUMN training_allowed boolean NOT NULL DEFAULT false;

CREATE TABLE dataset_versions (
    id uuid PRIMARY KEY,
    workspace text NOT NULL,
    created_by text NOT NULL,
    manifest jsonb NOT NULL,
    files jsonb NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
