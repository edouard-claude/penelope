//! Offline V1 import. Only unsealed text can enter or leave this cache.
use penelope_store::rusqlite::{Connection, Result};

pub struct Text<'a> {
    pub session: &'a str,
    pub seq: i64,
    pub role: &'a str,
    pub text: &'a str,
    pub tokens: i64,
    pub time: &'a str,
    pub episode: i64,
}
pub fn index(db: &Connection, msg: Text<'_>) -> Result<i64> {
    let body = serde_json::json!({"blocks":[{"type":"text","text":msg.text}],"tool_calls":[]});
    db.execute("insert into messages(session_id,seq,role,content,tokens_est,ts,episode) values(?,?,?,?,?,?,?)",(msg.session,msg.seq,msg.role,body.to_string(),msg.tokens,msg.time,msg.episode))?;
    let id = db.last_insert_rowid();
    db.execute(
        "insert into messages_fts(content,session_id,msg_id) values(?,?,?)",
        (msg.text, msg.session, id),
    )?;
    Ok(id)
}
pub fn remove(db: &Connection, id: i64) -> Result<bool> {
    if db.execute("delete from messages where id=? and sealed=0", [id])? == 0 {
        return Ok(false);
    }
    db.execute("delete from messages_fts where msg_id=?", [id])?;
    Ok(true)
}
