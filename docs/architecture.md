# Architecture de Pénélope

Le binaire compose les services du moteur et les adaptateurs de canal. Pour suivre
un tour de la file jusqu’au résultat, voir le [parcours du moteur](moteur-mermaid.md).
Le graphe Cargo et les mesures ci-dessous se relisent depuis la racine du dépôt.

Les décisions qui fondent ce découpage sont [0013](decisions/0013-decoupage-du-daemon.md)
(le daemon découpé en crates, la passerelle au-dessus) et
[0014](decisions/0014-boucle-pipeline.md) (la boucle d'agent en étapes typées) ; le gel
qui les a encadrés jusqu'à la bascule du 27 septembre 2026 est
[0015](decisions/0015-gel-0.17-et-branche-v1.md) ; ses règles tiennent toujours la dette au
niveau atteint. La charte et les spécifications de la V1 sont dans `design/v1/` (suivi
par git, non embarqué dans le binaire).

## Les couches

Le niveau d'une crate est la longueur du plus long chemin de ses dépendances internes
(`[dependencies]` seulement, les dépendances de test ne comptent pas). Une crate ne
dépend que de crates de niveau strictement inférieur : il n'y a aucun cycle, et
`penelope-archtest` le vérifie (`there_is_no_dependency_cycle`).

```
 niveau
   13   cli
   12   evals
   11   gateway-telegram
   10   daemon
    9   orchestrator
    8   conversation   dream   executor   ops
    7   agent   vault   mcp-host
    6   app
    5   workflow
    4   tools   agenda-mcp
    3   context   mcp   memory
    2   llm   hitl   skills   telegram
    1   kernel
    0   store   observe   platform   archtest
```

Les arêtes qui portent la structure, une fois retirées celles qu'une autre implique
(réduction transitive) :

```
 cli ──────────────► agenda-mcp ──► mcp
 cli ──────────────► evals ──► gateway-telegram ──► daemon
                                gateway-telegram ──► telegram   (bibliothèque Bot API)

 daemon ───────────► orchestrator, ops, mcp-host
 orchestrator ─────► agent, conversation, dream, executor
 conversation, dream, executor, ops ──► vault
 agent, vault, mcp-host ─────────────► app
 app ──────────────► context, workflow      (et par eux toutes les crates métier)
```

Deux lectures. Au-dessus de `app`, une crate ne connaît sa voisine que par un port de
`penelope-app` : la boucle ne voit ni la conversation ni l'exécuteur, l'exécuteur ne voit
ni la boucle ni l'orchestrateur. La passerelle Telegram est **au-dessus** du daemon : elle
l'appelle, et le daemon ne la connaît que par ses ports (décision 0013). Les évaluations
sont au-dessus de la passerelle : l'étape `telegram` d'un scénario joue ses commandes par
la vraie passerelle, sur un transport simulé ; depuis la 1.0.16, elles dépendent aussi de
l'orchestrateur, dont l'étape `drive` fait passer le pilote des workflows sur les runs
d'un plan approuvé (`crates/penelope-evals/Cargo.toml`, #191).

Pour relire le graphe :

```bash
cargo metadata --no-deps --format-version 1 \
  | jq -r '.packages[] | .name + " : " + ([.dependencies[]
      | select(.kind == null and (.name | startswith("penelope-"))) | .name] | join(" "))'
```

## Les crates

Le tableau présente le rôle de chaque crate. Pour ses dépendances directes,
utiliser la commande de la section [Les couches](#les-couches).

| Crate | Rôle |
|---|---|
| `penelope-store` | SQLite en WAL, migrations versionnées, acteur écrivain unique |
| `penelope-observe` | journaux JSON, caviardage (`Redactor`), détection d'injection, métriques |
| `penelope-platform` | la seule crate qui connaît l'OS : dossiers, processus, secrets, bac à sable, service, anti-veille, réduction d'image (`ImageShrinker`), découverte de la machine (`discover`) |
| `penelope-kernel` | journal d'événements, ledger d'effets, configuration, sessions, file des tours, budget |
| `penelope-llm` | fournisseurs, catalogue (les modèles locaux rangés à part), routage, coûts, appels d'outils rendus en texte (`sse::text_tool_call`) |
| `penelope-hitl` | politiques, demandes d'approbation, échantillons du juge (`samples`) |
| `penelope-skills` | skills, rechargement à chaud |
| `penelope-telegram` | client Bot API typé, rendu, gabarits, formulaires |
| `penelope-context` | moteur de contexte, compaction, pliage du journal, projecteur, différence du préfixe (`prompt.updated`) |
| `penelope-mcp` | client MCP, transports, OAuth |
| `penelope-memory` | vault, index, rappel, consolidation, signaux d'usage, `owner_quote` |
| `penelope-tools` | définitions des outils natifs, détecteur de boucles, arguments |
| `penelope-workflow` | schéma, validation, runs et planifications, compilation d'un plan approuvé (`plan`), configuration et verdicts de livraison (`delivery`, `delivery/gate.rs`) |
| `penelope-app` | `Services`, les ports, le bus des tours, les boucles supervisées, l'élicitation, la liste d'outils gelée (`frozen_tools`), l'inventaire et la carte de la machine (`machine`, `environment`), le juge (`judge`, `model_judge`) |
| `penelope-agent` | la boucle d'agent et le pipeline d'outils |
| `penelope-mcp-host` | superviseur des serveurs MCP, OAuth des serveurs |
| `penelope-vault` | la mémoire en fichiers : pages, concepts, épisodes, notes, revue, signaux d'usage jugés au message suivant (`usage_feedback`) |
| `penelope-conversation` | conversation d'une session, préfixe retenu et sa différence (`prefix`), compaction de fond et résumé sur le préfixe (`compaction/on_prefix.rs`), titres, alerte de budget |
| `penelope-dream` | consolidation nocturne, cartes de contradiction et entrées contestées (`dream/clash.rs`), digest, accueil, ingestion |
| `penelope-executor` | outils natifs, `self_status`, documentation embarquée, vision, voix, magasin des jobs |
| `penelope-ops` | doctor (dont `local.rs`, `judge.rs`, `machine.rs`), mise à jour, sauvegarde, Hermes, Codex, purge, fork et retour arrière, arrêts journalisés (`lifecycle`) |
| `penelope-orchestrator` | moteur de workflows, ordonnanceur, veille et réveil (`scheduler/wake.rs`), livraison et gate de production (`workflow/delivery`) |
| `penelope-daemon` | composition, moteur des tours, coureurs, supervision, RPC |
| `penelope-gateway-telegram` | la passerelle Telegram, adaptateur pilotant, trace des outils (`telegram/trace.rs`) |
| `penelope-evals` | suites déterministes, scénarios rejouables, rejeu |
| `penelope-agenda-mcp` | le serveur MCP d'agenda CalDAV en lecture (iCalendar, récurrences, `PROPFIND` et `REPORT`), servi par `penelope agenda-mcp` et par son propre binaire |
| `penelope-cli` | le binaire `penelope` : CLI, client RPC, composition, `dataset export`, `local install` et `agenda-mcp` sans daemon |
| `penelope-archtest` | les règles d'architecture et le gel |

`penelope-cli` dépend de `penelope-hitl` depuis la 1.0.13 (#233) : la lecture des
échantillons du juge (`penelope dataset export`) vit à côté de leur écriture. Elle dépend
de `penelope-agenda-mcp` depuis la 1.0.37 (#295, décision
[0018](decisions/0018-agenda-caldav-en-lecture.md)) : le serveur d'agenda entre dans la
release sans second binaire à emballer.

Deux relevés complémentaires. Le premier compte toutes les lignes Rust de chaque
`src/`, tests inclus. Le second liste les fichiers de plus de 800 lignes, hors
`tests.rs`, `*_tests.rs` et dossiers `tests/`. Les tests intégrés à un fichier
de produit comptent dans sa taille. Pour les seuils bloquants, le test
d’architecture tient aussi compte des modules de test déclarés dans le budget.

```bash
for src in crates/*/src; do
  printf '%s ' "$src"
  find "$src" -name '*.rs' -exec cat {} + | wc -l
done

find crates/*/src -name '*.rs' ! -name 'tests.rs' ! -name '*_tests.rs' ! -path '*/tests/*' \
  -exec wc -l {} + | awk '$1 > 800 && $2 ~ /[.]rs$/ { print $1, $2 }' | sort -nr
```

### Ce que le daemon garde

`penelope-daemon/src` regroupe les modules suivants (liste blanche `[daemon].modules` du budget) :

- la composition : `runtime` (`Daemon`, son cœur `Core`, `Hooks`, `Providers`, reprise
  au démarrage, état), `supervisor` (`Daemon::run`, boucles supervisées), `runner`
  (traitement de la file des tours) ;
- le moteur des tours : `engine` (le tour dans `engine.rs` ; les ports du moteur
  implémentés par `Core` dans `engine/intake.rs`, `engine/models.rs`, `engine/media.rs` ;
  `impl Admin` dans `engine/admin.rs`),
  `tool_jobs` (lancement et livraison des jobs d'outils), `history` (rattrapage des caches
  à l'ouverture d'une session) ;
- les implémentations des ports de la boucle qui lisent la base : `approval_mode`
  (`KvModes`), `prompt_snapshot` (`StoredSnapshots`), et à côté `cache_audit`
  (contexte volatil et préfixe stable de l'audit du cache) et `audit` ;
- la façade RPC (`rpc/`) et le flux runtime (`runtime_events`) ;
- les adaptateurs qui dérivent du cœur ce qu'une crate du dessous attend, faute
  d'autre place : `agent` (`services_of` et les entrées `decide_approval`,
  `close_unopened`, `close_interrupted_turns` en `&Services` : `penelope-agent` ne nomme
  pas `Services`, qui porte le moteur de contexte), `workflow` (`context_of`,
  `orchestrator_of` : le contexte de l'orchestrateur lit les providers, le bus, l'état
  des runs), `compaction` (`context_of`), `selfknow` (`codex_view`, servi par `Admin`) ;
- des modules de tests seuls, qui jouent un tour réel sur le daemon : `dream`,
  `executor`, `ingest`, `wiki_e2e`.

Le daemon ne réexporte plus rien d'une autre crate (T30) : `lib.rs` exporte ses modules
propres et `VERSION` ; `Daemon` se nomme `runtime::Daemon` (T33). Un appelant nomme la
crate où vit le code
(`penelope_app::services::Services`, `penelope_app::bus::Origin`,
`penelope_orchestrator::workflow::start_run(&penelope_daemon::workflow::context_of(d), …)`).
Hors de la passerelle, la CLI et les évaluations ne citent du daemon que `runtime::Daemon`,
`VERSION`, `runner::{process, run_pool}`, `rpc::Rpc` et trois adaptateurs
(`agent::decide_approval`, `compaction::context_of`, `workflow::orchestrator_of`) :

```bash
grep -rhoE 'penelope_daemon::[A-Za-z_]+(::[A-Za-z_]+)?' crates/penelope-evals crates/penelope-cli | sort | uniq -c
```

### La composition

`penelope-cli` compose le processus (`commands.rs`, commande `daemon`) :

1. `Daemon::new(home, Some(penelope_gateway_telegram::cards))` : les cartes du canal
   arrivent avant `Services::bootstrap`, pour que les workflows soient validés contre les
   gabarits dès leur chargement ;
2. `penelope_gateway_telegram::compose(&d)` construit la passerelle depuis la
   configuration, sans réseau ;
3. `d.run(gateway)` annonce un propriétaire joignable, crée le superviseur MCP, puis
   démarre la passerelle (ordre de l'issue #12, testé par
   `a_gateway_is_announced_before_mcp_and_started_after_it`).

`Daemon::new(home, None)` démarre sans canal ; c'est ce que font les tests du daemon.

### Le daemon et son cœur

`Daemon` est le processus : reprise au démarrage, boucles, tours (`run_turn`), dans les
blocs `impl Daemon` des quatre fichiers de `[daemon].impl_daemon`. Il ne tient qu'un
`Arc<Core>` et se lit comme lui (`Deref`). `Core` porte l'état partagé (services, bus,
`Handle`, branchements, providers, compactions, runs, embeddings, boucles surveillées)
et implémente les ports du moteur ; c'est ce que tiennent les surfaces : `Rpc`, la
passerelle (`TelegramGateway::daemon`), les contextes de l'orchestrateur et de la
compaction, la livraison des jobs d'outils. Aucun module du daemon hors de ces quatre
fichiers ne nomme `Daemon` (R6, T33) :

```text
 penelope-cli ── Daemon::new ──► Daemon ── Arc<Core> ──► Rpc, TelegramGateway,
                                   │                      workflow / compaction::context_of,
                                   │                      tool_jobs
                                   └── run, recover, run_turn (process)
```

## Du tour à la mission

Le tour courant détient le bail. Le coût est imputé au tour d’origine.
Les identifiants de session, de run et de tour sont des types distincts dans `TurnSpec`.

### Capacités de mission

| Zone | Avant extraction | Accès actuel | Test minimal |
| --- | --- | --- | --- |
| Décision | Services | État, événement, dépense et heure | Trace en mémoire |
| Pilote | Services | BudgetLedger, Clock et fonction de vérification | Base en mémoire, horloge de test, verdict injecté |
| Continuation | Services | Services, transactions et MissionPorts | File et stockage réels, ports simulés |

La composition fournit la fonction de vérification. La boucle d’agent garde
son accès au stockage pour les crédits, le journal et les échantillons
d’approbation. Aucun port de canal ne change.

### Décision de mission

```text
reçu + état + heure + dépense
          |
          v
       décision ----> Verify(génération, tour, commande)
          |                       |
          |                verdict corrélé
          |                       |
          v                       v
       Publish <------------------+
          |
          v
  consommation du reçu + état + éventuelle suite (transaction unique)
```

La réservation précède la vérification. Après un crash, un résultat perdu
met la mission en attente. La décision rejette un verdict périmé et le commit
recontrôle la génération et le compteur persistés. Une annulation explicite arrête la mission. Sans vérification indépendante, le résultat reste annoncé (`Reported`). Un verdict favorable de la vérification permet de conclure (`Done`). Le budget reste observé
avant la vérification. Un compteur de tours saturé suspend désormais la mission
pour éviter tout retour à zéro. Les workflows conservent leur propre moteur.

### Entrées persistées

La file du noyau isole les lignes illisibles avant attribution du bail.
À la lecture, `app::engine::input` distingue message, déclenchement planifié,
réveil par job, nouvelle tentative et reprise après accord. Le daemon valide
avant les hooks et le modèle. Le JSON d'origine reste intact, extensions et
images comprises. Une incohérence termine le tour en échec et libère la session.

## Les ports

Un port est un trait défini sous la crate qui le consomme, implémenté au-dessus. Presque
tous vivent dans `penelope-app`, sous toutes les crates du cœur. La colonne « consommé
par » liste les crates qui en tiennent un `dyn`, hors tests. Pour retrouver les déclarations de traits publics, utiliser
`rg -n '^\s*pub trait ' crates/*/src --type rust`.

### Ports de `penelope-app`

| Port | Module | Rôle | Implémenté par | Consommé par |
|---|---|---|---|---|
| `ProviderSource` | `ports` | le fournisseur d'un modèle, l'override actif | `Providers` (daemon, `runtime.rs`) | conversation, dream, executor, ops, orchestrator, vault |
| `McpGateway` | `ports` | appeler un outil MCP, politique déclarée, outils promus (`promoted_tools`) | `McpSupervisor` (mcp-host) | daemon, executor, orchestrator, evals |
| `McpAdmin` | `ports` | administrer les serveurs MCP (`mcp.*`) | `McpSupervisor` (mcp-host) | daemon, dream, mcp-host, ops, orchestrator, vault |
| `Messenger` | `ports` | envoyer texte, fichier, carte, question au propriétaire | `TelegramGateway` (passerelle) | conversation, daemon, dream, executor, mcp-host, ops, orchestrator |
| `Orchestrator` | `ports` | lancer un workflow, un sous-agent, une image ; planifier (`schedule_*`) | `WorkflowOrchestrator` (orchestrator) | daemon, executor, orchestrator |
| `Admin` | `ports` | ce que `self_status` et `config_set` lisent du processus | `Core` (daemon, `engine/admin.rs`) | daemon, executor, orchestrator |
| `TurnIntake` | `engine` | mettre en file un message, une relance, une reprise ; la session de chat d'un canal | `Core` (daemon, `engine/intake.rs`) | passerelle, rpc, daemon, evals |
| `SessionModels` | `engine` | épingler un alias sur une session, l'état de son modèle (`/model`) | `Core` (daemon, `engine/models.rs`) | passerelle, rpc |
| `Transcriber` | `engine` | transcrire un vocal (rôle `stt`), décrire des images (`image_describe`) | `Core` (daemon, `engine/media.rs`) | passerelle, daemon |
| `ChannelDelivery` | `bus` | livraison durable d'un tour, seuils de rafale, nom et destination d'une origine, alerte d'une planification, sonde du canal au réveil (`probe`) | `TelegramGateway` ; `DeliveryChannel`, `BurstChannel` (daemon, `runner.rs`) | app, conversation, daemon, orchestrator |
| `TurnSink` | `outcome` | fragments d'un tour en cours (dont `ToolCall` et `ToolResult`, que la trace Telegram rend) | `BusSink` (app), `NullSink`, `RecordingSink` | agent, daemon |
| `OwnerChannel` | `elicitation` | montrer une élicitation MCP au propriétaire | `TelegramGateway` | app (`Broker`) |
| `Cards` | `channel` | gabarits de cartes, catalogue, liens profonds, commandes du canal | `TelegramCards` (passerelle) | app (`Services.channel`) |
| `Gateway` | `gateway` | démarrer un canal composé au-dessus du daemon | `TelegramGateway` | daemon |
| `Conversation` | `conversation` | les messages d'une session vus par la boucle | `SessionConversation` (conversation), `MemoryConversation` (app) | agent |
| `Compactor` | `conversation` | compacter sur débordement prouvé | `OverflowCompactor` (conversation) | conversation |
| `ToolExecutor` | `tool_executor` | exécuter un appel d'outil | `NativeToolExecutor` (executor) | agent, app, daemon, executor |
| `Inbox` | `steering` | réclamer les messages arrivés pendant un tour, à un `Checkpoint` | `TurnInbox` (conversation) | agent, conversation |
| `AttemptSink` | `attempts` | garder une tentative d'appel au modèle | `JournalAttempts` (app, écrit `conv.attempt`), `MemoryAttempts` | agent |
| `Judge` | `judge` | juge d'approbation : décrire ce que fait une ligne `shell_exec` sans motif possible, sous les planchers déterministes | `ModelJudge` (app, `model_judge.rs`), `NoJudge` | agent |

Ce que `penelope-app` fournit en plus des traits :

- `Services` (`services.rs`) : tous les registres assemblés par `Services::bootstrap`
  (base, horloge, journal, ledger, configuration, sessions, file des tours, budget,
  moteur de contexte, mémoire, skills, outils MCP, approbations, workflows, jobs), et
  `Services.channel` (`Channel { cards, delivery }`) ;
- `Slot<T>` : la case d'un branchement posé après le démarrage (la passerelle et le
  superviseur MCP arrivent après les boucles), lue au moment de s'en servir ;
- `Handle` (arrêt, redémarrage, compteurs ; `Handle::stop` journalise chaque arrêt
  demandé, #225) et `Supervision` (ce qu'une boucle supervisée reçoit : registre,
  `Handle`, horloge, journal) ;
- `Bus` et `Origin` (`bus.rs`), les helpers sur `&Services` (`helpers.rs`, dont le garde
  anti-veille `keep_awake`) et les doubles de test partagés (`testing.rs` :
  `RecordingMessenger`, `MockProviders`) ;
- `frozen_tools` (la liste d'outils d'une session, calculée à une frontière et resservie
  telle quelle, #236), `machine` et `environment` (l'inventaire et la carte de la
  machine, #156 et #260), `codex_scope` (ce que l'abonnement ChatGPT ne sert pas).

### Ports de la boucle, dans `penelope-agent`

La boucle ne reçoit pas `Services` mais `AgentServices` (`ports.rs`) : les registres
qu'elle touche, quatre ports que seul le daemon sait implémenter sur la base,
`AttemptSink` et `Judge` (branché par le daemon, `agent.rs`), et le
fournisseur des modèles de repli (`FallbackProviders`, posé sur la requête par
`TurnSpec::with_providers`, `engine.rs`). Le dernier appel d'une session, pour l'audit
du cache, se lit dans le `BudgetLedger` du noyau (`previous_call`) ; les parties pures de
l'audit (empreinte, fournisseur collant, cause d'un raté) sont dans `penelope_llm::cache`.

| Port | Rôle | Implémenté par (daemon) | Double de test |
|---|---|---|---|
| `SessionModes` | mode d'approbation d'une session | `KvModes` (`approval_mode.rs`) | `MemoryModes` |
| `SessionInfo` | nature d'une session | `SessionStore` (kernel) | le même, sur une base en mémoire |
| `PromptSnapshots` | instantanés du préfixe, cause d'un raté de cache | `StoredSnapshots` (`prompt_snapshot.rs`) | `NoAudit` |
| `JobRunner` | détacher un appel long en job | `DaemonJobs` (`agent.rs`) | `NoJobs` |
| `FallbackProviders` | le fournisseur du modèle d'un repli : un repli `openrouter:` d'un modèle `local:` part chez OpenRouter, pas chez le serveur local (#259) | `Providers` (`runtime.rs`) | absent : sans lui, le repli garde le fournisseur du modèle principal |

### Autres ports

| Port | Crate | Implémenté par |
|---|---|---|
| `DigestSource` | `penelope-dream` | `DigestFeed` (orchestrator, `scheduler/digest.rs`) |
| `Connector` | `penelope-mcp-host` | `ProcessConnector` |
| `SwitchHost` | `penelope-ops` | `SystemHost` |
| `Provider`, `TokenSource`, `QuotaSink` | `penelope-llm` | fournisseurs OpenRouter, compatibles OpenAI (dont les serveurs locaux), Codex ; jetons et quota Codex (ops) |
| `Transport` | `penelope-mcp` | stdio, HTTP |
| `Directories`, `ProcessHost`, `SecretStore`, `Sandbox`, `ServiceManager`, `PowerManager`, `ImageShrinker` | `penelope-platform` | backends macOS et génériques (`ImageShrinker` : `sips` sous macOS, `Unsupported` ailleurs, #242) |
| `BotTransport` | `penelope-telegram` | HTTP, simulé |
| `Clock`, `UsageWatcher` | `penelope-kernel` | horloge système ou de test ; alerte de budget |

### Contextes plutôt que daemon

Les crates sorties du daemon ne reçoivent pas `&Daemon` mais un contexte qui porte ce
qu'elles en lisaient : `penelope_conversation::compaction::Context` (services, providers,
bus, état), `penelope_dream::Context` (services, providers, embeddings),
`penelope_orchestrator::Context` (services, providers, `Handle`, bus, état des runs,
embeddings, `AgentServices`, `Admin` optionnel). Le daemon les compose ; leurs tests les
montent sur `Services::for_tests` et `MockProviders`, sans daemon.

## La frontière canal

Le cœur ne nomme pas Telegram. La règle est mécanique (`penelope-archtest`,
`freeze.rs`) :

- Les crates agnostiques sont déclarées dans le test (`CHANNEL_AGNOSTIC_CRATES` : tout le socle, les
  crates métier sauf `penelope-telegram`, et le cœur jusqu'au daemon) ; les autres ont le droit de
  nommer le canal (`CHANNEL_CRATES` : `penelope-telegram`, la passerelle, la CLI, les
  évaluations, archtest). Une crate qui n'est d'aucun côté fait échouer
  `every_crate_is_on_one_side_of_the_channel_boundary`.
- Dans une crate agnostique, les lignes de code (hors commentaires et tests) ne citent le
  motif `CHANNEL_PATTERN` (`telegram` en toute casse, `tg_…`, `chat_id`, `topic_id`,
  `callback_data`, `find_by_topic`) que dans la mesure de `[channel.allowed]` : les plafonds
  par fichier ne peuvent que descendre. Les entrées permanentes le
  disent en commentaire : l'historique SQL, immuable (`store/migrations.rs`,
  `store/migrations/init.rs`), le schéma qui nomme ses canaux (`kernel/config.rs`,
  `kernel/config/channel.rs`), la forme des jetons (`observe/redact.rs`) et
  `Origin::Telegram` (`app/bus.rs`, jusqu'à T37).
- `penelope-app`, `penelope-executor` et `penelope-daemon` ne dépendent pas de
  `penelope-telegram` ; seules `penelope-cli` (la composition) et `penelope-evals` (l'étape
  `telegram` des scénarios) dépendent de la passerelle (`GATEWAY_DEPENDENTS`).

Ce qui traverse la frontière passe par cinq ports : `ChannelDelivery` (livraison d'un
tour, carte de rafale et ses seuils, nom d'une conversation, destination d'une
planification, sonde au réveil), `Messenger` (envois au propriétaire), `OwnerChannel`
(élicitation MCP, dont la vérification du formulaire), `Cards` (gabarits, liens profonds,
commandes) et `Gateway` (démarrage). Sans canal branché, les messages du cœur disent
« canal » là où ils disaient « Telegram ». La trace des outils (1.0.14) ne traverse rien :
la passerelle lit `ToolCall` et `ToolResult` sur le bus et les rend dans sa boucle
`telegram.trace`.

## Le journal, source unique

La conversation vit dans la table `events`, chaînée par hachage comme le reste du journal
d'audit, sous des événements `conv.*` (`penelope-context/src/journal/`) : `conv.system`,
`conv.user`, `conv.context`, `conv.assistant`, `conv.tool_result`, et ceux qui modifient
la surface vue par le modèle, `conv.summary` (remplace une plage), `conv.rewind` (coupe),
`conv.fork` (hérite du préfixe d'une autre session), `conv.import` (scelle l'historique
d'avant la V1, migration `0021_history_seal`). Les tentatives échouées (`conv.attempt`)
sont journalisées hors surface : elles ne repartent jamais dans un prompt. À côté, deux
événements disent ce que le modèle sait au-delà du préfixe retenu (#236,
`penelope-context/src/store/prompt.rs`) : `prompt.updated`, la différence du préfixe
partie en fin de prompt avec son message, et `skill.loaded`, une skill chargée avec
l'empreinte de son corps ; `session.project` porte le sujet de travail d'une session.

- **Lecture.** Ce que le modèle reçoit est dérivé du journal par un pliage pur
  (`penelope_context::derive`, sans base ni horloge), repris sur les seuls événements
  nouveaux (`read/cache.rs`). Il n'y a pas d'autre source : les caches ne servent qu'aux
  autres lecteurs (plein texte, outils d'historique, préparation des résumés) et au
  repli d'une session que le journal ne sait pas redonner (décision 0017).
- **Écriture.** Toute écriture de la conversation est un événement `conv.*`, commité
  seul, puis sa projection dans la seconde transaction du même thread écrivain
  (`HistoryStore::journaled`, `penelope-context/src/store/dual.rs`) ; un fork et
  l'archive d'un retour arrière sont projetés en entier depuis leur héritage
  (`projector::project_in`). `HistoryStore` prend le journal à sa construction : il n'y a
  plus de chemin d'écriture sans événement.
- **Caches.** `messages`, `messages_fts`, `message_context`, `lcm_nodes`, `lcm_edges`,
  `prompt_snapshots` et `projections_session` : seule `penelope-context` les écrit, ce que
  vérifie `only_the_context_crate_writes_the_conversation_caches` (`caches.rs`). Le
  projecteur rattrape à l'ouverture d'une session ce qu'une écriture n'a pas posé,
  `penelope history verify` compare journal et caches, `penelope history reindex` refait
  les caches depuis le journal.
- **Plus d'état de conversation en `kv`** : le message d'un tour déjà écrit se lit au
  journal par la clé du tour, le préfixe retenu dans le dernier `conv.system`.
- **Pour la boucle.** Le vocabulaire qu'elle écrit (bornes de tour, provenance,
  tentatives, tuiles du préfixe) est dans `penelope_kernel::journal` ; elle remet ses
  tentatives au port `AttemptSink` et ne voit aucun type du moteur de contexte, ce que
  vérifie `the_agent_crate_reaches_no_context_type_through_its_ports` (`reach.rs`).

## Les règles d'architecture

`cargo test -p penelope-archtest` les vérifie toutes ; leurs messages d'erreur disent quoi
faire.

### Dépendances

- Une règle par crate du socle et du cœur (`dependency_rules`, `lib.rs`) : store,
  kernel, observe, platform, llm, context, hitl, telegram, app, mcp-host, vault, ops,
  agent, dream, executor, conversation, orchestrator. Une dépendance hors de la liste
  échoue (`ca_3_1_dependency_rules_hold`). La liste de référence se trouve dans `dependency_rules`.
- Un test nommé par interdit qui compte : `the_agent_crate_sees_neither_context_memory_channel_nor_daemon`,
  `the_executor_crate_sees_neither_the_daemon_nor_the_agent_loop`,
  `the_conversation_crate_sees_neither_daemon_loop_nor_channel`,
  `the_orchestrator_crate_sees_neither_the_daemon_nor_the_channel`,
  `the_ops_crate_depends_neither_on_the_daemon_nor_on_the_mcp_host`,
  `the_app_crate_sees_neither_the_daemon_nor_the_channel`,
  `the_daemon_does_not_depend_on_the_channel_library`, `only_the_cli_depends_on_the_gateway`
  (qui admet aussi les évaluations), et leurs voisins pour vault, dream, mcp-host.
- Aucun cycle ; aucun chemin littéral, appel shell, signal Unix ni API Trousseau hors de
  `penelope-platform` ; aucune dépendance propre à un OS ailleurs ; `#![forbid(unsafe_code)]`
  dans chaque point d'entrée, aucune crate exemptée.

### Le gel

Les nombres de `crates/penelope-archtest/budget.toml` ne montent jamais :
`UPDATE_BUDGET=1 cargo test -p penelope-archtest` les abaisse, et
`scripts/check-budget.sh` refuse en CI toute remontée sans le trailer
`Dérogation-budget: #N` (décision 0015).

Les plafonds et les exceptions sont dans
[`budget.toml`](../crates/penelope-archtest/budget.toml).

| Règle | Ce qu’elle contrôle | Section du budget |
|---|---|---|
| R1 à R3 | Taille des sources et des tests, exceptions historiques | `files` |
| R4 | Taille du daemon | `crates` |
| R5 et R6 | Modules, implémentations et usages de `Daemon` | `daemon` |
| R7 | Dérogations à la limite de longueur des fonctions | `lints` |
| R8 | Maintien des tests d’acceptation | `ca` |
| R9 | Lignes de produit non couvertes par crate | `coverage.uncovered` |
| R10 | Surfaces visibles sans scénario | `scenarios.missing` |
| Frontière canal | Mentions du canal dans le cœur | `channel.allowed` |

R10 est vérifiée par `every_visible_surface_has_a_scenario`
(`scenarios.rs`) : chaque commande Telegram, outil natif et méthode RPC est exercé par
au moins un des scénarios de `crates/penelope-evals/scenarios/`
(`ls -d crates/penelope-evals/scenarios/*/ | wc -l`), ce qu'on lit dans leurs fichiers et
non dans une déclaration. R11 est tenue par la suite `scenarios` de `penelope-evals`
(scénarios de session rejouables sans clé).

R9 n'est pas dans `cargo test` : `scripts/coverage-check.sh` mesure
(`cargo llvm-cov --workspace`, vingt minutes et plus) et compare chaque crate à son plafond
et au relevé de `main` au point de fourche (`[coverage.main]`, crates dispensées avec
leur raison dans `[coverage.exceptions]`). Il se lance à la main ; `--update` n'abaisse
jamais qu'à la mesure. Depuis la 1.0.9 (#243), le cliquet de la CI refuse aussi un
plafond de `[coverage.uncovered]` qui monte ou disparaît.

## Ce qui reste

- **Découpage sous 800 lignes** (charte §3.4). Le second relevé de la section
  [Les crates](#les-crates) identifie les candidats à examiner. Ce seuil de revue
  est distinct des plafonds R1 et R2.
- **Mesure de R9** : le cliquet refuse en CI un plafond de `[coverage.uncovered]` qui
  monte (#243), mais la mesure elle-même (`scripts/coverage-check.sh`) n'y tourne pas :
  elle est manuelle.
- **Journal** : l'archive d'un `/rewind` n'est pas encore un fork par référence (elle
  n'a pas de journal à elle) ; un retour arrière qui coupe dans le préfixe scellé empêche
  la mère de se replier (décision 0017, écarts restants).
- **Après la V1** : T34 (registre d'outils natifs enfichable, au lieu des appels
  `Orchestrator::schedule_*` depuis l'exécuteur), T37 (`Origin::Channel` et liaison de
  session générique : voir les mentions restantes dans le budget).
- **Graphe cargo** : `penelope-agent` atteint encore `penelope-context` par
  `penelope-app`, qui porte `Services` et son moteur de contexte ; la règle `reach.rs`
  garantit qu'aucun type ne passe, pas que l'arête disparaisse.
