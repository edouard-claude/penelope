# Pénélope | Du message à l'effet durable

Les flèches montrent le contrôle ou les données à l'exécution. Les noms courts désignent les crates `penelope-*`.

## 1. Qui pilote quoi ?

Le daemon assemble les services et supervise les tâches Tokio. Le modèle propose des appels. Le code Rust décide de leur exécution. Trois unités ont des durées de vie différentes. Une session contient plusieurs tours, un tour peut appeler le modèle plusieurs fois et un run de workflow peut survivre à plusieurs redémarrages.

```mermaid
flowchart TB
    Boot["cli / penelope daemon"] --> Socket["platform / réserver la socket du répertoire"]
    Socket --> Recovery["daemon / recover<br/>tours, effets, requêtes LLM, runs"]
    Recovery --> S["daemon / supervisor<br/>Services et ports de app"]
    S --> MCP["mcp-host / serveurs et OAuth"]
    MCP --> GW["gateway-telegram + telegram"]
    S --> RPC["RPC local"]
    GW --> Intake["TurnIntake"]
    RPC --> Intake
    S --> Cron["orchestrator / scheduler"]
    Cron -->|prompt planifié| Intake
    Cron -->|workflow| WF["orchestrator / pilote des runs"]
    Intake --> Q[("kernel / TurnQueue")]
    Q --> R["daemon / runners"]
    R --> E["daemon / engine"]
    E --> A["agent / AgentLoop"]
    WF -->|étape agent| A
    WF -->|étape directe| X["executor / outils"]
    A <-->|Conversation| C["conversation + context"]
    A <-->|ChatRequest et flux| L["llm / fournisseurs"]
    A -->|ToolExecutor| X
    X --> MCP
    X --> OS["platform / fichiers, processus et secrets"]
    S --> BG["Maintenance, catalogue, machine<br/>résultats des jobs, renouvellement des accès"]
```

Le CLI compose la passerelle Telegram au-dessus du daemon. Les ports de `app` permettent au moteur de livrer une réponse sans appeler directement la Bot API. Le scheduler et le pilote de workflows tournent indépendamment du pool de conversation.

[Supervision](../crates/penelope-daemon/src/supervisor.rs) · [Services](../crates/penelope-app/src/services.rs) · [Ports](../crates/penelope-app/src/ports.rs)

## 2. Un message, du canal à la réponse

```mermaid
sequenceDiagram
    actor U as Propriétaire
    participant G as Telegram ou RPC
    participant Q as TurnQueue
    participant R as Runner
    participant D as Daemon
    participant J as Journal
    participant A as AgentLoop
    participant B as Bus
    U->>G: Message, pièces jointes éventuelles
    G->>D: Résoudre ou créer la session
    D->>Q: enqueue avec origine et clé de déduplication éventuelle
    D->>B: notify_enqueued
    R->>Q: claim avec bail exclusif par session
    par Pendant l'exécution
        R->>Q: heartbeat avec jeton du bail
    and Traitement
        R->>D: run_turn
        D->>D: Valider le tour et son origine avant les hooks et le modèle
        D->>B: begin et jeton d'annulation
        D->>J: Message déjà enregistré pour cet ID ?
        D->>D: Hooks et frontière d'épisode
        D->>J: Écrire le texte simple une seule fois
        D->>D: Routage, traitement des images et contexte
        D->>A: TurnSpec, conversation, outils, fournisseur
        A-->>B: Fragments et activité
        B-->>G: Aperçu en direct
        A-->>D: TurnOutcome
        D->>B: end
        D->>D: Retour mémoire et compaction de fin de tour
        D-->>R: Issue du tour
    end
    alt Bail toujours détenu
        R->>Q: Clôturer selon l'issue
        Note over R,G: Crash possible entre clôture et remise au canal
        R-->>G: Livraison selon origine et issue
        G-->>U: Réponse, carte ou erreur
    else Bail perdu
        R-->>R: Abandon sans livraison
    end
```

Les sessions avancent en parallèle. Dans une session, le verrou sérialise les tours. Le texte simple entre au journal avant le routage. Pour une photo, le moteur attend de savoir si le modèle accepte l'image ou si le rôle `image_describe` doit la décrire. Le bus diffuse les fragments en mode best effort et conserve séparément l'issue pour les clients en attente.

[Entrée](../crates/penelope-daemon/src/engine/intake.rs) · [File](../crates/penelope-kernel/src/turn.rs) · [Runner](../crates/penelope-daemon/src/runner.rs) · [Bus](../crates/penelope-app/src/bus.rs)

## 3. Ce que reçoit le modèle

