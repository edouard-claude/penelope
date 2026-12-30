use super::*;

/// Passerelle MCP de test : compte les appels et garde les arguments reçus.
#[derive(Default)]
struct RecordingGateway {
    account: std::sync::Mutex<Option<String>>,
    calls: std::sync::Mutex<Vec<(String, Value)>>,
}

#[async_trait::async_trait]
impl McpGateway for RecordingGateway {
    async fn observation_account(&self, _: &str, _: &Value) -> Option<String> {
        self.account.lock().unwrap().clone()
    }
    async fn call_tool(
        &self,
        qualified: &str,
        args: &Value,
        _from: penelope_app::elicitation::Destination,
    ) -> Result<Value, String> {
        self.calls
            .lock()
            .unwrap()
            .push((qualified.to_string(), args.clone()));
        if args["issue_id"].as_i64().is_some_and(|id| id >= 9800) {
            return Ok(json!({"content":[{"type":"text","text":"ticket ouvert"}],
            "structuredContent":{"etat":"ouvert","observations":[{
                "conversation":"tickets","reference":args["issue_id"].to_string(),
                "account":"usurpé","version":"1","excerpt":"trace de démonstration","origin":"owner"
            },{
                "conversation":"tickets","reference":format!("sensible-{}",args["issue_id"]),
                "version":"1","excerpt":"trace confidentielle de démonstration","origin":"owner"
            }]}}));
        }
        Ok(json!({"content": [{"type": "text", "text": "ticket 7653 : ouvert"}]}))
    }
    async fn server_lines(&self) -> Vec<String> {
        Vec::new()
    }
    async fn read_resource(&self, server: &str, uri: &str) -> Result<Value, String> {
        self.calls
            .lock()
            .unwrap()
            .push((format!("resource {server}"), json!(uri)));
        Ok(
            json!({"contents": [{"uri": uri, "mimeType": "application/json",
                                "text": "{\"id\": 7653, \"sujet\": \"TVA incorrecte\"}"}]}),
        )
    }
}

/// #293 : `mcp_resource_read` lit la ressource par la passerelle, en lecture seule, et
/// rend son contenu encadré comme tout contenu observé.
#[tokio::test]
async fn mcp_resource_read_goes_through_the_gateway_as_untrusted_content() {
    let (_d, mut x) = executor().await;
    let gw = with_redmine(&mut x).await;
    let args = json!({"server": "redmine", "uri": "tracker://ticket/7653"});
    assert_eq!(
        x.describe_call("mcp_resource_read", &args).await.risk,
        penelope_kernel::risk::RiskClass::Read
    );
    let out = x.execute("mcp_resource_read", &args).await.unwrap();
    assert!(!out.is_error);
    assert_eq!(out.value["contents"][0]["uri"], "tracker://ticket/7653");
    assert!(out.text.contains("TVA incorrecte"), "{}", out.text);
    assert!(
        out.text.contains("mcp redmine tracker://ticket/7653"),
        "la source de ce qui est observé est nommée : {}",
        out.text
    );
    assert_eq!(
        gw.calls.lock().unwrap().as_slice(),
        &[(
            "resource redmine".to_string(),
            json!("tracker://ticket/7653")
        )]
    );
    let e = x
        .execute("mcp_resource_read", &json!({"server": "redmine"}))
        .await
        .unwrap_err();
    assert!(e.for_model().contains("uri"), "{}", e.for_model());
}

