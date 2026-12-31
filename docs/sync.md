# Conversations partagées entre Mac et VPS

Le binaire `penelope-sync` et la commande `penelope sync` utilisent le même crate. Le journal JetStream du VPS fait autorité pour les fils et notes explicitement partagés. Chaque hôte garde une réplique SQLite séparée de la base du daemon. Les clients chiffrent les événements avant publication avec XChaCha20-Poly1305. Le processus de secours a la clé de déchiffrement et peut donc lire ces fils. En V2 le worker VPS de secours est désactivé hors doublure locale. La synchronisation est un transport externe indépendant. La désactiver pour fonctionner hors ligne.

## Usage

Pour un tour du chat desktop ou iPhone traité par le daemon du Mac, le worker attend jusqu’à cinq minutes le premier signe de progression, puis trois minutes entre deux signes de progression, dans une limite totale de trente minutes. Un fragment de réponse ou de raisonnement non vide, un appel d’outil ou son résultat relance le délai d’inactivité. Pendant la préparation du contexte, seul un compteur MLX strictement croissant à total constant (`: keepalive n/total`) prolonge cette attente, sans raccourcir le délai initial. Le daemon transmet uniquement l’événement `prefill` associé à la session. La présence du Mac et les renouvellements de bail ne le prolongent pas. À l’expiration, le worker ferme le flux, marque le résultat incertain et ne rejoue aucune action. Les autres chemins, dont le secours VPS, conservent leur limite de trois minutes.

Le champ facultatif `timeout` du résultat incertain et le message du compagnon distinguent l’absence de premier événement utile (`first_progress`), le silence après progression (`idle`) et le plafond du tour (`limit`). Le journal du worker donne la dernière phase et le nombre d’appels MCP observés sur le flux, sans arguments ni fragments. Un appel LLM `completed` indique que le collecteur a rendu un résultat, y compris si son motif de fin est une annulation. Le tour peut alors être `cancelled` et le fragment conservé dans le transcript du Core avec `interrupted`. Le compagnon garde la demande, sans présenter ce fragment comme une réponse confirmée.

Sur le Mac configuré, utiliser le lanceur `penelope-sync`. Choisir un identifiant unique et stable par demande, y compris pour les notes. Le même identifiant avec le même contenu restitue le résultat précédent. Le même identifiant avec un autre contenu est refusé.

```sh
penelope-sync status
penelope-sync note --session bureau --id note-001 langue français
penelope-sync send --session bureau --id message-001 'Quelle est ma langue de travail ?'
penelope-sync result message-001
penelope-sync history bureau
penelope-sync note --session bureau --id note-002 langue
```

La dernière commande retire la note du contexte futur. L’historique chiffré est conservé. Les arguments de ligne de commande peuvent figurer dans l’historique du shell. Pour une saisie interactive, charger l’environnement privé puis lancer `penelope chat --session sync:bureau`. Chaque nouvelle saisie crée un identifiant. Pour reprendre après une coupure, consulter `result` avec l’identifiant affiché. La commande `penelope voice --session sync:bureau` utilise le même chemin pour le texte transcrit, avec la capture, la transcription et la synthèse sur le Mac.

Sur le VPS, dans le répertoire du déploiement, utiliser par exemple `docker compose exec -T standby /bin/sh /app/worker.sh status`. `result` et `history` restent disponibles hors ligne. Le VPS ne peut pas soumettre de tour au nom du Mac. Les demandes mobiles restent signées par le téléphone.

## Identité et migration du journal

Les deux workers et la passerelle doivent exécuter la même version. Un ancien worker n’est pas compatible avec les enveloppes signées. Ne pas déployer progressivement sur un journal en écriture.

