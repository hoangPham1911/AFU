ALTER TABLE turns ADD COLUMN input_tokens bigint CHECK (input_tokens >= 0);
ALTER TABLE turns ADD COLUMN output_tokens bigint CHECK (output_tokens >= 0);