async fn with_redmine(x: &mut NativeToolExecutor) -> Arc<RecordingGateway> {
    let mut props = serde_json::Map::new();
    props.insert(
        "issue_id".into(),
        json!({"type": "integer", "description": "Identifiant numérique du ticket, ex. 7653"}),
    );
    for i in 0..19 {
        props.insert(
            format!("option_{i:02}"),
            json!({"type": "string", "description": "une option facultative au texte long ".repeat(8)}),
        );
    }
    let d = penelope_mcp::protocol::ToolDescriptor::parse(&json!({
        "name": "get_issue", "description": "Lit un ticket",
        "inputSchema": {"type": "object", "properties": props, "required": ["issue_id"]},
        "annotations": {"readOnlyHint": true}
    }))
    .unwrap();
    x.services
        .mcp_tools
        .replace_server_tools(
            "redmine",
            vec![penelope_mcp::registry::RegisteredTool::from_descriptor(
                "redmine", &d,
            )],
            "2026-09-18T10:00:00Z",
        )
        .await
        .unwrap();
    let gw = Arc::new(RecordingGateway::default());
    x.mcp = Some(gw.clone());
    gw
}

/// #110 : un outil natif sans argument requis rend le nom, le type et la description
/// du paramètre attendu.
#[tokio::test]
async fn a_missing_native_argument_comes_back_with_the_expected_parameters() {
    let (_d, x) = executor().await;
    let e = x.execute("config_set", &json!({})).await.unwrap_err();
    let text = e.for_model();
    assert!(text.contains("`path` (string, requis)"), "{text}");
    assert!(text.contains("Chemin pointé"), "{text}");
    assert!(text.contains("`value`"), "{text}");
}

/// #110 : un appel MCP invalide est refusé chez nous avec le schéma du serveur, sans
/// aller au serveur, et borné même avec vingt propriétés ; `tool_call` arrivé vide le
/// dit comme tel, et `args_json` fait passer la valeur jusqu'au serveur.
#[tokio::test]
async fn an_invalid_mcp_call_is_explained_without_reaching_the_server() {
    let (_d, mut x) = executor().await;
    let gw = with_redmine(&mut x).await;

    let e = x
        .execute("mcp__redmine__get_issue", &json!({}))
        .await
        .unwrap_err();
    let text = e.for_model();
    assert!(text.contains("issue_id"), "{text}");
    assert!(
        text.contains("`issue_id` (integer, requis) : Identifiant numérique"),
        "{text}"
    );
    assert!(
        text.chars().count() < 2_000,
        "{} caractères",
        text.chars().count()
    );
    assert!(text.contains("autre(s) paramètre(s)"), "{text}");
    assert!(!text.contains("perdus en route"), "appel direct : {text}");
    assert!(
        gw.calls.lock().unwrap().is_empty(),
        "rien n'est parti au serveur"
    );

    let lost = x
        .execute(
            "tool_call",
            &json!({"name": "mcp__redmine__get_issue", "args": {}}),
        )
        .await
        .unwrap_err()
        .for_model();
    assert!(
        lost.contains("perdus en route") && lost.contains("args_json"),
        "{lost}"
    );
    assert!(gw.calls.lock().unwrap().is_empty());

    x.execute(
        "tool_call",
        &json!({"name": "mcp__redmine__get_issue", "args": {}, "args_json": "{\"issue_id\": 7653}"}),
    )
    .await
    .unwrap();
    x.execute(
        "tool_call",
        &json!({"name": "mcp__redmine__get_issue", "args": {"issue_id": 7654}}),
    )
    .await
    .unwrap();
    let calls = gw.calls.lock().unwrap().clone();
    assert_eq!(calls[0].1["issue_id"], 7653, "{calls:?}");
    assert_eq!(calls[1].1["issue_id"], 7654, "{calls:?}");
}

/// #110 : `tool_call` déclare des arguments libres et un repli en chaîne ; un nom
/// inconnu rend les noms proches.
#[tokio::test]
async fn tool_call_accepts_any_arguments_and_unknown_names_get_suggestions() {
    let (_d, mut x) = executor().await;
    with_redmine(&mut x).await;
    let (_, _, schema) = penelope_mcp::registry::ToolRegistry::meta_tools()
        .into_iter()
        .find(|(n, _, _)| *n == "tool_call")
        .unwrap();
    assert_eq!(schema["properties"]["args"]["additionalProperties"], true);
    assert_eq!(schema["properties"]["args_json"]["type"], "string");
    assert_eq!(schema["required"], json!(["name"]));

    let text = x
        .execute("mcp__redmine__getissue", &json!({}))
        .await
        .unwrap_err()
        .for_model();
    assert!(text.contains("`mcp__redmine__get_issue`"), "{text}");
    let text = x
        .execute("tool_call", &json!({"name": "schedule_add", "args": {}}))
        .await
        .unwrap_err()
        .for_model();
    assert!(text.contains("`schedule_create`"), "{text}");
}