1. Suspendre les nouveaux envois et drainer les tours. Vérifier avec `status` que la file est vide et qu’il n’y a aucune prise. Arrêter la passerelle, le projecteur et les workers. Sauvegarder le journal et les répliques. Sur journal existant, comparer la séquence finale au dernier état vérifié sur le Mac. Cette borne fixe, identique sur les trois installations, est `PENELOPE_SYNC_LEGACY_THROUGH`. Pour un journal neuf elle vaut zéro. Ne jamais la relever pour faire disparaître une alerte.
2. Dans le répertoire privé du Mac, exécuter une seule fois `umask 077` puis `./penelope-sync identity mac.pk8`. Le fichier privé ne quitte jamais le Mac. Conserver une sauvegarde protégée. Copier uniquement la sortie publique base64, vérifiée hors bande, dans `PENELOPE_MAC_PUBLIC` sur les trois installations. Définir `PENELOPE_MAC_SIGNING_KEY` avec le chemin absolu du fichier uniquement dans `worker.env` du Mac. Conserver la clé de chiffrement du journal.
3. Délivrer le certificat `gateway` et mettre à jour les permissions NATS, les CSR de renouvellement, les trois environnements et les binaires. Sur le Mac, définir `PENELOPE_COMPANION` sur le dossier privé et mettre à jour le délai launchd du worker à 1830 secondes, la durée maximale d’un tour et sa publication. Vérifier les trois projections avec `status` avant de rouvrir les écritures. Comparer la séquence, les rejets et l’historique. En cas d’écart, maintenir les écritures suspendues.
4. Lancer le nouveau compagnon Voix sur le Mac. Il exporte uniquement la clé publique du téléphone associé dans `phone.pub`. Le worker publie ce droit signé après rattrapage. Démarrer ensuite le secours, la passerelle et le projecteur, puis ouvrir les nouveaux clients. Une révocation locale retire le droit d’exécution dès sa prise en compte par le Mac, même si la passerelle est indisponible. Un téléphone non appairé ne peut pas autoriser lui-même sa clé.
5. Après les premières écritures signées, ne pas remettre les anciens workers sur le flux. Conserver les sauvegardes et utiliser uniquement un lecteur compatible avec les deux formats.

Le téléphone signe les octets UTF-8 de `penelope.sync.v1`, LF, horodatage Unix décimal, LF, puis le corps JSON original encodé en base64 standard. Le moteur reconstruit la demande exclusivement depuis ces octets. Le Mac signe ses publications avec son identité, l’époque du flux, la séquence et la date. Le rejeu du préfixe historique ne constitue pas une authentification rétroactive. Les demandes historiques encore en attente expirent. Le relais HTTPS et le VPS peuvent toujours voir les données partagées, altérer l’affichage de leur propre réponse ou interrompre la disponibilité. La signature n’est pas une preuve biométrique.

Une entrée invalide est isolée par séquence dans `rejected` sans journaliser le contenu. `status` expose le nombre de rejets. Si aucune enveloppe de taille suffisante n’est authentifiée, vérifier les clés avant toute reprise. Les erreurs réseau, SQLite et de continuité du flux interrompent toujours la lecture.

## Comportement à la coupure

Le Mac accepte jusqu’à quatre conversations en parallèle. Le journal conserve la première demande admissible de chaque fil. Une réponse ou un renouvellement de bail exige l’identifiant et la séquence de prise correspondante. Un tour lent ne retarde plus une autre conversation. Une demande attend au maximum cinq minutes après signature avant sa prise, avec 30 secondes de tolérance pour une horloge en avance. Après expiration, le client propose de reprendre le texte en brouillon pour un nouvel envoi volontaire. Le Mac transmet à sa session locale uniquement les échanges du secours intervenus depuis sa dernière réponse. Les interrogations `poll` acceptent un curseur `since` pour limiter le transfert des tours. Chaque publication indique la dernière séquence attendue du flux. En cas de conflit, le perdant relit les événements. La déduplication repose sur les identifiants persistants du journal, indépendamment de la fenêtre de déduplication de NATS.

Le Mac peut prendre un tour dès que le daemon est joignable. La demande tapée est séparée des notes et pièces jointes pour le contrôle d’export. La décision passe par le sélecteur du Mac ou d’un appareil habilité. Le démon garde la main sur l’admission MLX.

Le numéro de séquence de la prise sert de jeton de clôture. Un seul worker reçoit l’accusé qui autorise un appel. La prise est renouvelée toutes les cinq secondes. Après 25 secondes sans renouvellement observé, un autre worker peut clôturer le tour en état `uncertain`. La réponse en attente de publication est conservée localement et ne peut plus remplacer un résultat clôturé. Une perte de l’accusé de prise, une panne du modèle ou un arrêt en cours d’inférence peuvent laisser une demande sans réponse. Une nouvelle tentative volontaire exige un nouvel identifiant et peut être facturée. L’absence de doublons s’applique au rejeu d’un même identifiant dans ce journal.

