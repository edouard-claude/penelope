# Pénélope V2 en coexistence passive

## Installation depuis les sources

La [distribution standard](../install-headless.md) concerne V1. Pour évaluer V2 sur un Mac de test, placer les deux dépôts voisins `penelope` et `penelope-ui` sur leurs branches v2 compatibles. Le cœur utilisé par la CI de l’interface est épinglé dans son workflow. Ne pas associer des générations différentes.

Le script optionnel `scripts/v2/install.sh` vise macOS Apple Silicon avec Homebrew, Python 3.14, Rust 1.98, Xcode, dx, caches Cargo et archive WebRTC déjà disponibles. Prévoir plus de 60 Gio libres. Les environnements mlx-lm et mlx-audio et les instantanés du [profil Qwen](QWEN.md), de transcription et de synthèse doivent exister. Vérifier la liste exacte dans le script avant toute exécution. Cette recette crée une application signée localement et une clé privée distincte. Elle ne remplace aucune installation et ne lance aucun service. En cas d'interruption, examiner les destinations partielles avant toute reprise.

Le profil d’exemple est local uniquement. Le moteur hybride générique peut aussi préparer un envoi OpenRouter autonome, sous conditions et après accord explicite. Le lanceur de coexistence l’interdit. Les réglages Codex ne branchent aucun transport conversationnel dans le daemon V2.

## Démarrage passif

Avant tout [transfert exclusif](TELEGRAM.md), V1 reste responsable des envois et de la planification. Pour essayer V2, ouvrir **Pénélope V2** dans le dossier Applications du compte ou http://127.0.0.1:18284/ sur ce Mac. Après une nouvelle connexion macOS, lancer les services avant d’ouvrir l’application.

```sh
b="$HOME/.local/penelope-v2"
r="$HOME/.penelope-v2-local"
"$b/service.py" start
"$b/service.py" status
open "$HOME/Applications/Pénélope V2.app"
```

Le statut doit indiquer le profil ci-dessus et quatre services prêts. Le marqueur `.penelope-v2` contient 2. Les données et la configuration sont sous `$r/data` et `$r/config`. L’application V1 conserve son nom et son emplacement.

## Premier essai

1. Sur le Mac, ouvrir un nouveau fil, laisser le modèle par défaut et envoyer « Réponds par Tulipe ». Attendre la première réponse avant de renvoyer. Choisir un ancien fil dans la liste pour le reprendre. En cas de résultat incertain, vérifier le fil avant toute nouvelle demande.
2. Dans un fil existant, saisir `/projet :créer Atelier`, puis `/projet :liste` et `/projet :lier IDENTIFIANT`. Utiliser `/projet :détacher` pour quitter le projet. Examiner `/projet :chercher Atelier`, `/projet :candidats` et la provenance avant de confirmer un souvenir.
3. Utiliser Missions puis Nouvelle mission ou préparer `/mission Vérifier le projet --check cargo test`. Relire le contrôle avant confirmation. `/mission status` et `/mission stop` concernent le fil. Garder l’autonomie arrêtée en coexistence. Aucun rappel importé ne doit sonner.
4. Consulter les approbations et l’Inbox. `/projet :veille liste`, `/projet :veille inbox` et `/projet :veille stop` permettent d’inspecter et de suspendre. Pour arrêter aussi tout travail local, fermer les interfaces et arrêter les services.
5. Dans les réglages des modèles, conserver le routage local et les alias sur `local:default_model`. Le [sélecteur local](QWEN.md) agit sur tous les fils. Une sélection par message est refusée. Le Web et le téléphone donnent accès au dialogue et à un sous-ensemble des commandes.

## Voix et iPhone

Sur le Mac, ouvrir Voix puis **Parler sur ce Mac**. Autoriser le micro seulement au moment de parler. Régler la voix et la vitesse dans la configuration V2, section voice, services arrêtés. Pour le chat iPhone, lancer `~/.local/penelope-v2/wifi.py`, garder le QR privé et ouvert sur le même Wi-Fi. Ouvrir Pénélope V2 puis Voix et **Scanner le QR du Mac**. Accepter caméra et réseau local. Confirmer le bon Mac. Le chat est indépendant du micro. Pour la voix, choisir **Autoriser un appel Wi-Fi sans serveur** côté Mac, puis saisir le code vocal temporaire sur l’iPhone et toucher **Parler sur le Wi-Fi**. Arrêter l’appel puis fermer la fenêtre du QR pour couper l’accès. Au prochain QR, faire **Oublier ce Mac** puis scanner à nouveau.

Pour la voix du navigateur, ouvrir le Web local et lancer dans un terminal privé la commande suivante. Ne pas partager le code à usage unique.

```sh
PENELOPE_SECRETS=file PENELOPE_MASTER_KEY_FILE="$b/master" "$b/bin/penelope-v2" --home "$r" voice --web http://127.0.0.1:18284
```

## Exploitation

Lancer une ligne à la fois. Les journaux peuvent contenir des données privées. Ne pas appliquer les recommandations de doctor destinées au service de production.

```sh
"$b/service.py" logs
"$b/service.py" doctor
"$b/service.py" restart
"$b/service.py" stop
"$b/service.py" disable
```

`disable` décharge les jobs temporaires. Aucun LaunchAgent de connexion n’est installé. Pour revenir à V1, fermer aussi l’accès Wi-Fi, quitter Voix et Pénélope V2, puis ouvrir Pénélope habituelle. Aucun transfert de compte n’est nécessaire.