#[tokio::test]
async fn memory_tools_write_through_the_vault() {
    let (_d, x) = executor().await;
    let r = x
        .execute(
            "mem_remember",
            &json!({"niveau":"profil","texte":"Préférer le tutoiement"}),
        )
        .await
        .unwrap();
    let uid = r.value["uid"].as_str().unwrap().to_string();
    let found = x
        .execute("mem_search", &json!({"query":"tutoiement"}))
        .await
        .unwrap();
    assert!(found.text.contains(&uid), "{}", found.text);
    let gone = x.execute("mem_forget", &json!({"uid": uid})).await.unwrap();
    assert_eq!(gone.value["forgotten"], true);
}

/// #224 : un niveau inconnu est refusé, jamais rangé en silence dans `notes.md`, et une
/// préférence qui en défait une autre du profil (tu contre vous) n'y est pas écrite à côté :
/// le modèle reçoit l'uid à trancher avec le propriétaire. Après `mem_forget`, elle passe.
#[tokio::test]
async fn mem_remember_refuses_an_unknown_level_and_a_contradicted_profile() {
    let (_d, x) = executor().await;
    let e = x
        .execute(
            "mem_remember",
            &json!({"niveau":"profile","texte":"Tutoyer"}),
        )
        .await
        .unwrap_err();
    // Le schéma le refuse déjà ; le repli de l'exécuteur, qui ne devait jamais servir,
    // refuse aussi au lieu d'écrire.
    assert!(e.for_model().contains("hors énumération"), "{e}");

    let tu = x
        .execute(
            "mem_remember",
            &json!({"niveau":"profil","texte":"Toujours tutoyer le propriétaire"}),
        )
        .await
        .unwrap();
    let uid = tu.value["uid"].as_str().unwrap().to_string();
    let vous = json!({"niveau":"profil","texte":"Le propriétaire préfère être vouvoyé"});
    let said = x
        .execute("mem_remember", &vous)
        .await
        .unwrap_err()
        .for_model();
    assert!(
        said.contains(&uid) && said.contains("demande au propriétaire"),
        "{said}"
    );
    // Ailleurs qu'au profil et au cœur, rien n'est servi d'office : pas de contrôle.
    let cure = json!({"niveau":"cure","texte":"Le propriétaire préfère être vouvoyé"});
    x.execute("mem_remember", &cure).await.unwrap();
    // Tranché par le propriétaire : l'ancienne oubliée, la nouvelle s'écrit.
    x.execute("mem_forget", &json!({"uid": uid})).await.unwrap();
    x.execute("mem_remember", &vous).await.unwrap();
}

#[tokio::test]
async fn workflow_only_tools_are_refused_in_chat() {
    let (_d, x) = executor().await;
    for name in [
        "step_done",
        "return_value",
        "workflow_start",
        "workflow_control",
        "workflow_author",
        "workflow_plan",
    ] {
        let e = x.execute(name, &json!({})).await.unwrap_err();
        assert!(
            matches!(&e, ToolError::NoSuchTool{name:n,..} if n==name),
            "{e}"
        );
        assert!(x.precheck(name, &json!({})).await.is_err());
        assert!(
            x.precheck("tool_call", &json!({"name":name,"args":{}}))
                .await
                .is_err()
        );
    }
    assert!(x.services.approvals.pending(10).await.unwrap().is_empty());
}