Le contexte inclut au plus les 32 échanges récents qui tiennent dans le budget de 48 000 octets, notes comprises. Les conversations ordinaires, la mémoire privée du daemon, les outils, les missions, les automatisations, Telegram et le transport iPhone ne sont pas déplacés. Sans accès à JetStream, les écritures partagées s’arrêtent. Le daemon local ordinaire reste indépendant. Un VPS unique reste un point de panne.

## Installation du VPS

Les fichiers du service se trouvent dans `deploy/sync`. Construire le binaire Linux pour l’architecture du VPS avec `cargo build --locked -p penelope-sync --release` sur Linux ou par compilation croisée. Placer le binaire, `compose.yaml`, `worker.sh` et `nats.conf` dans un répertoire privé dédié. Le déploiement Compose utilise les certificats racines de l’hôte Linux.

## Identités et accès

NATS écoute sur TCP 4222 en IPv4. TLS 1.3 précède tout échange NATS. Seule l’autorité privée des serveurs est acceptée côté Rust. Le serveur associe le SAN email du certificat client à un utilisateur explicite. Chaque appareil peut publier sur `penelope.sync.v1` et demander les métadonnées ou un événement de `PENELOPE_SYNC_V1`. Il peut uniquement écouter `_INBOX.<appareil>.>`. Aucun droit de gestion de flux en exploitation. Les deux workers ont accès à tout le journal partagé. Les droits par sujet ne séparent pas les sessions.

Avec OpenSSL 3, invoquer `sh /chemin/vers/deploy/sync/pki.sh` depuis des répertoires privés (700) en dehors du dépôt, fichiers en 600. Les arguments successifs sont les suivants.

1. Dans le répertoire de signature isolé, `ca` produit deux autorités. Sauvegarder leurs clés hors ligne. Aucune clé de signature sur le VPS.
2. Sur le VPS, dans trois répertoires distincts `secrets/server`, `secrets/vps` et `secrets/gateway`, lancer respectivement `request server`, `request vps` et `request gateway`. Sur le Mac, dans le sous-répertoire privé `mac`, lancer `request mac`. Seuls les CSR quittent les appareils.
3. Vérifier la provenance des CSR puis les copier dans le répertoire de signature. Lancer `sign server nom.dns.du.vps`, `sign vps`, `sign gateway`, `sign mac`. Retourner chaque certificat .crt à côté de sa clé et copier `clients.crt` sous le nom `ca.crt` dans `secrets/server`, puis `servers.crt` sous le nom `ca.crt` dans `secrets/vps`, `secrets/gateway` et `mac`.
4. Dans `secrets/worker` écrire les affectations shell de `PENELOPE_SYNC_KEY` (32 octets en base64, générés une seule fois par `openssl rand -base64 32`), `PENELOPE_SYNC_MODEL` et `OPENROUTER_API_KEY`. Conserver la clé existante pour une migration.

Uniquement pour un journal neuf, ajouter temporairement `"$JS.API.STREAM.CREATE.PENELOPE_SYNC_V1"` au tableau publish du seul VPS (copier la liste journal_pub dans sa règle). Exécuter `docker compose up -d journal` puis `docker compose run --rm --no-deps standby init`. Restaurer la configuration restrictive avant le démarrage normal avec `docker compose up -d --force-recreate journal standby`.

## Renouvellement automatique

Les feuilles durent 180 jours. Le Mac renouvelle à 60 jours de l’échéance à partir des CSR conservés dans `~/.penelope-sync-ca`. Les clés existantes restent sur chaque machine. Les autorités doivent rester accessibles sur le Mac, en mode 600 dans un répertoire 700. Leur remplacement reste manuel avec alerte à 210 jours. Le Mac doit avoir une session ouverte et joindre le VPS au moins une fois pendant la fenêtre de 60 jours.

