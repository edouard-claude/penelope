# Client MCP

Le client MCP est la priorité absolue du PRD : il doit parler à **tous** les serveurs,
quelle que soit leur version de protocole, sans que l'utilisateur ait à le savoir.

## Versions de protocole

Cinq versions sont implémentées et testées, chacune contre un serveur simulé qui se
comporte comme sa version :

| Version | Ce qu'elle apporte |
|---|---|
| `2024-11-05` | Socle : `initialize`, `tools`, `resources`, `prompts`, stdio et SSE historique |
| `2025-03-26` | Streamable HTTP, `completion/complete`, annotations d'outils |
| `2025-06-18` | Sortie structurée (`structuredContent` + `outputSchema`), élicitation, `resources/subscribe` |
| `2025-11-25` | Tâches longues, ressources typées, journalisation serveur |
| `2026-07-28` | Découverte sans état par `server/discover`, tâches avec reprise (défaut) |

## Négociation

Une seule séquence, appliquée à tout serveur, quel qu'il soit :

```
1. server/discover (2026-07-28)
     ├── succès ────────────────► mode sans état, version annoncée par le serveur
     ├── 404 / méthode absente ─┐
     └── erreur transport ──────┤
                                ▼
2. initialize avec la version préférée
     ├── succès ────────────────► version annoncée par le serveur (peut être < demandée)
     └── −32022 UnsupportedProtocolVersion
                                ▼
3. initialize avec la meilleure version commune annoncée dans l'erreur
     └── échec ─────────────────► serveur marqué en échec, jamais de boucle
```

Conséquence directe, vérifiée par un test : deux serveurs de versions différentes
peuvent vivre derrière la même URL et sont chacun traités selon la sienne.

## Transports