```mermaid
flowchart TB
    M["Message et session"] --> Route["Alias de session ou routeur<br/>classification si nécessaire"]
    M --> Vec["Embedding du message en parallèle"]
    Route --> P["Filtrer selon l'origine et la disponibilité<br/>modèle épinglé = aucun repli"]
    Vec --> Recall["memory / rappel lexical et sémantique"]
    Vault["vault / Markdown et index"] --> Recall
    Vault --> T2["T2 / profil, coeur, projet et fichiers"]
    Rules["SOUL.md + règles du moteur"] --> T0["T0 / identité et politique"]
    Cap["skills, workflows, MCP, méta-outils"] --> T1["T1 / index des capacités"]
    T0 & T1 & T2 --> Cache["conversation / préfixe retenu"]
    Cache -->|préfixe stable| Req["ChatRequest"]
    Cache -->|différence tant que le cache est chaud| T4
    J[("events / conv.*")] --> Fold["context / reconstruire la session"]
    Fold --> T3["T3 / résumés LCM et messages récents verbatim"]
    Recall --> T4["T4 / heure, souvenirs, intentions<br/>état du run et skills chargées"]
    T3 & T4 --> Req
    Cap --> Tools["Définitions d'outils gelées à la frontière"]
    Tools --> Req
    Req --> Call["llm / appel en streaming"]
    P --> Call
```

Le rappel automatique peut se limiter à la recherche plein texte si les embeddings manquent. Le contexte volatil reste attaché au message qui l'a reçu. Une mise à jour de skill peut donc atteindre le prochain appel sans invalider tout le préfixe. En mode hybride, les rôles de revue et de consolidation restent locaux. Le chat et les embeddings suivent chacun leur routage.

[Moteur](../crates/penelope-daemon/src/engine.rs) · [Tuiles](../crates/penelope-context/src/tiers.rs) · [Préfixe](../crates/penelope-conversation/src/prefix.rs) · [Rappel](../crates/penelope-memory/src/recall.rs)

## 4. La boucle interne d'un tour

```mermaid
flowchart TD
    Start["Tour initial ou reprise"] --> Pending{"Appels sans résultat<br/>dans le transcript ?"}
    Pending -->|oui| Pipe["Décider puis exécuter le lot, figure 5"]
    Pipe -->|attente| Pause["AwaitingApproval"]
    Pipe -->|résultats écrits| Guard
    Pending -->|non| Guard{"Arrêt, budget, plafond<br/>ou contrôle de coût ?"}
    Guard -->|plafond du tour| Limit["CallLimit, le pilote décide de la suite"]
    Guard -->|arrêt ou budget| Stop["Arrêt ou demande de décision"]
    Guard -->|continuer| Input["Intégrer les messages arrivés en cours de tour"]
    Input --> Prompt["Projeter la conversation actualisée"]
    Prompt --> LLM["Appel LLM, flux, coût et usage"]
    LLM -->|erreur| Recover{"Récupération possible ?"}
    Recover -->|repli, compaction ou retrait des images| Prompt
    Recover -->|épuisée| Fail["Failed"]
    LLM -->|vide| Empty{"Fin silencieuse autorisée ?"}
    Empty -->|oui| Done["Answered"]
    Empty -->|relance possible une fois| Prompt
    Empty -->|sinon| Fail
    LLM -->|contenu| Log["Journaliser la sortie assistant"]
    Log -->|appels d'outils| Pending
    Log -->|texte final| Hook{"Hook turn_end"}
    Hook -->|premier blocage| Prompt
    Hook -->|accord ou second passage| Done
    Start -.-> Cancel["Annulation possible en cours de tour<br/>Cancelled"]
```

Le point de reprise est le premier appel d'outil sans résultat. Après un accord, la boucle peut donc exécuter l'appel déjà formulé avant de solliciter à nouveau le modèle. Un nouveau message pendant un lot peut suspendre les appels encore en attente après la fin de l'appel courant.

[Boucle](../crates/penelope-agent/src/turn.rs) · [Appels en attente](../crates/penelope-agent/src/pending.rs) · [Gardes](../crates/penelope-agent/src/guards.rs)

## 5. Qui autorise et qui exécute ?

