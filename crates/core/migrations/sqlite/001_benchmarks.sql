CREATE TABLE benchmarks (
    target_id TEXT PRIMARY KEY REFERENCES targets(id) ON DELETE CASCADE,
    latest TEXT NOT NULL, baseline TEXT
);
