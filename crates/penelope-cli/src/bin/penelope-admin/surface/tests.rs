use super::*;
#[test]
fn notes_leave_receipts_intact_and_replays_never_send_twice() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().canonicalize()?;
    fs::create_dir(root.join("data"))?;
    let source = Connection::open(root.join(DB))?;
    source.execute_batch("create table sessions(id,title,kind,state);create table messages(session_id,seq,role,content,sealed);insert into sessions values('test','ui-main','chat','active')")?;
    let mut ledger = Ledger::open(&root)?;
    fs::write(ledger.dir.join("ui-main"), "test")?;
    let ask = json!({"op":"ask","id":thread("ask"),"session":"ui-main","text":"test"});
    assert!(ledger.accept(&source, &ask)?.is_some());
    assert!(ledger.accept(&source, &ask)?.is_none());
    for (i, role) in ["user", "assistant"].iter().enumerate() {
        source.execute(
            "insert into messages values('test',?,?,?,0)",
            params![
                i as i64 + 1,
                role,
                json!({"blocks":[{"type":"text","text":role}]}).to_string()
            ],
        )?;
    }
    drop(ledger);
    let mut ledger = Ledger::open(&root)?;
    let before = ledger.projection(&source, None)?;
    assert_eq!(before["turns"][0]["result"]["state"], "uncertain");
    let mut note = json!({"op":"note","name":"demo","id":thread("note"),"session":"ui-main","value":"Reprise"});
    ledger.accept(&source, &note)?;
    let after = ledger.projection(&source, None)?;
    assert_eq!(before["turns"], after["turns"]);
    assert_ne!(before["notes"], after["notes"]);
    note["value"] = json!("collision");
    assert!(ledger.accept(&source, &note).is_err());
    assert!(!allowed(&json!({"method":"ui.decide"}), false));
    assert!(allowed(&json!({"method":"ui.decide"}), true));
    assert!(!allowed(&json!({"method":"shell_exec"}), true));
    Ok(())
}
