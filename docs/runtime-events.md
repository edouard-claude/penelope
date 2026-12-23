# Flux d'événements runtime

Le daemon expose, sur activation, un WebSocket local de lecture seule. Il sert à
observer l'activité de Pénélope, pas à converser avec elle ni à commander ses actions.
Ce n'est pas le serveur OpenClaw Gateway : Pénélope reprend son modèle de flux
d'observation sans intégrer OpenClaw. Chaque événement est écrit dans le journal
SQLite avant son émission. Une reconnexion avec `after_id`
rejoue les événements suivants ; l'ID SQLite est l'identifiant idempotent et l'horloge
séquentielle globale. Le flux reprend aussi après une perte du tampon en direct.

Le tour courant identifie l’acquisition dans la file. Après un accord, la
consommation reste imputée au tour d’origine indiqué par la carte. Les identifiants
de session, de run et de tour restent des chaînes en JSON et en SQLite.

## Activer un consommateur

Créer un jeton aléatoire d'au moins 32 caractères, l'enregistrer avec
`penelope secret set runtime_pathlayer`, puis ajouter dans `config.toml` :

```toml
[observability]
runtime_stream_bind = "127.0.0.1:9465"

[[observability.runtime_consumers]]
name = "pathlayer"
token_secret = "runtime_pathlayer"
kinds = ["runtime.tool", "runtime.llm"]
```

Redémarrer Pénélope. Une liste de consommateurs vide désactive le serveur. Chaque
consommateur a un secret distinct et son propre filtre de types exacts ; une liste
`kinds` vide reçoit tous les types. Le bind refuse toute adresse autre que
`127.0.0.1`. Le jeton se transmet dans l'en-tête `Authorization: Bearer …` à
`ws://127.0.0.1:9465/events?after_id=0`. Un secret absent ou trop court empêche
le démarrage du flux.

## Contrat

Chaque message est un objet JSON avec `event_id`, `sequence` (même ID),
`session_seq`, `timestamp`, `kind`, `session_id`, `run_id`, `payload` et
`actuation: null`. Les réponses du client sont ignorées : aucun ordre ou arrêt de
Pénélope ne passe par ce canal. Les empreintes de la chaîne d'audit ne sont pas
exportées. Le `payload` est rédigé selon les règles communes et borné à 64 Kio ;
un contenu plus grand devient `{ "truncated": true, "bytes": … }`. La purge d'une
session s'applique au replay du journal.

