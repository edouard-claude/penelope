-- Le retrait appartient au fait retiré. Il ne contient ni extrait ni
-- identifiant de la source qui l'a corrigé, laquelle peut expirer avant lui.
ALTER TABLE observations ADD COLUMN retired_ms INTEGER;
ALTER TABLE observations ADD COLUMN retirement TEXT;
UPDATE observations AS o SET (retired_ms,retirement)=(
 SELECT c.saved_ms,l.kind FROM observation_links l JOIN observations c ON c.id=l.child
 WHERE l.parent=o.id AND l.kind IN ('replaces','cancels') ORDER BY c.id LIMIT 1
) WHERE EXISTS(SELECT 1 FROM observation_links WHERE parent=o.id AND kind IN ('replaces','cancels'));
CREATE TRIGGER obs_retire AFTER INSERT ON observation_links
 WHEN new.kind IN ('replaces','cancels') BEGIN
 UPDATE observations SET retired_ms=(SELECT saved_ms FROM observations WHERE id=new.child),
 retirement=new.kind,revision=revision+1 WHERE id=new.parent AND retired_ms IS NULL;
END;
-- Avant 0035 les commandes du propriétaire héritaient des attributs de
-- la source sans le préciser. Conserver cette restriction en cas de doute.
INSERT OR IGNORE INTO observation_links
 SELECT child,parent,CASE WHEN kind='replaces' THEN 'lineage' ELSE 'evidence' END FROM observation_links JOIN observations ON id=child
 WHERE origin='owner' AND kind IN ('confirms','replaces');
ALTER TABLE observations ADD COLUMN shielded INTEGER NOT NULL DEFAULT 0;
-- Une ancienne dérivation externe n'a pas de verdict de filtrage hérité.
UPDATE observations SET shielded=1 WHERE id IN (
 SELECT child FROM observation_links WHERE kind='evidence');