* Mac Apple Silicon avec Python 3.11+ et OpenSSL 3 Homebrew. Copier `renew.py` et `pki.sh` dans le répertoire privé PenelopeSync. Configurer les fichiers privés `renew.host` sur les deux hôtes. Générer une clé SSH Ed25519 dédiée `renew_ed25519` dans ce répertoire. Vérifier la clé d’hôte SSH dans known_hosts. Lancer `python3 deploy/sync/agent.py renew` après installation du VPS. launchd contrôle à la connexion, toutes les 12 heures et à 10 h 15.
* VPS sous Linux. Installer `renew.py` en 700 dans `/opt/penelope-sync` et `renew.cron` en 644 dans `/etc/cron.d/penelope-mtls`, propriétaire root. Dans authorized_keys de root, préfixer la clé publique dédiée par `restrict,command="/usr/bin/python3 -I /opt/penelope-sync/renew.py serve"` suivi d’une espace. Cette clé autorise uniquement le contrôle et le dépôt des trois certificats publics. Le trafic applicatif reste en mTLS direct.
* Les fichiers sont remplacés par renommage atomique. NATS reçoit SIGHUP après validation de la configuration. Les connexions existantes restent ouvertes. Les nouveaux clients lisent les nouvelles feuilles. Chaque lot local est restauré si sa sonde échoue. Les lots Mac et VPS sont indépendants.
* Vérifier `renew.ok` ou `renew.failed` dans chaque répertoire privé. Sur le Mac, l’échec déclenche une notification macOS via osascript, soumise aux réglages de notifications. Consulter aussi `renew.log`. Sur le VPS, le contrôle indépendant toutes les 12 heures signale les échecs et les échéances sous 45 jours dans `journalctl -t penelope-mtls`. Relancer avec `launchctl kickstart gui/$(id -u)/app.penelope.sync.renew`. Pour une rotation immédiate, lancer `/opt/homebrew/bin/python3 -I "$HOME/Library/Application Support/PenelopeSync/renew.py" force`.
* Tests isolés avec `python3 -B deploy/sync/test_renew.py` sous Python 3.11 ou supérieur.

Pour chaque nouvel appareil créer un identifiant inédit, son certificat, une ligne utilisateur et un préfixe de réponses distinct. Pour révoquer, retirer la ligne, recréer le serveur et le relais pour couper les sessions, puis vérifier le refus. Ne jamais réutiliser un identifiant compromis. Une compromission de la clé du journal nécessite aussi une rotation applicative et une migration des données.

Le stream fichier est borné à 1 Gio et refuse les nouvelles publications lorsqu’il est plein. Surveiller le stockage et sauvegarder le volume JetStream et la clé séparément. Ne jamais recréer automatiquement le flux lors d’une panne. Les répliques refusent une autre date de création. Ne pas utiliser `docker compose down -v` pour une mise à jour.

## Installation du Mac

Installer `penelope-sync` et `deploy/sync/mac.sh` dans `~/Library/Application Support/PenelopeSync`, répertoire de mode 700. Créer `worker.env` en mode 600, avec la clé du journal et les réglages locaux suivants. Conserver la clé OpenRouter uniquement côté secours pour ce service.

```sh
PENELOPE_SYNC_KEY=REMPLACER
PENELOPE_NATS_URL=tls://nom.dns.du.vps:4222
PENELOPE_NATS_DEVICE=mac
PENELOPE_NATS_CA="$HOME/Library/Application Support/PenelopeSync/mac/ca.crt"
PENELOPE_NATS_CERT="$HOME/Library/Application Support/PenelopeSync/mac/mac.crt"
PENELOPE_NATS_KEY="$HOME/Library/Application Support/PenelopeSync/mac/mac.key"
PENELOPE_SYNC_DB="$HOME/Library/Application Support/PenelopeSync/mac.sqlite"
PENELOPE_LOCAL_URL=http://127.0.0.1:18182/v1
PENELOPE_SYNC_MODEL=default_model
```

Pour un modèle MLX déjà téléchargé, installer mlx-lm dans l’environnement virtuel `mlx` du répertoire privé, puis lancer `python3 deploy/sync/agent.py mlx /chemin/absolu/du/snapshot`. On peut aussi réutiliser un serveur local compatible OpenAI en adaptant le modèle et son URL. Lancer ensuite `python3 deploy/sync/agent.py worker` et placer un lien vers `mac.sh` dans le PATH sous le nom `penelope-sync`. Les agents launchd du compte se nomment `app.penelope.sync.mlx` et `app.penelope.sync.worker`. Ils démarrent à l’ouverture de session.

