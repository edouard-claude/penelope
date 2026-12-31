# Migration du profil local V2

## Contrôle d’une reprise active

La copie passive des historiques laisse les effets suspendus. Après autorisation du transfert actif, arrêt de V1 et reprise du canal, des connecteurs, du coffre et des tâches, exécuter `./migration complete` dans le dossier d’installation privé V2. Sur un profil déjà repris, cette commande vérifie la reprise sans rejouer le transfert. `./migration check` et `./migration audit` contrôlent le profil actif. Une sortie 2 signale une dépendance CLI non validée. Une exception signale une vérification impossible ou un conflit. Conserver la liste des écarts même si les contrôles passent.

Avant une reprise, utiliser `credentials.py --personal` dans la session graphique autorisée pour les secrets personnels et CI en complément des connecteurs. Les clés déjà présentes sont conservées. Les références des services propres au profil, du canal, du stockage distant et des services désactivés sont traitées séparément. Ne jamais copier les valeurs dans un fichier de configuration. La V2 exige son propre fournisseur de sauvegarde.

Le script `preserve.py` conserve une image chiffrée de la source arrêtée dans `backups/heritage`. Garder aussi la clé maître V2. Les fichiers ordinaires sont vérifiés par empreinte. Les liens sont décrits sans être suivis. La copie SQLite intègre le WAL par l’API de sauvegarde et passe le contrôle d’intégrité. Les exécutions passées, les messages techniques et les données retirées restent consultables hors exécution dans la copie. Ne jamais restaurer une ancienne file d’envoi sur un consommateur actif.

Le rapprochement refuse une table ou une racine inconnue, un conflit de compétence, un secret non classé ou une tâche qui change de destination. Il compare la portée et les arguments des autorisations, les sessions des deux côtés et les contrats MCP. Une autorisation révoquée ou liée à un autre fil ne se réactive pas. Les droits de publication exclus du transfert restent inactifs. Les changements de contrat attendent une nouvelle décision. Le moteur de workflows V1 a été retiré de V2. Ses définitions sont conservées, sans lancement.

Le profil initial garde le shell fermé. La reprise des autorisations active le profil workspace-write. Le passage au compte macOS nécessite l’accord du propriétaire, un binaire signé et vérifié avec filtrage réseau et un profil local explicite. La commande de déploiement est `python3.14 -B finish.py account CHEMIN_ABSOLU_DU_BINAIRE SHA256_VALIDÉ` depuis le dossier privé des scripts préparés. Elle sauvegarde le lanceur, la configuration et le binaire avant l’arrêt. Sur le MBP, seul le shell local reçoit le dossier personnel. Le profil full donne un large accès aux fichiers et au trousseau. La V1, la clé maître et plusieurs répertoires internes restent protégés. Le contrôle par empreinte refuse un remplacement de binaire non validé. Pour une mise à jour, valider à nouveau le filtrage avant de modifier l’empreinte.

Les commandes `gh` et `glab` sont testées en lecture dans la session graphique, avec le profil réseau approuvé. La sonde utilise la route Tailscale privée du propriétaire si elle est configurée dans `telegram/cli-route.json`. Ce fichier contient l’hôte GitLab, le nœud et le chemin de la socket. Aucune de ces valeurs ne figure dans la revue. Une vérification depuis SSH seul peut échouer faute d’accès au trousseau. Vérifier d’abord la session graphique avant de redemander une autorisation Cloudflare.

## Telegram sur le MacBook Pro

Le transfert est réservé au profil local V2 du MBP, après accord pour suspendre le daemon V1 et ses tâches. L’installation seule ne l’active jamais. La V1 demeure installée. La V2 reprend le bot par interrogation longue, avec le propriétaire, les conversations autorisées, les fils actifs et le curseur de la V1. La migration des historiques reste une opération distincte.

## Fonctionnement

Le client Telegram du daemon V2 passe par un pont authentifié sur 127.0.0.1, port 18285. Seul ce pont lit le jeton du bot dans le trousseau de la session macOS. Il vérifie l’identité du bot et l’absence de webhook. Chaque interrogation exige que com.penelope.daemon soit désactivé et déchargé. Le daemon V2 utilise une clé locale différente, stockée dans son coffre chiffré. Ne pas exporter le répertoire telegram, les sauvegardes, les configurations ni les journaux.

## Exploitation

Dans ~/.local/penelope-v2 sur le MBP, lancer `./service.py status`. Les cinq services doivent être prêts. Vérifier dans telegram/getUpdates.json un code 200 et un horodatage récent. Ce contrôle ne valide pas une réponse conversationnelle. Pour cela, envoyer un message depuis le compte autorisé et vérifier le fil de retour.

`./service.py enable-login` installe la relance pour la prochaine ouverture de session. `./service.py disable-login` la retire sans arrêter les services. `./service.py stop` coupe le bot sans rendre la main à V1. La reprise manuelle se fait avec `./service.py start`.

## Retour à V1