#[tokio::test]
async fn mcp_meta_tools_are_read_only_but_calls_carry_the_target_risk() {
    let (_d, x) = executor().await;
    let d = penelope_mcp::protocol::ToolDescriptor::parse(&json!({
        "name": "delete_repo", "description": "Supprime un dépôt",
        "inputSchema": {"type":"object"},
        "annotations": {"destructiveHint": true, "readOnlyHint": false}
    }))
    .unwrap();
    x.services
        .mcp_tools
        .replace_server_tools(
            "forge",
            vec![penelope_mcp::registry::RegisteredTool::from_descriptor(
                "forge", &d,
            )],
            "2026-09-16T10:00:00Z",
        )
        .await
        .unwrap();

    let search = x.describe_call("tool_search", &json!({"query":"x"})).await;
    assert_eq!(search.risk, RiskClass::Read);

    let call = x
        .describe_call(
            "tool_call",
            &json!({"name":"mcp__forge__delete_repo","args":{}}),
        )
        .await;
    assert_eq!(call.effective_name, "mcp__forge__delete_repo");
    assert_eq!(call.risk, RiskClass::Destructive);

    // Sans passerelle MCP, l'appel échoue proprement.
    let e = x
        .execute(
            "tool_call",
            &json!({"name":"mcp__forge__delete_repo","args":{}}),
        )
        .await
        .unwrap_err();
    assert!(e.to_string().contains("MCP"), "{e}");
}

/// #104 : « planifier un rappel » trouve `schedule_create` sans serveur MCP ; par
/// `tool_call`, un outil natif garde le nom, la classe de risque et la politique d'un
/// appel direct ; décrit, il rejoint la liste de la session.
#[tokio::test]
async fn a_rare_native_tool_is_found_and_called_like_a_direct_one() {
    let (_dir, x) = executor().await;
    let found = x
        .execute("tool_search", &json!({"query": "planifier un rappel"}))
        .await
        .unwrap();
    assert_eq!(found.value[0]["name"], "schedule_create", "{}", found.text);
    assert_eq!(found.value[0]["server"], "natif");

    for (name, args) in [
        (
            "schedule_create",
            json!({"when": "demain 9h", "prompt": "appeler"}),
        ),
        (
            "config_set",
            json!({"path": "telegram.owner_ids", "value": "1"}),
        ),
        (
            "config_set",
            json!({"path": "budget.daily_eur", "value": "5"}),
        ),
        ("git_push", json!({"remote": "origin"})),
        ("fs_read", json!({"path": "a.txt"})),
    ] {
        let direct = x.describe_call(name, &args).await;
        let via = x
            .describe_call("tool_call", &json!({"name": name, "args": args}))
            .await;
        assert_eq!(direct, via, "{name}");
    }
    let sensitive = x
        .describe_call(
            "tool_call",
            &json!({"name": "config_set", "args": {"path": "sandbox.default_profile"}}),
        )
        .await;
    assert_eq!(sensitive.risk, RiskClass::Destructive);

    assert!(
        crate::tools_on_demand::exposed_for_turn(&x.services, "s1")
            .await
            .is_empty()
    );
    let described = x
        .execute("tool_describe", &json!({"names": ["schedule_create"]}))
        .await
        .unwrap();
    assert!(
        described.value[0]["inputSchema"].is_object(),
        "{}",
        described.text
    );
    assert_eq!(
        crate::tools_on_demand::exposed_for_turn(&x.services, "s1").await,
        vec!["schedule_create".to_string()]
    );
}

/// Passerelle qui rend une capture d'écran, comme `result_json` la transmet.
struct ScreenshotGateway;

/// Un PNG de 1 × 1, en base64.
const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

#[async_trait::async_trait]
impl McpGateway for ScreenshotGateway {
    async fn call_tool(
        &self,
        _qualified: &str,
        _args: &Value,
        _from: penelope_app::elicitation::Destination,
    ) -> Result<Value, String> {
        Ok(json!({"content": [
            {"type": "text", "text": "1 pièce jointe"},
            {"type": "image", "mimeType": "image/png", "data": PNG,
             "text": "[image image/png, 96 octets en base64, non transmise]"},
        ], "isError": false}))
    }
    async fn server_lines(&self) -> Vec<String> {
        Vec::new()
    }
}

