# 0027. Les sources externes restent pertinentes après la réponse finale

Décision du 29 décembre 2026 pour le §6.5 et les issues #541 à #543.

## Périmètre

Le modèle peut encore voir une page après avoir rendu sa réponse. La garde de
`penelope_vault::turn_trust` distingue désormais deux périmètres. Les sources
externes concernent la session. Seuls les messages du propriétaire depuis la
dernière réponse finale peuvent justifier une nouvelle écriture en son nom.
`mem_remember`, `mem_note` et la revue automatique consultent le même historique.
La revue utilise le message du tour qu'elle relit, même si le propriétaire en a
commencé un autre.

Le droit de lire un chemin ne prouve rien sur l'auteur du fichier. Les outils
`fs_read` et `fs_search` traitent donc le texte brut comme tiers, y compris une
lecture partielle, distante ou via `tool_call`. Cela vaut aussi pour un fichier
importé, d'origine inconnue ou situé dans un workspace approuvé. Le modèle reçoit
un texte encadré et peut le résumer. La garde reconnaît aussi le nom de l'outil
quand la réduction du résultat a retiré le cadre. Pour un document de confiance
ingéré comme tel, `mem_get` peut s'appuyer sur sa provenance dans l'index. Une
relecture brute du fichier ne bénéficie pas de cette preuve.

## Durée et confirmation

La garde lit les 200 dernières entrées du transcript persistant de la session,
y compris les entrées couvertes par un résumé. Une réponse finale, une compaction
et un redémarrage ne lèvent donc pas la protection. Au-delà de 200 entrées,
la garde signale un historique tronqué et exige aussi une confirmation. Une
nouvelle session sans reprise d'historique repart sans ces sources. Un retour
arrière retire les entrées coupées du transcript consulté.

Dans une session exposée, la phrase du propriétaire doit reprendre le fait à
retenir. Par exemple, « Oui, retiens que le bureau ferme à 17 h. » confirme
« le bureau ferme à 17 h », sans autoriser « le bureau ferme à 18 h ». Un simple
« oui » ne désigne aucun fait. La comparaison conserve l'ordre, les nombres, les
négations et les adresses. Elle tolère la formule de mémorisation, les espaces,
le point final et la reprise de « nos réunions » par « les réunions ». La
commande explicite `/retiens` reste disponible. Dans une session sans source
externe, les déductions de l'agent et le rapprochement de phrases de #245 restent
possibles. Une citation sans rapport avec le texte ne suffit plus.

## Consolidation

Sans cette preuve, `mem_remember` refuse l'écriture. `mem_note` conserve le
candidat avec son origine `untrusted`, la liste des outils en `source_ref` et
l'état `question`. La commande `penelope mem candidates` permet au propriétaire
de l'examiner. Le candidat ne passe ni au journal de mémoire, ni au tri du rêve,
ni au rappel automatique. Redicter le fait crée une écriture distincte. La
proposition initiale conserve son origine. Les anciens candidats marqués externes
sont groupés à part avant dédoublonnage. Aucun groupe mêlant les deux niveaux
de confiance ne peut passer au tri.

Cette évolution ne reconstitue pas la provenance des entrées déjà promues.
