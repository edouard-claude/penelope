# Pénélope V2 en profil séparé

## Archive du cœur

Les archives `penelope-cli-v2.*` contiennent le CLI et le daemon. Vérifier la signature
minisign et la somme de l’archive avant extraction dans un répertoire neuf.
Nommer le binaire `penelope-v2` pour activer le contrôle du profil explicite.
Vérifier `./penelope-v2 --version`. Ne pas remplacer le binaire V1 ni utiliser
son répertoire de données. Le client V1 peut annoncer la nouvelle version, mais
il ne peut pas installer ces archives avec sa commande de mise à jour.
Voir la [migration](MIGRATION.md) et le [retour arrière](ROLLBACK.md).

## Installation depuis les sources

La [distribution historique](../install-headless.md) concerne V1. Pour installer V2 sur un Mac, placer les deux dépôts voisins `penelope` et `penelope-ui` sur leurs branches v2 compatibles. Le cœur utilisé par la CI de l’interface est épinglé dans son workflow. Ne pas associer des générations différentes.

Le script optionnel `scripts/v2/install.sh` vise macOS Apple Silicon avec Rust 1.98, Xcode, dx, caches Cargo et archive WebRTC déjà disponibles. Prévoir plus de 60 Gio libres. Cette recette crée une application signée localement et une clé privée distincte. Elle ne remplace aucune installation et ne lance aucun service. En cas d’interruption, examiner les destinations partielles avant toute reprise.

Pour les seuls binaires, lancer `cargo build --locked -p penelope-cli -p penelope-gateway-telegram -p penelope-companion --features penelope-companion/host`. Aucun interpréteur ni poids requis. Pour dialoguer en mode passif, fournir un endpoint compatible sur 127.0.0.1:18282/v1 ou préparer [MLX](QWEN.md). La voix exige un endpoint audio sur le port 18283. Pour un profil autonome hors coexistence, utiliser le CLI avec `--home` et le fournisseur HTTP configuré, sans installer ces moteurs.

