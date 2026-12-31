# Retour immédiat et sauvegardes

## Sauvegarde nocturne du MBP actif

Le profil V2 du MBP sauvegarde chaque nuit à 4 h, heure de La Réunion, dans `~/.local/penelope-v2/backups/nightly`. Il utilise le fournisseur local `dir`. La rotation native conserve sept sauvegardes quotidiennes, quatre hebdomadaires et douze mensuelles. La sauvegarde locale reste exposée à la perte du disque. Le stockage S3 de V1 n’est pas modifié.

La phrase de sauvegarde V2 est conservée dans le trousseau de session sous le service `local.penelope.v2.backup`, compte `penelope-v2`, et dans le coffre chiffré du daemon. Ne jamais l’afficher dans une conversation ou un journal. Chaque sauvegarde réussie contrôle le déchiffrement, la présence de la base, du manifeste et du coffre, puis vérifie l’empreinte du fichier copié. L’archive et son manifeste restent privés sur le MBP.

Le motif exact `mcp-data/<chemin>/**` dans `backup.exclude` laisse l’arborescence désignée hors du calcul d’espace, des fichiers temporaires et de l’archive. Le manifeste signale cette exclusion. Les règles Git du workspace ne s’appliquent pas aux autres données MCP. Le volume chiffré WhatsApp reste séparé, à conserver avec la clé maître V2. Une restauration de la seule archive nocturne ne rétablit pas la session WhatsApp.

Pour le retour à V1 sur le MBP, consulter TELEGRAM.md. Les instructions suivantes concernent la coexistence passive.

## Profil passif

Fermer le QR, arrêter les sessions vocales, quitter l’auxiliaire Voix et Pénélope V2. Exécuter `~/.local/penelope-v2/service.py disable`. Contrôler les quatre lignes à zéro via `status`. Continuer dans la V1 déjà opérationnelle. Ne pas modifier launchd, les fichiers, le trousseau ou les comptes V1.

## Sauvegarde et répétition sur copie

```sh
b="$HOME/.local/penelope-v2"
"$b/service.py" stop
snap=$("$b/migration" backup)
"$b/migration" verify --backup "$snap"
"$b/migration" restore --backup "$snap"
```

restore crée et vérifie un autre répertoire privé sous `$b/backups`. Le profil courant reste en place. Le manifeste local couvre les fichiers et la base SQLite sauvegardée via backup. Les caches, verrous, jetons d’exécution, répertoires state et logs sont exclus. Le journal de réception du compagnon est copié services fermés. Conserver séparément la clé locale master, indispensable aux secrets éventuels. Ces sauvegardes privées ne sont pas chiffrées par le script. Aucune copie hors machine.

## Annuler un import

Reprendre pour snap le chemin de la sauvegarde automatique imprimé **avant l’import concerné**. Pour le premier import de cette machine, il s’agit du premier snapshot de la série. Vérifier la date et le manifeste. Mettre de côté le travail intervenu entre-temps. Avec les clients fermés et les services V2 arrêtés, lancer

```sh
"$b/migration" verify --backup "$snap"
"$b/migration" rollback --backup "$snap"
"$b/service.py" start
"$b/bin/penelope-v2" --home "$HOME/.penelope-v2-local" history verify --json
```

Le rollback remplace le profil V2 complet par deux renommages sur le même volume. Il conserve le profil précédent sous before-rollback-* et rétablit son nom si le second renommage lève une erreur. En cas de coupure entre renommages et de racine absente, ne rien initialiser. Services arrêtés, vérifier quelle copie contient le profil précédent et lui rendre le nom `~/.penelope-v2-local`. Ne pas réactiver de tâche sur la seule foi d’une sauvegarde.
