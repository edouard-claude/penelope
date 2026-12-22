# Telegram

Telegram est l'interface principale : c'est par là que Pénélope demande, rend compte et
reçoit des ordres. Le client Bot API est écrit à la main, sans bibliothèque tierce, pour
que les nouveautés du protocole soient adoptées le jour où elles sortent.

Un seul propriétaire est autorisé (`owner.telegram_user_id`). Tout autre expéditeur,
message ou clic de bouton, est classé `Unauthorized` et ne déclenche rien.

## Deux rendus, un seul arbre

Un message est rendu **une fois** en arbre Markdown, puis projeté deux fois :

```
  Markdown (sortie du modèle)
        │
        ▼
   arbre d'événements  (pulldown-cmark)
        │
        ├──► blocs riches   (Bot API 10.1+ : titres, listes, code, citations, tableaux)
        └──► HTML de repli  (le sous-ensemble que Telegram accepte depuis toujours)
```

Le repli HTML n'est pas une seconde implémentation : c'est la même traversée, avec un
autre émetteur. Une divergence entre les deux est donc impossible par construction, et un
test vérifie que **chaque** gabarit du catalogue rend quelque chose dans les deux formes.

Le repli se déclenche quand le serveur refuse une capacité (par exemple parce que le
client du propriétaire est trop ancien), jamais sur une erreur de transport : une erreur
« chat introuvable » n'a rien à voir avec le rendu et ne doit pas dégrader silencieusement
tous les messages suivants.

Le HTML brut présent dans la sortie du modèle est **échappé**, pas supprimé : ce que le
modèle a écrit reste visible, sans pouvoir injecter de balise.

## Découpe

Un message dépasse 4096 caractères ? Il est découpé sur des frontières sûres. Un bloc de
code n'est jamais coupé en deux : la clôture est réécrite dans le fragment courant et
rouverte dans le suivant, avec le même langage. Sinon le lecteur reçoit un fragment qui
s'affiche comme du texte brut, puis un fragment qui s'affiche comme du code.

## Gabarits

25 gabarits livrés, surchargeables par un fichier TOML dans `templates/` portant le même
identifiant. Un gabarit du disque prime sur celui livré, et la substitution est chargée à
chaud.

```toml
# templates/tool_approval.toml
id = "tool_approval"
body = "{{intention}}\n\n{{action}}"
variables = ["intention", "action"]
```

