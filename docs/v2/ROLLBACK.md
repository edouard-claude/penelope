# Retour arrière et sauvegardes

Depuis le répertoire privé de la V2, choisir un nom d’archive inédit. Conserver la clé séparément. La copie inclut les fichiers admissibles, la base SQLite et le registre du compagnon. Les journaux, caches, états volatils, volumes privés et exclusions du profil ne sont pas inclus. Préserver séparément le trousseau, les volumes, les agents, les exécutables et les fichiers de contrôle.

```sh
r="$HOME/.penelope-v2-local"
a="$PWD/bin/penelope-admin"
snap="$PWD/backups/profil.enc"
"$a" backup "$r" "$snap" --key "$PWD/master"
"$a" verify "$snap" --key "$PWD/master"
"$a" restore "$snap" --key "$PWD/master"
```

La restauration produit un répertoire privé neuf et ne lance rien. Vérifier son intégrité et ses compteurs. Après une écriture concurrente refusée, refaire une sauvegarde en période calme. Pour annuler un import passif, arrêter les services, préserver la cible actuelle, mettre la copie validée à sa place et réexaminer les autorisations avant démarrage.

Sur un profil actif, préférer restaurer les exécutables et agents V2 précédents en gardant les données courantes. Suspendre l’entrée, vérifier les opérations en cours, fermer le QR et les clients. Décharger uniquement le job concerné, attendre la disparition du processus, remettre ses fichiers vérifiés et le recharger une seule fois. Contrôler le port, les curseurs, la file de sortie et les reçus. Une ancienne base ne doit jamais provoquer un rejeu. Ne pas réactiver V1.
