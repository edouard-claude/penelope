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
