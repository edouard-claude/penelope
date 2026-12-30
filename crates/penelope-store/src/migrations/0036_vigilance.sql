-- Le profil local a un propriétaire. Les portées sont celles du registre personnel.
CREATE TABLE autonomy_stops(scope TEXT PRIMARY KEY, since_ms INTEGER NOT NULL);
CREATE TABLE watches(
 id INTEGER PRIMARY KEY AUTOINCREMENT, scope TEXT NOT NULL, sid TEXT NOT NULL,
 source TEXT NOT NULL, account TEXT NOT NULL, generation INTEGER NOT NULL,
 spec TEXT NOT NULL, state TEXT NOT NULL DEFAULT 'active', revision INTEGER NOT NULL DEFAULT 1,
 cursor INTEGER NOT NULL, checked INTEGER, due INTEGER NOT NULL, changed INTEGER,
 result TEXT NOT NULL DEFAULT 'initialisation', checks INTEGER NOT NULL DEFAULT 0,
 errors INTEGER NOT NULL DEFAULT 0, mission TEXT, created INTEGER NOT NULL
);
CREATE INDEX watch_due ON watches(state,due);
CREATE INDEX watch_scope ON watches(scope,source,account);
CREATE INDEX obs_watch ON observations(scope,source,account,id);
-- Projection Inbox. Aucune copie des extraits, aucune intention d'envoi externe.
CREATE TABLE vigilance(
 id INTEGER PRIMARY KEY AUTOINCREMENT, watch INTEGER NOT NULL REFERENCES watches ON DELETE CASCADE,
 proof INTEGER REFERENCES observations ON DELETE CASCADE,
 previous INTEGER REFERENCES observations ON DELETE SET NULL,
 decision TEXT NOT NULL, reason TEXT NOT NULL, at_ms INTEGER NOT NULL,
 visible INTEGER NOT NULL, until_ms INTEGER NOT NULL, batch INTEGER, seen INTEGER,
 UNIQUE(watch,proof)
);
CREATE INDEX vigilance_batch ON vigilance(watch,batch,visible);
CREATE INDEX vigilance_proof ON vigilance(proof);
CREATE INDEX vigilance_previous ON vigilance(previous);
CREATE TABLE method_versions(
 id INTEGER PRIMARY KEY AUTOINCREMENT, scope TEXT NOT NULL, name TEXT NOT NULL,
 proof INTEGER NOT NULL UNIQUE REFERENCES observations ON DELETE CASCADE,
 example INTEGER NOT NULL REFERENCES observations ON DELETE CASCADE,
 state TEXT NOT NULL DEFAULT 'proposed', tested INTEGER
);
CREATE UNIQUE INDEX method_active ON method_versions(scope,name) WHERE state='active';
CREATE INDEX method_example ON method_versions(example);
-- Une restriction du parent continue de s'appliquer aux descendants.
CREATE VIEW stopped_sessions AS
 WITH RECURSIVE paused(id) AS (
 SELECT s.id FROM sessions s LEFT JOIN kv ON k='session.project.'||s.id
 WHERE EXISTS(SELECT 1 FROM autonomy_stops a WHERE a.scope='*' OR a.scope=
 CASE WHEN json_valid(v) THEN CASE WHEN json_extract(v,'$.how')='registre'
 THEN 'p:'||json_extract(v,'$.project') WHEN json_extract(v,'$.project') IS NOT NULL THEN 'legacy:'||s.id ELSE 'owner' END ELSE 'owner' END)
 UNION SELECT s.id FROM sessions s JOIN paused p ON s.parent_id=p.id)
 SELECT id FROM paused;
CREATE VIEW stopped_background AS
 SELECT s.id FROM sessions s JOIN stopped_sessions a ON a.id=s.id
 WHERE s.kind<>'chat' OR EXISTS(SELECT 1 FROM kv WHERE k='mission.'||s.id
 AND CASE WHEN json_valid(v) THEN json_extract(v,'$.state')='running' ELSE 1 END);
