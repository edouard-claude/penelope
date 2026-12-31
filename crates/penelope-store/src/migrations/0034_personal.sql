-- Le projet du fil est une clé session.project.* déjà lue par la garde d'export.
CREATE TABLE personal_projects(
 id TEXT PRIMARY KEY, name TEXT NOT NULL, details TEXT NOT NULL DEFAULT '{}',
 revision INTEGER NOT NULL DEFAULT 1, archived INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE personal_sources(
 scope TEXT NOT NULL, source TEXT NOT NULL, account TEXT NOT NULL,
 days INTEGER NOT NULL, readable INTEGER NOT NULL, generation INTEGER NOT NULL,
 PRIMARY KEY(scope,source,account)
);
-- Une révision par lecture distincte. Rien de confidentiel dans les événements.
CREATE TABLE observations(
 id INTEGER PRIMARY KEY AUTOINCREMENT, fingerprint TEXT UNIQUE NOT NULL,
 scope TEXT NOT NULL, source TEXT NOT NULL, account TEXT NOT NULL,
 conversation TEXT NOT NULL, reference TEXT NOT NULL, version TEXT NOT NULL,
 origin TEXT NOT NULL, category TEXT NOT NULL, entity TEXT NOT NULL,
 event_ms INTEGER, observed_ms INTEGER NOT NULL, saved_ms INTEGER NOT NULL,
 checked_ms INTEGER NOT NULL, valid_from INTEGER, valid_to INTEGER, expires INTEGER,
 confirmed_ms INTEGER, confidence INTEGER NOT NULL,
 excerpt TEXT NOT NULL, state TEXT NOT NULL, pending INTEGER NOT NULL DEFAULT 0,
 revision INTEGER NOT NULL DEFAULT 1, vector BLOB, model TEXT
);
CREATE INDEX obs_entity ON observations(scope,entity,event_ms);
CREATE INDEX obs_source ON observations(scope,source,account,conversation,reference);
CREATE INDEX obs_date ON observations(scope,observed_ms);
CREATE INDEX obs_due ON observations(expires) WHERE expires IS NOT NULL;
CREATE INDEX obs_pending ON observations(id) WHERE pending=1;
CREATE INDEX obs_work ON observations(id) WHERE state='fresh';
CREATE TABLE observation_links(
 child INTEGER NOT NULL REFERENCES observations ON DELETE CASCADE,
 parent INTEGER NOT NULL REFERENCES observations ON DELETE CASCADE,
 kind TEXT NOT NULL, PRIMARY KEY(child,parent,kind), CHECK(child>parent)
);
CREATE INDEX obs_parent ON observation_links(parent,kind);
CREATE TABLE personal_tombstones(fingerprint TEXT PRIMARY KEY);
CREATE VIRTUAL TABLE obs_fts USING fts5(excerpt,entity,tokenize='unicode61 remove_diacritics 2');
CREATE TRIGGER obs_index AFTER INSERT ON observations BEGIN
 INSERT INTO obs_fts(rowid,excerpt,entity) VALUES(new.id,new.excerpt,new.entity);
END;
CREATE TRIGGER obs_hide AFTER UPDATE OF pending ON observations WHEN new.pending=1 BEGIN
 DELETE FROM obs_fts WHERE rowid=new.id;
END;
CREATE TRIGGER obs_drop AFTER DELETE ON observations BEGIN
 DELETE FROM obs_fts WHERE rowid=old.id;
END;
-- Une correction ou un résumé ne survit pas à la perte de son ascendance.
CREATE VIEW readable_observations AS
 SELECT o.* FROM observations o
 WHERE o.pending=0 AND (o.origin='owner' OR EXISTS(
 SELECT 1 FROM personal_sources s WHERE s.scope=o.scope AND s.source=o.source
 AND s.account=o.account AND s.readable=1))
 AND (o.scope NOT LIKE 'p:%' OR EXISTS(
 SELECT 1 FROM personal_projects p WHERE p.id=substr(o.scope,3,26) AND p.archived=0));
CREATE TABLE personal_exports(id INTEGER PRIMARY KEY REFERENCES observations ON DELETE CASCADE,
 digest TEXT NOT NULL, ready INTEGER NOT NULL DEFAULT 0);
CREATE TABLE personal_runs(id INTEGER PRIMARY KEY, report TEXT NOT NULL);
