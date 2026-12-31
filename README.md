<img align="right" src="docs/assets/penelope.png" width="72" height="72" alt="">

# Pénélope

**V2 en revue, installation séparée.** Suivre la [prise en main](docs/v2/PRISE-EN-MAIN.md), la [migration sélective](docs/v2/MIGRATION.md) et le [retour arrière](docs/v2/ROLLBACK.md). Les binaires Cargo et le compagnon fonctionnent sans Python. Le profil fourni cible un endpoint local compatible MLX. Les [moteurs MLX](docs/v2/QWEN.md) restent facultatifs. Le [routage hybride](docs/v2/PRISE-EN-MAIN.md#inférence) distingue le dialogue OpenRouter avec droits bornés et l’export unique avec aperçu. [Codex via ChatGPT](docs/v2/PRISE-EN-MAIN.md#codex-via-chatgpt) utilise la même boucle, sous réserve d’une connexion OAuth et des droits du compte. Les commandes de distribution, la relève distante et les exemples ci-dessous décrivent la V1.

[![CI](https://github.com/edouard-claude/penelope/actions/workflows/ci.yml/badge.svg)](https://github.com/edouard-claude/penelope/actions/workflows/ci.yml)
[![Version](https://img.shields.io/github/v/release/edouard-claude/penelope?label=version)](https://github.com/edouard-claude/penelope/releases/latest)

**Une assistante personnelle qui travaille sur ton Mac et que tu pilotes depuis ton téléphone.**
Tu lui parles depuis [Pénélope UI sur Mac et iPhone](https://github.com/edouard-claude/penelope-ui), sur Telegram, au micro du Mac ou dans un terminal. Elle peut retrouver
une décision, surveiller un travail en cours et te demander ton accord quand une étape l’exige.

[Installer sur macOS](docs/install-headless.md) · [Utiliser Telegram](docs/telegram.md) · [Documentation](docs/README.md) · [Comparer avec OpenClaw et Hermes](docs/comparaison.md)

## Utiliser Pénélope sur Mac et iPhone

Le [moteur sur le Mac](docs/install-headless.md) exécute les outils et vérifie les autorisations. [Pénélope UI](https://github.com/edouard-claude/penelope-ui) affiche le chat, les approbations et le suivi des missions. Tu peux commencer sur le Mac seul, puis ajouter les fonctions à distance selon tes besoins.

| Tu veux… | Composants à installer |
| --- | --- |
| Parler au Mac ou valider une action depuis l’iPhone | [Pénélope Relay](https://github.com/edouard-claude/penelope-relay) met les appareils en relation. WebRTC utilise une liaison directe ou passe par TURN. Le Mac doit être éveillé. |
| Retrouver les mêmes fils sur les deux appareils | [Pénélope Sync](crates/penelope-sync) réplique les fils et notes partagés depuis [NATS JetStream sur le VPS](docs/sync.md#installation-du-vps). L’iPhone accède au journal par la [passerelle HTTPS](https://github.com/edouard-claude/penelope-relay/blob/main/docs/passerelle.md). |

**Quand le Mac dort**, le [secours facultatif](docs/sync.md#comportement-à-la-coupure) peut envoyer le message, l’historique récent et les notes partagées à OpenRouter. Au retour, le Mac rattrape le journal avant de reprendre la main.

## Une journée avec Pénélope

> **8 h 30** — « Chaque matin, regarde mon agenda et mes tickets ouverts. Qu’est-ce qui mérite mon attention avant midi ? »

Une règle planifiée lance le bilan. Une fois [l’agenda CalDAV](docs/install-headless.md#agenda-caldav)
et le [serveur MCP](docs/mcp.md) du gestionnaire de tickets connectés, elle peut croiser les deux sources.
Tu peux aussi déclencher un suivi sur un événement et grouper les notifications pendant les heures calmes.

> **10 h** — « Pourquoi avait-on repoussé la migration d’Atlas en septembre ? Qu’est-ce qui a changé depuis ? »

Elle peut remonter de la décision actuelle aux versions précédentes du projet et citer les passages
datés qui les justifient. Si tes notes donnent la date du report sans en expliquer la raison, elle
doit te le dire. Tu peux lire et corriger sa [mémoire Markdown](docs/install-headless.md#mémoire-qui-apprend) toi-même.

> **14 h** — « Prends le premier ticket, reproduis le bug dans une branche et prépare un correctif avec un test. »

Une [mission](docs/missions.md) peut travailler dans un répertoire Git isolé. Dans la conversation, tu peux suivre son état et lire le résultat des vérifications.

> **17 h** — « Où en est la livraison ? Si elle prend plus de temps que d’habitude, préviens-moi. »

La mission conserve sa progression après une coupure. Quand une action a pu aboutir sans confirmation, Pénélope te demande de trancher avant de la répéter.

## Ce que tu peux lui confier

| Besoin | Ce que fait Pénélope |
|---|---|
| [Traiter tes messages](docs/install-headless.md#photos-et-documents) | Transcrire un vocal Telegram, examiner une photo avec un modèle compatible ou ajouter un PDF ou un fichier `.docx` aux sources de ta mémoire. |
| [Organiser ta journée](docs/install-headless.md#rappels-et-tâches-planifiées) | Lire un calendrier, proposer un déplacement de rendez-vous, attendre ton accord pour le modifier, te rappeler un sujet quand tu en reparles. |
| [Garder le fil](docs/install-headless.md#mémoire-qui-apprend) | Distinguer un essai d’une préférence, relier les corrections, retirer un souvenir du rappel même après réindexation. Les sauvegardes restent distinctes. |
| [Repérer une habitude](docs/install-headless.md#surveillance-et-apprentissage) | Proposer une procédure après avoir observé la même suite de consultations réussies dans deux conversations. Tu décides de l’adopter. |
| [Suivre une mission](docs/missions.md) | Retrouver son état et les limites de la vérification |
| [Intervenir en cours de route](docs/install-headless.md#jobs-doutils) | Suivre une commande en direct, reprendre la main sur son terminal ou partager le tien en lecture seule. |
| [Brancher tes outils](docs/mcp.md) | Interroger tes services via MCP, charger des compétences et appliquer tes propres contrôles avec des [hooks](docs/hooks.md). |
| [Comprendre un résultat](docs/context.md#relire-ce-que-le-modèle-a-lu) | Relire le contexte disponible pour un tour, suivre les appels d’outils et examiner les [coûts](docs/install-headless.md#coûts) par modèle ou par session. |

## Ce qui reste sur ton Mac

Le service, écrit en Rust, tourne sous ton compte macOS avec `launchd`. Une instance répond
à un seul propriétaire. Le journal et l’état des travaux sont dans SQLite. Les notes sont des
fichiers Markdown. Tu choisis séparément où s’exécutent les modèles.

- **Local** — Avec [MLX](docs/install-headless.md#inférence-locale-sur-mac) et `local_only`,
  le service refuse les fournisseurs d’inférence distants. Telegram et les outils connectés utilisent toujours le réseau.
- **Hybride** · En mode [balanced](docs/install-headless.md#routage-hybride-du-chat-10128), MLX reste la cible initiale. Un export requiert un projet autorisé, un tarif vérifié et un accord ponctuel. Seul le texte présenté dans l’aperçu est envoyé.
- **État** · `penelope session model status` affiche le choix du fil et la file locale. `penelope session model mlx` annule les propositions cloud en attente.
- **Voix** — [`penelope voice`](docs/install-headless.md#parler-à-pénélope-sur-le-mac) écoute le micro
  et coupe la lecture si tu reprends la parole. La transcription et la synthèse utilisent des services
  locaux. Le texte suit le routage du chat. La synthèse attend la réponse complète. Prévois un casque,
  car il n’y a ni annulation d’écho ni mot de réveil.

Les [règles d’approbation](docs/install-headless.md#shell-et-bac-à-sable), les budgets et le choix des
outils déterminent ce qu’elle peut faire seule. Le Mac héberge l’assistante. Une mission peut aussi
exécuter ses commandes sur un hôte Linux distant via SSH.

## Démarrer

Pour compiler depuis les sources, ouvre un terminal sur un Mac équipé de Rust et Git.

```bash
git clone https://github.com/edouard-claude/penelope.git
cd penelope
cargo build --release --locked -p penelope-cli
./target/release/penelope paths
```

La commande `paths` affiche les répertoires du profil. Pour continuer, suis le
[guide d’installation](docs/install-headless.md#2-compiler-et-installer), configure un
[modèle](docs/install-headless.md#6-modèles) et fais un [premier essai en ligne de commande](docs/install-headless.md#7-premier-essai-en-cli).
Tu peux aussi télécharger un [binaire précompilé](https://github.com/edouard-claude/penelope/releases/latest).

## Tests

```bash
cargo test -p penelope-memory --test long_term
cargo test -p penelope-evals --test scenarios
cargo test -p penelope-evals --test crash_process
cargo test --workspace
```

Le premier test simule six mois de corrections et d’oublis sur 150 recherches lexicales par projet.
Il mesure ce que l’index retrouve. Le [banc de réponse](crates/penelope-evals/README.md#mémoire-et-réponse-finale) mesure séparément injection, citation et abstention. Retrouver la source ne garantit pas une réponse fidèle.

Sur Unix, la [suite de reprise](crates/penelope-evals/README.md) interrompt un processus par `SIGKILL` et vérifie son état après deux redémarrages.

[Architecture](docs/architecture.md) · [Commandes](docs/README.md#commandes-en-ligne) · [Historique des versions](docs/progress.md) · [Issues ouvertes](https://github.com/edouard-claude/penelope/issues)
