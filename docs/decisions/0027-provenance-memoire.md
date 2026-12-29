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

La garde parcourt par pages tout le transcript persistant de la session, y compris
les entrées couvertes par un résumé. SQLite cherche les cadres dans les résultats
d'outils sans en rendre le texte. Une réponse finale, une compaction et un
redémarrage ne lèvent donc pas la protection, et la longueur d'une session réutilisée
ne l'expose pas à elle seule. Un « historique tronqué » ne signale plus qu'une lecture
en échec : rien ne prouve alors l'absence de tiers ni la parole du propriétaire, et
aucune écriture directe ne passe. Une nouvelle session sans reprise d'historique ni de
notes repart sans ces sources. Un retour arrière retire les entrées coupées du
transcript consulté.

Dans une session exposée, la phrase du propriétaire doit reprendre le fait à
retenir. Par exemple, « Oui, retiens que le bureau ferme à 17 h. » confirme « le
bureau ferme à 17 h », sans autoriser « le bureau ferme à 18 h ». Un simple « oui »
ne désigne aucun fait. La comparaison conserve l'ordre, les nombres, les négations
et les adresses. Elle tolère la formule de mémorisation (« retiens que », « note :
», « souviens-toi que », « n'oublie pas que », « je confirme que »), la casse de la
première lettre, les espaces, la forme de l'apostrophe, le point final, la reprise
de « nos réunions » par « les réunions » et celle de « je préfère » par « Préfère ».
La négation de « n'oublie pas que » porte sur l'oubli, jamais sur le fait. La
commande explicite `/retiens` reste disponible. Dans une session sans source
externe, les déductions de l'agent et le rapprochement de phrases de #245 restent
possibles. Une citation sans rapport avec le texte ne suffit plus.

## Notes de session

`session_notes` écrit dans le vault des décisions que le rêve récolte. Leur provenance
est notée en base au moment de l'écriture, ligne à ligne, dans la fiche
`notes.provenance.<session>` que l'agent ne peut pas écrire. Une ligne déjà connue garde
la sienne quand la section est réécrite. Seule la parole du propriétaire lève une source
externe. `/fork` et la reprise de notes copient la fiche avec le fichier. La session
d'arrivée est exposée aux mêmes sources, puisque ces notes entrent dans chacun de ses
prompts, même si la ligne est effacée ensuite.

À la récolte, une décision externe devient un candidat `untrusted` à l'état `question`,
comme avec `mem_note`. Une ligne sans fiche (note antérieure à cette décision, fichier
modifié à la main) ou une fiche illisible reçoit le même traitement, sous la source
« notes de provenance inconnue ». Les décisions déjà récoltées ne le sont pas de nouveau.

## Sous-agents et workflows

Un sous-agent parle dans une conversation en mémoire et les étapes d'un workflow se
passent leurs sorties sans transcript. L'exécuteur d'outils retient donc lui-même les
sources externes qu'il a lues et les ajoute à celles de la session. Le résultat d'un
sous-agent exposé est encadré, ce qui expose le parent qui le lit.

Dans un run, l'exposition est notée en base (`wf.external.<run>`) avant la sortie de
l'étape. Elle vaut pour les étapes suivantes, pour les sous-workflows et pour le run
parent. Une étape `shell` marque le run dès que le réseau lui est ouvert, par `network:
true` ou par le réglage global `sandbox.shell_network` ; `shell_exec` appelé dans un run,
sous-agent compris, suit la même règle. Une étape `wait` sur une tâche MCP ou sur un
événement le marque aussi. Les sorties d'étapes ne sont pas modifiées. Les consignes que le moteur
écrit dans la session du run ne sont jamais prises pour la parole du propriétaire.

L'exposition passe aussi entre un run et les conversations :

- un run lancé par `workflow_start` ou par « vas-y » naît avec les sources de la
  conversation. Les marques sont écrites dans la transaction qui crée le run : si elles
  échouent, il n'existe pas ;
- un run lancé par un webhook, un sondage ou un abonnement MCP, ou un événement interne
  naît marqué du nom de ce déclencheur ;
- `workflow_start`, `workflow_status`, `workflow_control` et le refus qui cite l'état d'un
  run encadrent leur texte si le run est
  exposé. La marque est aussi dans la valeur structurée, celle que le ledger rejoue ;
- une étape `mission` transmet les sources du run à la conversation de la mission, et
  celles de la mission au run.

`artifact_read` encadre un artefact né dans une session ou un run exposé, quelle que soit
la conversation qui le relit. Une origine inconnue ou illisible est tenue pour externe.

Un run cité par un artefact mais absent de la base compte aussi comme une origine inconnue.
La rétention garde les marques `wf.external.` : la ligne du run et ses artefacts restent.

Un job d'arrière-plan partage les sources de l'exécuteur qui l'a lancé. Son résultat, lu
par `job_status`, `job_wait` ou `job_list` depuis n'importe quelle conversation, est
marqué d'après l'outil et les arguments gardés sur sa ligne, donc après un redémarrage.

Si la marque d'un run ne s'écrit pas, un outil externe par nature ne part pas. Un outil
dont seul le texte révèle la source a déjà tourné : sa sortie est retenue et l'effet
devient incertain dans le ledger, à trancher par le propriétaire. La marque est retentée
à chaque appel.

Limites connues :

- en conversation, `shell_exec` n'est externe que si l'appel demande `network: true`. L'ouverture globale
  `sandbox.shell_network` ne compte pas : elle exposerait toutes les conversations de
  l'instance et bloquerait les écritures demandées par le propriétaire ;
- `history_grep` et les autres outils `history_*` ne transmettent pas les sources de la
  session qu'ils relisent ;
- une planification créée par une conversation exposée n'en garde pas les sources ;
- une bulle de l'agent citée depuis une autre session, ou écrite hors d'un tour, n'apporte
  pas ses sources à la session qui la cite ; son texte n'est pas pour autant la parole du
  propriétaire ;
- un contact, un sondage ou un lieu reçu, le texte d'un bouton proposé par l'agent et la
  relance d'une confirmation MCP expirée comptent encore comme la parole du propriétaire ;
- les anciens messages des fils synchronisés, rangés sans cadre, n'exposent pas leur session.

## Pièces jointes

Le contenu d'un fichier reçu est celui d'un tiers. Le nom de fichier d'un artefact, posé à
sa création par le canal qui le range, en est la marque : `artifact_read` l'encadre partout,
y compris dans sa propre conversation. Aucun outil ne nomme ses artefacts. Les artefacts
antérieurs sans nom ne sont pas exposés en masse, ils suivent leur session ou leur run ; les
fichiers déjà reçus avaient un nom et sont couverts.

Quand le texte du document, ou la description d'une image, est inséré dans le message, il y
est encadré. La garde retire les blocs encadrés et les mentions qui citent un nom de
fichier ; ce que le propriétaire a tapé à côté reste sa parole. Le contenu et les noms posés
hors cadre perdent leurs `<<<` et `>>>`. Un cadre ne s'ouvre et ne se ferme qu'en ligne
entière ; un marqueur ailleurs, un cadre sans fin ou l'ancien cadre des documents font
écarter toute la suite. Une image montrée au modèle expose la session.

La dictée reste la parole du propriétaire. Un fichier audio, la légende ou la voix d'un
message transféré est celle d'un tiers, et `/mien` n'y a pas d'effet. `penelope mem reclaim`
exige la même confirmation exacte dès que le message est encadré ou la session exposée.

La synchronisation compose son message par `compose_request` : consignes, contexte et
extrait de pièce jointe encadrés d'abord, puis la demande après une marque que rien de ce
qui précède ne peut porter. Seule la demande, entière, est la parole du propriétaire.

Une bulle de l'agent citée dans une réponse n'est pas la parole du propriétaire. La citer
n'expose pas la session : le transcript suit déjà ce que l'agent a lu.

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