```mermaid
flowchart TB
    Call["Appel demandé"] --> Check["Liste autorisée, décision antérieure,<br/>détection de boucle et arguments"]
    Check -->|refus| Deny["Résultat de refus ou arrêt du lot"]
    Check -->|à évaluer| Policy["hitl / politique sur l'outil réel<br/>et ses arguments"]
    Policy --> Hooks["Hook pre_tool"]
    Hooks -->|arguments modifiés| Again["Réévaluer la politique et la portée de l'accord"]
    Hooks -->|inchangés| Judge
    Again --> Judge["Juge facultatif sur certains shell_exec<br/>contrôle déterministe avant levée de carte"]
    Judge --> Dec{"Décision"}
    Dec -->|refus| Deny
    Dec -->|accord requis| Card["Carte propriétaire<br/>suspendre à cet appel"]
    Card --> Owner{"Décision enregistrée"}
    Owner -->|chat| Resume["TurnKind::Resume dédupliqué"]
    Owner -->|workflow| Wake["Réveiller le pilote"]
    Owner -->|sous-agent en arrière-plan| Job["Le job attend la décision"]
    Resume --> Check
    Check -->|accord antérieur applicable| Run
    Dec -->|autorisé| Run{"Mode d'exécution"}
    Run -->|lectures compatibles| Read["Jusqu'à 4 lectures simultanées"]
    Run -->|effet| Ledger["Ledger avant exécution, figure 6"]
    Read --> Exec["NativeToolExecutor ou passerelle MCP"]
    Ledger -->|nouvel effet| Exec
    Ledger -->|déjà terminé| Result["Résultats dans l'ordre des appels"]
    Exec --> Result
    Deny --> Result
    Result --> Next["Retour à la boucle, figure 4"]
```

Une demande expirée ne peut plus autoriser un outil, même si le prochain balayage
n’a pas encore eu lieu. Pour les outils synchrones, le ledger vérifie à la clôture
que la tentative est toujours celle qui a été émise.

La décision et l'exécution sont deux passes. Si le troisième appel exige une carte, les deux premiers peuvent partir. Une écriture attend la fin des lectures précédentes. Une réécriture par hook qui change les arguments approuvés peut exiger une nouvelle carte.

[Pipeline](../crates/penelope-agent/src/pipeline.rs) · [Décision](../crates/penelope-agent/src/pipeline/decide.rs) · [Reprise](../crates/penelope-daemon/src/engine/intake.rs)

## 6. Crash entre l'envoi et la réponse

```mermaid
stateDiagram-v2
    [*] --> planned : intention enregistrée
    planned --> dispatching : avant appel externe
    planned --> planned : reprise possible avant envoi
    dispatching --> completed : résultat enregistré
    dispatching --> failed : échec connu
    dispatching --> planned : redémarrage, effet idempotent
    dispatching --> unknown : redémarrage, effet non idempotent
    unknown --> Decision : effet non idempotent
    Decision --> Retry : autorisation de retenter
    Decision --> Abandon : refus
    completed --> Replay : même effet redemandé
    Replay --> [*] : renvoyer le résultat stocké
    failed --> [*]
    Abandon --> [*]
    Retry --> [*] : nouvelle tentative permise
```

Exemple critique. Un serveur distant accepte un envoi puis le daemon tombe avant d'écrire le résultat. Le bail expiré permet de reprendre le tour. Le ledger garde l'envoi en état incertain et bloque une requête identique non idempotente. Seule la décision humaine permet alors une nouvelle tentative. Cette distinction évite de promettre une exécution exactement une fois chez un tiers.

[Transitions et contrôle des doublons](../crates/penelope-kernel/src/effects.rs) · [Baux](../crates/penelope-kernel/src/turn.rs)

## 7. Conversation, caches et compaction

```mermaid
flowchart TD
    Write["Message, sortie assistant, résultat ou tentative"] --> J[("SQLite WAL / events<br/>événements conv.* versionnés")]
    J --> Fold["derive / plier les événements dans l'ordre"]
    Fold --> View["Transcript de session"]
    J --> Project["projector / appliquer les écritures idempotentes"]
    Project --> DB[("Caches de lecture dont messages")]
    J -.->|rattrapage ou reconstruction| Project
    View --> Size{"Seuil de contexte atteint ?"}
    Size -->|non| Prompt["T3 / projection active"]
    Size -->|oui| Split["Séparer passé ancien et queue récente"]
    Split --> Leaf["leaf / plage contiguë de messages"]
    Leaf --> Cond["condensed / résumer plusieurs enfants si nécessaire"]
    Leaf --> Cover["Choisir les résumés couvrant le passé sans trou"]
    Cond --> Cover
    Split --> Tail["Messages récents mot pour mot"]
    Cover --> Publish["Publier le résumé prêt à une frontière de tour"]
    Publish --> Prompt
    Tail --> Prompt
```

Le journal fait autorité pour la conversation. Si le processus tombe entre l'événement et sa projection, le projecteur rattrape les caches. Le DAG de résumés conserve les liens vers les sources. La compaction peut se préparer en fond, intervenir avant la reprise d'une session froide ou servir de récupération sur dépassement de fenêtre.

[Journal](../crates/penelope-context/src/journal/mod.rs) · [Projecteur](../crates/penelope-context/src/projector.rs) · [LCM](../crates/penelope-context/src/lcm.rs) · [Compaction](../crates/penelope-conversation/src/compaction.rs)

## 8. De la conversation à la mémoire durable

