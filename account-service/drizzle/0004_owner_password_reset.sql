-- Owner-issued temporary passwords (2026-11-28). NULL means a normal password.
-- A value is the time the temporary password stops working; signing in with it
-- then requires choosing a new password (POST /v1/password/complete-reset).
ALTER TABLE accounts ADD COLUMN temp_password_expires_at INTEGER;