### Cache local MLX

Le lanceur MLX réserve jusqu’à six entrées au cache de préfixes, avec un budget de 3 Go pour éviter que les tâches de fond évincent immédiatement le chat. Ce budget ne plafonne pas la mémoire totale du serveur. Utiliser une version de mlx-lm qui accepte les options `--prompt-cache-size` et `--prompt-cache-bytes`. Le premier tour après un redémarrage doit relire son historique. Les tours suivants peuvent réutiliser le début commun tant que le modèle, les outils et le contexte restent compatibles.

Quand le moteur est libre, lancer `cargo run -p penelope-evals --example answers -- mlx` sur le Mac. Ajouter `--long` pour un historique synthétique d’environ 25 000 tokens avec Qwen. Le test effectue trois appels MLX locaux sans écrire dans le journal. Il utilise le cache du serveur et peut donc en évincer des entrées.

Pour mesurer la réutilisation, comparer les compteurs de tokens en entrée et en cache du même fil avant et après une revue de mémoire. Les tokens en cache sont déjà inclus dans les tokens en entrée. Mesurer séparément le délai du premier fragment et la durée totale.

## Tests

`cargo test -p penelope-sync --test failover -- --ignored --nocapture` lance un serveur NATS local temporaire et deux workers avec des doublures HTTP. Prévoir OpenSSL 3 et `nats-server` dans le PATH. Le test isole les bases, force une coupure après envoi et redémarre le serveur avant de reconstruire une nouvelle réplique.

Avec les variables PENELOPE_NATS_* exportées, `python3 deploy/sync/check_access.py` vérifie le refus de TLS 1.2, des clients sans certificat, des abonnements hors périmètre et des publications interdites.

## Compagnon connecté

Les applications partagent les fils ui-*. Le processus Mac utilise le binaire penelope dans le répertoire privé PenelopeSync quand PENELOPE_COMPANION pointe sur ce répertoire. Chaque fil possède son fichier local contenant l’identifiant de session du daemon. Le CLI surface accepte sur stdin des objets JSON poll, ask ou note. Les identifiants restent stables pendant les réessais. Le VPS peut traiter les messages du chat mais ne pilote pas les outils du Mac.

Le projecteur `runtime.py` publie uniquement l’instantané local des exécutions et des planifications. La surface distante refuse le fil réservé `ui-runtime-v1`. Aucune note du journal ne déclenche de commande. Pour les modifications, utiliser les actions du compagnon authentifié sur le Mac. Installer le projecteur dans le dossier privé et le lancer avec `deploy/sync/agent.py runtime`.

### Nom DNS pour le renouvellement

Avant d’activer les tâches de renouvellement, écrire le nom DNS figurant sur le certificat serveur, seul et sans port, dans le fichier privé `renew.host` des deux machines. Le lanceur le lit dans `~/Library/Application Support/PenelopeSync/` sur le Mac et dans `/opt/penelope-sync/` sur le VPS. Pour mettre à jour une installation existante, créer ces fichiers **avant** de remplacer `renew.py`.

## Révisions des widgets

Déployer ensemble les workers Mac et VPS et les exécutables qui traitent les demandes des compagnons avant d’utiliser les révisions. Les anciens événements sans marqueur restent lisibles comme des définitions complètes. Une modification du studio marquée `patch` fige la définition de départ sans son aperçu. Le modèle reçoit cette définition et la demande. Le moteur applique de 1 à 32 opérations RFC 6902 sur une copie, contrôle les chemins, limite la taille intermédiaire et valide les blocs et exemples avant de recalculer l’aperçu. Un échec laisse le widget publié intact.

Le journal reconstitue les publications dans l’ordre. La projection mobile et desktop expose les résumés des vingt versions précédentes par widget. Une restauration exige la révision courante et une cible du même widget. Elle crée une nouvelle publication avec l’identifiant unique de la demande, sans inférence. Une publication concurrente invalide une restauration ou une publication fondée sur une révision dépassée. Supprimer le widget retire aussi son historique de la galerie.
