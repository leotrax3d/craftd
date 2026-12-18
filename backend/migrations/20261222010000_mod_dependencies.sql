-- Required dependencies of Modrinth mods: which installed projects were
-- installed by craftd only because another one needs them, and who needs
-- whom (to find dependencies nobody needs any more).
ALTER TABLE server_mods ADD COLUMN auto_installed INTEGER NOT NULL DEFAULT 0 CHECK (auto_installed IN (0, 1));

CREATE TABLE server_mod_deps (
    server_id  TEXT NOT NULL REFERENCES servers (id) ON DELETE CASCADE,
    -- The project that needs `depends_on`.
    project_id TEXT NOT NULL,
    depends_on TEXT NOT NULL,
    PRIMARY KEY (server_id, project_id, depends_on)
) STRICT;
