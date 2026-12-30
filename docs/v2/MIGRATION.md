# Import V1 en coexistence

Travailler depuis le compte propriétaire. Fermer le QR, les interfaces V2 et la voix avant toute écriture. La V1 reste en service. Le script migration du dossier installé confine la lecture de la source avec sandbox-exec. Il refuse un schéma inattendu, les liens du profil cible et les sockets actifs. Ne jamais utiliser une copie brute de la base ouverte.

```sh
b="$HOME/.local/penelope-v2"
"$b/migration" inventory
"$b/service.py" stop
"$b/migration" simulate --groups chat,memory,history
```

Lire les compteurs, notamment removed et conflicts. En cas de conflit, isoler le groupe et examiner les deux versions localement. Le relevé de simulation est recalculé à chaque appel, car la V1 continue d’évoluer. Pour appliquer les groupes choisis, puis comparer à nouveau et rouvrir le profil, exécuter successivement

```sh
"$b/migration" import --groups chat,memory,history
"$b/migration" check --groups chat,memory,history
"$b/service.py" start
"$b/bin/penelope-v2" --home "$HOME/.penelope-v2-local" history verify --json
```

Le code 2 de check indique un écart à examiner. Après interruption, vérifier le profil et reprendre par simulate. Les opérations import et check servent aussi au différentiel. Le contrôle des journaux se fait après redémarrage. Ne jamais lancer un second import en parallèle.

## Contrat des données

Sources SQLite 0032 ou 0033, cible 0038. SQLite ouvre la source en mode ro avec query_only et produit un instantané en mémoire par backup, WAL compris. integrity_check et foreign_key_check doivent passer. Les préférences TOML sont lues séparément. Le SQL additionnel de scripts/v2/import.sql et les données sont appliqués dans une même transaction après sauvegarde vérifiée. La table v1_import associe identifiant source empreinté, schéma, empreintes de départ et d’arrivée, cible et horodatage. Les migrations du daemon restent inchangées.

| Groupe | Destination et règle |
|---|---|
| chat | Fils avec parent, état, dates et blocs de texte utilisateur ou assistant. Exclusion du contenu compacté, purgé, technique ou suspect. Les topics deviennent des références non routables. |
| memory | Entrées actives générales avec provenance, non retirées et non remplacées. Observations externes de confiance 40, datées, scope propriétaire et recherche lexicale. Pas de promotion automatique en décision. |
| history | Préférences filtrées et métadonnées des règles, tâches, missions, connecteurs, compétences, effets, runs et approbations. Dans v1_preview, deux contraintes SQL imposent owner=v1 et suspended=1. Aucun secret ni corps de compétence à exécuter. |

Un arrêt global de l’autonomie accompagne l’import. Le registre de prévisualisation ne peut ni réarmer une tâche ni valider un reçu. Pour les tâches filtrées, redacted_schedules indique combien de spécifications et de cibles ont été remplacées par leurs empreintes. Toute activation requiert une revue de la définition d’origine, de ses accès et des derniers reçus. Les entrées historiques restent des traces, y compris si la source évolue. Une tâche absente de l’inventaire final ne doit jamais être activée.

Les modifications V2 concurrentes et les disparitions ambiguës produisent un conflit. Les corrections et retraits compatibles sont réconciliés sur la copie importée. Le journal scellé reste immuable. Les nouveaux messages passent alors par une continuation liée, une purge ultérieure touchant le préfixe exige un oubli explicite côté V2. Suspendre l’usage des fils concernés jusqu’à résolution. Ne pas recopier manuellement les anciennes notes pour contourner ces règles.

## Portée

Ce chemin est spécialisé pour les profils inventoriés. Les rattachements historiques session.project sont repris sur les fils chat. Chaque nom distinct alimente le registre de projets. Un nom ou un titre commun ne donne aucun droit de partage. La mémoire sourcée de chaque fil rattaché reste dans son périmètre legacy jusqu’à rapprochement explicite. Changer le rattachement ne transfère pas ces observations automatiquement. Les entrées dotées d’un champ projet indépendant et les documents sans preuve de provenance ou de conservation ne sont pas convertis. Un autre Mac avec ces données nécessite son propre rapprochement avant bascule. Les règles de filtrage textuel sont prudentes et ne prouvent pas l’absence de tout secret en langage libre. Les données importées restent privées sur ce Mac. Aucune reconstruction distante, aucun vecteur repris.

## Reprise après transfert exclusif du MBP

Les étapes suivantes concernent uniquement la bascule du MBP de décembre 2026, déjà réalisée. L’import de coexistence reste séparé. Le contrôle d’exclusivité exige une V1 désactivée et déchargée. Les scripts de reprise sont spécifiques à cet inventaire. Ils refusent une deuxième activation et les conflits avec les tables V2 déjà peuplées.

Le programme credentials.py s’exécute une fois dans la session macOS du propriétaire. Il lit les seules références de connecteurs, laisse les jetons d’accès temporaires dans le trousseau V1 et transfère les valeurs durables au coffre chiffré V2 par la socket privée. Lorsque le fournisseur refuse le renouvellement, il faut réautoriser le compte. Un renouvellement réussi peut invalider un ancien jeton de renouvellement V1.

La simulation trial.py utilise une copie SQLite et un répertoire privé éphémère. Le module port.py rapproche les destinations par compte et sujet. Il exige une correspondance unique. Les sessions fermées perdent leurs droits. Les permissions automatiques sont limitées aux lectures, contrôlées avant la reprise contre le catalogue redécouvert. Les flux restent archivés. Les changements de fiches projet déjà effectués dans V2 ont priorité. Le dossier data/migration/conflits conserve les versions divergentes de V1.

Pour la bascule, cutover.py vérifie la signature, les empreintes et l’absence de travail en cours, puis arrête les services concernés. Une sauvegarde vérifiée sert à créer un nouveau profil. La copie précédente reste disponible sur le MBP. Si le démarrage échoue pendant cette étape, le profil antérieur est rétabli. Les identifiants de déduplication sont conservés. Les tâches restent en pause pendant les contrôles du bot et des connecteurs.

Le daemon actif utilise les protections natives de Pénélope pour ses sous-processus. macOS refuse un second confinement Seatbelt dans un processus déjà confiné. Les chemins privés et la V1 sont exclus des lectures autorisées aux outils confinés. Mailbridge garde son accès au trousseau et SafariDriver son exception de profil complet. Les définitions MCP sont vérifiées au démarrage avec le manifeste privé du MBP. Les modifications des définitions nécessitent une nouvelle vérification du manifeste.

Après vérification, resume.py retire uniquement la suspension globale créée par l’import identifié et réactive les tâches dans une transaction. Le planificateur recalcule les occurrences futures depuis leur fuseau. Il ne reçoit aucune demande d’exécution immédiate. Contrôler les échéances et la liste des serveurs après démarrage. La reprise de V1 est documentée dans TELEGRAM.md.