```mermaid
flowchart TD
    Turn["Échange interactif sélectionné"] --> Review["vault / memory_review en fond"]
    Review --> Candidate["Candidats typés et citations du propriétaire"]
    Candidate --> Daily["Journal Markdown du jour"]
    Daily --> Dream["dream / consolidation nocturne"]
    Dream --> Criteria["Durable, utile, précis, introuvable ailleurs, endossé"]
    Criteria --> Gate{"Décision du code"}
    Gate -->|insuffisant| Keep["Sans promotion"]
    Gate -->|conflit protégé| Card["Carte de contradiction"]
    Card -->|ignorer| Keep
    Card -->|remplacer ou conserver une exception| Edit
    Gate -->|admis| Edit["Ajouter, remplacer ou retirer une entrée"]
    Edit --> History[("mem_history / versions et provenance")]
    Edit --> Files["vault / Markdown versionné dans Git"]
    Files --> Snapshot["Instantanés T2"]
    Files --> Index["Index lexical et vecteurs disponibles"]
    Index --> Recall["Rappel contextuel T4"]
    Snapshot & Recall --> Model["Tour suivant"]
    Model --> Feedback["usage_feedback / souvenir repris et réaction du propriétaire"]
    Feedback -->|contestation| Dispute["Suspendre le rappel automatique et soumettre à révision"]
    Feedback -->|confirmation explicite| Reinforce["Renforcer le souvenir"]
    History --> Get["mem_get / versions liées et citations disponibles"]
```

Le résumé LCM réduit le coût d'une session. La consolidation choisit ce qui pourra traverser les sessions. Une correction peut ainsi rester lisible dans le transcript, devenir candidate le jour même, puis remplacer une préférence après validation. Une réponse ordinaire reste neutre dans le retour d'usage.

[Revue](../crates/penelope-vault/src/review.rs) · [Consolidation](../crates/penelope-dream/src/dream/) · [Retour d'usage](../crates/penelope-vault/src/usage_feedback.rs)

## 9. Workflow durable et mission autonome

```mermaid
flowchart TD
    Trigger["Plan approuvé, démarrage explicite ou scheduler"] --> Run[("workflow / RunStore")]
    Run --> Driver["orchestrator / pilote du run"]
    Driver --> Step{"Étape courante"}
    Step -->|agent| A["AgentLoop dans la session du run<br/>ou session fraîche jusqu'à step_done"]
    Step -->|shell ou outil| E["Exécution avec ledger pour les effets"]
    Step -->|question, délai ou sous-workflow| W["Enregistrer l'attente et rendre la main"]
    W -->|réveil| Driver
    Step -->|mission| M["Objectif, critère et limites"]
    Direct["mission start"] --> M
    M --> Q["Tour de mission via TurnQueue"]
    Q --> Receipt["Clôture et réservation de la suite dans SQLite"]
    Receipt --> Outcome{"Décision selon état, tour, heure et dépense"}
    Outcome -->|coût illisible ou compteur saturé| Review
    Outcome -->|annulation| Stopped["Stopped"]
    Receipt -->|verdict perdu après crash| Review["Attente du propriétaire"]
    Outcome -->|plafond d'appels| Limits
    Outcome -->|réponse ordinaire| Limits{"Budget, échéance et limite d'inactivité"}
    Outcome -->|fin annoncée| Check{"Vérification configurée ?"}
    Check -->|non| Reported["Reported, validation nécessaire"]
    Check -->|oui| Test{"Verdict de la génération et du tour actifs"}
    Test -->|interruption explicite| Stopped
    Test -->|verdict périmé| Ignore["Ignorer le résultat tardif"]
    Stopped --> Final
    Reported --> Final
    Test -->|échec avec sortie| Limits
    Limits -->|compteur et prochain tour dans une transaction| Q
    Limits -->|limite atteinte| Final["Issue de mission"]
    Test -->|succès| Done["Done, résultat vérifié"]
    Done --> Final
    Outcome -->|bloquée| Final
    Final -->|si étape du run| Advance
    A & E --> Advance["RunStore.advance<br/>résultat et transition dans une transaction"]
    Advance -->|étape suivante| Driver
    Advance -->|fin du run| Delivery["Livraison selon la configuration"]
```

Le workflow persiste un curseur d'étape. La mission persiste un objectif et réévalue la fin après chaque tour. Un job d'outil en arrière-plan a encore un autre cycle de vie. Il prend en charge l'effet déjà planifié et la boucle `tool_jobs` rapporte le résultat à la session.

[Décision de mission](../crates/penelope-app/src/mission/decision.rs) · [Pilote](../crates/penelope-orchestrator/src/workflow/mod.rs) · [Étape agent](../crates/penelope-orchestrator/src/workflow/step_agent.rs) · [Mission](../crates/penelope-app/src/mission.rs) · [Jobs](../crates/penelope-daemon/src/tool_jobs.rs)
