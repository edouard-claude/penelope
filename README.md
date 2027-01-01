<img align="right" src="docs/assets/penelope.png" width="72" height="72" alt="">

# Pénélope V2

[![CI](https://github.com/edouard-claude/penelope/actions/workflows/ci.yml/badge.svg)](https://github.com/edouard-claude/penelope/actions/workflows/ci.yml)
[![Version](https://img.shields.io/github/v/release/edouard-claude/penelope?label=version)](https://github.com/edouard-claude/penelope/releases/latest)

**Une assistante personnelle sur ton Mac.** Commence une conversation en local, confie une question à un modèle distant puis reprends le même fil sur MLX. Le Mac conserve les messages, exécute les outils et vérifie les autorisations.

[Prise en main](docs/v2/PRISE-EN-MAIN.md) · [Passer de V1 à V2](docs/v2/MIGRATION.md) · [Mac et iPhone](https://github.com/edouard-claude/penelope-ui) · [Documentation](docs/README.md)

## Démarrer

**Tu utilises déjà la V1 ?** Conserve son binaire et son profil. [Sauvegarde tes données](docs/v2/ROLLBACK.md), simule l’import sur une copie et vérifie les résultats avant la bascule. N’ouvre jamais la base V1 avec le daemon V2. Un seul service doit relever [Telegram](docs/v2/TELEGRAM.md).

| Besoin | Installation |
|---|---|
| CLI et daemon | Télécharge une [archive signée par son manifeste](https://github.com/edouard-claude/penelope/releases/tag/v2.0.0). Vérifie la signature minisign et la somme, puis [extrais le binaire dans un nouveau répertoire](docs/v2/PRISE-EN-MAIN.md#archive-du-cœur). |
| Application Mac, voix et services | Suis [l’installation depuis les sources](docs/v2/PRISE-EN-MAIN.md#installation-depuis-les-sources) avec les dépôts `penelope` et `penelope-ui` côte à côte. Le script crée un profil séparé et laisse les services arrêtés. |
| iPhone | [Appaire le téléphone au Mac](docs/v2/PRISE-EN-MAIN.md#voix-et-iphone) avec le QR Wi-Fi temporaire. Les décisions restent soumises à authentification. |

Le cœur et le compagnon sont en Rust. Ils fonctionnent sans Python. Les [moteurs MLX](docs/v2/QWEN.md) restent facultatifs. Le profil local fourni attend un serveur d’inférence compatible sur le Mac.

Pour vérifier une installation complète déjà démarrée, lance ces commandes sur le Mac.

```sh
b="$HOME/.local/penelope-v2"
r="$HOME/.penelope-v2-local"
"$b/bin/penelope-admin" service status
"$b/bin/penelope-v2" --home "$r" status
open "$HOME/Applications/Pénélope V2.app"
```

## Changer de modèle dans le même fil

MLX est le choix initial du profil hybride. Le mode `local_only` interdit toute inférence distante. En mode `balanced`, sélectionne un modèle depuis le Mac, l’iPhone appairé ou le terminal. Remplace `sid` par l’identifiant du fil, puis utilise l’une des commandes du tableau à la place de `status`.

```sh
sid="identifiant-du-fil"
"$b/bin/penelope-v2" --home "$r" session model status --session "$sid"
```

| Choix | Effet |
|---|---|
| `mlx` | Revenir au modèle local pour la conversation. |
| `dialogue` ou `dialogue-once` | Utiliser OpenRouter pour le fil ou le prochain message écrit. |
| `codex` ou `codex-once` | Utiliser [Codex via ChatGPT](docs/v2/PRISE-EN-MAIN.md#codex-via-chatgpt) pour le fil ou le prochain message écrit, selon le forfait. |
| `openrouter` ou `once` | Préparer un export réduit avec aperçu et accord ponctuel. |

Dans un sujet Telegram autorisé, même en envoi anonyme, écris `/model codex`, `/model codex-once` ou `/model mlx`. « Passe sur Codex » sélectionne aussi ChatGPT pour ce fil. En anonyme, seul le texte direct du message courant peut partir vers Codex, sans historique ni outils. Les transferts et citations ne changent pas le modèle.

Le choix du modèle ne donne aucun droit d’export. Le propriétaire autorise le projet, le fil, le modèle, la durée et les dépenses. Pour [partager l’historique admissible](docs/v2/PRISE-EN-MAIN.md#continuité-entre-fournisseurs), configure les droits avant le premier message concerné. Les réponses de MLX restent locales car elles peuvent inclure des souvenirs privés. Les transcriptions, les outils et leurs résultats ont leurs propres autorisations.

## Ce que tu peux lui confier

- **Retrouver une décision.** « Pourquoi avons-nous reporté le lancement ? » Consulte les sources du projet et corrige une note devenue obsolète.
- **Suivre une mission.** « Reproduis le bug dans une branche et prépare un test. » Le fil garde la progression et les preuves. Une action au résultat incertain doit être vérifiée avant toute nouvelle tentative.
- **Organiser un rappel.** Choisis une échéance ou un événement. Les tâches importées de V1 restent suspendues jusqu’à leur examen.
- **Parler au Mac.** La transcription et la synthèse peuvent rester locales, même quand un modèle distant traite du texte autorisé.

Les missions remplacent les anciens graphes de workflows. Utilise les clients V2 avec le daemon V2. Les [connecteurs MCP](docs/mcp.md), les commandes et les canaux réseau restent soumis à leurs propres réglages.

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
