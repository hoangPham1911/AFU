CREATE TABLE conversations (
    id uuid PRIMARY KEY
);

CREATE TABLE turns (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    conversation_id uuid NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    question text NOT NULL,
    answer text NOT NULL,
    model text,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX turns_conversation_id_id_idx ON turns (conversation_id, id DESC);
