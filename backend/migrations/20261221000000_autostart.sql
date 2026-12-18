-- Start servers again after craftd or the host restarted.
-- `autostart` is the per-server setting (default on); `desired_running` is
-- what craftd last saw: set when the server starts, cleared when it is
-- stopped, exits cleanly or crashes for good.
ALTER TABLE servers ADD COLUMN autostart INTEGER NOT NULL DEFAULT 1;
ALTER TABLE servers ADD COLUMN desired_running INTEGER NOT NULL DEFAULT 0;
