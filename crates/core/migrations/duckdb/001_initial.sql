CREATE TABLE samples (
    target_id VARCHAR, time BIGINT, v0 DOUBLE, v1 DOUBLE, v2 DOUBLE,
    v3 DOUBLE, v4 DOUBLE, v5 DOUBLE
);
CREATE TABLE raw_metrics (target_id VARCHAR, time BIGINT, body BLOB);
CREATE TABLE rollup_10s (
    target_id VARCHAR, time BIGINT,
    lo0 DOUBLE, hi0 DOUBLE, lo1 DOUBLE, hi1 DOUBLE, lo2 DOUBLE, hi2 DOUBLE,
    lo3 DOUBLE, hi3 DOUBLE, lo4 DOUBLE, hi4 DOUBLE, lo5 DOUBLE, hi5 DOUBLE,
    PRIMARY KEY (target_id, time)
);
CREATE TABLE rollup_60s (
    target_id VARCHAR, time BIGINT,
    lo0 DOUBLE, hi0 DOUBLE, lo1 DOUBLE, hi1 DOUBLE, lo2 DOUBLE, hi2 DOUBLE,
    lo3 DOUBLE, hi3 DOUBLE, lo4 DOUBLE, hi4 DOUBLE, lo5 DOUBLE, hi5 DOUBLE,
    PRIMARY KEY (target_id, time)
);