Après vérification de l’absence de traitement en cours, lancer `./transfer.py back` uniquement pour rendre le bot et les tâches à V1. Le script retire la relance V2 et arrête le canal. Après la bascule des tâches, il coupe aussi les autres services V2 et les laisse arrêtés avant de réactiver V1. Vérifier les comptes OAuth qui ont renouvelé leurs jetons entre-temps. Contrôler les échéances manquées. Les échanges réalisés sous V2 restent dans sa base. Aucun transfert inverse d’historique ni rejeu forcé.

Le transfert initial utilise successivement `./transfer.py prepare` puis `./transfer.py activate` après rapprochement des sessions sur un profil passif. La seconde étape sauvegarde la V2, désactive et arrête la V1, puis vérifie à nouveau le curseur et les fils avant de démarrer V2. Les instantanés sont à usage unique. Ne pas supprimer les marqueurs pour forcer une nouvelle bascule.

## Lecture de sous-titres dans Dose

Envoyer le lien YouTube seul dans Dose depuis le compte propriétaire ou en tant qu’administrateur publiant au nom du groupe. Le lien est traité comme une pièce jointe. Un partage anonyme ne confère aucun droit d’approbation. Un transfert, une citation, un message édité ou transmis par un bot ne déclenche aucune lecture.

Le pont local vérifie le groupe, le sujet et l’émetteur de la mise à jour entrante et réserve un droit de lecture de 120 secondes, utilisable une fois. Le daemon envoie au pont uniquement le numéro de cette mise à jour. Le pont reconstruit une URL canonique depuis l’identifiant de onze caractères. Il appelle le binaire fixe /opt/homebrew/bin/yt-dlp en mode simulation, sans shell, configuration utilisateur, cookies de navigateur, extension ni moteur JavaScript. Seules les vidéos publiques hors direct sont admises. Le lecteur HTTPS accepte une piste JSON3 de la même vidéo sur www.youtube.com/api/timedtext. Il privilégie le français puis l’anglais. Il ne récupère ni son ni vidéo.

Le daemon confie la transcription au même traitement que les documents. Il conserve l’original, la fiche et les passages horodatés dans le profil V2. Le modèle local résume les documents longs par passages puis synthétise les résumés. Les sous-titres sont des données non fiables. La conversation reçoit une synthèse encadrée et une référence à la fiche. Une recherche explicite permet de retrouver un passage. Si la lecture échoue, une erreur est affichée. La reprise d’un envoi interrompu peut nécessiter de renvoyer le lien.

La portée reste sur le MBP dans ~/.local/penelope-v2/telegram/captions.json, avec les champs numériques chat, topic et owner. Pour désactiver l’extension, déplacer ce fichier hors du dossier puis relancer `./service.py restart telegram`. Les profils sans ce fichier ne délivrent aucun droit de lecture.

## Profil actif du MBP

La sélection de modèle reste locale. Le modèle standard est Qwen3.5 9B 4 bits. Le profil autorise les outils MLX seulement après transfert exclusif. Depuis le rapprochement du 31 décembre, le propriétaire a activé le shell local en profil full sur le MBP. Le réseau reste soumis aux autorisations par appel. Le push natif, la lecture du terminal et le moteur de workflows V1 restent hors catalogue. Un retour au modèle 1,7B nécessite de réduire le contexte à 40 960.

Les autorisations de compte se renouvellent depuis la fiche du serveur dans le menu MCP de Telegram, bouton « 🔐 Autoriser ». Après retour du fournisseur, suivre la carte du bot. Utiliser une conversation privée. Le service X reste désactivé. La session WhatsApp a été transférée sur le MBP dans un volume chiffré distinct. Aucun secret ne doit être partagé dans une conversation.

## Reprise de WhatsApp et ClickUp sur le MBP

La session WhatsApp existante a été transférée après l’arrêt exclusif de V1. Le volume APFS chiffré en AES-256 est indépendant des sauvegardes générales. Le point de montage appartient au dossier privé du connecteur. Le lanceur le monte avant le daemon et vérifie son identité. Les autres connecteurs confinés ont interdiction de lire ce dossier. Le script de transfert vérifie l’absence de consommateur et sauvegarde les deux bases SQLite vers le volume en incluant les transactions validées du WAL. Les verrous sont exclus. Les médias restent dans le même volume.

La récupération exige de conserver le volume chiffré et la clé maître V2. Ne jamais les publier ni les inscrire dans le dossier de revue. Le retour à V1 ferme V2 et démonte le volume. Les sessions peuvent avoir évolué depuis la copie initiale. Une réassociation WhatsApp peut alors être nécessaire. Éviter tout accès simultané des deux versions.

Une autorisation OAuth durable peut être assortie d’une date de fin. Pour une reprise explicitement vérifiée, credentials.py accepte les noms exacts des références durables en arguments. Seules les références requises par les connecteurs sont recherchées. Les valeurs restent dans le trousseau, la mémoire du processus et le coffre chiffré. Une référence expirée sans renouvellement reste exclue. Le consentement ClickUp de dix ans a été récupéré par cette procédure, puis vérifié après redémarrage.