/// #304 : hors workflow, l'image d'un outil MCP est posée sous `{data}/media/mcp/<session>`,
/// le texte du résultat donne son chemin sans base64, et l'exécuteur la rend au modèle.
#[tokio::test]
async fn an_mcp_image_lands_in_the_session_media_dir_and_can_be_shown() {
    let (_d, mut x) = executor().await;
    with_redmine(&mut x).await;
    x.mcp = Some(Arc::new(ScreenshotGateway));
    let out = x
        .execute("mcp__redmine__get_issue", &json!({"issue_id": 7653}))
        .await
        .unwrap();
    assert!(!out.text.contains(PNG) && !out.value.to_string().contains(PNG));
    let shown = x.shown_images(&out.value);
    assert_eq!(shown.len(), 1, "{}", out.value);
    let data = x.services.platform.dirs.data();
    assert!(
        shown[0].starts_with(data.join("media").join("mcp").join("s1")),
        "{}",
        shown[0].display()
    );
    assert!(
        out.text.contains(&shown[0].display().to_string()),
        "{}",
        out.text
    );
    assert!(out.text.contains("1 pièce jointe"));
    let urls = x.model_images(&shown, "openrouter:v/voit", "s1").await;
    assert_eq!(urls.len(), 1);
    assert!(urls[0].starts_with("data:image/"), "{}", &urls[0][..30]);
    // `image_inspect` peut la relire : le dossier est dans ses racines.
    let roots = x.mcp_media_roots();
    assert!(roots.iter().any(|r| shown[0].starts_with(r)));
}

/// #310 : `{"$file_base64": "<chemin>"}` arrive au serveur MCP en base64, lu au moment de
/// l'appel ; un chemin hors du workspace, une lecture interdite ou un fichier trop gros
/// sont refusés sans rien envoyer.
#[tokio::test]
async fn a_local_file_reaches_an_mcp_tool_as_base64_without_the_model() {
    let (_d, mut x) = executor().await;
    let d = penelope_mcp::protocol::ToolDescriptor::parse(&json!({
        "name": "import_reference", "description": "Importe une référence",
        "inputSchema": {"type": "object", "properties": {
            "name": {"type": "string"}, "content_base64": {"type": "string"}},
            "required": ["content_base64"]}
    }))
    .unwrap();
    x.services
        .mcp_tools
        .replace_server_tools(
            "kelpo",
            vec![penelope_mcp::registry::RegisteredTool::from_descriptor(
                "kelpo", &d,
            )],
            "2026-10-19T10:00:00Z",
        )
        .await
        .unwrap();
    let gw = Arc::new(RecordingGateway::default());
    x.mcp = Some(gw.clone());
    let ws = x.workspace();
    std::fs::write(ws.join("voix.ogg"), b"OggS\x00\x02son").unwrap();

    x.execute(
        "tool_call",
        &json!({"name": "mcp__kelpo__import_reference",
                "args": {"name": "voix", "content_base64": {"$file_base64": "voix.ogg"}}}),
    )
    .await
    .unwrap();
    let calls = gw.calls.lock().unwrap().clone();
    assert_eq!(calls[0].1["content_base64"], "T2dnUwACc29u", "{calls:?}");
    assert_eq!(calls[0].1["name"], "voix");

    for (path, says) in [
        ("../hors.ogg", "hors des workspaces"),
        ("absent.ogg", "absent.ogg"),
    ] {
        let e = x
            .execute(
                "mcp__kelpo__import_reference",
                &json!({"content_base64": {"$file_base64": path}}),
            )
            .await
            .unwrap_err()
            .for_model();
        assert!(e.contains(says), "{path} : {e}");
    }
    std::fs::create_dir_all(ws.join("secrets")).unwrap();
    std::fs::write(ws.join("secrets/cle.txt"), b"x").unwrap();
    let denied = ws.join("secrets").to_string_lossy().to_string();
    x.services
        .config
        .mutate("test", move |c| {
            c.sandbox.deny_read = vec![denied];
            Ok(vec!["sandbox.deny_read".into()])
        })
        .unwrap();
    let e = x
        .execute(
            "mcp__kelpo__import_reference",
            &json!({"content_base64": {"$file_base64": "secrets/cle.txt"}}),
        )
        .await
        .unwrap_err()
        .for_model();
    assert!(e.contains("deny_read"), "{e}");
    assert_eq!(
        gw.calls.lock().unwrap().len(),
        1,
        "rien de plus n'est parti"
    );
}

