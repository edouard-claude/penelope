# Migration du profil local V2

## Import passif sélectif

Conserver la source V1, sa sauvegarde et ses clés. Fermer les clients et arrêter les services de la cible passive avant de travailler dans `~/.local/penelope-v2`. Ne pas ouvrir la base V1 directement avec V2. Le lanceur `migration` confine les écritures hors de la source.

1. Comparer `./migration inventory` et `./migration simulate`. Sélectionner les mêmes groupes à chaque étape avec `--groups chat,memory,history`. Examiner tout conflit avant de poursuivre.
2. Après validation, `./migration import` sauvegarde la cible avant écriture. Conserver le chemin imprimé et vérifier la [restauration sur copie](ROLLBACK.md).
3. Contrôler avec `./migration check` avant bascule. Une différence impose un rapprochement. L’historique importé ne vaut ni acquittement ni autorisation de relance.

## Contrôle d’une reprise active

Le [transfert Telegram](TELEGRAM.md) et la reprise des tâches sont des opérations séparées, réservées au profil d’exploitation compatible. Le lanceur vérifie des noms de services, des exceptions de confinement et des contrats de connecteurs précis. Ne pas reproduire ces exceptions sur une autre machine pour satisfaire le contrôle.

La copie passive des historiques laisse les effets suspendus. Après autorisation du transfert actif, arrêt de V1 et reprise du canal, des connecteurs, du coffre et des tâches, exécuter `./migration complete` dans le dossier d’installation privé V2. Sur un profil déjà repris, cette commande vérifie la reprise sans rejouer le transfert. `./migration check` et `./migration audit` contrôlent le profil actif. Une sortie 2 signale une dépendance CLI non validée. Une exception signale une vérification impossible ou un conflit. Conserver la liste des écarts même si les contrôles passent.

Avant une reprise, utiliser `credentials.py --personal` dans la session graphique autorisée pour les secrets personnels et CI en complément des connecteurs. Les clés déjà présentes sont conservées. Les références des services propres au profil, du canal, du stockage distant et des services désactivés sont traitées séparément. Ne jamais copier les valeurs dans un fichier de configuration. La V2 exige son propre fournisseur de sauvegarde.

Le script `preserve.py` conserve une image chiffrée de la source arrêtée dans `backups/heritage`. Garder aussi la clé maître V2. Les fichiers ordinaires sont vérifiés par empreinte. Les liens sont décrits sans être suivis. La copie SQLite intègre le WAL par l’API de sauvegarde et passe le contrôle d’intégrité. Les exécutions passées, les messages techniques et les données retirées restent consultables hors exécution dans la copie. Ne jamais restaurer une ancienne file d’envoi sur un consommateur actif.

Le rapprochement refuse une table ou une racine inconnue, un conflit de compétence, un secret non classé ou une tâche qui change de destination. Il compare la portée et les arguments des autorisations, les sessions des deux côtés et les contrats MCP. Une autorisation révoquée ou liée à un autre fil ne se réactive pas. Les droits de publication exclus du transfert restent inactifs. Les changements de contrat attendent une nouvelle décision. Le moteur de workflows V1 a été retiré de V2. Ses définitions sont conservées, sans lancement.

Le profil initial garde le shell fermé. La reprise des autorisations active le profil workspace-write. Le passage au compte macOS nécessite l’accord du propriétaire, un binaire signé et vérifié avec filtrage réseau et un profil local explicite. La commande de déploiement est `python3.14 -B finish.py account CHEMIN_ABSOLU_DU_BINAIRE SHA256_VALIDÉ` depuis le dossier privé des scripts préparés. Elle sauvegarde le lanceur, la configuration et le binaire avant l’arrêt. Dans cette recette, seul le shell local reçoit le dossier personnel. Le profil full donne un large accès aux fichiers et au trousseau. La V1, la clé maître et plusieurs répertoires internes restent protégés. Le contrôle par empreinte refuse un remplacement de binaire non validé. Pour une mise à jour, valider à nouveau le filtrage avant de modifier l’empreinte.

Les commandes `gh` et `glab` sont testées en lecture dans la session graphique, avec le profil réseau approuvé. La sonde utilise la route Tailscale privée si elle est configurée dans `telegram/cli-route.json`. Ce fichier contient l’hôte GitLab, le nœud et le chemin de la socket. Aucune de ces valeurs ne figure dans la revue. Une vérification depuis SSH seul peut échouer faute d’accès au trousseau. Vérifier d’abord la session graphique avant de redemander une autorisation Cloudflare.

## Sessions et autorisations

Une session WhatsApp sur volume chiffré doit rester exclusive. Conserver séparément le volume et la clé maître. Un transfert à froid exige une source arrêtée et une copie SQLite incluant le WAL. Une réassociation peut être nécessaire au retour. Ne jamais faire tourner deux consommateurs.

Pour OAuth, vérifier portée, durée et renouvellement. Une référence durable exige une validation explicite. Une référence expirée sans renouvellement reste exclue. Ne jamais transmettre de valeur de secret dans le chat.
