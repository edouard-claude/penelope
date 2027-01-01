use super::*;
use penelope_platform::loopback::{
    self, Bytes, Method, Reply, Request, Response, StatusCode, empty, header,
};
use penelope_store::rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    os::unix::fs::{FileTypeExt, PermissionsExt},
    sync::{Arc, LazyLock, Mutex},
    time::UNIX_EPOCH,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, UnixListener, UnixStream},
    sync::Semaphore,
    time::timeout,
};
const MAX: usize = 98304;
const LIMIT: usize = 8 << 20;
fn valid(id: &str) -> bool {
    static PATTERN: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"^ui-(main|[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12})$").unwrap()
    });
    PATTERN.is_match(id)
}
fn thread(sid: &str) -> String {
    format!(
        "ui-{}",
        uuid::Uuid::new_v5(
            &uuid::Uuid::NAMESPACE_URL,
            format!("penelope:local:v1:{sid}").as_bytes()
        )
    )
}
fn digest(value: &Value) -> Result<String> {
    let mut sorted = value.clone();
    sorted.sort_all_objects();
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&sorted)?)
    ))
}
fn bind(dir: &Path, key: &str, sid: &str) -> Result<()> {
    use std::io::Write;
    ensure!(
        valid(key)
            && sid.len() == 28
            && sid
                .strip_prefix("s_")
                .is_some_and(|id| id.bytes().all(|b| b.is_ascii_alphanumeric()))
    );
    let dest = dir.join(key);
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(sid.as_bytes())?;
    if let Err(e) = tmp.persist_noclobber(&dest) {
        ensure!(e.error.kind() == std::io::ErrorKind::AlreadyExists)
    }
    ensure!(
        !dest.is_symlink() && fs::read_to_string(dest)? == sid,
        "Collision de fil"
    );
    Ok(())
}
async fn rpc(root: &Path, method: &str, params: Value) -> Result<Value> {
    let mut socket = UnixStream::connect(root.join("state/rpc.sock")).await?;
    let token = fs::read_to_string(root.join("state/rpc.token"))?;
    let req = json!({"auth":token.trim(),"method":method,"params":params,"jsonrpc":"2.0","id":1});
    socket.write_all(&serde_json::to_vec(&req)?).await?;
    socket.write_all(b"\n").await?;
    let mut line = Vec::new();
    BufReader::new(socket.take(LIMIT as u64))
        .read_until(b'\n', &mut line)
        .await?;
    let mut reply: Value = serde_json::from_slice(&line)?;
    Ok(reply.get_mut("result").context("RPC")?.take())
}
struct Ledger {
    dir: PathBuf,
    db: Connection,
    previous: String,
    revision: u64,
}
impl Ledger {
    fn open(root: &Path) -> Result<Self> {
        let dir = root.join("companion");
        fs::create_dir_all(&dir)?;
        ensure!(dir.canonicalize()? == dir && !root.join(LEDGER).is_symlink());
        let db = Connection::open(root.join(LEDGER))?;
        db.execute_batch("create table if not exists receipts(id text primary key,thread text,fingerprint text,state text,boundary integer,approval text,created integer);
 create table if not exists notes(session text,name text,value text,primary key(session,name));
 create table if not exists receipt_timeouts(id text primary key references receipts(id), reason text not null);
 update receipts set state='uncertain' where state='started';")?;
        let source = read_database(&root.join(DB))?;
        if source
            .prepare("select 1 from sqlite_master where name='v1_import'")?
            .exists([])?
        {
            for id in source.prepare("select target from v1_import join sessions on sessions.id=target where v1_import.kind='sessions'")?.query_map([],|r|r.get::<_,String>(0))?{
 let id=id?;bind(&dir,&thread(&id),&id)?;
 }
        }
        Ok(Self {
            dir,
            db,
            previous: String::new(),
            revision: 0,
        })
    }
    fn accept(
        &mut self,
        source: &Connection,
        p: &Value,
    ) -> Result<Option<(String, String, String)>> {
        let key = p["id"].as_str().context("id")?;
        let name = p["session"].as_str().context("session")?;
        ensure!(valid(key));
        let fingerprint = digest(p)?;
        if let Some(old) = self
            .db
            .query_row("select fingerprint from receipts where id=?", [key], |r| {
                r.get::<_, String>(0)
            })
            .optional()?
        {
            ensure!(old == fingerprint, "Identifiant réutilisé");
            return Ok(None);
        }
        if p["op"] == "note" {
            let title = p["name"].as_str().context("name")?;
            ensure!(
                (valid(name) || (name == "ui-titles-v1" && valid(title)))
                    && title.chars().count() <= 128
            );
            ensure!(
                p["value"].is_null()
                    || p["value"]
                        .as_str()
                        .is_some_and(|s| s.chars().count() <= 4096)
            );
            let tx = self.db.transaction()?;
            tx.execute(
                "insert or replace into notes values(?,?,?)",
                params![name, title, p["value"].as_str()],
            )?;
            tx.execute(
                "insert into receipts values(?,?,?,'note',0,null,unixepoch())",
                [key, name, &fingerprint],
            )?;
            tx.commit()?;
            return Ok(None);
        }
        let text = ask(p)?;
        let path = self.dir.join(name);
        ensure!(!path.is_symlink() && path.metadata()?.len() <= 128);
        let sid = fs::read_to_string(path)?;
        ensure!(
            source
                .prepare("select 1 from sessions where id=? and kind='chat' and state='active'")?
                .exists([&sid])?
        );
        ensure!(
            !self
                .db
                .prepare("select 1 from receipts where thread=? and state='started'")?
                .exists([name])?
        );
        let boundary = source.query_row(
            "select coalesce(max(seq),0) from messages where session_id=?",
            [&sid],
            |r| r.get::<_, i64>(0),
        )?;
        self.db.execute(
            "insert into receipts values(?,?,?,'started',?,null,unixepoch())",
            params![key, name, fingerprint, boundary],
        )?;
        Ok(Some((key.into(), sid, text.into())))
    }
    fn finish(&mut self, key: &str, reply: Result<Value>) -> Result<()> {
        let (state, approval, timeout) = match &reply {
            Ok(v) if v["outcome"] == "answered" => ("answered", None, None),
            Ok(v) if v["outcome"] == "awaiting_approval" && v["approval_id"].is_string() => {
                ("answered", v["approval_id"].as_str(), None)
            }
            Err(error) => {
                let timeout = error
                    .downcast_ref::<penelope_sync::StreamTimeout>()
                    .map(|stop| {
                        eprintln!("chat.stream {stop}");
                        serde_json::to_string(&stop.reason)
                    })
                    .transpose()?;
                ("uncertain", None, timeout)
            }
            _ => ("uncertain", None, None),
        };
        let tx = self.db.transaction()?;
        if tx.execute(
            "update receipts set state=?,approval=? where id=? and state='started'",
            params![state, approval, key],
        )? == 1
            && let Some(reason) = timeout
        {
            tx.execute(
                "insert into receipt_timeouts values(?,?)",
                params![key, reason],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    fn projection(&mut self, source: &Connection, since: Option<u64>) -> Result<Value> {
        let mut turns: Vec<Value> = vec![];
        let mut notes = vec![];
        let pending = self
            .db
            .prepare("select 1 from receipts where state='started'")?
            .exists([])?;
        let mut size = 0;
        let mut paths = fs::read_dir(&self.dir)?.collect::<std::io::Result<Vec<_>>>()?;
        paths.sort_by_key(|e| e.file_name());
        for file in paths {
            let key = file.file_name().to_string_lossy().into_owned();
            if !valid(&key) || !file.file_type()?.is_file() {
                continue;
            }
            ensure!(file.metadata()?.len() <= 128);
            let sid = fs::read_to_string(file.path())?;
            let Some(title) = source
                .query_row(
                    "select title from sessions where id=? and kind='chat'",
                    [&sid],
                    |r| r.get::<_, Option<String>>(0),
                )
                .optional()?
            else {
                continue;
            };
            if let Some(title) = title.filter(|t| !t.is_empty() && !valid(t)) {
                notes.push(json!({"session":"ui-titles-v1","name":key,"value":title.chars().take(60).collect::<String>()}));
            }
            // Associate every receipt with the first user message after its boundary.
            // A later question must never turn an earlier interruption into an answer.
            let mut receipts = self.db.prepare(
                "select r.boundary,r.state,r.approval,e.reason
                 from receipts r left join receipt_timeouts e on e.id=r.id
                 where r.thread=? and r.state<>'note' order by r.boundary,r.rowid",
            )?;
            let mut rows_by_turn = receipts.query([&key])?;
            let mut receipt = rows_by_turn.next()?;
            let before = turns.len();
            let mut statement=source.prepare(
                "select m.seq,m.role,m.content,json_extract(e.payload,'$.finish'),
                        coalesce(json_extract(e.payload,'$.interrupted'),0)
                 from messages m left join events e on e.id=m.event_id
                 where m.session_id=? and m.role in ('user','assistant') and m.sealed<>2 order by m.seq")?;
            let mut rows = statement.query([&sid])?;
            while let Some(row) = rows.next()? {
                let seq: i64 = row.get(0)?;
                let user = row.get::<_, String>(1)? == "user";
                let raw: String = row.get(2)?;
                size += raw.len();
                ensure!(size <= LIMIT * 2);
                let content: Value = serde_json::from_str(&raw)?;
                let text = content["blocks"]
                    .as_array()
                    .context("blocks")?
                    .iter()
                    .filter(|b| b["type"] == "text")
                    .filter_map(|b| b["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                if text.trim().is_empty() {
                    continue;
                }
                if user || before == turns.len() {
                    let mut result = json!({"host":"mac","state":"answered","text":""});
                    while let Some(r) = receipt {
                        if !user || seq <= r.get::<_, i64>(0)? {
                            break;
                        }
                        result["state"] = json!(r.get::<_, String>(1)?);
                        let approval = r.get::<_, Option<String>>(2)?;
                        result["approval_id"] = match approval {
                            Some(id) if source.prepare("select 1 from approval_requests where id=? and session_id=? and state='pending'")?.exists([&id,&sid])? => json!(id),
                            _ => Value::Null,
                        };
                        result["timeout"] = r
                            .get::<_, Option<String>>(3)?
                            .map(|s| serde_json::from_str(&s))
                            .transpose()?
                            .unwrap_or(Value::Null);
                        receipt = rows_by_turn.next()?;
                    }
                    turns.push(json!({"session":key,"id":thread(&format!("{sid}:{seq}")),"question":if user{&text}else{""},"result":result}));
                }
                if !user {
                    let result = &mut turns.last_mut().context("tour")?["result"];
                    let finish = row.get::<_, Option<String>>(3)?;
                    if row.get::<_, bool>(4)? || finish.as_deref() == Some("cancelled") {
                        result["state"] = json!("uncertain");
                        result["text"] = json!("");
                    }
                    if result["state"] == "uncertain" {
                        continue;
                    }
                    let target = &mut result["text"];
                    *target =
                        json!(format!("{}\n{text}", target.as_str().unwrap_or_default()).trim());
                    if finish.as_deref() == Some("length")
                        && let Some(note) = penelope_llm::FinishReason::Length.cut_note()
                    {
                        *target = json!(format!("{}{note}", target.as_str().unwrap_or_default()));
                    }
                }
            }
            if before == turns.len() && key != "ui-main" {
                turns.push(json!({"session":key,"id":thread(&format!("{sid}:empty")),"question":"","result":{"host":"mac","state":"answered","text":"Conversation sans message."}}))
            }
        }
        let mut stmt = self
            .db
            .prepare("select session,name,value from notes order by rowid")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let value: Option<String> = row.get(2)?;
            size += value.as_ref().map_or(0, String::len) + 128;
            ensure!(size <= LIMIT * 2);
            notes.push(json!({"session":row.get::<_,String>(0)?,"name":row.get::<_,String>(1)?,"value":value}));
        }
        let mut state = json!({"turns":turns,"notes":notes,"queue":if pending{"started"}else{"idle"},"presence":{"state":"mac","control":true},"routing":1});
        let hash = digest(&state)?;
        if hash != self.previous {
            self.previous = hash;
            self.revision = (UNIX_EPOCH.elapsed()?.as_micros() as u64).max(self.revision + 1);
        }
        if since == Some(self.revision) {
            state["turns"] = json!([]);
        }
        state["seq"] = json!(self.revision);
        Ok(state)
    }
}
fn ask(p: &Value) -> Result<&str> {
    let text = p["text"].as_str().context("text")?;
    ensure!(
        p["op"] == "ask"
            && p["session"].as_str().is_some_and(valid)
            && p["id"].as_str().is_some_and(valid)
            && (p["model"].is_null() || p["model"] == "")
            && (1..=32000).contains(&text.trim().chars().count())
    );
    Ok(text)
}
fn allowed(packet: &Value, mobile: bool) -> bool {
    let method = packet["method"].as_str().unwrap_or_default();
    if method != "ui.command" {
        return mobile && matches!(method, "ui.approvals" | "ui.decide" | "ui.read");
    }
    let params = &packet["params"];
    let arg = params["input"].as_str().unwrap_or_default();
    match params["name"].as_str().unwrap_or_default() {
        "status" | "context" | "usage" => true,
        "mission" => matches!(arg, "" | "status"),
        "projet" => {
            matches!(arg, "" | ":veille liste" | ":veille inbox")
                || matches!(
                    arg.split(' ').next(),
                    Some(":liste" | ":profil" | ":candidats" | ":chercher" | ":bilan" | ":source")
                )
        }
        _ => false,
    }
}
struct Surface {
    root: PathBuf,
    base: PathBuf,
    ledger: Arc<Mutex<Ledger>>,
    serial: tokio::sync::Mutex<()>,
    senders: Arc<Semaphore>,
}
impl Surface {
    async fn admin(&self, packet: &Value, mobile: bool) -> Result<Value> {
        if !allowed(packet, mobile) {
            return Ok(json!({"error":"denied"}));
        }
        let envelope = json!({"packet":packet,"grants":{"settings":packet["method"]=="ui.command","decisions":mobile,"reads":true}});
        use std::process::Stdio;
        let mut child = tokio::process::Command::new(self.base.join("bin/penelope-companion"))
            .env("PENELOPE_HOME", &self.root)
            .env("PENELOPE_V2_HOME", &self.root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        child
            .stdin
            .take()
            .context("stdin")?
            .write_all(&serde_json::to_vec(&envelope)?)
            .await?;
        let mut body = vec![];
        child
            .stdout
            .take()
            .context("stdout")?
            .take(LIMIT as u64 + 1)
            .read_to_end(&mut body)
            .await?;
        ensure!(body.len() <= LIMIT && child.wait().await?.success());
        Ok(serde_json::from_slice(&body)?)
    }
    async fn handle(self: Arc<Self>, raw: &[u8], mobile: bool) -> Result<Vec<u8>> {
        ensure!(
            raw.len() <= MAX
                && self
                    .root
                    .join("state/rpc.sock")
                    .symlink_metadata()?
                    .file_type()
                    .is_socket()
        );
        let p: Value = serde_json::from_slice(raw)?;
        let body = if let Some(packet) = p.get("admin") {
            timeout(Duration::from_secs(12), self.admin(packet, mobile)).await??
        } else {
            let _guard = self.serial.lock().await;
            if p["op"] == "ask" {
                ask(&p)?;
                let key = p["session"].as_str().context("fil")?;
                let dir = self.root.join("companion");
                if !dir.join(key).try_exists()? {
                    let data = timeout(
                        Duration::from_secs(10),
                        rpc(&self.root, "session.new", json!({"title":key})),
                    )
                    .await??;
                    bind(&dir, key, data["id"].as_str().context("session")?)?;
                }
            }
            let state = self.clone();
            let handle = tokio::runtime::Handle::current();
            tokio::task::spawn_blocking(move || -> Result<Value> {
                let mut ledger = state
                    .ledger
                    .lock()
                    .map_err(|_| anyhow::anyhow!("registre"))?;
                let db = read_database(&state.root.join(DB))?;
                db.execute_batch("begin")?;
                let slot = if p["op"] == "ask" {
                    Some(state.senders.clone().try_acquire_owned()?)
                } else {
                    None
                };
                if p["op"] != "poll"
                    && let Some((key, sid, text)) = ledger.accept(&db, &p)?
                {
                    let pending = state.clone();
                    handle.spawn(async move {
                        let _slot = slot;
                        let reply = penelope_sync::local_chat(&pending.root, &sid, &text).await;
                        if let Ok(mut ledger) = pending.ledger.lock()
                            && ledger.finish(&key, reply).is_err()
                        {
                            eprintln!("Impossible de clôturer le reçu du tour local");
                        }
                    });
                }
                ledger.projection(&db, p["since"].as_u64())
            })
            .await??
        };
        let bytes = serde_json::to_vec(&body)?;
        ensure!(bytes.len() <= LIMIT);
        Ok(bytes)
    }
    async fn web(self: Arc<Self>, request: Request<Bytes>) -> Result<Reply> {
        let headers = request.headers();
        if headers.get("host").is_none_or(|v| v != "127.0.0.1:18284") {
            return Ok(empty(StatusCode::FORBIDDEN));
        }
        let path = request.uri().path();
        let (mime, data) = if request.method() == Method::POST {
            if request.uri() != "/surface"
                || headers
                    .get("origin")
                    .is_none_or(|v| v != "http://127.0.0.1:18284")
                || headers.get("x-penelope").is_none_or(|v| v != "v2")
            {
                return Ok(empty(StatusCode::FORBIDDEN));
            }
            (
                "application/json",
                self.handle(request.body(), false).await?,
            )
        } else {
            ensure!(request.method() == Method::GET || request.method() == Method::HEAD);
            let root = self.base.join("web");
            let file = root.join(if path == "/" {
                "index.html"
            } else {
                path.trim_start_matches('/')
            });
            if !file.is_file() || file.canonicalize()? != file || !file.starts_with(&root) {
                return Ok(empty(StatusCode::NOT_FOUND));
            }
            ensure!(file.metadata()?.len() <= 64 << 20);
            let mime = match file
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or_default()
            {
                "html" => "text/html; charset=utf-8",
                "css" => "text/css",
                "js" | "mjs" => "text/javascript",
                "wasm" => "application/wasm",
                "svg" => "image/svg+xml",
                "png" => "image/png",
                "json" => "application/json",
                "woff2" => "font/woff2",
                _ => "application/octet-stream",
            };
            (mime, tokio::fs::read(file).await?)
        };
        Ok(Response::builder().header(header::CONTENT_TYPE,mime).header("Cache-Control","no-store").header("X-Frame-Options","DENY").header("Referrer-Policy","no-referrer").header("Content-Security-Policy","default-src 'self' blob: data:; script-src 'self' 'unsafe-inline' 'unsafe-eval' blob:; style-src 'self' 'unsafe-inline'; connect-src 'self' ws://127.0.0.1:*; frame-ancestors 'none'").body(data)?)
    }
    async fn local(self: Arc<Self>, listener: UnixListener) -> Result<()> {
        let slots = Arc::new(Semaphore::new(8));
        loop {
            let (socket, _) = listener.accept().await?;
            let Ok(permit) = slots.clone().try_acquire_owned() else {
                continue;
            };
            let state = self.clone();
            tokio::spawn(async move {
                let _permit = permit;
                let _ = timeout(Duration::from_secs(16), async {
                    let mut data = vec![];
                    let mut input = BufReader::new(socket.take((MAX + 3) as u64));
                    input.read_until(b'\n', &mut data).await?;
                    ensure!(data.pop() == Some(b'\n'));
                    let mobile = data.first() == Some(&1);
                    let body = state
                        .handle(&data[usize::from(mobile)..], mobile)
                        .await
                        .unwrap_or_else(|_| b"null".to_vec());
                    input.into_inner().into_inner().write_all(&body).await?;
                    Ok::<_, anyhow::Error>(())
                })
                .await;
            });
        }
    }
}
pub async fn serve(root: PathBuf, base: PathBuf) -> Result<()> {
    profile(&root)?;
    private(&base)?;
    let web = TcpListener::bind(("127.0.0.1", 18284)).await?;
    let socket = root.with_extension("surface");
    if socket.try_exists()? {
        ensure!(
            socket.symlink_metadata()?.file_type().is_socket()
                && matches!(UnixStream::connect(&socket).await,Err(e) if e.kind()==std::io::ErrorKind::ConnectionRefused)
        );
        fs::remove_file(&socket)?;
    }
    let local = UnixListener::bind(&socket)?;
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600))?;
    let state = Arc::new(Surface {
        ledger: Arc::new(Mutex::new(Ledger::open(&root)?)),
        root,
        base,
        serial: tokio::sync::Mutex::new(()),
        senders: Arc::new(Semaphore::new(4)),
    });
    let client = state.clone();
    tokio::select! {
    result=state.local(local)=>result,
    result=loopback::serve(web,MAX,8,move|request|{let client=client.clone();async move{client.web(request).await.unwrap_or_else(|_|empty(StatusCode::SERVICE_UNAVAILABLE))}})=>Ok(result?)
    }
}
#[cfg(test)]
mod tests;