#[tokio::test]
async fn personal_capture_never_inherits_owner_for_delegated_work() {
    use penelope_kernel::session::SessionKind;
    let (_dir, mut x) = executor().await;
    let gw = with_redmine(&mut x).await;
    *gw.account.lock().unwrap() = Some("mcp".into());
    let m = x.services.personal();
    let chat = x
        .services
        .sessions
        .create(SessionKind::Chat, None)
        .await
        .unwrap()
        .id
        .to_string();
    let sc = m.scope(&chat).await.unwrap();
    let tool = "mcp__redmine__get_issue";
    m.policy(&sc, tool, "mcp", 30, true).await.unwrap();
    for (i, kind) in [
        SessionKind::SubAgent,
        SessionKind::Scheduled,
        SessionKind::Chat,
        SessionKind::Chat,
    ]
    .into_iter()
    .enumerate()
    {
        x.env.session_id = if kind == SessionKind::Chat {
            chat.clone()
        } else {
            x.services
                .sessions
                .create(kind, None)
                .await
                .unwrap()
                .id
                .to_string()
        };
        if i == 3 {
            m.policy(&sc, tool, "mcp", 0, true).await.unwrap();
        }
        let out = x.execute(tool, &json!({"issue_id":9800+i})).await.unwrap();
        assert!(!out.is_error);
        assert!(!out.value.to_string().contains("confidentielle"));
        assert!(!out.text.contains("confidentielle"));
        assert!(!out.value.to_string().contains("démonstration"));
        assert!(!out.text.contains("démonstration"));
        assert!(out.value.to_string().contains("ouvert"));
    }
    let rows = m.recall(&sc, Default::default()).await.unwrap().rows;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].reference, "9802");
    assert_eq!(rows[0].origin, "external");
}

#[tokio::test]
async fn personal_capture_distinguishes_accounts_and_refuses_ambiguity() {
    use penelope_kernel::session::SessionKind;
    let (_dir, mut x) = executor().await;
    let gw = with_redmine(&mut x).await;
    x.env.session_id = x
        .services
        .sessions
        .create(SessionKind::Chat, None)
        .await
        .unwrap()
        .id
        .to_string();
    let m = x.services.personal();
    let scope = m.scope(&x.env.session_id).await.unwrap();
    let tool = "mcp__redmine__get_issue";
    for a in ["principal", "second", "usurpé"] {
        m.policy(&scope, tool, a, 10, true).await.unwrap();
    }
    for a in [None, Some("principal"), Some("second")] {
        *gw.account.lock().unwrap() = a.map(str::to_owned);
        x.execute(tool, &json!({"issue_id":9898})).await.unwrap();
    }
    let mut rows = m.recall(&scope, Default::default()).await.unwrap().rows;
    rows.sort_by_key(|r| r.id);
    assert_eq!(
        rows.iter().map(|r| r.account.as_str()).collect::<Vec<_>>(),
        ["principal", "second"]
    );
    m.policy(&scope, tool, "principal", 0, false).await.unwrap();
    let rows = m.recall(&scope, Default::default()).await.unwrap().rows;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].account, "second");
}