`runtime.tool` contient `tool`, `args`, `result`, `ok`, `duration_ms` et
`cost_usd_estimated` (0 pour les outils natifs, `null` pour MCP sans mesure).
`runtime.llm` contient modèle, fournisseur, rôle, compteurs de tokens et coût
mesuré ou estimé ; `context_hint: true` quand la requête portait l'indice de contexte de
l'expérience persévérance (#291, `agent.context_hint`), absent sinon. Les
événements de session et HITL portent leur cycle de vie ;
les événements préexistants couvrent les tours, runs, étapes, intents, planifications
et erreurs. L'ordonnanceur émet aussi `schedule.fired` après un déclenchement réussi ;
un créneau parti plus de cinq minutes après son heure y ajoute `planned` (l'heure prévue)
et `late` (la phrase qui l'annonce au propriétaire). `schedule.failed` suit chaque exécution
ratée (`alerted` : l'alerte est partie ou s'est tue, série en cours au même motif) et
`schedule.recovered` le succès qui clôt une série alertée (#229) ; `schedule.rearmed`
dit qu'une planification active restée sans prochain tir en a retrouvé un (`next_run`,
#458). Un `mcp_subscribe`
(#293) ajoute `mcp.resource_updated` (le serveur a prévenu : `server`, `uri`),
`schedule.subscription_lost` et `schedule.subscription_restored` (l'abonnement, avec
`lasted_ms` au retour) et `schedule.capped` (plafond horaire atteint : `items`,
`max_per_hour`).

`host.woke` dit que la machine sort de veille : l'horloge murale a avancé de plus de 60 s
de plus que l'horloge monotone entre deux passages de l'ordonnanceur. Il porte `slept_ms`
et `slept` (« 3 h 02 »). `host.health` le suit : `channel` (`ok`, `absent` ou `{error}`
après quelques essais de la sonde du canal) et `mcp_restarted` (les serveurs dégradés, en
échec ou en attente de reprise, relancés avec leur nouvel état). Les créneaux en retard
partent après cette passe, une fois chacun (#228).

`schedule.held` dit qu'un créneau dû attend la fin des heures calmes (#296) : `schedule`,
`planned` (le créneau) et `until` (la fin de la plage, « 07:00 ») ; une fois par créneau
retenu, pas à chaque passage. À la sortie, `schedule.fired` et `schedule.notified`
portent `quiet: true` pour ce qui a attendu, et `quiet.delivered` compte les éléments du
message groupé (`items`) dont ceux venus de la file persistée (`queued`).

`tool.job.started` et `tool.job.completed` encadrent un appel d'outil sorti de son tour
(un `shell_exec` ou un `sub_agent_spawn` lancé avec `background: true`). Le premier porte
`job`, `tool` et `effect` — l'identifiant de l'effet du ledger, resté `dispatching` tant
que le job tourne ; le second porte `job`, `effect` et l'état final (`completed`,
`failed` ou `cancelled`). Les deux sont attachés à la session d'origine, y compris quand
son tour est clos depuis longtemps. Le résultat, lui, ne passe pas par ces événements :
il revient dans la conversation par un tour de relance. Voir
[Jobs d'outils](install-headless.md#jobs-doutils).

`turn.started` porte, avec le modèle, les empreintes de ce que le modèle va lire :
`system_hash` (le préfixe T0 à T2) et `tools_hash` (la liste d'outils). Le texte n'est
jamais dans l'événement — il est gardé une fois, sous cette empreinte, et se relit par
`penelope audit show` (voir [Relire ce que le modèle a lu](context.md#relire-ce-que-le-modèle-a-lu)).
Pour un tour de la file, il porte aussi `turn_id` (la ligne de la file), `origin_turn`
(la requête du propriétaire, partagée par une reprise après approbation), `kind`
(`message`, `trigger`, `resume`, `nudge`) et `attempt` (la tentative, qui monte quand
un tour est rejoué après un redémarrage).

`turn.finished` ferme **chaque** tour ouvert, quelle que soit sa sortie, avec les mêmes
champs d'identité et `reason` :

| `reason` | Sortie | Champs en plus |
|---|---|---|
| `answered` | réponse finale | `iterations`, `cost_usd` |
| `awaiting_approval` | le tour attend une décision | `approval_id` |
| `cancelled` | arrêt demandé (`/stop`, bouton) | |
| `failed` | erreur du modèle, du fournisseur ou du tour | `error` |
| `budget_exceeded` | plafond de dépense atteint | `scope`, `spent_usd`, `limit_usd` |
| `loop_aborted` | détecteur de boucles | `report` |
| `calls_exhausted` | plafond d'appels au modèle du tour | `error` |
| `interrupted` | écrit au démarrage pour un tour que l'arrêt du processus a laissé ouvert ; jamais par la boucle | |

Un tour qui tombe avant d'appeler le modèle (fournisseur indisponible) est ouvert et
fermé ensemble, `turn.started` sans modèle. Un `turn.started` sans `turn.finished` de
même `turn_id` est un tour interrompu par un arrêt du processus : au démarrage suivant,
le daemon le ferme `interrupted` avant de servir, et le tour rejoué par la file ouvre sa
propre borne avec l'`attempt` suivant.

Entre ces deux bornes, la boucle écrit les événements suivants, attachés à la session
du tour (sauf `approval.decided`, qui ne l'est pas) :

| Kind | Écrit quand | Payload |
|---|---|---|
| `turn.merged` | des messages du propriétaire rejoignent le tour : avant qu'il parte (`phase: queued`) ou pendant, avant un appel au modèle ou entre deux appels d'outils (`phase: running`) | `turn`, `count`, `phase` |
| `turn.empty_answer` | le modèle n'a rendu ni texte ni appel d'outil ; relancé une fois, sauf si le raisonnement a mangé la sortie. `silent: true` : l'exécution d'une planification a fini sans message après son travail, rien n'est relancé ni envoyé (#467) | `model`, `upstream`, `generation_id`, `finish`, `native_finish`, `prompt_tokens`, `completion_tokens`, `reasoning_tokens`, `retried`, `silent` |
| `turn.loop_aborted` | le détecteur de boucles arrête les outils du tour | `report` |
| `turn.halted` | l'exécuteur a refusé le même outil deux fois dans le tour, avant toute carte (le gate « vas-y » de `workflow_start`, #302) : le tour s'arrête sur l'état connu, sans autre appel au modèle | `tool`, `answer` |
| `tool.result` | un appel d'outil a rendu son résultat | `tool`, `ok`, `shape` (la forme de la ligne de commande, jamais la commande) ; `nudge_style` (`classique` ou `doux`, #291) quand le résultat porte le rappel de délégation |
| `tool.call_id_reused` | un appel en attente porte un identifiant que la session a déjà vu (#266) : pour la carte d'approbation et le ledger d'effets, il est renuméroté sous une identité ancrée au message qui le porte ; le transcript garde l'identifiant émis | `call_id`, `identity`, `tool` |
| `llm.retried` | nouvel essai du même modèle après une erreur d'avant flux | `model`, `attempt`, `wait_s`, `error` |
| `llm.fallback_used` | la réponse vient d'un autre modèle que celui demandé : repli fait par OpenRouter entre ses modèles. Un repli joué par la boucle elle-même vers un autre fournisseur (1.0.22, #259 : serveur local arrêté, la suite part chez OpenRouter) ne l'écrit pas ; il ne laisse qu'un `conv.attempt` de cause `fallback`, puis le `conv.assistant` du modèle qui a répondu | `requested`, `served` |
| `llm.attachment_rejected` | le fournisseur refuse une image jointe (400) : les images de la requête sont retirées de la copie envoyée, une relance, et plus jamais renvoyées dans la session ; l'historique les garde (#231) | `model`, `motif`, `error`, `images` (SHA-256 de chaque image, jamais son contenu) |
| `approval.decided` | une carte d'approbation, ou un effet au sort incertain, est tranchée ; la première décision gagne | `id`, `approved`, `via`, `window` ; pour un effet incertain, `effect` et `choice` |
| `approval.judged` | le juge d'approbation (#203) a jugé une ligne `shell_exec` sans motif possible, ou n'a pas pu | `command_sha` (seize caractères du SHA-256 de la ligne, jamais la ligne), `mode`, `outcome` (`carte`, `auto_read`, `regle_pouvoirs`, `echec`) ; jugée : `verdict`, `powers`, `hosts`, `model`, `duration_ms`, `cost_usd`, `rule` ; en échec : `failure` (`indisponible`, `delai`, `schema`) et `detail` |

Avant l'appel, une photo trop lourde pour le fournisseur du modèle qui la lira (5 Mo en
base64 et 8 000 px de côté pour Anthropic) est réduite par l'outil du système (`sips`
sous macOS) : `media.image_reduced`, attaché à la session, porte `model`, `path` (la
photo reçue, gardée intacte), `before_bytes`, `after_bytes`, `before` et `after`
(`LxH`). Sans outil ou en échec, la photo part telle quelle (#242).

D'autres événements suivent la conversation hors de la boucle : le préfixe et les skills
(écrits par le moteur de contexte et l'exécuteur, attachés à la session), la mémoire
(écrits par le tour suivant et par la consolidation nocturne ; ceux de la consolidation ne
sont pas attachés à une session) et la livraison d'un plan (attachés à la session du run).

| Kind | Écrit quand | Payload |
|---|---|---|
| `prompt.updated` | la différence du préfixe retenu part en fin de prompt avec le message qui suit un changement (#236) ; une fois par différence | `base` (l'empreinte du préfixe retenu ; absent : skills seules), `rendered` (le préfixe décrit, entier, pour la différence suivante), `tiles`, `changed` (les tuiles changées), `rewritten` (celles dites réécrites, au-delà de 1 500 caractères), `skills` (nom → empreinte du corps ; vide : retirée), `chars` (la taille du bloc envoyé) |
| `skill.loaded` | `skill_load` a donné le corps d'une skill à la session ; sa modification ultérieure sera dite en `<mise-a-jour>` | `name`, `body_hash` |
| `memory.outcome` | le message suivant du propriétaire a jugé un souvenir servi par la réponse d'avant (#230) | `uid`, `success` (`true` sans marqueur de correction, `false` pour une correction qui reprend un mot du souvenir) |
| `memory.contested` | la consolidation soumet au propriétaire une entrée assez jugée dont la confiance est passée sous `contested_confidence` | `uid`, `approval` (la carte), `successes`, `contradictions` |
| `memory.contested_kept` | la carte a répondu « Rien » : l'entrée reste et ses signaux repartent de zéro | `uid`, `approval` |
| `memory.contested_retired` | la carte a répondu « Tout » : l'entrée est retirée | `approval`, `uid`, `retired` |
| `memory.reclaimed` | `penelope mem reclaim` a fini un passage réel (#285) ; jamais en `--dry-run`, ni quand chaque passage demandé avait déjà été fait | `dry_run`, `rejected` (`examined`, `requeued`, `kept`, `unreadable`, `already`), `source` (`file`, `facts`, `recorded`, `skipped`, `already` ; `null` sans `--source`) |
| `workflow.delivery` | une étape `delivery` d'un plan livré s'est terminée (PR, CI, E2E, bilan ou PR prod) | `run`, `stage`, `result`, `content` |
| `trace.narrated` | le modèle du rôle `trace` a été appelé pour la phrase de la bulle de trace des outils (`telegram.tool_trace = "narre"`, #273), réussi ou replié ; écrit par la passerelle, attaché à la session | `turn_id`, `alias`, `model`, `budget_ms` (500), `duration_ms`, `fallback` ; réussi : `prompt_tokens`, `completion_tokens`, `cost_usd` (0 en local), `kept` (la phrase précédente rendue à l'identique) ; replié : `reason` (`indisponible`, `erreur`, `delai`, `phrase_invalide`) et `detail` caviardé |

Les événements `conv.*` portent le **contenu** de la conversation, pour que le journal
se suffise (épopée #208, `design/v1/source-de-verite.md` §2.2). Chaque payload a
`"v": 1` et, pour ceux qui changent ce que le modèle lit, `surface` : `{"op":"append"}`
(un nœud de plus), `{"op":"replace","from":a,"to":b}` (une plage remplacée),
`{"op":"cut","after":a}`, `{"op":"inherit",…}` ou `{"op":"seal",…}`. Les bornes sont des
**adresses** de la surface : le `seq` de l'événement, plus l'`offset` hérité d'un fork
ou d'un scellement ; une ligne copiée d'une mère garde l'adresse qu'elle y avait.
La conversation se relit dans ces événements (décision
[0017](decisions/0017-journal-source-unique.md)) ; une ligne de `messages` (et un nœud
de `lcm_nodes`), cache qu'ils alimentent, cite son événement par `event_id`.

| Kind | Écrit quand | Payload |
|---|---|---|
| `conv.user` | un message utilisateur entre dans l'historique | `source` (`owner`, `merged`, `trigger`, `nudge`, `photo`), `content`, `episode`, `tokens_est` ; `turn_message_id` (l'identifiant du tour ou du message fusionné, clé d'idempotence) et `arrived_at` ; `mid_turn` s'il est arrivé pendant le tour |
| `conv.assistant` | une réponse du modèle est gardée | `content`, `tool_calls`, `reasoning`, `turn`, `step`, `model`, `provider`, `upstream`, `generation_id`, `finish`, `usage`, `cost_usd`, `system_hash`, `tools_hash`, `request_hash` ; `interrupted` après un arrêt |
| `conv.tool_result` | un résultat d'outil est gardé (`append`) ; ou son corps part en artefact (niveau 1) : `replace` de ce seul nœud, qui garde son adresse | `call_id`, `tool`, `ok`, `eager`, `content`, `tokens_est` ; en remplacement, `artifact_id`, `artifact_sha256`, `original_tokens` |
| `conv.system` | le préfixe système retenu change ; le premier d'une session fille remplace celui qu'elle hérite | `hash`, `rendered` (le texte entier), `tiles`, `reason` (`first`, `cold`, `compaction`) |
| `conv.context` | le contexte volatil est figé avec un message | `target` (l'adresse du `conv.user`), `block` |
| `conv.attempt` | un appel au modèle n'a pas donné de réponse gardée (#206) ; sans `surface`, il n'entre jamais dans l'historique | `turn`, `step`, `cause` (`stream_cut` flux coupé, `before_stream` erreur avant le flux, `fallback` la suite passe au modèle de repli, `empty_answer` réponse vide), `model`, `provider`, `error`, `partial_text` et `partial_reasoning` (le début reçu, rédigé), `llm_request_id` ; `usage`, `cost_usd` (déjà comptés, pas de seconde ligne d'usage) et `retry_prompt` (la consigne que la requête suivante ajoute) pour une réponse vide. Dix au plus par tour ; chacun est aussi une ligne `tentative sans réponse` de `penelope logs --turn` |
| `conv.summary` | un résumé est publié (compaction) : `replace` de la plage qu'il couvre, précédent résumé compris quand il le prolonge ; `context.compacted` suit | `node_id`, `previous_node_id`, `summary` (le texte rendu du nœud), `anchors`, `verbatim_users`, `model`, `tokens_src`, `tokens_self`, `batches_left`, `trigger`, `idempotency_key` (republier le même travail n'écrit pas un second événement) |
| `conv.fork` | premier `conv.*` d'une session fille (`/fork`) : elle hérite de la surface de sa mère ; `session.forked` suit | `parent`, `up_to` (dernière adresse héritée), `offset` |
| `conv.rewind` | `/rewind` : `cut` après le nœud qui précède le message de coupe (0 : tout) ; `session.rewound` suit | `turns`, `archive_session` |
| `conv.import` | scellement d'une session d'avant le journal (§4.5) | `messages`, `contexts`, `lcm_active`, `digest` |

Le contenu transite donc par ce flux : un message du propriétaire, une réponse, un
résultat d'outil, un résumé. Il reste local (le bind n'accepte que `127.0.0.1`), rédigé
selon les règles communes et borné à 64 Kio comme tout payload ; un gros résultat passe
en `{ "truncated": true, "bytes": … }`. Un consommateur filtre par kind exact : il ne
reçoit aucun `conv.*` qu'il n'a pas nommé, sauf avec une liste `kinds` vide. Ces
événements sont des données personnelles, purgées comme les autres.

## Démonstration Pathlayer

L'endpoint HTTP `POST /ingest` appartient à `HttpIngestAdapter` de Pathlayer :
Pénélope y envoie `{ "source": "penelope", "payload": <événement> }` via le
[relais de 48 lignes](../scripts/pathlayer_forwarder.py). Le [récepteur
Pathlayer](../scripts/pathlayer_listen.py) traduit `runtime.tool` en `ToolEvent`
et exécute `LoopDetector` en observation passive. Installer Pathlayer depuis son
dépôt et `websockets>=14,<17` dans le même environnement Python ; le récepteur
n'a besoin que de Pathlayer.

Pour tester sur une session isolée avec quatre lectures réelles du même fichier :

```bash
export PENELOPE_EVENTS_TOKEN="$(openssl rand -hex 32)"
python scripts/pathlayer_listen.py
# dans un autre terminal, avec le même jeton :
cargo run -p penelope-daemon --example runtime_pathlayer_demo
# dans un troisième terminal :
PENELOPE_EVENTS_URL=ws://127.0.0.1:9466/events \
PENELOPE_EVENTS_CURSOR="/tmp/penelope-pathlayer-demo-$$.cursor" \
python scripts/pathlayer_forwarder.py
```

Le replay transmet les quatre appels même si le relais démarre après leur
exécution ; le récepteur affiche `LOOP` avec la confiance et le motif. Le fichier
curseur est écrit en `0600` après chaque réponse HTTP réussie. Pour une instance
normale, omettre `PENELOPE_EVENTS_URL` et utiliser le jeton configuré ; les
deux processus restent sur la même machine.
