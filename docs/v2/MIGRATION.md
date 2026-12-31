# Migration du profil local V2

## Import hors ligne

Conserver V1 et sa clé, une copie complète des fichiers autorisés et une sauvegarde indépendante. Travailler sur une copie cohérente de la source avec son WAL. Utiliser un profil V2 initialisé et arrêté, jamais une base active. Les chemins doivent être absolus, privés et sans redirection. Depuis le répertoire d’installation, définir `source` sur la base de la copie V1.

```sh
r="$HOME/.penelope-v2-local"
a="$PWD/bin/penelope-admin"
"$a" migrate "$source" "$r"
"$a" migrate "$source" "$r" --apply "$PWD/backups/avant-import.enc" --key "$PWD/master"
```

La première commande simule sur copie. La seconde exige une nouvelle sauvegarde chiffrée, vérifie son extraction et applique une transaction. Tout conflit annule le lot. Schémas V1 acceptés 0032 et 0033, cible 0038. Relancer le plan après interruption avec la même source. Examiner les conflits avant tout nouvel essai. Les empreintes des anciens imports peuvent diverger. Aucun écrasement forcé.

La reprise concerne le texte admissible des conversations, les projets et la mémoire active avec provenance. Un fil scellé reçoit une suite distincte. Un oubli empêche la réimportation du souvenir. Les historiques d’effets, règles, approbations, tâches et missions restent des aperçus suspendus. Les pièces jointes de la V1 restent dans la sauvegarde source. Les droits, les secrets, les connecteurs et les identités de canaux exigent une reprise séparée. Ne jamais utiliser un aperçu pour autoriser ou rejouer une action.

## Remplacer une ancienne V2

Vérifier versions, agents, empreintes, identité du bot, curseurs, files, reçus et connecteurs. [Sauvegarder et vérifier une restauration](ROLLBACK.md). Conserver hors exécution les définitions launchd, les anciens binaires et la configuration privée. Préparer les moteurs optionnels et vérifier `bin/penelope-admin service check`. Une empreinte réseau différente interdit le démarrage du profil complet. Garder le daemon attesté jusqu’à validation de son remplaçant.

Remplacer séparément moniteur, surface, moteurs, pont et agent de connexion. Attendre la fin des opérations, décharger chaque ancien job, vérifier la libération de son port puis contrôler le remplaçant. Valider la projection, les permissions et la fraîcheur du sondage. Ne jamais lancer deux consommateurs. Ne retirer les anciens scripts qu’après contrôle des chemins, des liens, des processus et des redémarrages. Conserver V1 désactivée.