| Identifiant | Quand | Boutons |
|---|---|---|
| `answer` | Réponse ordinaire | Régénérer, Modèle supérieur, Mémoriser |
| `tool_approval` | Un outil demande l'autorisation | Autoriser, Pour ce run, Toujours, Refuser, Refuser avec raison |
| `destructive_confirm` | Seconde confirmation d'un geste destructeur | Confirmer, Annuler |
| `plan_proposal` | Un plan est proposé avant exécution | Appliquer, Réviser, Rejeter |
| `deploy_gate` | Porte avant déploiement | Déployer, Attendre la review, Annuler |
| `run_card` | Carte vivante d'un run | Pause, Reprendre, Annuler, Trace, Relancer l'étape |
| `run_done` | Run terminé | Trace, Relancer |
| `run_blocked` | Run bloqué | Réessayer, Passer l'étape, Annuler |
| `incident` | Incident pendant un run | Rollback, Réessayer, Laisser |
| `ticket_detected` | Un ticket est détecté ; émis par une planification `notify` (`mcp_subscribe`, #293) avec les boutons de planification : Relire maintenant, Voir la planification | Lancer le workflow, Ignorer, Plus tard |
| `question` | Question libre au propriétaire | Répondre |
| `form` | Un champ de formulaire | Précédent, Suivant, Envoyer, Renoncer |
| `mcp_oauth_required` | Un serveur MCP demande une autorisation | Ouvrir, Coller l'URL, Annuler |
| `mcp_url_elicitation` | Un serveur demande une action à l'humain | Ouvrir le lien, J'ai terminé, Annuler |
| `sampling_request` | Un serveur demande une génération (non annoncé, toujours refusé) | Autoriser, Refuser |
| `effect_unknown` | Une action reste incertaine après une interruption ou une réponse perdue, même en mode autonome | C'est fait, Relancer, Ignorer (jamais de règle) |
| `skill_proposal` | Une skill est proposée | Accepter, Refuser |
| `memory_proposal` | Des souvenirs sont proposés à la promotion (un changement de défaut de pratique, par exemple) | Accepter, Modifier, Refuser |
| `learned` | Ce qui a été appris récemment | — |
| `schedule_preview` | Un déclencheur planifié est proposé | Créer, Annuler |
| `workflow_preview` | Un workflow est proposé | Enregistrer, Lancer une fois, Rejeter |
| `budget_alert` | Un seuil de budget est franchi | — |
| `mcp_status` | Tableau des serveurs MCP | — |
| `digest` | Digest du matin | — |
| `heartbeat` | Battement de cœur | — |
| `stopped` | Génération interrompue | — |

Voici ce que donne `tool_approval` une fois rendu, tel qu'il apparaît dans la
conversation :

```
┌──────────────────────────────────────────────────┐
│ Approbation demandée                             │
│                                                  │
│ Je vérifie si la correction du nom d'expéditeur  │
│ est déjà partie en revue.                        │
│                                                  │
│ ┌──────────────────────────────────────────────┐ │
│ │ gh pr list --repo Fidelatoo/cron-send-add-   │ │
│ │ sender --state all --limit 10                │ │
│ └──────────────────────────────────────────────┘ │
│                                                  │
│ réseau · sortie complète · classe external ·     │
│ politique par défaut pour la classe external     │
│ 🌐 Accès au réseau demandé.                      │
├──────────────────────────────────────────────────┤
│ [✅ Autoriser]      [✅ Pour cette session]       │
│ [♾️ Toujours pour « gh pr » (réseau)] [❌ Refuser] │
└──────────────────────────────────────────────────┘
```

En tête, ce que Pénélope cherche à faire : la phrase qu'elle passe à l'appel
(`pourquoi`), sinon ton message qui a lancé le tour (« Pour ta demande : … »), jamais la
raison de la politique. Puis l'action telle qu'elle sera faite : la commande exacte, sans
échappement JSON, ou l'outil et ses valeurs sur une ligne (`issue_id = 7653 · status =
Résolu`). La dernière ligne regroupe les qualificatifs (réseau, sortie complète,
répertoire, serveur MCP), la classe de risque et la politique. « Toujours » dit sur quoi il
porte : une famille de commandes, un répertoire, un hôte, ou « cet outil » quand rien ne
le borne (outil MCP). Quand la ligne n'a pas de famille (commande composée), la carte n'a
pas de bouton « Toujours » et ses qualificatifs disent pourquoi (« pas de règle
possible »). Une carte à seconde confirmation ne porte pas « Pour cette session » ; son
« Toujours » mène à la seconde confirmation, qui dit ce que la règle couvrira avant de la
poser (décision [0026](decisions/0026-toujours-vaut-toujours.md)). Un réglage sensible
n'a pas de « Toujours » : il se confirme deux fois, à chaque fois. Variables : `intention`,
`action`, `details`, `alerte` ; un gabarit surchargé plus ancien garde `outil`, `serveur`,
`risque`, `arguments` et `raison`.

Une carte restée sans réponse revient : « ⏰ Rappel 1/2 » au bout d'une heure, « Rappel
2/2 » au bout de six, chaque fois avec des boutons neufs, dans la conversation d'origine.
Au bout de 24 h, la demande expire et le tour reprend en le disant au modèle.

Une demande dont le demandeur a disparu est retirée sans attendre l'échéance (#464) : le
sous-agent d'arrière-plan qui la posait a été arrêté ou perdu au redémarrage, son run est
terminé, sa session est close. Ses cartes, rappels compris, perdent leurs boutons et
gagnent une ligne « ⌛ Demande retirée : … » ; aucun message ne part. Une carte qui n'a pas
pu être modifiée reste cliquable : le clic répond « ⌛ Plus rien à approuver pour
`<outil>` : <raison>. », rien n'est tranché et aucun tour n'est lancé. Une carte expirée
ou annulée répond de la même façon.

Et `run_blocked`, qui porte la dernière sortie dans un bloc de code :

```
┌──────────────────────────────────────────────┐
│ ⛔ ticket-to-deploy bloqué                    │
│                                              │
│ Raison : aucune transition vraie à l'étape   │
│ « verifier »                                 │
│                                              │
│ Dernière sortie :                            │
│ ┌──────────────────────────────────────────┐ │
│ │ error[E0308]: mismatched types           │ │
│ │   --> src/tva.rs:42:9                    │ │
│ └──────────────────────────────────────────┘ │
├──────────────────────────────────────────────┤
│ [🔁 Réessayer] [⏭ Passer] [⏹ Annuler]        │
└──────────────────────────────────────────────┘
```

## Boutons et jetons

Telegram plafonne `callback_data` à 64 octets. Un identifiant de run, une étape et une
action n'y tiennent pas. Chaque bouton porte donc un **jeton opaque** en base62, court,
qui indexe une action stockée en base :

```
[✅ Autoriser]  ──►  callback_data = "a:7fK2pQ"
                          │
                          ▼
                 table `actions` : { kind, cible, run, session, expiration, propriétaire }
```

Trois propriétés en découlent, chacune couverte par un test :

- **Idempotence.** Un double clic ne déclenche qu'une fois ; le second reçoit le même
  résultat, pas une seconde exécution.
- **Autorisation.** Un clic d'un autre utilisateur est refusé, même s'il a vu la carte.
- **Expiration.** Un jeton périmé répond que la fenêtre est passée, il ne rejoue rien.

Outre `callback_data` et les liens, un bouton peut copier un texte (`copy_text`) : une
commande à compléter, comme `/retiens `. Les textes longs (digest, audit) renvoient vers un
écran précis par lien profond `https://t.me/<bot>?start=<écran>` (`approvals`,
`runs_stuck`, `audit`…), une fois le nom du bot connu.

## Formulaires

Un formulaire est engendré depuis un **JSON Schema**, pas écrit à la main : c'est le même
schéma qui sert à l'élicitation MCP et aux paramètres de workflow. Les champs requis
apparaissent dans l'ordre du tableau `required`, puis les optionnels par ordre
alphabétique, pour que l'ordre soit stable d'une fois sur l'autre.

Un champ à la fois, avec sa valeur par défaut préremplie et sa progression affichée. Les
saisies sont validées contre le schéma avant d'être acceptées.

