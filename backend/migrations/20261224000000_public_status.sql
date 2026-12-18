ALTER TABLE servers ADD COLUMN public_status INTEGER NOT NULL DEFAULT 0 CHECK (public_status IN (0, 1));
