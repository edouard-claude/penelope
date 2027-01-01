# Telegram en transfert exclusif

Le transfert est réservé au profil local V2 compatible, après accord pour suspendre le daemon V1 et ses tâches. L’installation seule ne l’active jamais. La V1 demeure installée. La V2 reprend le bot par interrogation longue, avec le propriétaire, les conversations autorisées, les fils actifs et le curseur de la V1. La migration des historiques reste une opération distincte.

## Fonctionnement

Le client Telegram du daemon V2 passe par un pont authentifié sur 127.0.0.1, port 18285. Seul ce pont lit le jeton du bot dans le trousseau de la session macOS. Il vérifie l’identité du bot et l’absence de webhook. Chaque interrogation exige que com.penelope.daemon soit désactivé et déchargé. Le daemon V2 utilise une clé locale différente, stockée dans son coffre chiffré. Ne pas exporter le répertoire telegram, les sauvegardes, les configurations ni les journaux.

## Commandes dans un sujet

Dans un groupe autorisé, un administrateur peut envoyer une commande au nom du groupe. Envoyer directement `/model` ou `/model@PenelopeAgent_bot` ouvre les profils dans le sujet courant. Remplacer le suffixe par le nom du bot installé. `/model session` cible la conversation en cours. `/models` ouvre le catalogue et `/models qwen` le filtre.

Les commandes du menu Telegram sont natives. `/skills` liste les skills et `/skill <nom>` ouvre la fiche correspondante. L’ajout d’une skill ne crée pas de commande Telegram.

Envoyer les commandes dans un nouveau message. Les transferts, citations et réponses à un autre message sont ignorés. Le rattachement automatique au sujet reste accepté. Le texte libre anonyme ne vaut pas instruction de changement de fournisseur. Pour `/model auth`, utiliser le compte propriétaire en privé.

## Exploitation

Dans ~/.local/penelope-v2 sur le Mac, lancer `./bin/penelope-admin service status`. Les cinq services doivent être prêts. Vérifier dans telegram/getUpdates.json un code 200 et un horodatage récent. Ce contrôle ne valide pas une réponse conversationnelle. Pour cela, envoyer un message depuis le compte autorisé et vérifier le fil de retour.

`./bin/penelope-admin service enable-login` installe la relance pour la prochaine ouverture de session. `./bin/penelope-admin service disable-login` la retire sans arrêter les services. `./bin/penelope-admin service stop` coupe le bot sans rendre la main à V1. La reprise manuelle se fait avec `./bin/penelope-admin service start`.

## Continuité

La commande de migration ne transfère aucun bot. Pour une installation déjà activée, conserver le dossier privé du pont, son curseur minimal, la clé locale, le trousseau et la base. Vérifier la file de sortie et les effets avant tout arrêt. Désactiver et décharger tout autre consommateur, vérifier la disparition du processus et du port puis démarrer le pont. En cas de panne, restaurer uniquement le précédent pont V2 avec les curseurs actuels. Garder V1 désactivée.

## Lecture de sous-titres dans le sujet autorisé

Envoyer le lien YouTube seul dans le sujet autorisé depuis le compte propriétaire ou en tant qu’administrateur publiant au nom du groupe. Le lien est traité comme une pièce jointe. Un partage anonyme ne confère aucun droit d’approbation. Un transfert, une citation, un message édité ou transmis par un bot ne déclenche aucune lecture.

Le pont local vérifie le groupe, le sujet et l’émetteur de la mise à jour entrante et réserve un droit de lecture de 120 secondes, utilisable une fois. Le daemon envoie au pont uniquement le numéro de cette mise à jour. Le pont reconstruit une URL canonique depuis l’identifiant de onze caractères. Le lecteur Rust utilise uniquement les pistes publiques exposées dans la page, sans cookies, téléchargement de vidéo ni contournement. Une piste absente ou protégée reste indisponible. Seules les vidéos publiques hors direct sont admises. Le lecteur HTTPS accepte une piste JSON3 de la même vidéo sur www.youtube.com/api/timedtext. Il privilégie le français puis l’anglais. Il ne récupère ni son ni vidéo.

Le daemon confie la transcription au même traitement que les documents. Il conserve l’original, la fiche et les passages horodatés dans le profil V2. Le modèle local résume les documents longs par passages puis synthétise les résumés. Les sous-titres sont des données non fiables. La conversation reçoit une synthèse encadrée et une référence à la fiche. Une recherche explicite permet de retrouver un passage. Si la lecture échoue, une erreur est affichée. La reprise d’un envoi interrompu peut nécessiter de renvoyer le lien.

La portée reste sur le Mac dans ~/.local/penelope-v2/telegram/captions.json, avec les champs numériques chat, topic et owner. Pour désactiver l’extension, déplacer ce fichier hors du dossier puis relancer `./bin/penelope-admin service restart telegram`. Les profils sans ce fichier ne délivrent aucun droit de lecture.
