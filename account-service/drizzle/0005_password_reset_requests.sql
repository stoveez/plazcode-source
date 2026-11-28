-- Password reset requests (2026-11-28). The worker also creates this table itself
-- on first run (ensureSchema), so deploying never depends on running this by hand.
CREATE TABLE IF NOT EXISTS reset_requests (
  id TEXT PRIMARY KEY,
  account_id TEXT NOT NULL,
  username TEXT NOT NULL,
  user_id TEXT,
  device_hash TEXT NOT NULL,
  secret_hash TEXT NOT NULL,
  note TEXT,
  known_device INTEGER NOT NULL DEFAULT 0,
  status TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  decided_at INTEGER,
  decided_by TEXT,
  deny_reason TEXT,
  approved_until INTEGER
);
CREATE INDEX IF NOT EXISTS reset_requests_status_idx ON reset_requests (status, created_at);
CREATE INDEX IF NOT EXISTS reset_requests_device_idx ON reset_requests (device_hash, status);