**Un formulaire vit dans son sujet.** La carte, les invites de champ, les erreurs de
validation, le récapitulatif et l'issue restent dans le chat et le sujet où le formulaire
s'est ouvert ; rien ne repart dans Général. Un formulaire ne lit que **son** sujet : un
message tapé ailleurs va à la session de ce sujet-là, il n'est jamais pris pour une
réponse. Deux formulaires peuvent donc être ouverts en même temps dans deux sujets (#149).
Avant, un seul formulaire existait par chat : celui ouvert dans un sujet avalait le texte
tapé dans un autre, et répondait dans Général.

Un formulaire oublié ouvert retient le texte de son sujet : `penelope doctor` signale
(`telegram_forms`) ceux qui attendent depuis plus d'une heure, avec leur sujet.

Depuis Bot API 9.3, un brouillon est proposé dans la zone de saisie plutôt que dans un
message : la réponse se corrige avant envoi.

Une demande d'élicitation MCP ouvre une carte qui nomme le serveur et cite sa demande :

```
🔐 Le serveur MCP redmine demande ta confirmation
│ Modifier le ticket 42 ?
Sans réponse d'ici 10 min, la demande est annulée.
[ ✅ Accepter ] [ 🚫 Refuser ]
[ ✖️ Annuler ]
```

Avec des champs, « 📝 Remplir » ouvre le formulaire ; le récapitulatif garde « Refuser ».
Pour un lien, la carte montre le domaine et l'adresse entière, et le bouton d'ouverture
n'apparaît qu'après accord. Détails dans [mcp.md](mcp.md#élicitation).

**Où elle arrive** : dans le chat et le sujet de la session qui a déclenché l'appel
d'outil, comme une carte d'approbation — pas dans le chat privé. Sans session (serveur
relancé par le superviseur, `mcp_poll`), elle arrive au foyer (voir `/home` ci-dessous).
Elle passe par la file d'envoi : une coupure réseau ne la perd plus.

À mi-délai, un rappel d'une ligne arrive au même endroit. Sans réponse au bout des dix
minutes, la demande est annulée, le serveur en est informé (« rien n'a été écrit »), et le
message d'annulation porte un bouton « 🔄 Relancer » qui redemande la même chose dans la
session : trois demandes identiques cliquées dans le vide, c'est trois attentes de dix
minutes.

### Le foyer : `/home`

Tout ce qui n'appartient à aucune session — alertes de budget, rappels d'approbation,
digest du rêve, veille, cartes d'autorisation MCP, élicitations sans conversation —
arrivait dans le chat privé du propriétaire. Dès que la conversation vit dans un groupe à
sujets, ce chat n'est plus lu.

`/home`, tapé dans le sujet voulu, en fait le **foyer** : ces avis y arrivent désormais.
`/home off` revient au chat privé. La clé équivalente est `telegram.home`
(`{ chat = -100…, topic = <id du sujet> }`). Une session, elle, garde toujours son propre
chat et son propre sujet : le foyer ne sert qu'à ce qui n'en a pas. Le chat privé reste
écouté, et `penelope doctor` réclame un foyer dès que des groupes sont autorisés.

## Commandes

Une quarantaine de commandes, groupées par famille : session, modèles, mémoire, MCP,
skills, workflows, planification, HITL, système. Chacune est reliée à une méthode RPC, et
un test vérifie que **toutes** le sont : une commande sans méthode serait une impasse.

```
/new /sessions /switch /close /purge /title /fork /rewind /compact /export /stop /home
/model /models /mode /mission /projet /budget /usage /context
/note /retiens /oublie /recall /appris /pratique /dream /intentions /mien /forget /accueil /audit
/mcp /mcp auth /p
/skills /skill
/wf /run /runs /resume
/schedules
/approvals /policies /quiet
/status /doctor /config /logs /restart /upgrade /secret /secrets
```

**Aucune commande ne répond par un « Usage : ».** Sans argument, chacune ouvre son écran :
un bouton par élément actionnable, le message redessiné en place après chaque action,
« Précédent / Suivant » au-delà de dix éléments, et un second écran « Confirmer /
Annuler » pour tout geste risqué (supprimer, oublier, fermer, redémarrer, installer ou
annuler une mise à jour).

```
Workflows (4)
[ ▶️ Construire puis vérifier ] [ ℹ️ ]
[ ▶️ Revue                     ] [ ℹ️ ]
```

| Commande | Écran |
|---|---|
| `/help` | familles, puis un bouton par commande |
| `/wf`, `/run` | ▶️ prépare un plan en conversation, ℹ️ étapes et paramètres ; `/run <workflow>` accepte aussi des paramètres dans la demande |
| `/runs`, `/resume` | état et étape de chaque run, ⏸ ▶️ ⏹ (confirmé), 🔎 détail ; `/resume` ne montre que les runs en pause ou bloqués |
| `/schedules` | ⚡ déclencher, ⏸/▶️, 📍 livrer dans cette conversation, 🗑 (confirmé) ; où livre chaque planification, sa dernière erreur et ses échecs de suite ; 🔔 : `urgent`, part même pendant les heures calmes ; `/schedules ici <id>` dans un sujet l'y déplace ; une exécution en échec arrive en alerte avec « Relancer maintenant » au premier échec, quand la raison change et aux paliers (5, 20, 100), puis « rétablie » au retour |
| `/mcp` | par serveur : détail, 🔄 redémarrer, 🧪 tester ; le détail ajoute 📜 journal, ⏻ activer ou désactiver, 🔐 autoriser |
| `/model` | profil actif et principal ; ● l'actif (dupliquer, renommer, garde Codex confirmée, supprimer confirmé), ○ un autre (bascule confirmée), « + Nouveau profil » ; familles 💬 Conversation, ⚙️ Travail de fond, 🎨 Médias, 🏠 Local / voix, chaque rôle avec son modèle effectif et sa raison (✓ suit le principal, ✎ surcharge, ⚡ capacité, 🏠 local, ⛔ garde Codex), un appui : « suivre le principal » ou « choisir un modèle » (fournisseur, puis modèle avec prix et fenêtre, 🔎 chercher) ; 🔁 modèle principal, 📋 tout voir, ⚠️ écarts des 24 h ; 📌 cette session (épinglage) ; `/model profil <nom>`, `/model profil nouveau <nom>`, `/model <cible> <modèle>` (#334) |
| `/models` | un modèle, puis l'alias auquel l'affecter ; 🔎 chercher |
| `/projet` | sujet de travail de la session : un bouton par projet connu du vault (fiches `projets/` comprises), et « Aucun » ; la mémoire d'office s'y limite ; dans un sujet Telegram, le projet est celui du sujet, le changer ne vaut que pour la session |
| `/mode` | ce qui part sans demande dans cette session : demander tout, lectures sans demande (défaut), tout sauf le destructif ; le mode actuel coché |
| `/mission` | sans argument, l'état de la mission de la session (tours, dépense, dernière note) ; `/mission <objectif> --check <commande> --cwd <dossier> --worktree --hook <commande après édition, {file}> --budget <$> --heures <h>` la lance : la session travaille d'une traite, relance d'elle-même après chaque tour, sans carte d'approbation, jusqu'à « MISSION TERMINÉE » (vérification verte), « MISSION BLOQUÉE », ou son budget ; trois vérifications rouges de suite (`--check` ou un sous-agent `test` qui recale) la mettent en attente avec le dernier verdict (#424) ; son plan et ses derniers verdicts vivent dans `.penelope/mission/` du dépôt, relus à chaque relance ; `/mission stop` l'arrête (#364), vérification en cours comprise : son processus est tué et son verdict ne relance rien ; `/stop` pendant la vérification arrête aussi la mission (#455). `--worktree` : la mission travaille dans son propre worktree git (`.penelope/worktrees/<mission>`, branche `penelope/mission-…`), retiré à la fin s'il est propre (#397) |
| `/skills`, `/skill` | 📖 voir, ⏪ version précédente (confirmé) |
| `/oublie`, `/forget` | une entrée (ou une session) par bouton, puis confirmation |
| `/appris`, `/pratique` | voir, ✅ valider, 🚫 rejeter |
| `/intentions`, `/policies` | ❌ annuler une intention, 🗑 retirer une règle (confirmé) ; une règle inutile (famille issue d'une commande composée, lecture déjà libre, jamais utilisée depuis une semaine) porte ⚠️ et la raison |
| `/status`, `/doctor` | résumé lisible, boutons vers l'écran de chaque alerte (MCP, dépenses, modèles) |
| `/config`, `/logs` | générations et sous-systèmes ; journal filtré par composant, « Plus » |
| `/restart`, `/close`, `/rewind` | confirmation ; un redémarrage confirmé laisse au journal une ligne `arrêt demandé` (`par: telegram`, `motif: /restart, confirmé`) et le démarrage suivant cite cet `arret_precedent` (1.0.1) |
| `/purge` | confirmation ; efface le contenu de la session (messages, résumés, artefacts, arguments et résultats d'outils, messages envoyés), la chaîne d'audit garde ses lignes sans leur contenu |
| `/fork` | ↪️ revenir à l'original |
| `/upgrade` | version installée et disponible, ⬆️ installer, ⏪ revenir (confirmés) ; sur une installation source, carte de bascule vers les releases |
| `/secrets <projet>` | 🔐 attend le bloc de credentials (5 min) ; réponse : noms rangés, lignes illisibles par numéro, message effacé |
| `/quiet`, `/secret`, `/p` | plages proposées (pendant la plage, planifications sans `urgent`, alertes MCP et relances d'approbation attendent, puis partent groupées sous « 🌙 Pendant les heures calmes : » ; une réponse au propriétaire et le digest partent toujours, #296) ; 🗑 par secret (confirmé) ; serveurs puis prompts MCP, arguments par formulaire |
| `/retiens`, `/recall`, `/note`, `/title` | ✏️ bouton qui copie la commande à compléter |
| `/context` | fenêtre de contexte de la session : modèle et fenêtre (repli prudent signalé pour un modèle absent du catalogue), prompt et cache du dernier appel tels que le fournisseur les compte, barre sur vingt cases, distance à la compaction et compactions passées ; part de chaque tuile T0 à T4 en **estimation locale**, l'écart au prompt réel (définitions d'outils) par différence, puis les totaux de la session ; 🔄 rafraîchir ; des nombres seulement, aucun texte de la conversation ; en CLI `penelope context [session] [--json]` (#322) |
| `/budget session <montant>` | plafond propre à la session ; au plafond, carte « continuer ? » avec +5 $, +20 $, Arrêter |

`/secret` liste ou supprime. Pour **ranger** des secrets, `/secrets <projet>` (1.0.53,
#350, décision [0022](decisions/0022-secrets-colles-hors-modele.md)) : colle le bloc tel
quel dans le message suivant, ou à la suite de la commande. Les sections (`DEV :`,
`[qa]`, `## PROD`) donnent l'environnement, et les lignes `clé : valeur` ou `CLÉ=valeur`
deviennent `ci.<projet>.<env>.<libellé>` (`ci.mentaleco.dev.access_key`) : le préfixe `ci.`
les sépare des secrets internes, qu'aucune commande ne reçoit.

Le message est intercepté avant toute écriture en base, n'est vu par aucun modèle, puis
est supprimé du chat. La réponse ne donne que les noms et les numéros des lignes
illisibles. Pénélope s'en sert ensuite par son nom dans n'importe quelle commande
(`shell_exec` avec `secrets`, 1.0.54, #352), sans voir la valeur. En SSH : `penelope secret import <projet> < fichier`.

### Rafales et messages pendant un tour

Un long texte collé arrive découpé par Telegram en messages de 4 096 caractères. Un
morceau à la limite, ou un message transféré, ouvre une fenêtre de
`telegram.text_group_window_ms` (2 s par défaut) : les morceaux qui suivent forment **un
seul tour**, recollés dans l'ordre (un morceau à la limite est la suite du précédent, les
autres sont séparés par une ligne vide), et un message court qui arrive pendant la fenêtre
la ferme après 300 ms de silence, comme dernier morceau. Un message court tapé seul, lui,
part **tout de suite** : un « merci » n'attend rien. Chaque morceau reçoit sa réaction
« reçu », mais une seule réponse part.

Une rafale appartient à sa conversation **et à son sujet** (#462) : dans un groupe à
sujets, un message tapé dans un autre sujet pendant la fenêtre part chez lui, dans sa
session. Ses messages restent en base tant qu'elle n'est pas en file : si le daemon
s'arrête pendant la fenêtre, le démarrage suivant les rejoue et la rafale part en un tour,
une seule fois. `/stop` vide la rafale du sujet où il est tapé.

Des messages distincts arrivés après cette fenêtre restent des entrées séparées. Si
plusieurs attendent dans la même session et le même chat/sujet, Pénélope les réclame
ensemble : chaque texte garde sa date de réception dans le transcript, mais une seule
réponse est envoyée en réponse au dernier message. Les reprises d'approbation et les
déclencheurs planifiés gardent leur priorité. Si un message arrive pendant les outils,
il rejoint le tour avant le prochain appel au modèle, qui voit les outils déjà exécutés
et la nouvelle consigne. Après la réponse finale, le message forme un nouveau tour.

Les réactions « reçu » restent attachées à chaque message Telegram d'origine. `/stop`
annule aussi toutes les lignes absorbées par un tour fusionné.

Au-delà de `telegram.burst_messages` (5) ou de `telegram.burst_chars` (20 000), y compris
pour plusieurs messages déjà en file, Pénélope ne répond pas d'elle-même : elle dit ce
qu'elle a reçu et demande quoi en faire.

```
📥 Tu m'as envoyé 41 messages (150 000 caractères). Qu'est-ce que j'en fais ?
[ 📄 Un seul document        ]
[ 📥 Ingérer sans répondre   ]
[ 1️⃣ Un par un ] [ 🗑 Tout annuler ]
```

« Ingérer sans répondre » passe par l'ingestion de documents : fiche source dans le vault,
passages indexés, propositions de mémoire, sans réponse par morceau.

`/stop` arrête le tour en cours **et** vide la file de la session, met en pause les runs
des plans lancés depuis cette conversation (« Vas-y », #191 : un run en pause ne repart
pas seul), puis dit ce qui a été arrêté (« ⏹ Tour arrêté, 26 message(s) en attente
annulé(s). ») et nomme les autres runs qui restent ouverts, avec leur identifiant et leur
état.

`/stop tout` vide en plus les files des autres sessions du chat **et des sous-agents dont
le parent est dans ce chat**, met en pause les runs `running`, et **nomme** les runs
ouverts qu'il ne touche pas (`blocked`, `paused`) : ceux-là ne sont jamais annulés à ta
place, puisqu'un run annulé ne se reprend pas. `/run cancel <id>` en finit, la carte du
run permet de réessayer ou de passer l'étape.

Quand des runs restent ouverts, l'écran des runs suit la réponse : un bouton par run
(⏸ mettre en pause, ▶️ reprendre, ⏹ arrêter sous confirmation). « Laisser », c'est ne pas
cliquer.

Un run ouvert, quel que soit son état, empêche la réponse « Rien à arrêter » : c'est
précisément le run **bloqué** qui paraît « en cours » (issue #155). Les **ingestions de
document** en cours sont comptées par `/stop` et **interrompues** par `/stop tout` : leur
appel au modèle porte désormais le jeton d'annulation de leur session.

Les **jobs d'outils** (un `shell_exec` ou un `sub_agent_spawn` lancé en arrière-plan,
voir [Jobs d'outils](install-headless.md#jobs-doutils)) tournent hors d'un tour : `/stop`
coupe ceux de la session courante, `/stop tout` ceux de toutes les sessions du chat. Le
groupe de processus est tué, la réponse dit combien.

Une session reçoit un titre de quelques mots après son premier échange ; `/title
<texte>` renomme la session courante. `/sessions` rend un bouton par session (▶️ celle du
chat, ⏳ un tour en cours ou en attente, heure de dernière activité pour la plus récente) :
un clic bascule le chat dessus et met le menu à jour, « ⋯ » ouvre Basculer, Forker,
Renommer et Fermer. Douze sessions par page ; les fermées sont masquées sauf « Voir les
fermées » (ou `/sessions all`). `/switch` accepte un identifiant, un préfixe unique ou
un titre, `/close [session]` arrête une session et vide sa file, `/purge [session]` en
efface le contenu (RGPD, sans retour).

```
Sessions (14 · page 1/2)
[ ▶️ Refonte du site (16/09) 18:42 ] [ ⋯ ]
[ ⏳ Budget 2027 (15/09)          ] [ ⋯ ]
[ Plus anciennes » ] [ Voir les fermées ]
```

Seule la session au **focus** écrit dans le chat. Une session quittée (origine d'un fork,
ou laissée par `/switch`) finit son tour en cours sans rien écrire : réponse, messages,
fichiers et approbations sont mis de côté derrière une seule notification silencieuse,
mise à jour au fil de l'eau.

```
📬 2 réponses et 1 approbation en attente dans « Budget 2027 »
[ ↪️ Basculer ]
```

« Basculer » revient sur la session et envoie tout dans l'ordre ; une approbation déjà
tranchée entre-temps n'est pas renvoyée. Les nouveaux messages vont toujours à la session
au focus. `/upgrade install` installe la dernière version publiée (retour automatique à
l'ancienne si elle ne démarre pas), `/upgrade rollback` revient au binaire précédent,
après confirmation.

Quand le détecteur arrête un outil appelé en boucle, Pénélope répond quand même, sans
outil : ce qu'elle a tenté, l'erreur exacte renvoyée, ce qu'elle a déjà obtenu, et deux ou
trois suites en boutons (« Chercher autrement », « Je te précise… », « Laisser tomber »).
Un clic envoie la suite comme un message. Le résultat réel et une note d'arrêt restent
dans la conversation, pour que le tour suivant ne recommence pas à l'identique ; le
rapport technique (compteurs d'appels) reste dans les événements et `/logs`.

Un tour qui échoue arrive avec un bouton « 🔁 Réessayer » : la réponse est relancée sur
la même conversation, sans renvoyer le message. Un tour arrêté par son plafond de 24
appels au modèle n'est pas une erreur : le message le dit (« J'ai utilisé mes 24 appels
pour ce tour et je m'arrête là »), donne le coût du tour coupé et propose « ▶️ Continuer
(24 appels de plus) ». Le clic suit le même chemin que « Réessayer » : un nouveau tour
sur la même conversation, dernier résultat d'outil compris, avec son propre compteur
d'appels. Quand le plafond d'une session, du jour
ou d'un run est atteint, le message donne la clé exacte à relever (`budget.session_usd`,
`budget.daily_usd` ou `budget.run_usd`).

Vocaux, photos (albums compris) et documents (PDF, `.docx`, HTML, Markdown, texte) sont reçus : un vocal
est transcrit, une photo montrée au modèle s'il lit les images, un document versé dans
les sources du vault. D'une photo, la passerelle télécharge la plus grande taille que
Telegram propose sous 10 Mo (`largest_photo_within`) et ne refuse que si aucune ne tient ;
le tour la réduit ensuite à la limite du fournisseur qui la lira (`media.image_reduced`),
et si le fournisseur la refuse quand même, elle est retirée de la copie envoyée, la
réponse finit par « Image non lue : refusée par le fournisseur (motif) », et la session
n'en souffre plus (voir [Photos et documents](install-headless.md#photos-et-documents)).

Les autres types ne lancent jamais un tour vide (#461, `penelope_telegram::other`) :

| Reçu | Ce qu'il devient |
|---|---|
| vidéo, note vidéo | un fichier, comme un document : déposé dans le workspace, et sa légende part en tour avec le chemin (20 Mo au plus, limite de l'API Bot) |
| sticker, localisation, lieu, contact, sondage, liste, dé, jeu, facture, story | une ligne lisible en tête du message (« [sticker 😀] », « [localisation 48.85, 2.35] »), suivie de la légende s'il y en a une |
| message de service (sujet créé, renommé ou fermé, message épinglé, membre arrivé, titre changé) | rien : ce n'est pas un message entrant |
| type inconnu, sans légende | une réponse « Je ne sais pas lire ce type de message », qui nomme le champ de l'API, sans tour |

Derrière le canal, la file refuse un tour `message` sans texte ni image
(`TurnQueue::enqueue`), d'où qu'il vienne.

Une adresse de retour OAuth collée (`code=` et `state=`, avec ou sans `http://`) termine
l'autorisation en attente et ne part jamais vers le modèle.

Un workflow proposé en conversation passe par `workflow_plan`. Sa carte affiche le but,
les étapes typées, la version et l'empreinte de la révision dans le même sujet. Une
réponse corrige le plan ; une nouvelle carte remplace la version courante. « Vas-y (vN) »
approuve la révision montrée et lance **un** run qui l'exécute en phases (voir
[Workflows](workflows.md#plan-approuvé-exécuté-en-phases)) ; un second clic est déjà
traité. Le bouton d'une autre révision est refusé comme clic périmé, même si son numéro
de version est repris par un plan suivant. Après la spécification, les tests et le code,
une carte d'OK attend dans le sujet avec la sortie de la phase : « Continuer », « Laisse
filer » (plus de carte d'OK jusqu'au prochain point dur) ou « Arrêter ». Un plan qui écrit
du code est ensuite livré en dev (PR, CI, E2E) : chaque étape qui échoue pose une carte
« livraison bloquée » avec « Réessayer » et « Arrêter », et ce qui manque (forgeur,
branche, jeton) est demandé clé par clé sur la carte. Après l'E2E, le bilan vérifié arrive
avec « Proposer la PR prod », « Re-vérifier » et « Refuser » : rien ne part vers la
production sans ce clic, et un bilan périmé refait PR, CI et E2E avant de reposer une
carte neuve (voir [Gate de production](workflows.md#gate-de-production)). `/stop` dans la
conversation met en pause les runs des plans qu'elle a lancés.
`workflow_start` ne lance plus directement depuis Telegram.
Les approbations d'outils d'un run gardent aussi cette destination : la carte, le clic
Autoriser ou Refuser, « Déjà tranché », la seconde confirmation destructive et la réponse
de budget reviennent dans le sujet du run. La destination de la carte est conservée en
base pour un clic après redémarrage ; si elle manque, l'origine enregistrée du run sert
de repli, puis la session. Une raison de refus tapée dans un autre sujet ne tranche pas
l'approbation.

```
▶️ Lancer « Ticket → correctif → déploiement » ? (ticket-to-deploy)
Paramètres
- ticket_id : 7647
- ticket_url : https://…/issues/7647
Brief
Export CSV vide depuis la 2.3 ; piste : filtre de dates.
[ ▶️ Lancer ] [ ⏸ Pas encore ]
```

Une question de workflow qui attend un formulaire (`input: "form:<id>"`) s'ouvre au
clic sur le choix : un champ par écran, boutons pour une énumération ou un booléen, un
message pour le reste, « Précédent » et « Passer », récapitulatif puis « Envoyer ». La
saisie est validée contre son schéma avant de repartir au workflow.

## Sujets

Dans un groupe avec sujets activés, chaque run ou session longue peut recevoir son propre
fil. Les cartes du run y restent groupées au lieu de se mélanger à la conversation.

Changer de session dans un fil (`/switch`, `/sessions`, `/fork`) ne coupe plus celle
qu'on quitte : ses tours en file s'exécutent en fond, ce qu'elle produit est retenu, une
seule notification la signale avec un bouton pour y revenir, et tout est délivré au
retour. `/sessions` marque celles qui travaillent (⏳ et le nombre de tours en file). Une
session en fond reste soumise à son plafond : au-delà, elle s'arrête sans toucher à la
session du fil. `/new` sur une session qui travaille encore demande d'abord : la garder
en fond (la nouvelle session prend le fil, l'ancienne finit son travail) ou la fermer, en
disant combien de tours seraient perdus.

Chaque sujet porte sa propre session : plusieurs chantiers avancent en parallèle, un par
sujet. **Un sujet est un projet** (#301) : créer le sujet « Dose » crée le projet `dose`
(fiche `projets/dose.md` dans le vault, au gabarit du wiki) et toutes les sessions de ce
sujet, présentes et futures, lui appartiennent, qu'il soit connu de la mémoire ou pas.
Renommer le sujet renomme le projet : la fiche suit (l'ancien nom reste en alias, les
wikilinks sont réécrits), les annotations `projet` et la section de `projets.md` aussi,
les sessions aussi. Le sujet « Général » et le foyer (`/home`, `telegram.home`) ne sont
pas des projets. Une session hors sujet (conversation privée) prend pour projet celui que
nomment son titre ou son premier message, parmi les projets connus du vault (annotation
`projet`, section de `projets.md`, fiche `projets/`), sinon aucun. La mémoire injectée
d'office s'y limite : le profil et les entrées sans projet partout, celles d'un projet
seulement dans ses sessions ; le reste revient par le rappel quand la question le vise, ou
par `mem_search`. `/sessions` le montre (📁) ; `/projet` dans un sujet montre le projet du
sujet, et le changer ne vaut que pour cette session, la réponse le dit : une nouvelle
session du sujet revient à son projet.

À la mise à jour, les sujets déjà nommés deviennent des projets au premier démarrage, une
fois : fiches manquantes créées, sessions sans projet rattachées, rattachements déduits
d'un titre ou d'un premier message remplacés ; un choix fait avec `/projet` est conservé.
Le digest du lendemain le dit (« 18 sujets, 18 projets, N sessions rattachées, M
rattachements corrigés »). Le préfixe du prompt d'une session rattachée est refigé une
fois, au tour suivant, pas à chaque tour.

Pour monter un tel groupe :

1. Créer un groupe, activer les sujets (il devient un supergroupe) et y ajouter le bot
   comme administrateur ; sinon, désactiver son mode privé chez @BotFather
   (`/setprivacy`, *Disable*), faute de quoi il ne voit que les commandes.
2. Écrire un premier message dans le groupe. Pénélope ne répond pas (le groupe n'est pas
   encore autorisé), mais `penelope doctor`, ligne « Conversations Telegram », donne son
   identifiant (`-100…`), son type et son titre ; le journal aussi.
3. Autoriser le groupe par cet identifiant :

```bash
penelope config set telegram.allowed_chats '[-1001234567890]'
```

Le changement s'applique sans redémarrer. Dans un groupe listé, seul le propriétaire est
écouté ; s'il écrit en administrateur anonyme, Telegram envoie ses messages au nom de
`GroupAnonymousBot` (`1087968824`), avec le groupe comme expéditeur : ce message-là, dans
ce groupe-là, vaut propriétaire. Un autre membre, ou l'anonyme d'une autre conversation,
est ignoré. Un groupe absent de la liste est ignoré en silence, même avec
`telegram.allow_groups` : l'interrupteur ne suffit plus, il faut l'identifiant.

## Signes de vie

Pendant qu'un tour travaille, l'indicateur « écrit… » est renvoyé toutes les quatre
secondes (Telegram l'efface au bout de cinq, ou dès qu'un message du bot arrive), dans le
sujet de la session : il part dès la mise en file du message, avant même que le tour
démarre, et s'arrête avec lui. L'action suit ce qui se passe : « envoie un fichier » pour
`send_file`, « enregistre un vocal » pour `send_voice`, « envoie une photo » pour
`image_generate`, « écrit… » sinon. Ces appels sont jetables, hors de la file d'envoi
durable, et leur échec ne touche jamais le tour. En conversation privée, le brouillon
porte en plus une ligne d'état sur l'outil en cours (« ⚙️ shell_exec · cargo test »).

**Écarts de modèle** (1.0.47, #333). Un appel servi par un autre modèle que celui du
profil est dit **une fois**, au moment où il arrive, dans la conversation qu'il concerne
(celle du tour, du run ; le foyer pour le travail de fond) : « ⚠️ repli sur
`deepseek-v4.1-flash` : `gpt-5.6-sol` en échec après 5 tentatives (…) », « ⚠️ `rêve` part
sur `deepseek-v4.1-flash` : garde Codex (travail de fond) ». Le retour est dit aussi :
« ✅ retour sur `gpt-5.6-sol` ». Le cœur verse l'annonce au journal (`model.notice`), le
canal l'écrit ; `/model` → « ⚠️ Écarts en cours » liste ceux des dernières 24 h.

**Trace des outils** (1.0.14, #222). Une bulle par tour, posée au premier appel d'outil
et modifiée en place, reste dans la conversation quand le tour est fini :
`💻 shell_exec · echo test (×4) ✅`. Une icône par famille d'outil, l'argument principal
(commande, chemin, adresse, requête ; jamais un texte libre), `tool_call` déballé, un
outil MCP en `serveur · outil`. Les appels consécutifs identiques se groupent (`×N`) ;
`✅` quand tout a réussi, `❌ 2/4` pour un lot mixte, `🚫` pour un appel refusé avant
exécution, `⏹` pour un appel sans résultat à la fin du tour. `telegram.tool_trace` choisit
`off`, `compact` (défaut : l'argument en privé, les familles seules en groupe) ou `full`
(un extrait du résultat en plus, en privé) ; relu à chaque tour. Au plus une modification
en vol, toutes les 1,5 s en privé et 3 s en groupe ; au-delà de 3 800 caractères, « … et N
appel(s) de plus » puis l'appel courant. La bulle part avant la réponse par construction
(la réponse n'est enfilée qu'après l'acquittement de la boucle de trace), et une
modification ratée (`429`, `not modified`) ne retarde jamais la réponse. Une session en
arrière-plan n'a pas de bulle ; une bulle ouverte au moment d'un redémarrage est close au
démarrage suivant (« ⏹ interrompu par un redémarrage »). Arguments et extraits sont
caviardés (`crates/penelope-gateway-telegram/src/telegram/trace.rs`).

Deux modes de plus, du moins cher au plus riche (1.0.26, #273), quand quinze lignes
`📄 fs_read ✅` ne disent pas ce que Pénélope fait :

- `resume` : une seule ligne, déterministe, par famille et par verbe, dans l'ordre
  d'apparition : `📄 6 lectures, 7 recherches · 💻 cargo test en cours`, puis
  `… · ✅`, ou `❌ 2 échecs`, `🚫 1 refusé`, `⏹ 1 sans réponse`. Les lectures groupent
  `fs_read`, `fs_list` et `artifact_read`, les recherches `fs_search`, la mémoire dit
  « rappels » et « notes », un outil MCP « appels `<serveur>` » ; la commande shell est
  citée en privé, comptée en groupe. Aucun appel de modèle, aucune latence.
- `narre` : à chaque modification de la bulle, le modèle du rôle `trace` reçoit la liste
  des douze derniers groupes d'appels dans l'ordre (« 2. fs_read notes.txt (×2) fini »),
  arguments **déjà caviardés**, état (en cours, fini, échoué, refusé, sans réponse), et
  rend une phrase de 4 à 8 mots qui dit le sujet du travail, derrière un emoji d'une liste
  fermée donnée au modèle (📄 lecture de fichiers, ✍️ écriture ou modification, 🔎
  recherche, 💻 commande, 🌐 web, 🧠 mémoire, 🌿 git, 🔌 service externe, 💬 message
  envoyé) : « 💻 Historique des logs et correction des fichiers ». La phrase remplace la
  liste ; un emoji hors liste est remplacé par celui de l'activité (ou ⏸️, ✅, 🚫 selon
  l'état), un pictogramme de plus est retiré, une réponse vide, trop longue ou porteuse
  d'un secret est ignorée. Le modèle ne voit jamais un résultat d'outil ni un contenu de
  fichier ; une référence `${SECRET:…}` dans une commande devient `[secret]`.

Le prompt du rôle (1.0.29, #280) est celui mesuré sur dix tours réels : une consigne
**sans phrase d'exemple** (le prompt de la 1.0.27 en donnait une, « Relecture des notes de
septembre », et les petits modèles la recopiaient neuf fois sur dix), la liste des emojis
et leur sens, quatre tours d'exemple en few-shot, puis la liste seule. La phrase précédente
n'y est plus : c'était une seconde source de recopie. L'anti-clignotement est dans la
boucle : le modèle n'est rappelé que si la trace a changé, et une phrase identique à celle
posée ne modifie pas la bulle.

Le rôle `trace` se règle par `models.roles.trace` ; sans lui, l'alias `local` puis le
premier alias `local:` de texte (ni voix, ni image, ni embeddings) est pris : un modèle de
1,7 milliard de paramètres en 4 bits suffit (`mlx-community/Qwen3-1.7B-4bit`, réflexion
éteinte par `penelope local install --no-think`, voir
[l'inférence locale](install-headless.md#inférence-locale-sur-mac)), et rien ne sort de la
machine. Sans alias local, le tour passe en `resume` et `penelope doctor` le dit (contrôle
`telegram.trace`, qui sonde aussi le serveur du rôle). L'appel est **borné à 1 200 ms, une
seule tentative** (un modèle de cette taille répond en 0,5 à 1,1 s sur un M1 Pro ; la bulle
ne s'édite de toute façon qu'au plus toutes les 1,5 s), et n'est jamais sur le chemin de la
réponse : la bulle est créée avec la ligne `resume`, le modèle parle dans la tâche de chaque
modification et à la clôture, une fois la réponse partie ; un dépassement, un serveur
arrêté ou une réponse inutilisable laissent la ligne `resume` pour cette modification, sans
un mot d'erreur dans la bulle. Chaque narration est journalisée (`trace.narrated` : jetons, durée, repli et sa
raison) et comptée au rôle `trace` dans l'usage, à 0 $ pour un modèle local et au coût
mesuré pour un modèle distant, qu'un propriétaire peut choisir en le sachant.

## Limites et reprise

Le client respecte les limites de débit de Telegram sans perdre de message : un `429`
avec `retry_after` est attendu puis rejoué. La file d'envoi est durable, donc un
redémarrage ne fait pas disparaître un message en attente. Un `update_id` déjà traité ne
crée pas un second tour, même après un crash.

Les messages d'un même chat partent dans l'ordre : une erreur de transport isolée est
reprise tout de suite, et un envoi qui doit attendre sa nouvelle tentative retient ceux qui
le suivent dans ce chat (les autres chats ne l'attendent pas), si bien qu'une longue
réponse ne se lit jamais dans le désordre. Un refus définitif (message trop long, chat
introuvable) est dit dans le chat par une courte note en texte brut, et `/status` compte
les messages non envoyés.

Un sujet supprimé n'est pas un refus définitif (#463). Telegram ne prévient pas quand un
sujet disparaît : Pénélope l'apprend au refus d'un envoi (« message thread not found »). Le
même message part alors dans le fil général du groupe, précédé d'une ligne qui dit d'où il
vient (« ↪️ Sujet « Veille » supprimé : ce message lui était destiné. ») ; la note d'échec
ne part que si ce second essai est refusé lui aussi. Les planifications et les runs en
cours qui livraient dans ce sujet sont rattachés au fil général au même moment :
`/schedules` le montre, et leurs envois suivants arrivent sans détour. La session du sujet
n'est pas déplacée : sa conversation s'est arrêtée avec lui.

## Tester sans réseau

Le mock Bot API implémente le même contrat que le vrai transport :

```bash
cargo test -p penelope-telegram
```

Il sert aussi aux suites transverses, par exemple pour dérouler le flux OAuth
`paste_back` de bout en bout dans la suite de conformance MCP.

## Limites actuelles

- Seul le long polling est lancé : `telegram.mode = "webhook"` n'est pas servi, et la
  validation le refuse depuis la 1.0.37 (#294) ; les webhooks entrants de Pénélope
  (`[webhooks]`) sont une autre porte, pas une passerelle Telegram.
- Un PDF scanné est lu par OCR sur macOS seulement, et seulement s'il n'a aucune couche
  texte.

Voir [progress.md](progress.md).
