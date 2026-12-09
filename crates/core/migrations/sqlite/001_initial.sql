CREATE TABLE targets (
    id TEXT PRIMARY KEY, view TEXT NOT NULL, token TEXT
);
CREATE TABLE gateway (
    id INTEGER PRIMARY KEY CHECK(id=1), enabled INTEGER NOT NULL,
    port INTEGER NOT NULL, admin_hash TEXT
);
INSERT INTO gateway (id, enabled, port, admin_hash) VALUES (1, 0, 8765, NULL);
CREATE TABLE routes (
    model TEXT PRIMARY KEY, target_id TEXT NOT NULL REFERENCES targets(id) ON DELETE CASCADE,
    upstream_model TEXT NOT NULL
);
CREATE TABLE keys (
    id TEXT PRIMARY KEY, name TEXT NOT NULL, prefix TEXT NOT NULL, hash TEXT NOT NULL UNIQUE,
    daily_requests INTEGER, daily_tokens INTEGER, revoked INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE ledger (
    id INTEGER PRIMARY KEY, time INTEGER NOT NULL, key_id TEXT NOT NULL REFERENCES keys(id),
    model TEXT NOT NULL, outcome TEXT NOT NULL, status INTEGER,
    input_tokens INTEGER, output_tokens INTEGER, total_tokens INTEGER,
    duration_ms INTEGER, first_content_ms INTEGER, failure_kind TEXT
);
CREATE INDEX ledger_key_time ON ledger(key_id, time);