Le profil d’exemple est local uniquement. Le lanceur passif reste confiné. Sur un profil actif, le [dialogue hybride](#inférence) exige une configuration explicite. Pour utiliser le forfait ChatGPT, suivre [Codex via ChatGPT](#codex-via-chatgpt).

## Diagnostic et chat dans l’Atelier

Sur Mac, **Diagnostic du Mac** appelle directement le moteur local. Le compagnon et la CLI accordent 60 secondes à la réponse complète. Le journal indique la phase, la durée et le résultat du transport. Une nouvelle tentative ouvre une connexion indépendante.

Le chat local attend cinq minutes la première progression, puis trois minutes entre deux signes de progression, avec une limite totale de trente minutes. Les notifications vides ne prolongent aucun délai. Une coupure laisse un tour marqué comme incomplet dans le fil. Vérifier les actions déjà réalisées avant de renvoyer le message. Le compagnon ne relance aucun outil automatiquement.

## Démarrage passif

Avant tout [transfert exclusif](TELEGRAM.md), V1 reste responsable des envois et de la planification. Pour essayer V2, ouvrir **Pénélope V2** dans le dossier Applications du compte ou http://127.0.0.1:18284/ sur ce Mac. Après une nouvelle connexion macOS, lancer les services avant d’ouvrir l’application.

```sh
b="$HOME/.local/penelope-v2"
r="$HOME/.penelope-v2-local"
"$b/bin/penelope-admin" service start
"$b/bin/penelope-admin" service status
open "$HOME/Applications/Pénélope V2.app"
```

Vérifier le daemon et la surface. Les moteurs externes apparaissent seulement si configurés. Le marqueur `.penelope-v2` contient 2. Les données et la configuration sont sous `$r/data` et `$r/config`. L’application V1 conserve son nom et son emplacement.

## Premier essai

1. Sur le Mac, ouvrir un nouveau fil, laisser le modèle par défaut et envoyer « Réponds par Tulipe ». Attendre la première réponse avant de renvoyer. Choisir un ancien fil dans la liste pour le reprendre. En cas de résultat incertain, vérifier le fil avant toute nouvelle demande.
2. Dans un fil existant, saisir `/projet :créer Atelier`, puis `/projet :liste` et `/projet :lier IDENTIFIANT`. Utiliser `/projet :détacher` pour quitter le projet. Examiner `/projet :chercher Atelier`, `/projet :candidats` et la provenance avant de confirmer un souvenir.
3. Utiliser Missions puis Nouvelle mission ou préparer `/mission Vérifier le projet --check cargo test`. Relire le contrôle avant confirmation. `/mission status` et `/mission stop` concernent le fil. Garder l’autonomie arrêtée en coexistence. Aucun rappel importé ne doit sonner.
4. Consulter les approbations et l’Inbox. `/projet :veille liste`, `/projet :veille inbox` et `/projet :veille stop` permettent d’inspecter et de suspendre. Pour arrêter aussi tout travail local, fermer les interfaces et arrêter les services.
5. Dans les réglages des modèles, conserver le routage local et les alias sur `local:default_model`. Le [sélecteur local](QWEN.md) agit sur tous les fils. Un alias local du fil choisit un endpoint déjà configuré, sans charger un autre modèle. Le Web et le téléphone donnent accès au dialogue et à un sous-ensemble des commandes.

## Voix et iPhone

Sur le Mac, ouvrir Voix puis **Parler sur ce Mac**. Autoriser le micro seulement au moment de parler. Régler la voix et la vitesse dans la configuration V2, section voice, services arrêtés. Pour le chat iPhone, lancer `~/.local/penelope-v2/bin/pair-v2`, garder le QR privé et ouvert sur le même Wi-Fi. Ouvrir Pénélope V2 puis Voix et **Scanner le QR du Mac**. Accepter caméra et réseau local. Confirmer le bon Mac. Le chat est indépendant du micro. Pour la voix, choisir **Autoriser un appel Wi-Fi sans serveur** côté Mac, puis saisir le code vocal temporaire sur l’iPhone et toucher **Parler sur le Wi-Fi**. Arrêter l’appel puis fermer la fenêtre du QR pour couper l’accès. Au prochain QR, faire **Oublier ce Mac** puis scanner à nouveau.

Pour la voix du navigateur, ouvrir le Web local et lancer dans un terminal privé la commande suivante. Ne pas partager le code à usage unique.

```sh
PENELOPE_SECRETS=file PENELOPE_MASTER_KEY_FILE="$b/master" "$b/bin/penelope-v2" --home "$r" voice --web http://127.0.0.1:18284
```

## Exploitation

Lancer une ligne à la fois. Les journaux peuvent contenir des données privées. Ne pas appliquer les recommandations de doctor destinées au service de production.

```sh
"$b/bin/penelope-admin" service logs
"$b/bin/penelope-admin" service doctor
"$b/bin/penelope-admin" service restart
"$b/bin/penelope-admin" service stop
"$b/bin/penelope-admin" service disable
```

`disable` décharge les jobs temporaires. Aucun LaunchAgent de connexion n’est installé. Pour revenir à V1, fermer aussi l’accès Wi-Fi, quitter Voix et Pénélope V2, puis ouvrir Pénélope habituelle. Aucun transfert de compte n’est nécessaire.

## Inférence

Le profil livré conserve MLX, ses créneaux et les alias Qwen. Les modes `local_only` et `offline` interdisent le catalogue réseau et le dialogue distant. Les connecteurs gardent leur propre politique. Le lanceur passif reste local. Une mise à jour ne crée aucun droit.

Pour un essai ultérieur avec le binaire et le lanceur de cette révision, partir d’un profil actif de test. Conserver ses tables de ressources, ses alias, les protections réseau et ses limites de dépense. Utiliser le magasin du profil avec `penelope --home "$r" secret set openrouter_api_key`. Remplacer les deux tables dans `config/config.toml`, adapter le modèle aux deux endroits, le projet, le fil, la date et le plafond. Une clé ne doit jamais figurer en clair dans le fichier. Recharger la configuration via `penelope --home "$r" config reload` et vérifier le statut. Aucune réinstallation des données ou des modèles n’est nécessaire.

```toml
# Fragment pour un profil actif de test. Remplacer les tables correspondantes.
# Modèle fictif et droit expiré. Définir une échéance UTC en millisecondes.
[providers.openrouter]
enabled = true
api_key = "${SECRET:openrouter_api_key}"
base_url = "https://openrouter.ai/api/v1"

[models.routing.hybrid]
mode = "balanced"
local = "local:default_model"
cloud = "openrouter:vendor/model"
max_usd_per_million = 5.0
export_projects = ["personal"]
prefer_cloud = false

[[models.routing.hybrid.grants]]
project = "personal"
model = "openrouter:vendor/model"
endpoint = "https://openrouter.ai/api/v1"
session = "SESSION_DE_TEST"
expires_ms = 1
max_call_usd = 0.30
history = true
tools = []
results = []
transcripts = false
children = false
autonomous = false
fallback = false
```

Dans un fil, utiliser `penelope --home "$r" session model status --session "$sid"`. Remplacer `status` par l’une des valeurs suivantes. Les commandes textuelles fonctionnent aussi sur le canal propriétaire. Le sélecteur Mac et iPhone appairé expose les choix courants.

| Choix | Portée |
|---|---|
| `refresh` | GET public manuel du catalogue sans authentification. Les prix expirent après une heure. |
| `mlx`, `alias:main` | Retour local et attente MLX, ou alias de conversation sur la boucle locale. |
| `dialogue`, `dialogue-once` | Dialogue OpenRouter pour le fil ou le prochain message écrit. Le choix seul ne donne aucun droit. |
| `openrouter`, `once` | Export réduit pour chaque message ou le prochain. Relire puis autoriser le devis unique sous 120 secondes. |
| `mission-cloud`, `mission-local` | Objectif de la mission active, lié à son identifiant. Le distant exige `autonomous`. |
| `auto-safe` | MLX en premier. Sur saturation, contexte estimé trop grand ou échec de sonde locale, repli avant départ si `fallback` et droit valide. Sinon voie locale. |
| `auto-tools` | Pour un travail outillé, exiger les capacités déclarées et, si repli, des outils explicitement autorisés. |
| `ask`, `refuse` | Sur le même constat, proposer un choix explicite ou arrêter avant envoi. Renvoyer la demande après sélection. |
| `private` | Verrou local persistant pour le projet. Le choix d’un fournisseur ne le lève pas. |
| `codex` | Sélectionne le forfait ChatGPT pour le fil. Utiliser `codex-once` pour le prochain message ou `mission-codex` pour la mission active. |

Un droit appartient au profil propriétaire. Omettre `session` étend le droit au projet. Ajouter `mission` pour le borner à un identifiant. Les droits qui se chevauchent sont refusés. Retirer le droit et recharger pour le révoquer. Revenir sur MLX invalide les choix distants du fil. Une requête partie reste potentiellement facturable. Aucun rejeu automatique du dialogue distant. Pour OpenRouter, la réservation commune couvre la fenêtre entière en entrée et le maximum de sortie. Un coût absent est compté au plafond. Une réponse perdue appelle un rapprochement manuel.

Le dialogue transmet le texte direct et, si `history`, uniquement les échanges déjà autorisés encore présents dans le fil. La compaction reste locale. Les plus anciens extraits sont retirés si nécessaire. Les médias, consignes internes, rappels mémoire et données marquées sensibles restent locaux. Les détecteurs de secrets ne sont pas infaillibles. Ne saisir que du contenu exportable. `tools` autorise les schémas nommés et `results` leurs résultats filtrés. Les décisions d’exécution restent locales. Un enfant distant exige en plus `children`, `autonomous`, l’outil `sub_agent_spawn` et une délégation unique du parent vers la même cible. Le mode voix permet STT et TTS locaux avec le dialogue distant sur transcription finale en direct si `transcripts` est actif. Aucun audio brut ne part vers le fournisseur de dialogue.

### Codex via ChatGPT

Dans le sélecteur V2, Codex désigne le [forfait ChatGPT pour les applications locales](https://developers.openai.com/siwc/token-sharing-open-source/). Le daemon envoie le tour filtré à Responses. Pénélope exécute les outils dans sa boucle habituelle. Aucun App Server, processus Codex CLI, jeton V1 ou clé API OpenAI n’intervient. Cette intégration en préversion a été testée sur des serveurs simulés. L’accès réel dépend des droits du compte, de l’espace de travail et du modèle.

Sur un profil V2 actif, conserver les tables de ressources et le modèle local existants. Laisser le fournisseur historique `providers.codex.enabled` désactivé. Pour utiliser uniquement MLX et ChatGPT, désactiver aussi `providers.openrouter.enabled` et retirer `cloud` de la table hybride. Pour garder également OpenRouter, ajouter seulement la ligne `chatgpt` à la table équilibrée existante et un droit distinct.

```toml
[models.routing.hybrid]
mode = "balanced"
local = "local:default_model"
chatgpt = "codex:example"
export_projects = ["personal"]

[[models.routing.hybrid.grants]]
project = "personal"
session = "SESSION_DE_TEST"
model = "codex:example"
endpoint = "https://api.openai.com/v1"
expires_ms = 1
max_call_usd = 0.0
```

Le modèle est fictif et le droit expiré. Sur le Mac du daemon, avec `r` égal au répertoire du profil V2, recharger puis ouvrir le lien dans le navigateur de ce même Mac sous trois minutes. Le retour OAuth écoute sur un port éphémère de `127.0.0.1`.

```sh
penelope --home "$r" config reload
penelope --home "$r" model auth chatgpt
penelope --home "$r" model auth chatgpt --status
```

Vérifier `plan_authorized`, choisir un `slug` dans `models` et remplacer les deux occurrences de `example`. Renseigner la session et une échéance UTC en millisecondes. Recharger. Le catalogue indique les modèles visibles. Seul un appel réel confirme leur disponibilité. Pour le mettre à jour explicitement, utiliser `model auth chatgpt --refresh`.

```sh
penelope --home "$r" config reload
penelope --home "$r" session model codex-once --session "$sid"
```

« Utilise Codex pour cette demande » arme le prochain message écrit pendant deux minutes. « Passe sur Codex » concerne le fil. « Mission Codex » exige `autonomous = true`. « Repasse sur MLX » retire ces choix. Les transcriptions en direct exigent `transcripts`. Les fonctions locales autorisées sont regroupées dans le namespace `penelope`. Les enfants distants, les outils hébergés et le repli automatique vers ChatGPT restent désactivés.

Une [inscription OAuth](https://developers.openai.com/siwc/token-sharing-open-source/sign-in) par profil. Le daemon vérifie l’identité signée et les permissions, conserve les justificatifs dans le coffre et renouvelle l’accès à l’approche de l’expiration. `model auth chatgpt --logout` retire les jetons et conserve l’association pour une reconnexion au même compte. Si `revoked` est faux, vérifier la révocation dans ChatGPT. En mode local strict, aucune requête de révocation ne part.

Le montant de 0 USD représente l’absence de dépense API séparée. Le quota et les éventuels crédits ChatGPT restent applicables. La réserve de sortie est locale, car [Responses sur forfait](https://developers.openai.com/siwc/token-sharing-open-source/preview-limitations) refuse `max_output_tokens`. Aucun passage automatique à une clé payante ni rejeu après erreur, limite ou coupure. Seul `response.completed` valide le flux.

### Continuité entre fournisseurs

Pour partager le texte d’un fil de test entre plusieurs modèles, définir `history = true` et `shared_history = true` sur chaque droit concerné, avec un identifiant `session` explicite et sans mission. Associer ChatGPT avant le premier tour. À partir de cet accord, les messages écrits directs admissibles deviennent disponibles pour ces destinataires, même si MLX répond. Les réponses finales distantes peuvent aussi suivre si le droit source autorise ce partage et n’autorise aucun résultat d’outil. Les réponses de MLX restent locales car elles peuvent reprendre des souvenirs privés. Un changement de droit ou d’inscription ChatGPT sépare les empreintes. L’historique antérieur ne devient pas exportable en ajoutant un droit. Retirer les droits et recharger pour arrêter le partage. Le binaire installé `bin/penelope-v2` accepte les commandes de sélection et de connexion ChatGPT avec le chemin absolu du profil V2.
