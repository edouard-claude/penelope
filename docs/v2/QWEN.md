# Qwen local du profil de coexistence

Dans ~/.local/penelope-v2, lancer `./bin/penelope-admin service model` pour comparer le modèle servi par MLX au choix enregistré. La sélection est commune à tous les fils de la V2 du Mac, Telegram compris.

| Commande | Poids locaux |
| --- | --- |
| `./bin/penelope-admin service model standard` | mlx-community/Qwen3.5-9B-4bit |
| `./bin/penelope-admin service model heretic` | djtheron/Qwen3.5-9B-heretic-v2-mlx-4Bit |
| `./bin/penelope-admin service model small` | mlx-community/Qwen3-1.7B-4bit |

Le choix est conservé dans models/.text-model. Un changement recharge uniquement le service MLX. Éviter de démarrer une conversation pendant le chargement. Le sélecteur vérifie la file des tours avant la bascule. Si l'identité du modèle ou le test de génération échoue, il tente de recharger le précédent. Pour revenir manuellement, utiliser la commande correspondant au modèle précédent.

Les variantes doivent déjà être installées dans models sous leur nom exact. La commande ne télécharge rien. Le réseau de MLX, les outils, le routage cloud et les autres connecteurs conservent leurs restrictions. Le serveur garde un seul modèle de texte actif. La voix a son propre service.

## Budget de contexte

Le profil de coexistence utilise 40 960 pour `providers.local.context_window`. Un profil 9B peut être qualifié séparément à 98 304. Réduire cette valeur à 40 960 avant de revenir au modèle 1,7B. Le 1,7B déclare 40 960 positions et les deux 9B en déclarent 262 144. Quand le modèle est chargé, le profil local demande à l’adaptateur MLX de compter le prompt complet, outils et gabarit compris (`input_source=mlx_template`). Si le comptage est indisponible, la V2 utilise la taille en octets du JSON complet (`json_bytes`). Dans les deux cas, elle ajoute la sortie réservée et la marge avant admission. Elle refait le calcul après compactage. Les gros résultats restent accessibles par pages avec `artifact_read`.

Les demandes de dialogue interactives et planifiées peuvent attendre jusqu’à 30 minutes avant la réservation de l’appel local. Le tour conserve son bail de session et libère son worker pendant cette attente et la génération. `runners.count` accepte de 1 à 64 workers (4 par défaut). Les créneaux MLX restent indépendants. macOS suspend les nouvelles admissions de fond sous pression thermique sérieuse, et toutes les admissions MLX sous pression critique. L’histogramme `penelope_schedule_phase_seconds` sépare l’attente, l’inférence, les outils et le temps total. L’événement `schedule.progress` indique si une tâche attend une approbation, a abouti ou a échoué. Le champ `resumed` identifie une reprise.

## Adaptateur facultatif

Un serveur externe compatible suffit pour le cœur. Le [serveur texte](https://github.com/ml-explore/mlx-lm/blob/main/mlx_lm/server.py) accepte un choix de modèle ou d’adaptateur par requête. Le [serveur audio](https://github.com/Blaizzy/mlx-audio/blob/main/mlx_audio/server.py) accepte aussi des noms de modèles et expose d’autres routes. Le profil isolé impose des poids locaux, une liste de routes et le traitement local du processeur Whisper. Le seul fichier Python autorisé, `deploy/mlx/adapter.py`, applique ces contraintes aux API MLX. Rust sélectionne les poids, gère les préférences et supervise les processus. Versions vérifiées sur Mac avec mlx-lm 0.31.3 et mlx-audio 0.5.4. Requalifier ces interfaces avant toute mise à jour.

Pour ajouter MLX à une installation passive, définir `b="$HOME/.local/penelope-v2"`. Créer `"$b/runtime"` en mode 700 et y copier l’adaptateur de la révision du binaire en mode 600. Dans ce répertoire, créer les liens `mlx` et/ou `audio` vers les chemins absolus des interpréteurs des environnements externes correspondants. Conserver les liens vers les instantanés locaux dans `"$b/models"` sous leurs noms de dossiers, avec configuration et poids. Chaque modèle autorisé par `providers.extra.audio.models` doit être disponible. Pour Whisper, prévoir aussi le processeur whisper-tiny dans le cache Hugging Face du HOME isolé `"$b/home"`. Vérifier avec `"$b/bin/penelope-admin" service check`. Le lanceur interdit le téléchargement.

## Suivi local facultatif

Depuis le répertoire d’installation, `bin/penelope-admin service enable-monitor` installe un échantillonnage launchd toutes les dix minutes. `disable-monitor` le retire. `sample` prend une mesure et `report 24` écrit un bilan dans `~/.local/penelope-v2-monitor/rapport.md`. La base conserve au plus 4 096 mesures sur quatorze jours. Les percentiles portent sur les 4 096 dernières requêtes locales terminées de la fenêtre. La disponibilité indique une écoute locale, sans génération ni requête au fournisseur distant.
