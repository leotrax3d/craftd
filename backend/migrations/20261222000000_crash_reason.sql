-- Why craftd gave up restarting a crashed server: the last relevant lines of
-- the container log, set together with `crashed_at` and cleared with it.
ALTER TABLE servers ADD COLUMN crash_reason TEXT;
