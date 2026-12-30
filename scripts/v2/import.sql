-- Extension additive hors migrations du daemon, installée dans la transaction d'import.
CREATE TABLE IF NOT EXISTS v1_import (
 kind TEXT NOT NULL, source_id TEXT NOT NULL, source_schema TEXT NOT NULL,
 version INTEGER NOT NULL DEFAULT 1, source_hash TEXT NOT NULL, target_hash TEXT NOT NULL,
 target TEXT NOT NULL, imported_ms INTEGER NOT NULL, PRIMARY KEY(kind,source_id)
);
-- Aucun ordonnanceur, consommateur ou moteur d'autorisation ne lit cette table.
CREATE TABLE IF NOT EXISTS v1_preview (
 id TEXT PRIMARY KEY, kind TEXT NOT NULL, payload TEXT NOT NULL,
 owner TEXT NOT NULL DEFAULT 'v1' CHECK(owner='v1'), suspended INTEGER NOT NULL DEFAULT 1 CHECK(suspended=1)
);
CREATE INDEX IF NOT EXISTS v1_source ON v1_import(source_id);
