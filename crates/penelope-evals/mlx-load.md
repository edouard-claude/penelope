# Mesurer la charge de MLX sur le Mac

Le banc `mlx-load-1` compare le chat et une mission, seuls puis
ensemble sur le même Core et le même serveur local. Chaque essai part d'une base
jetable. Le routage reste en `local_only`. Les seuls outils accessibles au modèle
sont la lecture simulée du cas MCP et la description d’outil de la mission.

## Préparation

À la racine, compiler une fois puis exécuter les contrôles hors réseau. Le chemin
affiché par Cargo après `Executable tests/mlx_load.rs` est le binaire à conserver.

```bash
cargo test -p penelope-evals --test mlx_load --no-run
cargo test -p penelope-evals --test mlx_load
```

Terminer les compilations et arrêter les autres charges avant les mesures. Dans
un terminal séparé, démarrer MLX avec un modèle déjà en cache. Conserver la
commande, la version de MLX, la quantification et les limites configurées avec
le relevé. Aucune fenêtre de contexte n'est déduite d'une estimation du client.

```bash
mlx_lm.server --model mlx-community/Qwen3.5-9B-4bit --port 8080 --max-tokens 4096
```

## Essais

Renseigner le chemin du binaire précompilé. `PENELOPE_MLX_PORT` vaut 8080 par
défaut. `PENELOPE_MLX_REVISION` est facultative et doit désigner la révision
exacte du modèle lorsqu'elle est connue. Comparer le nom du modèle à la réponse
de `curl -fsS http://127.0.0.1:8080/v1/models` sur le port choisi. Certains
serveurs MLX exigent l'identifiant exact du snapshot local après `local:`.
Un identifiant court peut alors produire `request_error` sans premier jeton.
Le relevé contient cet identifiant. Masquer le chemin personnel avant partage.

```bash
export PENELOPE_LIVE_LOCAL_MODEL=local:mlx-community/Qwen3.5-9B-4bit
export PENELOPE_MLX_REPEAT=4
BANC="target/debug/deps/mlx_load-<empreinte>"
PENELOPE_MLX_CASE=calcul PENELOPE_MLX_MODE=chat PENELOPE_MLX_START=cold \
  "$BANC" --ignored --exact compare_local_load --nocapture
```

Pour chaque couple de scénario et de mode, redémarrer le serveur avant la
première requête et rejouer cette commande. La première mesure à froid suppose
que le cache de préfixes du serveur est vide. Les trois suivantes réutilisent
le serveur. Répéter la série complète au moins trois fois, en variant l'ordre
des modes. Le banc ne vide aucun cache système. L'étiquette `cold` est déclarée
par l'opérateur. Vérifier les jetons servis depuis le cache dans les résultats.

| Variable | Valeurs |
| --- | --- |
| `PENELOPE_MLX_CASE` | `calcul`, `mcp`, `code`, `all`, ou `mcp_code` sur demande |
| `PENELOPE_MLX_MODE` | `chat`, `mission`, `concurrent`, `all` |
| `PENELOPE_MLX_START` | `cold`, `warm`, `unknown` |
| `PENELOPE_MLX_REPEAT` | De 2 à 100 passages par couple |

Sans filtre, les neuf couples se suivent. Seul le premier passage bénéficie
de l'étiquette de départ. Le premier passage de chaque autre couple a un état
de cache inconnu. Les passages répétés portent `warm`.

Le scénario supplémentaire `mcp_code` demande une fonction Rust qui restitue une valeur aléatoire après une seule lecture. Le banc compare le texte sans l’exécuter. `last_progress` indique le dernier fragment utile de chaque requête, avant la fin du flux.

Pour la recette des tâches planifiées, lancer `"$BANC" --ignored --exact morning::live_morning --nocapture`. Le banc prépare quatre tâches synthétiques dans une base jetable, déclenche l’ordonnanceur, puis traite le tri et la veille tech en série, la veille générale et les agendas en parallèle. Il contrôle la réponse, la lecture unique et l’événement final de chaque session. Les mesures sur la sortie d’erreur ne contiennent ni consigne ni réponse. Ce test ne contacte aucune boîte réelle.

## Lecture du relevé

Chaque invocation produit un fichier distinct `target/mlx-*.jsonl`. Une ligne
regroupe un essai et ses deux résultats en mode concurrent. Les horloges
démarrent après la préparation de la session et du run. Les durées sont en
millisecondes. Chaque branche dispose de 1 800 secondes au plus.

- `first_token_ms` mesure le délai au premier fragment non vide de texte ou
  de raisonnement, ou au premier appel d'outil complet. Le préremplissage
  et les en-têtes sont exclus. Le délai par appel part de son propre départ.
- `attempts` compte les appels au fournisseur, reprises comprises. Chaque
  entrée de `calls` conserve le modèle demandé, les paramètres explicites,
  la durée, la fin et les jetons reçus, dont `usage.cached`. Les valeurs
  absentes restent nulles. Le banc ne conserve aucun texte produit.
- `transport_ok` exige un flux terminé sans erreur pour chaque appel.
  `finish` indique l'issue du chat ou du run. Une réponse fausse peut avoir
  un transport réussi. `correct` vérifie séparément le résultat fonctionnel.
- `calcul` attend `391 Iris`. `mcp` attend une lecture réussie et la valeur
  synthétique tirée au sort à chaque essai. `code` demande un programme
  arithmétique en notation polonaise inversée de 64 jetons au plus. Une
  machine à pile bornée le compare à une référence indépendante sur 101 303
  couples montant-remise, sans interpréteur externe.
