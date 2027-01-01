-- Survit à la rétention des corps de requête. Aucune libération par délai.
CREATE TABLE call_reservations(
    request_id TEXT PRIMARY KEY,
    session_id TEXT NOT NULL,
    run_id TEXT,
    day TEXT NOT NULL,
    held_usd REAL NOT NULL CHECK(held_usd>=0),
    usage_id INTEGER UNIQUE REFERENCES usage(id)
);
CREATE INDEX held_session ON call_reservations(session_id);
CREATE INDEX held_run ON call_reservations(run_id);
CREATE INDEX held_day ON call_reservations(day);
