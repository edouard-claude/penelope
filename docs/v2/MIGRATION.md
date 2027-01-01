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

Avant la bascule, vérifier le rapport JSON sur la sortie d’erreur. Pour les tâches actives, les connecteurs non désactivés et les règles non révoquées, `missing` et `extra` comptent les différences d’identifiants. `changed` compte les définitions différentes à identifiant constant. Un simple changement de sérialisation peut modifier cette empreinte.

L’inventaire `workspace` compare les chemins relatifs des fichiers ordinaires sans lire leur contenu. Un compteur `source_skipped` ou `target_skipped` non nul signale un inventaire incomplet (lien, entrée inaccessible ou spéciale, limite de 100 000 entrées atteinte). Le rapport ne révèle aucun chemin.

Chaque entrée de `checks` identifie la tâche par empreinte. Examiner les motifs de `blockers`, notamment le connecteur d’un déclencheur MCP et la liaison du fichier `etat`. Les états `missing_or_unreadable`, `redirected_or_special` et `outside_workspace` nécessitent une vérification locale. Corriger puis répéter la simulation. Vérifier séparément les dépendances implicites des consignes et l’équivalence fonctionnelle des autorisations.

Sur le MBP actif, seul le connecteur explicitement autorisé dans `sandbox.allow_keychain_for` reçoit le répertoire du compte macOS comme HOME par défaut. Les autres processus gardent le répertoire isolé. Vérifier Mailbridge avec une lecture de l’état des boîtes dans la session graphique qui possède le trousseau.

## Remplacer une ancienne V2

Vérifier versions, agents, empreintes, identité du bot, curseurs, files, reçus et connecteurs. [Sauvegarder et vérifier une restauration](ROLLBACK.md). Conserver hors exécution les définitions launchd, les anciens binaires et la configuration privée. Préparer les moteurs optionnels et vérifier `bin/penelope-admin service check`. Une empreinte réseau différente interdit le démarrage du profil complet. Garder le daemon attesté jusqu’à validation de son remplaçant.

Remplacer séparément moniteur, surface, moteurs, pont et agent de connexion. Attendre la fin des opérations, décharger chaque ancien job, vérifier la libération de son port puis contrôler le remplaçant. Valider la projection, les permissions et la fraîcheur du sondage. Ne jamais lancer deux consommateurs. Ne retirer les anciens scripts qu’après contrôle des chemins, des liens, des processus et des redémarrages. Conserver V1 désactivée.