- `memory_before` et `memory_after` donnent la pression mémoire, le swap et
  la RAM du Mac quand le système les expose. Ces deux points ignorent les
  pics éventuels en cours d'essai.

Comparer par corpus, modèle, révision, scénario, phase, mode et rôle. Donner les
effectifs, les deux taux sur tous les essais et la médiane des durées en
signalant les expirations et les valeurs manquantes séparément. La concurrence
se mesure en comparant chaque rôle à son témoin isolé.

## Relevé du 1er janvier 2027 (#548, #551, #562)

MacBook Air M2, 24 Gio, modèle local Qwen3.5-9B-heretic-v2-mlx-4Bit
(`81f59dd`). Le serveur local avec outils est resté chargé. Le profil V2
passif installé sur ce poste ne proposait ni appels MCP ni comptage de
jetons. Aucun changement de service ni copie de secret.

Un passage synthétique de `morning::live_morning` par version, avec le même
banc appliqué à la 2.0.0 (`1270959a`) puis à la 2.0.1. Les quatre réponses
attendues et les quatre événements `completed` sont présents à chaque passage.
Deux requêtes modèle et une lecture MCP par tâche. Les deux dernières tâches
s’exécutent en parallèle.

| Durée du tour en ms | 2.0.0 | 2.0.1 |
| --- | ---: | ---: |
| Tri des e-mails | 13 079 | 13 695 |
| Veille tech | 14 085 | 13 980 |
| Veille générale | 25 280 | 24 331 |
| Agendas | 30 736 | 29 566 |

Sur 22 échantillons système par passage, charge CPU moyenne de 30,3 % puis
29,8 % (`top`), occupation GPU de 94,0 % puis 97,4 % (`ioreg`). Pression
mémoire de niveau 1 à la fin de chaque tâche. Entre le premier et le dernier
échantillon de `vm_stat`, 3,58 puis 7,42 Mio relus depuis le swap et aucune
écriture. Ces mesures incluent les autres processus du Mac. Un seul passage
ne permet pas de classer les versions.

Sur deux passages de `mcp_code` en mode concurrent, les quatre tours ont
rendu le code attendu avec une lecture chacun. Dernier fragment `delta`,
fin du modèle `stop`, issue du tour `answered`. Les arrêts à 300, 180 et
1 800 s sont testés avec une horloge simulée.

La commande de diagnostic du compagnon a reçu une réponse valide en
10,9 s au repos et 16,7 s sous charge. L’affichage final dans l’application
installée reste à confirmer. La reprise après accord est testée hors ligne.
Restent la recette sur le MBP M1 Pro 32 Go et le contrôle du trousseau
depuis le profil migré.

## Relevé du 2 janvier 2027 sur le MacBook Pro (#548, #551, #562)

Pour partager le créneau du serveur MLX avec le daemon actif, définir
`PENELOPE_LIVE_MLX_LOCK_DIR` avec le chemin absolu du répertoire contenant
`mlx-0.lock`. Le banc utilise une base jetable et un seul créneau local.

Sur le M1 Pro 32 Gio, le test `scheduled_mlx_batch` du binaire `v2_mlx` a
utilisé Qwen3.5-9B-4bit, quatre requêtes et aucun appel d’outil par passage.
Les deux dernières tâches démarrent ensemble. Les quatre réponses sont
correctes à chaque passage. La durée du groupe est celle du dernier retour.

| Mesure | 2.0.2 | 2.0.3 en qualification |
| --- | ---: | ---: |
| Tri en ms | 33 355 | 33 576 |
| Veille tech en ms | 1 392 | 1 399 |
| Veille générale en ms | 1 370 | 1 396 |
| Agendas en ms | 2 681 | 2 711 |
| Total en ms | 37 428 | 37 686 |
| CPU moyen cumulé des processus en % | 34,67 | 38,80 |
| GPU moyen en % | 98,71 | 99,00 |
| Pression mémoire | 1 | 1 |
| Swap lu en Kio | 0 | 64 |
| Swap écrit en Kio | 0 | 0 |

Sept échantillons système par passage, espacés de six secondes. La charge
CPU est la somme des pourcentages de `ps`, avec 100 % par cœur. Le GPU
vient de `ioreg`, la pression mémoire de `sysctl` et les transferts de
`vm_stat` avec des pages de 16 Kio. Les temps proches sur un seul passage
ne permettent pas de conclure à un gain de vitesse.

Le test distinct `atelier_mlx_stream` a terminé en 44 085 ms avec une seule
lecture MCP, une dernière phase `Writing` et une issue `answered`. L’Atelier
a affiché 94 contrôles en 18,5 s au repos et 50,1 s sous charge MLX.
Les quatre comptes IMAP ont répondu en lecture seule dans la session
graphique du Mac. Ces essais ne valident pas les livrables des tâches
de production.

Le second parcours `morning::live_morning` ajoute une lecture MCP par
tâche. Chaque tâche a rendu la valeur attendue après deux appels au modèle
et a émis `schedule.progress=completed`. Le tri a pris 10 040 ms, la veille
tech 3 378 ms, la veille générale 5 992 ms et les agendas 7 256 ms.
La reprise d’une approbation synthétique après redémarrage a été vérifiée
séparément avec `scheduled_approval_resumes_the_original_contract_once_after_recovery`.
Les deux essais graphiques avec validation stricte de la réponse RPC ont
affiché 93 contrôles en 6,6 s au repos et 6,8 s sous charge. Le daemon a
changé entre les deux séries de mesures graphiques.
