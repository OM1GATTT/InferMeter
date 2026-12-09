WITH daily_usage AS (
    SELECT key_id, COUNT(*) AS requests,
        COALESCE(SUM(total_tokens),0) AS tokens,
        SUM(outcome='pending') AS pending,
        MAX(outcome='complete' AND total_tokens IS NULL) AS missing
    FROM ledger WHERE time >= ?2 AND time < ?3 GROUP BY key_id
)
UPDATE keys SET day=?1, requests_used=daily_usage.requests, tokens_used=daily_usage.tokens,
    pending_requests=daily_usage.pending, missing_usage=daily_usage.missing
FROM daily_usage WHERE keys.id=daily_usage.key_id;