| Transport | Quand | Notes |
|---|---|---|
| `stdio` | Serveur local lancé par Pénélope | Le processus tourne dans son propre groupe, sous profil de bac à sable `mcp-stdio` : lectures de `sandbox.deny_read` refusées (clés, secrets, base), trousseau fermé sauf déclaration (voir [Bac à sable](#bac-à-sable)) ; les orphelins sont récupérés au démarrage |
| Streamable HTTP | Serveur distant, ≥ 2025-03-26 | Session par en-tête, reprise de flux ; en 2026-07-28, en-têtes miroirs du corps (`MCP-Protocol-Version`, `Mcp-Method`, `Mcp-Name` = nom de l'outil, du prompt ou URI de la ressource), à partir de 2025-06-18 la version négociée dans `MCP-Protocol-Version` |
| SSE historique | Serveur distant < 2025-03-26 | Conservé pour les serveurs anciens, jamais choisi spontanément |

`transport = "auto"` (défaut) choisit d'après les champs présents : `command` ⇒ stdio,
`url` ⇒ HTTP.

## Déclarer un serveur

Un fichier TOML par serveur dans `mcp.d/`. Le nom du fichier donne le nom du serveur.

```toml
# mcp.d/forge.toml
url = "https://forge.exemple.fr/mcp"
headers = { Authorization = "${SECRET:FORGE_TOKEN}" }
scopes = ["repo:read", "repo:write"]
timeout = "45s"
eager_schemas = false

[tool_policy]
create_pr = "ask"
delete_branch = "ask_twice"
```

```toml
# mcp.d/compta.toml
command = "compta-mcp"
args = ["--stdio"]
env = { COMPTA_BASE = "{data}/compta" }
lazy_start = true
idle_timeout = "10m"
roots = ["{data}/compta"]
```

`{data}`, `{config}`, `{state}`, `{logs}`, `{cache}` et `~/` sont développés au lancement
du processus dans `command`, `args`, `cwd`, les valeurs de `env` et `roots` ; la
déclaration garde le gabarit, `penelope mcp show` le montre tel quel. Jusqu'à la 1.0.26,
`env` faisait exception : `{data}` arrivait tel quel au serveur, qui créait un dossier
nommé `{data}` dans son répertoire courant (#270). Les secrets s'écrivent `${SECRET:nom}`
dans `env` et `headers`.

Un fichier invalide est **signalé**, pas fatal : les autres serveurs se chargent quand
même. Déposer, modifier ou retirer un fichier est pris en compte à chaud, sans
redémarrage.

`roots` mérite une seconde de réflexion : ce sont les répertoires exposés au serveur par
`roots/list`. Jamais le home entier.

Un champ se modifie sans rouvrir le fichier : `penelope mcp edit <nom> <champ> <valeur>`.
Pour un champ liste (`args`, `scopes`, `roots`), une valeur seule vaut une liste d'un
élément, jamais découpée (`args "--mode lecture"` donne `["--mode lecture"]`) ; plusieurs
valeurs s'écrivent en JSON :

```bash
penelope mcp edit mailbridge roots '["/Users/moi/pieces", "/Users/moi/brouillons"]'
```

Une valeur de mauvaise forme est refusée en nommant la forme attendue. `penelope config
set` suit la même règle pour les listes de la configuration
(`sandbox.allow_keychain_for mailbridge`).

### Safari sur macOS

Sur un Mac où `/usr/bin/safaridriver --help` indique `--mcp`, déclare Safari comme un serveur
local dans `mcp.d/safari.toml`. Le nom du serveur est libre.

```toml
transport = "stdio"
command = "/usr/bin/safaridriver"
args = ["--mcp"]
lazy_start = true
max_concurrency = 1

[tool_policy]
navigate_to_url = "ask"
page_interactions = "ask"
evaluate_javascript = "ask_twice"
get_network_request = "ask_twice"
```

Vérifie la connexion avec `penelope mcp test safari` puis examine les outils avec
`penelope mcp show safari`. Cet exemple couvre quatre outils. Les autres suivent la
politique du moteur. Le profil `mcp-stdio` autorise la demande du droit système
`com.apple.safaridriver.allow` pour cette commande exacte. Le trousseau reste fermé.
Pour arrêter le serveur sans effacer sa configuration, utilise `penelope mcp disable safari`.

## Bac à sable

Un serveur stdio tourne sous le profil de sa déclaration (`sandbox_profile`, `mcp-stdio`
par défaut ; `workspace-write` et `readonly` aussi). Sous macOS, ces profils :

- n'écrivent que dans `mcp-data/<nom>` et le répertoire temporaire ;
- refusent les lectures de `sandbox.deny_read` (clés, secrets, base, configuration), sauf
  son répertoire de données et ses `roots` ;
- ferment les sockets Unix locales, sauf la résolution DNS et l'agent SSH ;
- ferment le trousseau macOS.

Deux sorties, déclarées par le propriétaire dans la configuration (jamais dans `mcp.d`,
qu'un outil peut écrire) :

| Réglage | Ce qu'il ouvre |
|---|---|
| `sandbox.allow_keychain_for` | Le trousseau, et seulement lui : le reste du profil tient |
| `sandbox.allow_full_for` | Tout, avec `sandbox_profile = "full"` dans la déclaration |

### Un serveur qui lit ses propres identifiants dans le trousseau

Un pont de messagerie qui range ses mots de passe dans le trousseau (service
`mailbridge-mcp`, par exemple) ne les trouve plus sous bac à sable. Le piège : le
trousseau fermé ne répond pas « refusé » mais « introuvable » (`security` sort en 44, une
bibliothèque de trousseau dit `secret not found in keyring`), même pour un secret bien
rangé. Pénélope le dit : quand un serveur confiné échoue en parlant du trousseau
(`keychain`, `keyring`, `SecItem…`, `errSec…`), son erreur est suivie d'une ligne qui
nomme le bac à sable et le réglage, au lieu de laisser chercher le secret ailleurs.

Deux voies, la seconde étant la plus propre quand le serveur la permet :

```bash
penelope config set sandbox.allow_keychain_for '["mailbridge"]'
```

```toml
# mcp.d/mailbridge.toml : Pénélope lit le secret, le serveur ne touche pas au trousseau
command = "mailbridge"
env = { MAILBRIDGE_PASSWORD = "${SECRET:mailbridge_password}" }
```

Le secret se range une fois par `penelope secret set mailbridge_password` (saisie
masquée) ; il n'existe ensuite que dans l'environnement du processus, jamais dans
`mcp.d`. Cette voie suppose que le serveur sache lire son secret dans une variable.

Poser ou retirer un nom dans `allow_keychain_for` (ou `allow_full_for`) prend effet sans
redémarrage : au prochain appel, un serveur déjà lancé repart sous le profil en vigueur.
`penelope mcp list` (colonne « trousseau ») et `penelope mcp show <nom>` (`keychain`)
disent quels serveurs le joignent ; `penelope doctor` les nomme, avec la raison. Sur les
autres systèmes, les serveurs stdio confinés ne démarrent pas (pas de bac à sable, échec
fermé) : le réglage n'y change rien.

## L'agenda CalDAV, un serveur livré

Pénélope livre un serveur MCP d'agenda (1.0.37, #295, décision
[0018](decisions/0018-agenda-caldav-en-lecture.md)) : la sous-commande `penelope
agenda-mcp` lit et écrit un compte CalDAV (iCloud avec un mot de passe d'application,
Fastmail, Nextcloud, tout serveur en authentification Basic) et expose quatre outils de
lecture et, depuis 1.0.73 (#403), trois d'écriture. Il se déclare comme n'importe quel serveur stdio ; la
commande est `penelope` lui-même, donc présent dans chaque release :

```toml
# mcp.d/agenda.toml
command = "penelope"
args = ["agenda-mcp"]
timeout = "45s"

[env]
AGENDA_URL = "https://caldav.icloud.com"
AGENDA_USER = "prenom@icloud.com"
AGENDA_PASSWORD = "${SECRET:agenda_password}"
AGENDA_TIMEZONE = "Indian/Reunion"
```

```bash
penelope secret set agenda_password     # le mot de passe d'application, à l'invite
penelope mcp test agenda                # découverte, liste des calendriers, un outil
```

Le mot de passe n'existe que dans l'environnement du processus : Pénélope développe
`${SECRET:…}` au lancement, le serveur ne touche pas au trousseau et aucune de ses erreurs
ne le répète (« identifiants refusés par le serveur CalDAV (HTTP 401) : vérifier
`AGENDA_USER` et le mot de passe d'application »).

| Variable | Rôle |
|---|---|
| `AGENDA_URL` | Adresse de découverte : `https://caldav.icloud.com`, `https://caldav.fastmail.com/dav/`, `https://cloud.exemple.fr/remote.php/dav` ; sans identifiants dedans |
| `AGENDA_USER` | Le compte (l'adresse e-mail chez iCloud et Fastmail) |
| `AGENDA_PASSWORD` | Le mot de passe d'application, par `${SECRET:nom}` |
| `AGENDA_TOKEN` | Un jeton OAuth (`${OAUTH_ACCESS_TOKEN}`), envoyé en `Bearer` à la place du mot de passe (1.0.74, #405) |
| `AGENDA_TIMEZONE` | Fuseau par défaut des réponses, et celui des heures sans fuseau et des dates ; `UTC` sinon |
| `AGENDA_CALENDARS` | Noms des calendriers servis, séparés par des virgules ; tous les calendriers d'événements sinon |
| `AGENDA_TIMEOUT` | Délai d'une requête CalDAV, en secondes (20) |
| `AGENDA_TRACE` | Un fichier où ajouter chaque réponse WebDAV (sans les en-têtes), pour diagnostiquer un serveur qui ne rend aucun calendrier ; il doit être dans `{data}/mcp-data/<serveur>/`, seul dossier où le bac à sable laisse écrire (1.0.76, #409) |

La découverte suit RFC 6764 : `current-user-principal` sur l'adresse, `calendar-home-set`
du principal, puis la liste du dossier. Une adresse qui ne nomme pas de principal est
interrogée elle-même sur `calendar-home-set` (le principal de Google, 1.0.76, #409) ; les collections sans `VEVENT` (rappels, boîtes de
réception) sont écartées ; une redirection est suivie avec la même méthode. Les événements
viennent d'un `REPORT calendar-query` borné dans le temps, puis sont développés côté
serveur MCP : `TZID`, UTC, heures sans fuseau, journées entières, `DURATION`, `RRULE`
quotidienne, hebdomadaire (`BYDAY`), mensuelle (`BYMONTHDAY`, `-1FR`), annuelle,
`INTERVAL`, `COUNT`, `UNTIL`, `EXDATE`, instances déplacées ou annulées
(`RECURRENCE-ID`, `STATUS:CANCELLED`). Un `TZID` inconnu (nom Windows) est lu dans
`AGENDA_TIMEZONE`.

| Outil | Arguments | Rend |
|---|---|---|
| `calendar_list` | aucun | les calendriers lisibles (nom, adresse, couleur) |
| `events_today` | `timezone` (défaut : `AGENDA_TIMEZONE`) | les événements du jour dans ce fuseau, journées entières d'abord |
| `events_range` | `start`, `end` (`AAAA-MM-JJ`, jour entier, ou RFC 3339 ; 366 jours au plus), `timezone` | les événements de la période |
| `event_search` | `query`, `from`, `to`, `timezone` | ceux dont le titre, le lieu ou la description contient les mots, d'un mois en arrière à onze mois en avant par défaut, 50 au plus |

Chaque réponse porte un texte lisible (`- 11:00–11:45 Dentiste · Perso · 12 rue des
Lilas`, `- journée Fête · Famille`) et `structuredContent` : `timezone`, `count`,
`events[]` avec `uid`, `summary`, `calendar`, `all_day`, `start`, `end` (RFC 3339 dans le
fuseau demandé ; des dates seules pour une journée entière, fin incluse) et `location`.
La description reste chez le serveur. Une date illisible ou des identifiants refusés
reviennent en `isError`, que le modèle peut lire ; un outil inconnu est une erreur de
protocole. Le serveur parle le protocole 2025-06-18 au plus : la sonde `server/discover`
de Pénélope reçoit « méthode inconnue » et le `initialize` historique suit.

**L'écriture (1.0.73, #403).** Trois outils, chacun soumis à la politique de Pénélope
comme tout outil qui écrit (création et modification `write`, suppression `destructive`) :

| Outil | Arguments | Effet |
|---|---|---|
| `event_create` | `calendar` (nom), `summary`, `start`, `end`, `location`, `description`, `timezone` | crée l'événement ; sans fin, une heure, ou la journée pour une date |
| `event_update` | `uid`, `calendar`, puis ce qui change : `summary`, `start`, `end`, `location`, `description` | réécrit l'événement ; un début seul garde la durée |
| `event_delete` | `uid`, `calendar` | supprime l'événement ; une série récurrente l'est en entier, et le résultat le dit |

Les dates s'écrivent `AAAA-MM-JJ` (journée entière, fin incluse), `AAAA-MM-JJTHH:MM`
(heure locale du fuseau) ou RFC 3339 ; début et fin sont de même nature. Les heures sont
écrites en UTC, sans bloc `VTIMEZONE` à fabriquer ; la lecture les rend dans le fuseau
demandé. Chaque écriture est conditionnelle : `If-None-Match: *` à la création,
`If-Match` sur l'`ETag` lu sinon. Un événement changé ailleurs entre la lecture et
l'écriture n'est jamais écrasé (« l'événement a changé sur le serveur depuis sa lecture
(HTTP 412) »). Une série récurrente ne se modifie pas : il faudrait des `RECURRENCE-ID`.
Une modification ne touche que les propriétés de l'événement, jamais celles d'une alarme
(`VALARM`) qu'il contient, et fait avancer `SEQUENCE`.

**Le digest.** `penelope config set digest.agenda mcp__agenda__events_today` : chaque
matin, l'« Aujourd'hui » du digest mêle les rendez-vous aux planifications, rangés par
heure, journées entières en tête, dans `owner.timezone`. L'outil doit être en lecture et
connu du registre ; sinon, ou si le serveur répond en erreur, le digest le dit en une ligne
(« Agenda non lu : … ») et garde ses planifications. Rien de ce que l'agenda rend n'entre
en mémoire durable : un calendrier partagé contient des rendez-vous de tiers.

**Pas encore là.** La modification d'une série récurrente ou d'une seule occurrence,
les
fréquences infra-journalières et `BYSETPOS` des règles de récurrence, la relecture
mémoire qui proposerait une entrée d'agenda, et l'avertissement de cohérence quand une
planification double un événement.

## Registre paresseux

Un serveur peut publier des centaines d'outils. Les injecter tous dans le prompt coûterait
plus cher que le travail demandé. Le registre est donc **paresseux** : le modèle reçoit
trois méta-outils, et découvre le reste à la demande.

| Méta-outil | Rôle |
|---|---|
| `tool_search` | Cherche par mots-clés (FTS + repli lexical). Rend noms, descriptions courtes, niveau de risque ; les outils natifs à la demande d'abord (serveur `natif`) |
| `tool_describe` | Rend les schémas complets de 20 outils au plus |
| `tool_call` | Appelle un outil par son nom qualifié `mcp__<serveur>__<outil>`, arguments (`args`, objet libre, ou `args_json` en chaîne) validés contre son schéma **avant** l'envoi ; un refus rend les paramètres attendus, un nom inconnu les noms proches ; un outil natif par son nom, comme un appel direct |

Les mêmes méta-outils mènent aux outils natifs rares (planification, git, skills,
intentions, gestion des workflows), sortis de la liste de chaque appel de conversation
pour la garder sous 20 définitions : voir « Outils natifs » dans
[install-headless.md](install-headless.md#outils-natifs). Un outil natif décrit ou appelé
rejoint la liste de la session, et un outil sans usage depuis dix tours la quitte, à la
frontière suivante seulement : une pause plus longue que le cache ou une compaction. Entre
deux frontières, la liste est gelée (#236) ; chez Anthropic les outils précèdent le prompt
système, et chaque entrée ou sortie casserait tout le cache. D'ici là, `tool_call` atteint
l'outil.

Un outil réellement utilisé est marqué pour promotion dans l'ensemble « collant », qui
sera injecté directement dans la liste d'outils. La promotion ne prend effet **qu'à une
frontière de compaction** (`apply_promotions`, à la publication d'un résumé) ; chaque
session expose ensuite les outils promus à sa propre frontière suivante, avec les schémas
`eager`, sous le même plafond d'octets.

`eager_schemas = true` force les schémas d'un petit serveur critique en tuile T1, sous un
plafond global d'octets.

Des applications exposent aussi un serveur MCP sans rien déclarer dans `mcp.d` : Safari 27
(`safaridriver --mcp`), Xcode (`xcrun mcpbridge`). La carte de l'environnement (1.0.21,
#260) les relève à chaque passe d'inventaire, à côté des serveurs déclarés ; une capacité
trouvée et non branchée est **proposée une fois** au propriétaire (`machine.proposed`
retient la date : un refus n'est pas redemandé toutes les heures), et rien n'est écrit
dans `mcp.d` sans lui. Voir
[La carte de l'environnement](install-headless.md#la-carte-de-lenvironnement).

## Fichiers locaux en base64

Un outil qui attend un fichier encodé (`content_base64`) le reçoit sans que son contenu
passe par le modèle (1.0.76, #310). Dans les arguments, la valeur est remplacée par une
référence :

```json
{"name": "voix", "content_base64": {"$file_base64": "vault:attachments/voix.ogg"}}
```

- Pénélope lit le fichier au moment de l'appel, après la carte d'approbation. La carte
  montre le chemin, pas le contenu.
- Un appel qui joint un fichier demande **toujours** une carte, même vers un outil en
  lecture ou couvert par une règle « Toujours » : le fichier sort de la machine.
- Le chemin suit les règles des outils `fs_*` : workspaces et `vault:`.
- Une lecture interdite (`sandbox.deny_read`) est refusée, comme un fichier de plus de
  15 Mo.
- Le mécanisme vaut dans le chat comme dans un sous-agent, puisque les deux passent par
  `tool_call`.

## Risque et approbation

Les annotations d'outil (`readOnlyHint`, `destructiveHint`, `openWorldHint`) sont des
**indices**, pas une autorité : elles viennent du serveur, donc d'une source non fiable.
Elles alimentent une classification de risque que la configuration peut surcharger, outil
par outil, via `tool_risk`.

```toml
[mcp.policy]
read = "auto"
write = "ask"
destructive = "ask_twice"
external = "ask"
unknown = "ask"
```

Tant que la classe destructive est à `ask_twice`, une règle « Pour cette session » ne
dispense pas un outil destructif de ses deux confirmations, et la carte ne la propose pas.
« Toujours », lui, vaut toujours (décision
[0026](decisions/0026-toujours-vaut-toujours.md)) : la carte le propose, la seconde
confirmation le fait confirmer, et les appels suivants partent sans carte. Un outil annoncé
destructif à tort par son serveur se corrige dans la déclaration (`[tool_risk]`, par
exemple `marquer = "write"`) : il retrouve alors la carte simple.

Un résultat d'outil qui contient `isError: true` est transmis tel quel au modèle : c'est
une réponse, pas une panne du harnais, et le modèle doit pouvoir la corriger seul.

Un bloc **`image`** ou **`audio`** d'un résultat (issue #304) est posé sur disque, jamais
dans le transcript en base64 : dans `mcp-media/` du répertoire du run pour une étape de
workflow, sinon dans `{data}/media/mcp/<session>/`, sous un nom tiré de son contenu (la
même capture rendue deux fois est le même fichier), 10 Mo au plus (au-delà, rien n'est
écrit et le résultat le dit). Le résultat garde une mention courte avec le chemin, que
`image_inspect`, les outils de fichiers ou une étape suivante relisent. Si le modèle du tour
lit les images (d'après le catalogue), la capture lui est aussi montrée, réduite comme une
photo reçue, à l'appel qui suit le résultat seulement et comme contenu observé. La purge
d'une session emporte les fichiers que cite son historique ; la rétention quotidienne
retire ceux de `{data}/media/mcp` plus vieux que `retention.days`, et ceux d'un run partent
avec son répertoire.

Les **descriptions** et les schémas des outils viennent eux aussi du serveur, et le modèle
les lit comme des consignes (« tool poisoning »). `tool_search` et `tool_describe` les
rendent encadrés comme contenu non fiable, avec l'alerte du détecteur local s'il y voit une
consigne ; un outil exposé d'office (`eager_schemas`) porte la mention de son serveur, et sa
description est retirée si elle est suspecte. Chaque inscription d'outil est journalisée
(`mcp_tool_suspicious` quand le détecteur signale quelque chose) et la carte d'approbation
d'un outil signalé le dit.

Chaque outil est aussi **épinglé** par l'empreinte de sa description, de son schéma et de
ses annotations. Si un serveur les change en silence (`notifications/tools/list_changed`
après une mise à jour du paquet), les règles « Toujours » de cet outil sont révoquées,
l'événement `mcp.tool_changed` est journalisé et le propriétaire est prévenu : la prochaine
utilisation redemande. Une liste identique ne change rien.

## OAuth 2.1

Le flux complet est implémenté et testé contre un serveur d'autorisation simulé.

```
appel MCP ──► 401 + WWW-Authenticate: resource_metadata="…"
                 │
                 ▼
         RFC 9728  métadonnées de la ressource protégée
                 │
                 ▼
         RFC 8414  métadonnées du serveur d'autorisation
                 │
                 ▼
  enregistrement du client : CIMD  >  pré-enregistré  >  DCR (RFC 7591)
                 │
                 ▼
  authorize + PKCE S256 + resource (RFC 8707) + state
                 │
                 ▼
  redirection ──► validation de `iss` (RFC 9207) et de `state`
                 │
                 ▼
             échange du code ──► jeton, rafraîchi avant expiration
```

Deux modes de redirection, réglés par `mcp.oauth_redirect_mode` :

- `paste_back` (défaut, headless) : Pénélope envoie l'URL d'autorisation sur Telegram,
  l'humain se connecte depuis son téléphone, puis recolle l'URL de redirection dans la
  conversation. Rien n'a besoin d'écouter sur un port.
- `public_callback` : une URL publique de rappel, pour le cas où la machine est joignable.

Le consentement incrémental est géré : si un appel exige une portée manquante, seules les
portées nouvelles sont demandées, en conservant celles déjà accordées.

L'hôte du retour local se règle par `mcp.callback_host` : `127.0.0.1` par défaut,
`localhost` accepté, rien d'autre. `penelope doctor` affiche l'URL de rappel effective ;
c'est exactement celle à enregistrer chez le fournisseur.

**Renouvellement** (1.0.94, #431). Le jeton d'accès est renouvelé cinq minutes avant son
expiration, sur une connexion HTTP déjà ouverte comme au lancement : la connexion repart
avec le jeton neuf au prochain appel. Avec la rotation (Slack), le jeton de
rafraîchissement ne sert qu'une fois : un seul renouvellement par serveur à la fois, et le
jeton tourné est gardé. Un jeton refusé par la ressource alors qu'il semblait valide est
renouvelé, la connexion rouverte et l'appel rejoué une fois. Un renouvellement refusé par
le serveur d'autorisation (jeton révoqué ou déjà consommé) range le serveur en
« autorisation requise » et dit de refaire `penelope mcp auth <serveur>`.

**Un jeton qui meurt tous les sept jours.** Si un serveur repasse en « autorisation
requise » une semaine, jour pour jour, après chaque `mcp auth`, avec une erreur du genre
« Token has been expired or revoked », la cause n'est ni Pénélope ni le serveur MCP : le
client OAuth déclaré chez le fournisseur est resté en mode test. Google, par exemple,
révoque au bout de sept jours les jetons de rafraîchissement d'une application dont
l'écran de consentement est « En test » et le type d'utilisateur « Externe ». Le remède
est chez le fournisseur : passer l'application « En production » (Google Cloud, « Écran
de consentement OAuth », « Publier l'application » ; aucune validation n'est demandée
pour un usage personnel sans portée sensible vérifiée), puis refaire `penelope mcp auth
<serveur>` une dernière fois.

Les portées demandées viennent, dans l'ordre : de `scopes` dans la déclaration du serveur,
des portées manquantes annoncées par le défi 401, et à défaut de `scopes_supported` de la
ressource protégée (RFC 9728). Ce dernier recours évite une demande sans portée, que
certains serveurs refusent.

### Client confidentiel

Un serveur d'autorisation peut imposer un secret au client pré-enregistré. Sa valeur ne
doit jamais être écrite dans `mcp.d` : seule une référence au magasin de secrets y figure.

```bash
penelope secret set mon_mcp_client_secret
penelope mcp edit mon-serveur client_id <identifiant>
penelope mcp edit mon-serveur client_secret '${SECRET:mon_mcp_client_secret}'
```

Pénélope suit `token_endpoint_auth_methods_supported` et prend en charge
`client_secret_basic` et `client_secret_post`, à l'échange du code comme au
rafraîchissement. Sans `client_secret`, le client public PKCE reste le comportement par
défaut. Si la propriété de métadonnées manque pour un client confidentiel,
`client_secret_basic` est utilisé conformément à RFC 8414.

### Serveur stdio autorisé par OAuth (1.0.74, #405)

Un serveur stdio peut parler à un service qui n'accepte qu'OAuth : il déclare le serveur
d'autorisation (`oauth_issuer`) et son client, et reçoit le jeton dans son environnement
par `${OAUTH_ACCESS_TOKEN}`. `penelope mcp auth <serveur>` (ou `/mcp auth` sur Telegram)
mène le même parcours que pour un serveur HTTP : métadonnées de l'issuer (RFC 8414 puis
OpenID), PKCE S256, lien sur Telegram, retour collé. L'issuer est donné : pas de
découverte RFC 9728, et pas d'indicateur `resource`, puisqu'il n'y a pas de ressource à
désigner.

```toml
# mcp.d/agenda-pro.toml
command = "penelope"
args = ["agenda-mcp"]
oauth_issuer = "https://accounts.google.com"
client_id = "…apps.googleusercontent.com"
client_secret = "${SECRET:google_agenda_client_secret}"
scopes = ["https://www.googleapis.com/auth/calendar"]

[oauth_params]
access_type = "offline"   # sans lui, pas de jeton de rafraîchissement
prompt = "consent"

[env]
AGENDA_URL = "https://apidata.googleusercontent.com/caldav/v2/prenom@exemple.fr/user"
AGENDA_USER = "prenom@exemple.fr"
AGENDA_TOKEN = "${OAUTH_ACCESS_TOKEN}"
AGENDA_TIMEZONE = "Indian/Reunion"
```

- Le jeton est rafraîchi avant chaque lancement et n'est écrit ni dans `mcp.d`, ni dans un
  journal, ni dans une erreur.
- Comme il ne se renouvelle pas dans le processus, le serveur est relancé cinq minutes
  avant son expiration, au prochain appel.
- Sans autorisation, l'appel dit d'exécuter `penelope mcp auth <serveur>`, au lieu
  d'échouer en silence.
- `oauth_params` ajoute des paramètres à l'URL d'autorisation, mais ne remplace aucun
  paramètre du protocole (`client_id`, `state`, `scope`…).
- Plusieurs comptes chez un même fournisseur : une déclaration par compte, chacune avec
  son autorisation, sur le même client.

### Client pré-enregistré : Slack

`mcp.slack.com` n'offre ni CIMD ni enregistrement dynamique, et n'accepte que les apps
internes ou publiées au Marketplace. Il faut donc créer une app, une par espace de travail.
Elle ne sert que de porteur d'identité OAuth : le jeton obtenu est un jeton **utilisateur**
(`xoxp-`), et Pénélope ne voit que ce que voit le compte qui a autorisé. Le bot user du
manifeste n'est jamais utilisé ; Slack l'exige seulement pour que `oauth/v2_user/authorize`
accepte l'installation.

api.slack.com/apps → Create New App → From a manifest :

```json
{
  "display_information": { "name": "Pénélope" },
  "features": { "bot_user": { "display_name": "Pénélope", "always_online": false } },
  "oauth_config": {
    "pkce_enabled": true,
    "redirect_urls": ["http://localhost:7777/oauth/callback"],
    "scopes": {
      "user": ["channels:history", "channels:read", "groups:history", "groups:read",
               "im:history", "im:read", "mpim:history", "mpim:read",
               "search:read.public", "search:read.private", "search:read.im",
               "search:read.mpim", "search:read.files", "search:read.users",
               "users:read", "users:read.email", "files:read", "reactions:read",
               "canvases:read", "lists:read", "emoji:read", "chat:write",
               "reactions:write"]
    }
  },
  "settings": { "is_mcp_enabled": true, "token_rotation_enabled": false,
                "org_deploy_enabled": false }
}
```

Puis, dans cet ordre :

```bash
penelope config set mcp.callback_host localhost   # Slack refuse 127.0.0.1
penelope mcp edit slack client_id <Client ID de Basic Information>
penelope mcp edit slack scopes '["channels:history", "…"]'   # les portées du manifeste
penelope mcp auth slack
```

La troisième ligne n'est pas facultative : à défaut, Pénélope demande les
`scopes_supported` de la ressource, que Slack annonce plus largement que ce que le
manifeste déclare, et l'autorisation est refusée. **Les portées demandées doivent être
celles du manifeste, ou un sous-ensemble.**

Trois réglages font échouer l'autorisation s'ils manquent : `pkce_enabled` (sinon Slack
réclame un `client_secret`), `is_mcp_enabled` (sinon `HTTP 400 — App is not enabled for
Slack MCP server access`), et le bot user (sinon « doesn't have a bot user to install »).
Si l'espace de travail restreint les installations, un administrateur doit approuver l'app.

**Sélecteur d’espace de travail Slack** ([#378](https://github.com/edouard-claude/penelope/issues/378)).
Sur le workspace testé, le passage par le sélecteur a abouti à une demande
sans méthode PKCE et sans portées. Le parcours standard avec
`oauth_authorize_endpoint` réglé sur `/oauth/v2/authorize`, `scope` vide et
`oauth_scope_param` réglé sur `user_scope` a également échoué. Ces réglages
ne constituent donc pas un correctif validé.

Le 23 décembre, le test public avec une application fictive conservait le
challenge, sa méthode, les portées et `state` jusqu’au formulaire de connexion.
Seul `resource` disparaissait de la destination imbriquée. La cause de la perte
du PKCE après sélection du workspace reste à établir avec l’application interne.
Pour le diagnostic, comparer uniquement la présence, la longueur et l’égalité
des champs entre le formulaire et les redirections. Ne pas enregistrer d’URL
complète, de capture ni d’export HAR.

## Supervision

- Démarrage paresseux par défaut, extinction après `idle_timeout` sans usage (dix minutes
  par défaut). Un usage, c'est une connexion, un appel d'outil, une lecture de ressource
  ou le relevé d'une tâche ; la sonde de santé n'en est pas un. Jusqu'à la 1.0.110 elle en
  était un : chaque `ping` rendu remettait l'inactivité à zéro et aucun serveur ne
  s'arrêtait (#457). L'appel suivant relance le serveur ; il paie ce démarrage.
  Au repos, il reste compté parmi les serveurs prêts (`penelope status`, `doctor`).
- `idle_timeout = "0"` : le serveur démarre à la demande et ne s'arrête plus de lui-même.
  C'est le réglage d'un serveur qui garde un état en mémoire (une session de navigateur,
  un pont de messagerie connecté) et le perdrait à l'arrêt. `eager_schemas = true` et un
  abonnement à une ressource le gardent vivant aussi ; `lazy_start = false` le lance en
  plus dès le démarrage du daemon.
- Santé : un serveur vivant sans usage depuis une minute reçoit un `ping` par minute ; sans
  réponse en dix secondes, sa connexion est tenue pour perdue. Un serveur qui a un appel
  en cours n'est ni sondé ni arrêté, quelle que soit la durée de l'appel : le délai de
  l'appel (`timeout`) dit la panne. Les sondes partent ensemble, un serveur muet ne
  retarde pas l'entretien des autres.
- `connecting` ne dure que pendant une tentative. Après un échec, le délai de reprise
  augmente de façon exponentielle. Avec `lazy_start = false` ou `eager_schemas = true`,
  l'état `retry_scheduled` annonce une reprise au premier passage de l'entretien après
  ce délai (un passage toutes les quinze secondes). En `on_demand`, seul un nouvel usage
  relance la connexion après le délai. Si aucun outil n'a encore été découvert, corriger
  la configuration ou lancer `penelope mcp restart <nom>` pour relire les outils sans
  attendre. Un succès efface l'erreur et remet le compteur à zéro.
- Pour une sortie précoce en stdio, les réglages de l'Atelier affichent le code de sortie
  et une catégorie d'erreur. Le détail de la sortie d'erreur reste accessible localement
  avec `penelope mcp logs <nom>`. Il peut contenir des secrets.
- Un serveur hors d'usage se sait (1.0.120, #466). À son passage en `auth_required`
  (jeton révoqué, autorisation jamais donnée) ou en `failed` (plafond de tentatives
  atteint), le propriétaire reçoit **un** message : le serveur, le nombre d'outils perdus,
  la cause, et la commande qui le rebranche (`/mcp auth <nom>` ou `penelope mcp restart
  <nom>`). Plusieurs serveurs tombés ensemble font un seul message ; pendant les heures
  calmes il attend la fin de la plage. Ensuite plus rien tant que l'état ne change pas :
  ni à chaque appel raté, ni au redémarrage du daemon. Le digest du matin garde une ligne
  « Serveurs MCP : ❌ … » tant que ça dure, et `penelope doctor` écrit l'état du serveur
  dans la carte de l'environnement au lieu de « branché ». Un serveur qui retombe dans le
  même état moins d'un jour après son alerte ne sonne pas une seconde fois : le digest le
  dit. L'entrée se ferme quand le serveur répond de nouveau, quand il est autorisé,
  désactivé ou retiré de `mcp.d`. Jusqu'à la 1.0.119, un serveur en attente
  d'autorisation recevait chaque jour un lien valable dix minutes, mort quand il était
  lu, et une panne ne prévenait personne.
- Éviction LRU au-delà de `mcp.max_processes` (24 par défaut), sur le dernier usage ; un
  serveur qui a un appel en cours n'est pas évincé.
- Quantiles de latence et taux d'erreur par serveur, visibles dans `penelope doctor`.
- Au démarrage, les processus orphelins d'une vie antérieure sont tués à partir des
  fichiers laissés dans `state/mcp-pids`. Un fichier porte le pid et sa date de
  lancement, et part avec son processus : seul un processus resté vivant après un crash
  du daemon en laisse un. Le ramassage ne tue que si le pid est encore le processus lancé
  à cette date ; un numéro que le système a redonné à un autre n'est pas touché (1.0.108,
  #454).
- Au réveil de la machine (1.0.3, #228), avant que les créneaux en retard ne partent, une
  passe de santé relance les serveurs dégradés, en échec ou en attente de reprise, et
  journalise le résultat avec la sonde du canal (`host.health`, champ `mcp_restarted` :
  chaque serveur relancé avec son nouvel état ; voir
  [runtime-events.md](runtime-events.md#contrat)).

### Diagnostiquer un serveur qui ne démarre pas

Un serveur stdio qui meurt dit comment : son erreur porte le code de sortie ou le signal
et sa durée de vie (« le serveur s'est arrêté : sorti avec le code 1 après 40 ms, sans
rien écrire sur sa sortie d'erreur », « tué par le signal 9 (SIGKILL) après 2.3 s »),
suivis de sa dernière ligne d'erreur s'il en a écrit une. `penelope mcp show <nom>` et
`/mcp` gardent cette cause dans `last_error`, pas seulement « connexion fermée ».
`penelope mcp logs <nom>` et `penelope mcp test <nom>` rendent les lignes de sa sortie
d'erreur puis la fin du processus ; une sortie vide est dite en toutes lettres (« rien
sur la sortie d'erreur ; processus sorti avec le code 1 après 40 ms »), jamais rendue en
liste vide. Un code non nul très rapide sans un mot désigne presque toujours le programme
lui-même (binaire absent de son `PATH`, dépendance manquante, service tiers arrêté) : le
lancer à la main avec la même commande le confirme.

Quand la sortie d'erreur parle d'une écriture refusée (« Operation not permitted »,
« Permission denied »), l'erreur se termine par la cause la plus probable. Si une ligne
porte un gabarit resté tel quel (`{data}/…`), c'est lui : le serveur a créé un dossier
nommé `{data}` dans son répertoire courant, et le bac à sable l'a refusé ; l'erreur
rappelle où Pénélope développe ses gabarits, ou dit qu'un nom (`{home}/…`) n'en est pas un,
sans conseiller `sandbox_profile = "full"` (#270). Sinon, c'est le bac à sable qui refuse
peut-être une écriture hors de `mcp-data/<nom>`, et l'erreur donne la marche à suivre.

## Tester

La matrice versions × transports × primitives tourne sans réseau ni sous-processus, via
un transport en boucle qui implémente le même contrat que les vrais :

```bash
cargo test -p penelope-evals --test mcp_conformance
```

22 tests : négociation sur toute la matrice, versions mélangées derrière une URL,
annotations vers risque, sortie structurée validée, `isError` transmis, ressources,
gabarits, complétions, abonnements, journalisation, santé, tâches, élicitation
`input_required`, découverte OAuth, PKCE, rejet d'un `iss` invalide, consentement
incrémental, et le flux `paste_back` de bout en bout à travers le mock Telegram.

Le transport en boucle ne produit aucune requête HTTP, donc aucun en-tête : il n'a pas vu
qu'en 2026-07-28 chaque appel partait avec `Mcp-Name: penelope` au lieu du nom de l'outil,
refusé en `-32020` par un serveur conforme (issue #126). Trois tests passent donc par un
vrai serveur HTTP local qui, comme ClickUp, refuse tout désaccord entre en-têtes et
corps : `tools/call`, `resources/read` (URI hors ASCII, encodée `=?base64?…?=`),
`server/discover` et `tools/list` sans `Mcp-Name` ; un `-32020` gardé comme tel ; un
serveur 2025-11-25 qui refuse une version d'en-tête inconnue, et reçoit ensuite sa
version négociée sans `Mcp-Method` ni `Mcp-Name`.

`penelope mcp test <nom>` va jusqu'à un appel d'outil : un outil en lecture (annotation
`readOnlyHint`), sans argument requis ni politique `deny`, les `list`, `get` et `whoami`
d'abord. Une requête refusée pour sa forme (`-32020`, `-32600`, transport, HTTP) fait
échouer le test ; un refus de l'outil lui-même (arguments, erreur métier) le laisse
passer, avec une note. Un `-32020` en conversation passe le serveur en `degraded` et dit
au modèle que ce n'est pas une affaire d'arguments, sans l'inviter à réessayer.

Pas encore couvert : les en-têtes `Mcp-Param-*` qu'un serveur peut exiger par
`x-mcp-header` dans le schéma d'un outil.

## Administration

Le daemon démarre le superviseur et sert toutes les méthodes `mcp.*` : `penelope mcp
list|show|add|edit|rm|enable|disable|restart|test|auth|logs` en ligne de commande, `/mcp`
sur Telegram. Un serveur qui demande une autorisation OAuth passe en
`auth_required` : le propriétaire en est prévenu une fois (voir « Supervision »),
`/mcp auth <nom>` donne le lien, valable dix minutes, et
l'adresse de retour se colle dans la conversation, avec ou sans `http://`. Le détail
d'installation est dans [install-headless.md](install-headless.md), section « Serveurs
MCP ».

`penelope import hermes` reprend les `mcp_servers` d'un `config.yaml` Hermes : chaque
serveur est converti en `mcp.d/<nom>.toml`, essayé, puis marqué `ok`, `auth_required` ou
`failed` ; les secrets partent dans le SecretStore.

## Élicitation

Un serveur peut demander au propriétaire de confirmer une action, de remplir un
formulaire ou d'ouvrir un lien (`elicitation/create`). La demande arrive sur Telegram,
dans une carte qui nomme le serveur et cite son message :

- **confirmation** (schéma sans champ) : Accepter, Refuser, Annuler ;
- **formulaire** : « Remplir » ouvre un champ par écran (texte, nombre, booléen, choix
  simple ou multiple, titré ou non, valeurs par défaut), récapitulatif modifiable, puis
  Envoyer ; la saisie est validée contre `requestedSchema` ;
- **lien** (2025-11-25 et suivantes) : domaine en gras, adresse entière, alerte si le
  domaine est en Punycode ; rien n'est ouvert ni téléchargé sans l'accord du
  propriétaire. Après accord, un bouton ouvre le lien ; la fin signalée par le serveur
  (`notifications/elicitation/complete`) met la carte à jour.

La carte arrive **dans la conversation qui a déclenché l'appel d'outil** — le chat et le
sujet de la session, comme une carte d'approbation. Une demande sans session (serveur
relancé par le superviseur, `mcp_poll`) arrive au foyer du propriétaire (`telegram.home`,
voir [telegram.md](telegram.md#le-foyer--home)), le chat privé à défaut.

À mi-délai, un rappel arrive au même endroit. Sans réponse avant `elicitation_timeout`
(10 min par défaut, réglable par serveur), la demande est annulée (`cancel`), le serveur
en est informé, et le message d'annulation porte un bouton « Relancer » qui redemande la
même chose dans la session. Pendant l'attente, le délai de l'appel d'outil qui a déclenché
la demande est suspendu.

```toml
# mcp.d/redmine.toml
command = "redmine-mcp"
elicitation_timeout = "5m"
```

En 2026-07-28, la demande arrive dans un résultat `input_required` : l'appel est relancé
avec les réponses (`inputResponses`) et l'état du serveur (`requestState`), quatre fois au
plus. Une erreur −32042 (lien exigé) présente les liens, attend leur fin, puis retente
l'appel une fois.

Le modèle lit dans le résultat de l'outil qui a répondu : le propriétaire (accepté,
refusé, annulé), le délai dépassé, ou une annulation sans sollicitation quand aucun canal
ne joint le propriétaire. Il n'a donc pas à deviner pourquoi un serveur a renoncé.

L'élicitation n'est **annoncée** que si Telegram est configuré, et le sampling, toujours
refusé, ne l'est jamais : un serveur qui sait se passer de confirmation garde ses
replis.

## Abonnements aux ressources

Un serveur qui déclare `resources.subscribe` peut prévenir Pénélope qu'une ressource a
changé (`notifications/resources/updated`) au lieu d'être sondé. C'est le déclencheur
`mcp_subscribe` (1.0.37, #293) :

```bash
penelope schedule add mcp_subscribe \
  --spec '{"server":"pont","uri":"mail://inbox","id_path":"id"}' \
  --target '{"type":"prompt","prompt":"Trie le message {{id}}","label":"Courrier"}'
```

```text
ordonnanceur (10 s) ─► resources/subscribe posé au démarrage du serveur, reposé après
                        chaque reconnexion ; le serveur abonné n'est jamais arrêté pour
                        inactivité, sa santé est sondée
serveur ────────────► notifications/resources/updated ─► journal (`mcp.resource_updated`)
ordonnanceur ───────► fenêtre de 30 s (`window_ms`) ─► resources/read ─► éléments nouveaux
                        ou modifiés (empreinte, comme mcp_poll) ─► cible
```

- `server`, `uri` : la ressource. `item_path`, `id_path`, `filter` : comme `mcp_poll` ;
  sans `id_path`, la ressource entière est l'élément et chaque changement déclenche.
- `max_per_hour` (20) : un `prompt` ou un `workflow` ne part pas plus souvent ; le surplus
  est notifié sans modèle, avec la liste des éléments (`schedule.capped`).
- Repli : un serveur sans `resources.subscribe` (ou qui répond « méthode inconnue ») est
  sondé toutes les `every_ms` (60 s au moins), sans que l'utilisateur ait à choisir.
  `/schedules` et `penelope schedule list` montrent « abonnement `pont` mail://inbox ».
- Abonnement perdu : serveur arrêté, en panne ou en attente de reprise, le déclencheur
  n'exécute rien et n'alerte pas à chaque passage ; au-delà d'une heure, le digest du
  matin le dit (« abonnement MCP perdu depuis 2 h »). Au retour du serveur, l'abonnement
  est reposé et la ressource relue : ce qui a bougé pendant la coupure déclenche
  (`schedule.subscription_lost`, `schedule.subscription_restored`).
- Cible `notify` avec un gabarit du catalogue (`ticket_detected` : titre, projet,
  priorité, échéance, lien, remplis par les champs de l'élément) : la notification arrive
  en carte, avec « ⚡ Relire maintenant » et « 📅 Voir la planification ».
- Le modèle réveillé relit la ressource avec l'outil à la demande `mcp_resource_read`
  (`server`, `uri`) ; il lit aussi une ressource pointée par un `resource_link`.

La notification passe par le journal et par le passage suivant de l'ordonnanceur : la
cible part entre 30 et 40 s après le premier changement, puis groupe ce qui arrive dans
la fenêtre. Un serveur 2026-07-28 reçoit d'abord `subscriptions/listen`.

## Limites actuelles

- Les requêtes `sampling/createMessage` d'un serveur sont refusées (et la capacité n'est
  pas annoncée).
- Les filtres d'outils `include`/`exclude` d'Hermes n'ont pas d'équivalent : tous les
  outils d'un serveur sont exposés, la politique par outil (`tool_policy`) en restreint
  l'usage.

Voir [progress.md](progress.md).
