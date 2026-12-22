# Reproduire les interruptions du moteur

La suite `resilience` reconstruit les services sur le même dossier. La suite Unix
`crash_process` tue aussi un processus enfant par `SIGKILL`. Elle utilise un dossier
temporaire par point, une horloge de test, un fournisseur simulé et un registre
d’envois distinct de SQLite. Le parent attend un signal de l’enfant à la frontière
demandée, le tue puis ouvre deux fois la base. Le délai de 60 secondes sert uniquement
à signaler un blocage. Ce test ne mesure pas la durabilité après perte électrique.

```sh
cargo test -p penelope-evals --test resilience --test crash_process
PENELOPE_CRASH_POINT=8 cargo test -p penelope-evals --test crash_process kill_at_commit_boundaries -- --nocapture
```

L’annulation entre l’écriture des appels d’outils et leur exécution se teste dans
la boucle elle-même. Le transcript déclenche l’arrêt à l’écriture, sans minuterie.
Le tour suivant doit retrouver les appels clos et ne rien exécuter.

```sh
cargo test -p penelope-agent cancellation_after_recording_calls
```

| Point | Dernière opération avant l’arrêt |
|---|---|
| 0, 1, 2 | Mise en file, bail, réponse du fournisseur |
| 3, 4 | Clôture et réservation de suite, puis compteur et tour suivant |
| 5, 6 | Planification de l’effet puis création du job |
| 7, 8, 9 | Passage en vol, envoi enregistré hors SQLite, résultat confirmé |
| 10, 11 | Création du run puis transition avec journal |
| 12 | Écriture dans une transaction encore ouverte |
| 13 | Coût illisible avant consommation de la suite |
| 14 | Demande de décision déjà créée après un envoi incertain |
| 15 | Vérification exécutée, transaction du verdict refusée |

Aux points 7 et 8, vérifier une seule demande de décision malgré deux reprises.
Le registre externe distingue un envoi effectif d’une intention. Le témoin négatif
présente deux lignes pour un seul envoi attendu. Le point 13 exige une attente
explicite sans nouvelle dépense.

## Campagne générée hors réseau

La CI ordinaire exécute les points Unix et 48 séquences du ledger en SQLite mémoire.
Les séquences font varier les effets, leur idempotence, leur avancement et le nombre
de reprises. Elles ne lancent aucun enfant. Pour reproduire un échec, utiliser la
graine indiquée avec une seule séquence.

```sh
PENELOPE_CRASH_SEED=503 PENELOPE_CRASH_CASES=10000 cargo test -p penelope-evals --test crash_process seeded_ledger_restarts -- --nocapture
PENELOPE_CRASH_SEED=503 PENELOPE_CRASH_CASES=1 cargo test -p penelope-evals --test crash_process seeded_ledger_restarts -- --nocapture
```
