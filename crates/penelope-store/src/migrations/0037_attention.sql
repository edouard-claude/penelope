-- Date d'émission stable même si le reçu arrive des jours plus tard.
ALTER TABLE effects ADD COLUMN dispatched_ms INTEGER;
UPDATE effects SET dispatched_ms=CAST(round(unixepoch(updated_at,'subsec')*1000) AS INTEGER)
 WHERE tool='vigilance.notify' AND attempts>0;
CREATE INDEX vigilance_dispatch ON effects(dispatched_ms) WHERE tool='vigilance.notify';
