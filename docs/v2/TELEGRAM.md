# Telegram sur le MacBook Pro

Le transfert est réservé au profil local V2 du MBP, après accord pour suspendre le daemon V1 et ses tâches. L’installation seule ne l’active jamais. La V1 demeure installée. La V2 reprend le bot par interrogation longue, avec le propriétaire, les conversations autorisées, les fils actifs et le curseur de la V1. La migration des historiques reste une opération distincte.

## Fonctionnement

Le client Telegram du daemon V2 passe par un pont authentifié sur 127.0.0.1, port 18285. Seul ce pont lit le jeton du bot dans le trousseau de la session macOS. Il vérifie l’identité du bot et l’absence de webhook. Chaque interrogation exige que com.penelope.daemon soit désactivé et déchargé. Le daemon V2 utilise une clé locale différente, stockée dans son coffre chiffré. Ne pas exporter le répertoire telegram, les sauvegardes, les configurations ni les journaux.

## Exploitation

Dans ~/.local/penelope-v2 sur le MBP, lancer `./service.py status`. Les cinq services doivent être prêts. Vérifier dans telegram/getUpdates.json un code 200 et un horodatage récent. Ce contrôle ne valide pas une réponse conversationnelle. Pour cela, envoyer un message depuis le compte autorisé et vérifier le fil de retour.

`./service.py enable-login` installe la relance pour la prochaine ouverture de session. `./service.py disable-login` la retire sans arrêter les services. `./service.py stop` coupe le bot sans rendre la main à V1. La reprise manuelle se fait avec `./service.py start`.

## Retour à V1

Après vérification de l’absence de traitement en cours, lancer `./transfer.py back` uniquement pour rendre le bot et les tâches à V1. Le script retire la relance V2, arrête le canal V2, restaure la configuration passive et réactive le service V1 avant de relancer V2 en local. Contrôler les échéances manquées. Les échanges réalisés sous V2 restent dans sa base. Aucun transfert inverse d’historique ni rejeu forcé.

Le transfert initial utilise successivement `./transfer.py prepare` puis `./transfer.py activate` après rapprochement des sessions sur un profil passif. La seconde étape sauvegarde la V2, désactive et arrête la V1, puis vérifie à nouveau le curseur et les fils avant de démarrer V2. Les instantanés sont à usage unique. Ne pas supprimer les marqueurs pour forcer une nouvelle bascule.

## Lecture de sous-titres dans Dose

Dans un nouveau message envoyé au bot dans le sujet autorisé, écrire `/youtube https://youtu.be/IDENTIFIANT` avec l’identifiant réel de la vidéo. La commande accepte le propriétaire ou un administrateur publiant au nom de ce groupe. Un tel administrateur peut donc aussi demander une lecture publique. Cette exception ne change aucun droit d’approbation. Une URL seule provoque un rappel de la commande. Les transferts, citations, messages édités et demandes via un autre bot ne déclenchent aucune lecture.

Le pont local vérifie le groupe, le sujet et l’émetteur de la mise à jour entrante et réserve un droit de lecture de 120 secondes, utilisable une fois. Le daemon envoie au pont uniquement le numéro de cette mise à jour. Le pont reconstruit une URL canonique depuis l’identifiant de onze caractères. Il appelle le binaire fixe /opt/homebrew/bin/yt-dlp en mode simulation, sans shell, configuration utilisateur, cookies de navigateur, extension ni moteur JavaScript. Seules les vidéos publiques hors direct sont admises. Le lecteur HTTPS accepte une piste JSON3 de la même vidéo sur www.youtube.com/api/timedtext. Il privilégie le français puis l’anglais. Il ne récupère ni son ni vidéo.

Le bot joint au sujet un document Markdown horodaté. Le texte ne va pas au modèle. La commande ne génère pas de synthèse et ne crée aucune approbation. Le téléchargement ou l’envoi échoue explicitement si le service est indisponible. Après interruption du pont, une demande non terminée peut devoir être refaite.

La portée reste sur le MBP dans ~/.local/penelope-v2/telegram/captions.json, avec les champs numériques chat, topic et owner. Pour désactiver l’extension, déplacer ce fichier hors du dossier puis relancer `./service.py restart telegram`. Les profils sans ce fichier ne délivrent aucun droit de lecture.
