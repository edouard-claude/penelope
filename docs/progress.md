# Avancement

Tenu à jour conformément au §21 du PRD : étape, critères d'acceptation couverts,
décisions. Ce fichier dit aussi, sans détour, ce qui **n'est pas** fait.

Dernière mise à jour le 2 janvier 2027.

## Version 2

### 2.0.3

Le chat de l’Atelier suit désormais la progression du moteur local. Le motif d’expiration reste visible après réouverture et après un autre tour dans le même fil. Le journal indique la dernière phase et le nombre d’appels MCP (#548).

Le diagnostic du Mac distingue une expiration, une rupture de transport et une réponse invalide. Le compagnon et la CLI vérifient la réponse et consignent la phase en défaut sans exposer son contenu. Le délai de lecture est de 60 secondes (#551).

La pagination d’un artefact s’arrête à sa taille réelle. Deux tentatives sans progrès sur le même artefact arrêtent la boucle, même si le curseur varie. La recette MLX couvre quatre tâches planifiées sur données synthétiques avec un seul créneau (#562).

Le moniteur distingue l’attente d’approbation, la reprise et le résultat vérifié d’une tâche. Les durées d’admission et d’inférence incluent les échecs. L’audit de migration signale les fichiers absents et les changements de définition des tâches, connecteurs et autorisations sans exposer leur contenu (#562).

### 2.0.2

Le daemon respecte `runners.count` de 1 à 64. Une attente MLX libère le worker et conserve le bail de session. Les demandes explicites Codex et OpenRouter ont leurs propres places dans la file durable. Le suivi macOS relève les températures et les ventilateurs disponibles. Les admissions MLX suivent la pression thermique du système.

Les administrateurs anonymes d’un groupe Telegram autorisé peuvent sélectionner Codex ou MLX dans le sujet. Un message direct anonyme utilise Codex uniquement avec les droits du projet, sans historique ni outils.

### 2.0.1

Dans un groupe Telegram autorisé, les commandes envoyées au nom du groupe
ouvrent les mêmes menus avec ou sans suffixe `@bot`. Pénélope répond à
`/model`, `/model session` et `/models` dans le sujet courant sans consulter
le modèle. Les commandes transférées ou citées sont ignorées. La gestion
des connexions par `/model auth` reste réservée au propriétaire.

### 2.0.0

**Installation séparée obligatoire pour passer de V1 à V2.** Conserver le
binaire, les données et le trousseau V1. Sauvegarder le profil avant tout
import. La V1 peut signaler cette version, mais son programme de mise à jour
ne trouvera pas l’archive de remplacement. Ne pas renommer l’archive pour
forcer la mise à jour. Ne jamais ouvrir la base V1 avec le daemon V2.

Cette release distribue le CLI et le daemon. Pour l’installation complète
avec l’application Mac et les auxiliaires, suivre la
[prise en main](https://github.com/edouard-claude/penelope/blob/v2.0.0/docs/v2/PRISE-EN-MAIN.md).
La [migration sélective](https://github.com/edouard-claude/penelope/blob/v2.0.0/docs/v2/MIGRATION.md)
et le [retour arrière](https://github.com/edouard-claude/penelope/blob/v2.0.0/docs/v2/ROLLBACK.md)
préservent la séparation des profils. Un seul consommateur Telegram doit
être actif.

Une conversation peut alterner entre MLX, OpenRouter et Codex via ChatGPT.
Le choix du modèle et les droits d’export sont indépendants. Le partage
d’historique se limite au texte autorisé à partir du consentement.
Les outils et les approbations restent sous contrôle local. La reconnaissance
et la synthèse vocales peuvent rester sur le Mac.

Les missions remplacent les graphes de workflows. Les anciens RPC de gestion
des graphes ont été retirés. Utiliser les clients V2 correspondants.
Le cœur et les utilitaires Rust fonctionnent sans Python obligatoire.
Les moteurs MLX externes restent facultatifs.

## Version 1

Une section `### x.y.z` par lot, la plus récente en tête (décision
[0015](decisions/0015-gel-0.17-et-branche-v1.md), épopée #208). Les versions `1.0.0-alpha.N`
ont été écrites sur la branche `v1`, sans tag ni release, avant la bascule vers `main`.
La charte et les spécifications sont dans `design/v1/`.

### 1.0.159

Cinq corrections de sécurité, livrées ensemble, et une annulation qui se perdait.

**Publication.** Chaque job vérifie le commit du tag et joint sa référence aux
sommes signées. Les actions GitHub sont épinglées par commit, et seuls les jobs de
livraison et de publication gardent un droit d’écriture. Dependabot propose les
mises à jour. Le contrôle RustSec couvre aussi le compagnon avec `host`, et
rustix passe à 1.1.7.

**Masquage.** Le masquage des secrets dans la file d’envoi reprend les lots en
échec sans écraser un message modifié entre-temps. Doctor dit quand une lecture
des journaux ou de la base est partielle, au lieu de la compter comme réussie.

**Purge et rétention.** Les fichiers à supprimer sont enregistrés avec la purge et
repris après une interruption, images générées comprises. Les rapports indiquent
ce qui reste à supprimer. La date de rétention n’avance qu’après une passe
réussie, et une passe en échec est retentée au bout de cinq minutes.

**Sauvegarde.** Elle s’arrête avant l’envoi et la rotation si la liste des secrets
est illisible : une archive incomplète ne remplace plus les anciennes. Sur Mac,
la liste est verrouillée et remplacée d’un seul coup.

**Annulation.** Fermer la CLI juste après l’envoi arrête toujours le tour. Si le
client partait entre la réclamation du tour et son démarrage, l’annulation se
perdait et le tour continuait sans lecteur.

### 1.0.158

Une consigne lue dans un contenu tiers ne passe plus pour un fait du propriétaire
(#541 à #543). La provenance suit le contenu dans la session, les notes de
travail, les sous-agents, les jobs, les artefacts, les pièces jointes et les
runs. Une note non confirmée reste à examiner, hors du tri automatique. **Après
une lecture externe, un fait n’est retenu que si le propriétaire l’énonce** :
« Retiens que le bureau ferme à 17 h ». Les limites restantes sont dans la
[décision 0027](decisions/0027-provenance-memoire.md).

Les conversations et les étapes `tool` et `shell` partagent la même décision
d’autorisation, y compris après réécriture ou reprise (#545). Une commande que le
plan ne couvre pas attend une carte au lieu d’échouer. Un sous-agent attend aussi
sa réponse, et cette attente compte dans la durée du run. Un effet déjà terminé
est rejoué sans être redemandé.

**Le mode autonome n’accorde aucun droit**, même sur les anciens runs et dans
`backlog` (#546). Y passer lève seulement les demandes qu’une règle du
propriétaire autorise déjà, revérifiées à la reprise. Les accès prévus d’un
workflow s’affichent avant son lancement. Consulter la
migration (V1) avant de lancer une série. Voir la
[décision 0028](decisions/0028-autorisation-outils.md).

Les workflows retirés disparaissent au rechargement. Une étape `verify` peut
comparer des sorties JSON à des références fixes sans exécuter de code généré
(#547, #550).

Le chat du Mac distingue le silence initial, l’inactivité et le plafond de
trente minutes, et une réponse coupée le dit (#548). Les échecs de démarrage MCP
indiquent si une nouvelle tentative est prévue (#549). Le diagnostic du Mac
attend jusqu’à soixante secondes et précise la phase de l’échec (#551). Le guide
des hooks donne les deux profils acceptés par le parseur (#552). Le guide MCP
précise les limites du parcours OAuth Slack. La connexion à l’application interne
reste à vérifier (#378).

Deux [bancs d’évaluation](../crates/penelope-evals/README.md) mesurent les
injections indirectes et la charge concurrente sur MLX (#544, #553). Les tests
simulés ne constituent pas une mesure de performance sur un Mac en charge.
### 1.0.157

Les demandes du téléphone et les événements du Mac sont signés. La reprise isole les
entrées invalides et les demandes expirées attendent une confirmation. Les lectures
incrémentales réduisent les transferts. Les workers attendent la fin du tour sur SIGTERM.
Le runtime publie les états des workflows sans exécuter de consignes du journal.

Le bac à sable protège les identifiants de synchronisation. Le compagnon limite les
dépôts aux fils connus, applique un quota global et vérifie les adresses des MCP
distants. Le contrat des méthodes Swift dérive du cœur Rust.

**Migration coordonnée requise** pour les anciens journaux, les clients, le certificat
de passerelle et les workers. Suivre [la procédure](sync.md) avant tout redémarrage.

### 1.0.156

**Signer les sommes avec une clé compatible avec Pénélope (#180).**

Le guide précise comment générer une clé Ed25519 avec Minisign 2, vérifier sa
restauration et amorcer la confiance sur une installation existante. Un test
protège la commande de génération. La publication nettoie la copie temporaire
de la clé même si la signature échoue.

### 1.0.155

**Synchroniser l’index des commandes avec la CLI (#533).**

L’index consulté par `self_docs` couvre désormais les 23 entrées manquantes.
Un test compare la table à Clap pour détecter les omissions et les commandes
inconnues. La page d’architecture intègre les évolutions du moteur et donne
les commandes pour recalculer les volumes de code. Les diagrammes distinguent
le résultat signalé de la fin effective d’une tâche.

### 1.0.154

**Rejouer les invariants critiques et mesurer les mutations (#516).**

Des séquences de pertes de bail complètent les tests rapides. La campagne manuelle isolée détecte quatre défauts sur les accords, le ledger et la reprise. Aucun nouveau contrôle bloquant de performance ou de couverture.

### 1.0.153

**Contrôler les résultats sur cent tâches synthétiques (#515).**

Neuf familles, un pilote et trois passages locaux séparent le rejeu scripté du moteur des décisions structurées de Qwen2. Une déclaration sans fichier vérifiable ne suffit pas. Les mesures et les limites du juge figurent dans le README des évaluations.

### 1.0.152

**Évaluer la mémoire jusqu’à la réponse sourcée (#514).**

Le banc vérifie la correction, le redémarrage, la réindexation et la compaction avant de distinguer les documents retrouvés, les lignes injectées et les réponses du lecteur. Les essais locaux Qwen2 0.5B montrent des erreurs malgré une source correcte.

### 1.0.151

**Mesurer les coûts du moteur sur disque (#513).**

Le banc release sépare projection, préparation du résumé, recherche, file, effet durable et reprise. Quatre comparaisons détectent le ralentissement témoin. Les résultats et les limites de cinq minutes d’endurance figurent dans le README des évaluations. Aucun seuil CI ajouté.

### 1.0.150

**Lier la durée des tâches au tour et refuser les accords tardifs (#512).**

La disparition du pool annule ses runners. Une panique libère le tour actif, une vérification ne survit pas à sa génération et une carte expirée ne peut plus autoriser un effet entre deux balayages.

### 1.0.149

**Limiter les capacités du pilote de mission (#511).**

Le pilote reçoit la dépense via le ledger, une horloge et une fonction de vérification. Un test architectural protège la séparation avec la composition.

### 1.0.148

**Rendre les décisions de mission rejouables hors du daemon (#510).**

Le noyau de décision reçoit le temps et la dépense observés et corrèle le verdict au tour de sa génération. Un compteur saturé suspend la mission au lieu de déborder.

### 1.0.147

**Clôturer uniquement la tentative émise par le tour (#509).**

Pour les outils synchrones, Rust consomme le jeton à la clôture. SQLite vérifie le rang de la tentative pour écarter un résultat antérieur à une reprise. Les jobs et workflows conservent leur API.

### 1.0.146

**Libérer la session après une suite en échec (#520).**

Après vérification, seule la mise en attente est retentée. Un second refus reste visible dans les journaux. Un arrêt libère le reçu et la reprise isole les données illisibles sans rejouer les vérifications.

### 1.0.145

**Valider les entrées persistées avant exécution (#508).**

Une ligne illisible ne bloque plus la file. Une reprise ambiguë échoue avant tout appel au modèle. Le format persistant reste compatible.

### 1.0.144

**Distinguer session, run et tour d’origine pour éviter une imputation croisée (#507).**

TurnSpec emploie les identifiants du kernel. Le bail appartient au tour courant et les coûts au tour d’origine, sans changement des données persistées.

### 1.0.143

**Séparer le plafond d’appels des échecs et refuser les verdicts contradictoires (#506).**

La boucle et les workflows distinguent le plafond par type. Un verdict unique, historique ou JSON strict, peut déclencher une vérification. Sans contrôle indépendant le résultat reste annoncé.

### 1.0.142

**Éprouver les reprises sous SIGKILL (#505).**

La suite Unix interrompt un processus enfant à seize points, puis vérifie deux
redémarrages. Une campagne générée distincte exerce le ledger sur SQLite en mémoire.
Les commandes de rejeu figurent dans le [guide des évaluations](../crates/penelope-evals/README.md).

### 1.0.141

**Suspendre les décisions sur données illisibles (#504).**

Un coût absent vaut zéro, une ligne invalide bloque le calcul. La mission attend
le propriétaire si son budget ne peut être établi. Les règles, accords et périmètres
de session illisibles ne peuvent plus élargir une permission.

### 1.0.140

**Reprendre une mission entre deux tours (#503).**

La clôture réserve la suite sous le bail du tour. Le moteur publie ensemble le compteur
et le tour suivant. Une vérification interrompue ou une ancienne mission sans travail
identifiable attend une décision explicite. Une clôture refusée ne fait plus avancer la mission.

Si la publication échoue après la clôture, le redémarrage reprend la suite sans rejouer
le tour. Un reçu incohérent d’approbation ne verrouille plus la réponse du propriétaire.

### 1.0.139

**Remplacer Chrono par Jiff et mettre à jour les dépendances signalées par la CI.**

Les horloges, les récurrences iCalendar, le planificateur et les dates du journal utilisent Jiff. Les tests couvrent les formats persistés, le décalage réunionnais et les deux transitions de Paris. Les mises à jour de serde, serde_json, pin-project-lite, url et zip conservent la politique de contrôle des dépendances.

### 1.0.138

**Retrouver les circonstances d’une décision à partir de ses sources.**

La migration 0032 relie les candidats du propriétaire à la version consolidée sans dupliquer les conversations. Sur demande, `mem_get` restitue au plus douze versions liées du même projet et leurs citations datées. Une citation exacte enregistrée directement est reconnue par son empreinte. Les marqueurs causaux indiquent où lire, sans déduire une motivation. Les sources absentes, expirées, oubliées ou externes ne sont pas reconstruites. La relecture ne rouvre aucun ancien message et ne reconstitue pas les corrections antérieures faites en place.

### 1.0.137

**Qualifier six mois de corrections, de rappels et d’oublis.**

Le scénario local rejoue 180 jours, 120 attentes et 30 requêtes sans résultat. La première passe trouvait les 120 bonnes décisions en tête avec 54 intrus. Les identifiants alphanumériques sont désormais cherchés en entier. La correction relit la note et préserve ses annotations, les instantanés expirent au changement de jour UTC. Les résultats portent sur la recherche lexicale filtrée.

### 1.0.136

**Garder la consolidation sur la boucle locale en mode hybride.**

Les modes balanced et local_only réservent les rôles dream et memory_review au modèle local, y compris les propositions de documents et le découpage. Le repli de raisonnement est désactivé pour ce travail. Hors hybride les rôles existants restent configurables. Les conversations et les embeddings gardent leur propre routage.

### 1.0.135

**Retirer les propositions de procédure après un échec.**

Dans la fenêtre des 2 000 derniers événements, un échec ou une annulation de la même séquence de lecture annule les preuves précédentes. Deux sessions distinctes doivent réussir à nouveau. Seuls les candidats en attente sont supprimés. Aucune exécution automatique.

### 1.0.134

**Empêcher la réapparition des souvenirs explicitement oubliés.**

L’oubli par identifiant ou session invalide les instantanés et conserve un marqueur SQLite sans texte. Les autres retraits restent réversibles. Une panne de lecture des exclusions suspend la fabrication du contexte. Aucun effacement des archives ni détection des paraphrases.

### 1.0.133

**Unifier les corrections de souvenirs et conserver leur filiation.**

Les décisions de remplacement utilisent SupersedeEntry. Les nouvelles cartes portent une empreinte et les erreurs ne valent plus promotion. L’index retire et insère dans une transaction SQLite, distincte de l’écriture Markdown. Les instantanés sont invalidés.

### 1.0.132

**Distinguer preuve, essai et changement de sujet.**

Une réponse ordinaire ne renforce plus la mémoire. Une confirmation ambiguë portant sur plusieurs souvenirs reste neutre. Le tri refuse les préférences et décisions appuyées uniquement sur des formulations d’essai reconnues ou des questions. Les premiers scénarios hors ligne couvrent ces confusions.

### 1.0.131

**Reprise des rappels et livraison des résultats de fond.**

- Pour un rappel déclenché par le sujet d’un message, le compteur, le délai de
  réutilisation, le contexte du tour et le journal changent dans la même transaction.
  Le moteur revérifie l’éligibilité au moment d’écrire. Un rejeu retrouve le bloc
  déjà composé, même vide. Un échec du journal annule toute la consommation.
- Pour un job, l’accusé de livraison et la mise en file du résultat partagent une
  transaction. La limite du lot s’applique aux parents disponibles. Le moteur vérifie
  à nouveau la session, ses tours, les demandes en attente et la limite de réveils
  avant de livrer. Une annulation explicite du tour reste respectée.
- À la reprise, une tâche encore ouverte dont le registre d’effets contient déjà le
  résultat récupère la valeur confirmée. Sa présentation peut différer du texte
  initial. Une écriture incertaine garde les règles de la 1.0.130.
- La rétention conserve les résultats non livrés et les rappels des tours en attente.
  Ces données peuvent donc dépasser la durée habituelle. La purge explicite d’une
  session supprime ses rappels de tour et efface les résultats de ses jobs.
- Aucune migration. Les résultats marqués livrés avant cette mise à jour ne sont pas
  renvoyés rétroactivement.

### 1.0.130

**Fiabilité du moteur et suppression des chemins de reprise concurrents.**

- Une réponse perdue après émission d’une action non idempotente exige une décision,
  y compris en autonomie. Un processus mort ne démontre rien sur ses écritures externes.
  La décision et le changement d’état de l’effet sont validés ensemble. Le contrôle
  d’une requête identique porte sur le nom de l’outil et le JSON canonique, toutes
  sessions confondues. Il ne couvre ni les requêtes reformulées ni les actions déjà
  parties en parallèle.
- Une mission sans vérification passe en `reported`. Un workflow attend un accord
  explicite avant de valider cette étape. La sortie indique la preuve retenue.
  Le banc strict exige les trois histoires distinctes. La liste livrée ne transforme
  plus un résultat partiel en succès par une transition dédiée.
- Les commandes de workflow comparent la révision dans la transaction d’écriture.
  Passer une étape suspendue inscrit directement la visite suivante. Une commande
  d’outil sans orchestrateur échoue. La rétention préserve les points de reprise des
  runs actifs. Aucun changement de schéma.
- Tests de reprise après deux démarrages, de décision concurrente, de délai pendant
  une commande parallèle, de révision périmée et de validation en autonomie.

### 1.0.129

**Dialogue continu, reprise des étapes et apprentissage des habitudes.**

- `penelope voice` capte le micro du Mac pendant le tour et la lecture. Une reprise
  de parole coupe le flux et le lecteur. Transcription et synthèse sur boucle locale,
  texte confié au daemon habituel. Essai matériel au casque encore nécessaire.
- Le pilote conserve le résultat avant transition et l'échéance des relances avec
  leur compteur. Avancer, rediriger ou annuler efface le point de reprise en transaction.
- `settings.watchAfterMs` active la surveillance d'un run racine. Après trois succès,
  le seuil tient compte de la médiane des durées de la même définition.
- La consolidation propose des procédures de lecture observées dans deux conversations
  distinctes. Les arguments et résultats restent hors de la proposition.

### 1.0.128

**Routage hybride facultatif des conversations.**

- `models.routing.hybrid` accepte `local_only` et `balanced`. Le premier refuse les fournisseurs distants du daemon. Le second tient compte du type de session, de la longueur du message, du délai HTTP local récent et du prix des deux catégories de jetons.
- La sélection automatique ne sollicite pas le classifieur. Les replis des profils ne peuvent pas envoyer un échec local vers le cloud. Les épinglages manuels restent prioritaires en mode équilibré.
- Le serveur local utilise une adresse numérique de boucle locale avec port, sans proxy système ni redirection. Telegram affiche la raison du dernier choix via `/model`.
- Exemples et limites dans le guide d’installation. Le réglage n’isole pas les outils du réseau et les seuils ne sont pas calibrés sur le Mac du propriétaire.

### 1.0.127

**Déclencheurs événementiels persistants.**

- Entre les passages périodiques, les événements publiés réveillent l’ordonnanceur. La lecture par type et par identifiant utilise l’index SQLite existant. Les événements internes `schedule.*` restent sur le passage périodique pour éviter une boucle rapide.
- Chaque règle `event` mémorise sa position dès sa création. Une règle antérieure hérite du curseur global ou de celui des heures calmes. Une erreur de livraison directe laisse l’événement disponible au prochain passage. Une réactivation ignore la période de pause.
- Deux événements distincts donnent deux clés de tour. Une règle `once` ne traite que le premier événement. Les notifications groupées des règles événementielles passent par la file persistante avant envoi.
- La création d’un tour ou le lancement d’un workflow vaut prise en charge. La fin de son exécution reste suivie par le mécanisme de résultat existant. Une panne entre un effet externe et la sauvegarde du curseur peut répéter cet effet.
- Tests de reprise sur disque, saturation du canal, échec de livraison, rafale, pause, tir unique et sortie des heures calmes sans messagerie.

### 1.0.126

**Reprise des workflows, annulation et relance explicite.**

- Une transition bloquée ne se termine plus sur une reprise sans curseur. Les pauses ordinaires gardent leur curseur. Une relance explicite depuis le détail du run dans Telegram demande confirmation et vérifie la révision de la carte. Un refus humain reste bloqué.
- La migration 0031 conserve la définition des nouvelles exécutions, la révision et l'étape récupérable. Les runs historiques sans définition gardent leur résolution antérieure. Les blocages historiques sans curseur doivent être examinés, aucune tâche ne repart automatiquement.
- Le premier tour de mission et ses références, ainsi que l'enfant de liste et son rattachement, sont publiés atomiquement. Une relance de liste conserve les éléments terminés. Les effets externes d'une tâche échouée restent à vérifier avant de la relancer.
- Une annulation invalide les descendants et les résultats tardifs. Une réponse de formulaire ne peut plus en remplacer une autre. Le marqueur de fin de mission doit clore le compte rendu. Sans commande de vérification, cette déclaration reste celle du modèle.


### 1.0.125

**« Toujours » vaut toujours : la règle tient sous une double confirmation, et les outils
MCP retrouvent leur bouton (décision [0026](decisions/0026-toujours-vaut-toujours.md)).**

Deux lots avaient retiré « Toujours » de là où le propriétaire s'en servait. Il a tranché :
« Toujours = toujours ».

- **Ce que #445 (1.0.99) faisait de trop.** Le défaut était le clic unique : sur une carte
  double, « Pour cette session » et « Toujours » tranchaient sans la seconde carte. Le lot
  a aussi fait ignorer au moteur toute règle `Auto` pour un appel de classe destructive.
  La règle « Toujours » du propriétaire sur un outil MCP que son serveur annonce
  destructif, alors qu'il ne fait que marquer un élément, servie 523 fois, aurait cessé de
  valoir à l'installation : deux clics par appel. L'instance est restée en 1.0.98.
- **Ce que #150 (0.17.31) avait cassé sans le voir.** La carte ne gardait « Toujours » que
  si elle savait nommer sa portée ; un outil MCP n'a pas de motif, son bouton a disparu
  avec celui des commandes composées. Relevé dans la base du propriétaire : la dernière
  règle « Toujours » sur un outil MCP date du 20/09 au matin, le lot est du soir ; depuis,
  aucune, et 272 règles « Pour cette session » sur 90 outils MCP.
- Moteur (`PolicyEngine::evaluate_in`) : une règle « Toujours » s'applique quelle que soit
  la classe, compte ses usages, et couvre une liste `a && b` étape par étape. Une règle de
  run ou de session n'abaisse toujours pas une double confirmation ; le verdict la nomme.
- Cœur (`decide_approval`) : une demande double accepte « Toujours » et refuse run et
  session. `penelope approve <id> --always` y est accepté.
- Canal : la carte double porte « Toujours » et pas « Pour cette session ». Le clic ne
  tranche rien : la seconde confirmation dit ce que la règle couvrira et que les appels
  suivants partiront sans carte, et « Confirmer « Toujours » » la pose. Le jeton de
  session d'une ancienne carte mène à la seconde confirmation et n'autorise qu'une fois.
- Un outil sans motif (outil MCP, outil natif sans argument qui le borne) retrouve son
  bouton, qui dit sa portée : « ♾️ Toujours pour cet outil ». Une commande composée reste
  sans bouton (#150).
- Le plancher des réglages sensibles ne bouge pas : `config_set` sur le bac à sable, les
  fournisseurs, le canal, les outils, les politiques ou le juge redemande deux fois quoi
  que dise une règle. Sa demande porte `every_time` ; sa carte n'a pas de « Toujours » et
  le cœur le refuse, plutôt que d'écrire une règle sans effet.
- `doctor` : le contrôle `policy_dead_rules` est retiré, plus aucune règle « Toujours »
  n'est morte.

Tests : `an_always_rule_holds_under_a_double_confirmation`,
`a_session_rule_does_not_lower_a_double_confirmation` (moteur),
`a_double_confirmation_takes_always_but_no_session_window`,
`a_sensitive_setting_takes_no_always` (cœur),
`a_double_confirmation_card_keeps_always_behind_its_second_confirmation` et le bouton de
`an_mcp_approval_card_names_its_server_as_a_qualifier` (canal).

Pas fait : à spécificité égale, entre une règle qui autorise et une règle qui refuse le
même outil, la plus ancienne l'emporte, comme avant ; les cartes ne peuvent pas produire
ce cas. Le terminal interactif (`[t]oujours`) tranche une demande double sans seconde
question, comme `penelope approve` : une commande tapée y vaut confirmation.

### 1.0.124

**Annulation : le classifieur de complexité cède lui aussi, et le test du client parti ne
tient plus à 0,9 s.**

Le 12/11, la CI de `main` a échoué sur macOS après la fusion de la 1.0.118, sans rapport
avec ce lot : `a_stream_client_that_leaves_cancels_its_turn` a rendu `Answered` au lieu de
`Cancelled`, et la release a attendu une relance. Le test donnait 300 ms à chaque appel du
faux fournisseur ; un tour de trois appels tenait donc en 0,9 s, et sur une machine chargée
il finissait avant que le client soit parti. Le test avait déjà été durci une fois pour la
même raison (1.0.63).

Allonger la durée a montré ce que la durée courte cachait. À 5 s par appel, le tour ne
s'arrêtait qu'après 4,98 s : le classifieur de complexité, premier appel d'un tour sans
modèle collant, partait avec un jeton d'annulation neuf. Un `/stop`, un Ctrl-C ou un client
parti pendant ce premier appel attendait donc sa fin, 8 s au plus, alors que #100 promet
l'arrêt en moins de deux secondes.

- `select_model` et `classify` reçoivent le jeton du tour : l'appel du classifieur s'arrête
  avec lui, le tour retombe sur le routage par défaut et se clôt `cancelled` au premier
  contrôle de la boucle.
- La latence du faux fournisseur (`MockProvider::slow`) cède à l'annulation, comme le flux
  d'un vrai fournisseur : un test peut la choisir longue sans que l'arrêt l'attende.
- Le test passe à 5 s par appel : la fenêtre pendant laquelle le client doit partir passe
  de 0,9 s à 5 s au moins, et l'assertion « moins de deux secondes » couvre désormais le
  classifieur. Rouge avant le correctif (4,98 s), vert après.

Pas fait : d'autres appels annexes partent encore avec un jeton neuf (description d'image,
résumé de compaction, titre de session, narration de trace). Les deux premiers sont sur le
chemin d'un tour : un arrêt demandé pendant l'un d'eux attend encore sa fin ou son délai.

### 1.0.123

**`doctor` : quatre finitions, dont la ligne verte qui contredisait le journal (#469).**

Un `penelope doctor` du 11/11 portait quatre défauts sans lien entre eux, relevés dans la
même issue.

- **Clés de configuration : une seule ligne, qui dit tout.** Le journal avertissait de deux
  clés retirées (`backup.git_remote`, `tools.ci_hosts`) pendant que la ligne « Clés de
  configuration » écrivait « toutes connues » : la lecture tolérante ôtait les clés
  retirées de sa liste et ne les donnait qu'au journal. `Config::read` les rend à part
  (`Ignored { unknown, retired }`), `ConfigStore::ignored_keys` les garde, et la ligne les
  nomme, orange, avec le remède. `Config::parse` reste l'enveloppe qui journalise.
- **`penelope config unset <clé>…`**, qui manquait : le remède d'une clé retirée était
  « effacer la ligne à la main ». La commande retire les clés du fichier sans toucher au
  reste (commentaires, ordre, clés inconnues), avec ou sans daemon, qui relit le fichier
  s'il tourne. Tout ou rien : une clé que le fichier ne porte pas, ou un reste qui ne se
  valide plus, et rien n'est écrit. Générique : elle ôte aussi une faute de frappe, ou
  rend sa valeur par défaut à une clé connue. `config validate` dit les clés retirées avec
  la commande ; le contrôle `backup.git_remote` la propose quand un fournisseur est en
  place.
- **Un `penelope.db` hors de l'emplacement de la base.** L'issue demandait de trouver qui
  crée `state/penelope.db` et de corriger le chemin. Réponse : personne. Aucun chemin du
  code ne l'écrit, ni aujourd'hui ni dans l'historique du dépôt (`git log -S`) ; la base
  s'ouvre par `Directories::db_path` et par lui seul. Un outil SQLite lancé sur un chemin
  deviné crée un fichier vide en l'ouvrant : c'est l'explication qui reste, non établie
  au-delà. Il n'y avait donc pas de chemin à corriger. `doctor` gagne le contrôle
  `db.stray` : tout `penelope.db` à la racine d'un répertoire logique qui n'est pas celui
  de la base est nommé, avec `rm` s'il est vide, sans remède s'il ne l'est pas (à regarder
  d'abord). Rien n'est effacé d'office. Absent quand il n'y a rien à dire.
- **Les flux des services sont bornés.** `<service>.out.log` et `<service>.err.log` sont
  écrits par launchd, pas par `tracing` : la rotation quotidienne des `.jsonl` ne les
  voyait pas, et celui d'un serveur d'inférence pesait 4,9 Mo. Ils ne peuvent pas être
  renommés (launchd garde son descripteur) : au-delà de 2 Mio, le fichier est copié en
  `<nom>.log.1`, en `0600`, puis vidé en place. launchd ouvre ces fichiers en ajout, ce qui
  a été vérifié sur les processus en service : l'écriture suivante repart du début. Une
  seule génération, une passe par jour avec la rétention (`retention_tick`). Les quelques
  lignes écrites entre la copie et la troncature sont perdues.
- **La ligne du juge dit pourquoi.** « 4 échecs » ne permettait rien. L'événement
  `approval.judged` portait déjà la cause (`failure`) ; la ligne ajoute la cause la plus
  fréquente, sa part, et l'heure du dernier échec dans le fuseau du propriétaire :
  « 4 échec(s) ; cause dominante : délai dépassé (3 sur 4), dernier échec le 10/11 à
  14:32 ». Trois causes : délai dépassé, modèle indisponible ou refusé, réponse illisible.

Tests : `retired_keys_are_kept_apart_and_unset_removes_only_them` (noyau : les deux listes,
le fichier après `unset` au caractère près, tout ou rien, la relecture par un store
ouvert), `a_retired_config_key_still_in_the_file_is_not_all_known` (le test de l'issue : la
ligne n'est pas verte, puis le redevient une fois les clés ôtées),
`config_unset_removes_keys_without_a_daemon` (CLI),
`a_database_file_outside_its_place_is_named` (le test de l'issue : dossier neuf, aucun
`penelope.db` hors de l'emplacement ; puis un vide et un non vide),
`a_stream_log_beyond_the_bound_is_rotated_under_its_writer` (le test de l'issue : un
descripteur gardé ouvert en ajout continue au début du fichier vidé),
`a_missing_directory_or_a_symlink_is_left_alone`,
`the_daily_pass_bounds_the_stream_logs_of_services`,
`the_judge_line_names_the_main_cause_of_its_failures_and_the_last_one`.

Pas fait : les serveurs MCP n'ont pas de journal sur disque (leur `stderr` reste en mémoire,
borné) : rien à tourner. Une méthode RPC `config.unset` : la commande écrit le fichier puis
demande `config.reload`, comme `backup setup`. Le service n'est livré que sous launchd :
la borne s'applique à tout `*.log` du dossier des journaux, quel que soit ce qui l'écrit.

### 1.0.122

**Base : `doctor` n'accuse plus un fichier sain, la cause du « lecteur qui ment » (#468).**

#158 avait appris à `doctor` à ne pas croire un lecteur du pool qui rend « malformed
inverted index for FTS5 » : une connexion neuve tranche, le lecteur est fermé. La cause
restait inconnue et le symptôme revenait. L'issue proposait un test de charge pour la
chercher, et en attendant une relance des requêtes et un recyclage des lecteurs.

La cause tient en vingt lignes, sans charge, à tous les coups :

- FTS5 garde, par connexion, la structure de son index. Une recherche (`MATCH`) la
  revalide contre le fichier ; le contrôle d'intégrité la prend telle quelle.
- Une connexion qui a cherché, **ou qui s'est déjà contrôlée**, puis voit une autre
  connexion écrire dans l'index, même une seule ligne, rend donc au contrôle suivant
  « fts5: corruption found reading blob … » ou « checksum mismatch » sur un fichier sain.
  Une recherche sur cette connexion, et le contrôle redit `ok`.
- Le daemon vit exactement ainsi : quatre lecteurs qui cherchent, un écrivain qui range
  chaque message dans `messages_fts`. Le contrôle de `doctor` empruntait un lecteur du
  pool : passé le premier, presque chaque `doctor` accusait.
- **Les recherches, elles, n'ont jamais menti** : aucune requête n'échoue ni ne rend un
  résultat faux sur une telle connexion, et les quinze jours de journaux gardés n'ont
  pas une ligne d'erreur FTS5. Rien n'était abîmé, rien n'était à rejouer.

Ce qui change :

- **Le contrôle d'intégrité lit le fichier par une connexion ouverte pour lui**
  (`Store::integrity`, `integrity_report`), jamais par un lecteur du pool. Elle n'a rien
  en cache, et n'occupe ni le pool ni l'écrivain, comme la sauvegarde (#77).
- **`doctor` n'a plus de verdict « lecteur qui ment »**, ni son remède `penelope restart`
  qui ne réparait rien. Restent trois verdicts : intègre, index de recherche à
  reconstruire (`penelope store rebuild`), données atteintes (restauration).
- **Le pool ne perd plus de lecteur.** Chaque faux verdict en fermait un sans le
  remplacer : au quatrième, la lecture qui trouvait le pool vide attendait cinq secondes
  avant d'ouvrir une connexion, et le pool repartait d'une seule. `with_audit` et les
  compteurs d'âge et de service des lecteurs, qui ne servaient qu'à ce diagnostic, sont
  retirés.

Tests : `a_reader_that_searched_before_a_write_does_not_accuse_the_file` (les quatre
lecteurs cherchent, l'écrivain range un message, le contrôle dit `ok` ; un second
contrôle après une autre écriture aussi ; les recherches rendent le bon compte ; le pool
garde ses quatre lecteurs), `a_sound_database_is_sound`, `an_index_fault_names_the_table`,
`a_fault_after_opening_is_seen_and_names_the_table` (un index vraiment abîmé reste vu, et
le verdict ne s'use pas) ; `searching_then_writing_does_not_turn_the_database_check_red`
(`doctor` reste vert sur trois passages). Les deux premiers échouent sans le correctif.

Pas fait ici :

- La relance d'une requête après réouverture du lecteur, le compteur dans `doctor` et le
  journal de l'écriture en cours : sans objet, aucune requête ne voit cette erreur.
- Le recyclage des lecteurs par âge ou par nombre de requêtes : l'âge n'y était pour
  rien, une connexion d'une seconde ment autant qu'une de six jours. Pas de coût ajouté
  au rappel.
- Le test de charge de dix minutes : la cause est déterministe, le test la rejoue en
  quelques millisecondes.
- Le signalement à SQLite : le comportement se reproduit hors de Pénélope (3.54) ; à
  faire à part.

### 1.0.121

**Planifications : une exécution qui n'a rien à dire ne dit rien (#467).**

L'issue relevait des « réponses vides du modèle » sur `codex:gpt-6.1-sol` (4 tokens
produits, fin `Stop`), cause inconnue, et soupçonnait le décodeur ou un seuil vers 80 k
tokens. La relecture de la base de l'instance donne la cause, et ce n'est ni l'un ni
l'autre :

- 54 réponses vides en huit jours, 6 à 8 par jour (l'issue en comptait 43). **Toutes**
  dans la session d'une planification, aucune dans une conversation.
- 51 sur 54 viennent de deux planifications dont le prompt demande de ne rien envoyer
  sans nouveauté, et dont le livrable déclaré est un fichier d'état. 52 sur 54 arrivent
  après quatre résultats d'outils ou plus : le modèle a regardé, n'a rien trouvé, et s'est
  tu, comme demandé.
- La taille du prompt n'y est pour rien : de 14 k à 165 k tokens, médiane 59 k ; 8 cas
  sur 54 seulement dans la plage de 80 à 98 k annoncée.

Le défaut était donc de notre côté. La boucle prenait ce silence pour un raté, rejouait
le prompt avec « réponds maintenant, en texte », et le « rien de neuf » obtenu de force
partait chez le propriétaire, environ six fois par jour, au prix d'un second appel.
« La relance réussit, donc le propriétaire ne voit rien », écrivait l'issue : il voyait
justement le message que son prompt interdisait.

Ce qui change :

- **Un tour que personne n'attend peut finir sans message.** Dans la session d'une
  planification, une réponse sans texte ni appel d'outil, finie normalement (`Stop`),
  **après au moins un outil exécuté dans le tour**, est la fin du tour
  (`AgentLoop::may_end_silent`, `penelope-agent/src/turn.rs`). Pas de relance, pas de
  second appel ; la réponse vide n'entre pas au transcript.
- **Rien n'est envoyé.** Le runner ne livre pas une réponse vide d'exécution planifiée
  (le canal écrivait « (réponse vide) » pour un texte vide). L'exécution compte (`runs`),
  sans erreur.
- **Qui garde la relance.** Une conversation, relance d'une tâche de fond comprise :
  quelqu'un y attend. Une planification qui déclare `"livrable": "message"` : elle a
  promis d'écrire (`scheduler::may_end_silent`). Une réponse vide au premier appel, sans
  un seul outil : se taire sans avoir regardé n'est pas une décision. Une réponse coupée
  par son plafond ou mangée par le raisonnement : ce n'est pas un silence.
- **Les livrables `fichier:` et `run` sont vérifiés comme avant**, message ou non.
- **L'événement `turn.empty_answer`** porte `silent` (vrai pour une fin sans message) et
  `prompt_tokens`, que l'issue demandait.
- **Flux `chat/completions` coupé sans marque de fin** (le point « à confirmer » de
  l'issue, confirmé) : une connexion fermée sans `finish_reason` ni `[DONE]` était prise
  pour une fin normale, et ce qui était arrivé jusque-là pour la réponse. C'est
  maintenant une erreur rejouable (`StreamAccumulator::on_eof`) : flux coupé avant tout
  texte, même modèle puis repli ; après du texte, échec dit. Un `finish_reason` sans
  `[DONE]` reste une fin propre.
- **Codex : ce qu'une réponse vide a reçu.** L'accumulateur du dialecte Responses compte
  les types d'événements du flux (et le type de leur item, 32 au plus), sans aucun
  contenu ; une réponse terminée sans texte ni appel les écrit au journal avec son
  identifiant et son statut. Si un type d'événement porteur de texte était un jour
  ignoré, il s'y lirait.
- **La description de `schedule_create`** dit au modèle qu'un prompt qui ne doit écrire
  qu'en cas de nouveauté ne déclare pas le livrable `message`. Le guide a son
  paragraphe (« Se taire quand il n'y a rien à dire »).

Tests : `a_scheduled_run_with_nothing_to_say_sends_nothing` (de bout en bout : la
planification tire, le modèle lit son état puis rend une réponse vide ; deux appels au
modèle, rien au canal, `runs` à 1, pas d'erreur), `a_scheduled_run_with_news_still_delivers_it`,
`a_schedule_that_owes_a_message_keeps_its_retry` (`penelope-daemon/tests/silent_schedule.rs`) ;
`penelope-agent/src/tests/silent_end.rs` (fin sans message après le travail ; la
conversation garde sa relance ; réponse vide au premier appel ; réponse coupée par son
plafond) ; `scheduler::tests::silence` (livrable absent, fichier, run, message ;
conversation) ; `a_stream_cut_without_an_end_mark_is_a_retryable_error_not_an_answer`,
`a_finish_reason_without_done_is_a_clean_end` ;
`a_completed_answer_without_text_keeps_the_kinds_of_events_it_received`. Scénarios
`reponse-vide-relancee` et `outils-soi` régénérés (les deux champs de l'événement, la
description de l'outil).

Pas fait ici :

- « Un flux enregistré d'une réponse vide réelle, rejoué en test » : les journaux ne
  gardent pas les événements bruts d'un flux. Le test rejoue la forme relevée (des appels
  d'outils, puis une réponse terminée sans texte).
- Le compteur `doctor` des réponses vides par modèle : sans objet une fois la cause
  retirée. `turn.empty_answer` reste au journal, avec `silent` pour les distinguer.
- Abaisser le seuil de compaction pour ce modèle : la taille du prompt n'était pas en
  cause.
- Une sentinelle de silence à écrire par le modèle (« [rien] ») : ce serait apprendre un
  mot à chaque prompt planifié, quand la réponse vide dit déjà la chose.
- Les 3 réponses vides sur 54 venues de planifications à livrable `message` restent
  relancées : c'est leur contrat.

### 1.0.120

**MCP : un serveur hors d'usage est dit une fois, puis rappelé par le digest (#466).**

Sur une instance, deux serveurs d'agenda étaient en `auth_required` depuis six jours :
jeton révoqué, vingt appels en échec chacun dans la semaine. Les planifications qui
lisaient l'agenda tournaient sans lui.

Le constat de l'issue était en partie faux, et la relecture des journaux le corrige :

- « Aucun message au propriétaire » : il y en avait un par serveur et par jour. Le daemon
  poussait un lien d'autorisation à la fin des heures calmes. Ce lien vaut dix minutes :
  il était mort quand il était lu, et le message ne disait ni la cause ni depuis quand.
  Six jours de suite, deux liens morts chaque matin.
- « `doctor` les dit branchés » : son contrôle `mcp.<nom>` les montrait bien en échec.
  C'est la carte de l'environnement, deux écrans plus haut, qui écrivait « branché » pour
  tout serveur déclaré ; et le remède proposé était `penelope mcp restart`, qui ne rend
  pas un jeton.
- « Les tours planifiés concluent sans le dire » : 25 tours sur 28 disaient l'échec dans
  leur réponse. Rien à corriger là (voir « Pas fait ici »).
- Une panne durable (`failed`), elle, ne prévenait vraiment personne.

Ce qui change :

- **Une alerte, à l'entrée dans l'état.** `penelope_app::mcp_watch` tient dans `kv`
  (`mcp.blocked`) les serveurs en `auth_required` ou en `failed`. La passe de maintenance
  lui donne les états ; ce qui n'a pas encore été dit part en un message : le serveur,
  ses outils perdus, la cause (sans le remède que l'erreur recopie), la commande
  (`/mcp auth <nom>`, ou `penelope mcp logs` puis `restart` pour une panne) et le lien
  vers l'écran des serveurs quand le canal en a un. Plusieurs serveurs tombés ensemble
  font un seul message. Pendant les heures calmes, il attend dans la file.
- **Plus de rappel tant que l'état ne change pas.** Ni à chaque appel raté, ni à chaque
  passe, ni au redémarrage du daemon : `configured` et `connecting` ne ferment pas
  l'entrée, parce qu'un daemon qui redémarre ne sait rien du jeton. Un serveur qui
  retombe dans le même état moins d'un jour après son alerte ne sonne pas non plus : un
  serveur qui clignote irait sinon de l'alerte au silence toute la journée.
- **Le digest le rappelle** : « Serveurs MCP : ❌ `agenda` (autorisation requise depuis
  6 j, `/mcp auth agenda`) », tant que ça dure.
- **Le lien quotidien est retiré.** `/mcp auth <nom>` en donne un frais quand le
  propriétaire est là pour le suivre.
- **L'entrée se ferme** quand le serveur répond de nouveau (y compris un serveur
  paresseux revenu au repos entre deux passes : son dernier succès le dit), quand il est
  autorisé (`mcp auth` la ferme tout de suite), désactivé ou retiré de `mcp.d`. Une
  révocation plus tard est une nouvelle alerte.
- **`doctor`.** La carte de l'environnement écrit « autorisation requise » ou « en
  panne » au lieu de « branché » ; le contrôle `mcp.<nom>` d'un serveur en
  `auth_required` propose `penelope mcp auth <nom>`.
- **Le premier chargement.** Le superviseur MCP dit s'il a lu `mcp.d` (`McpAdmin::loaded`) :
  avant, sa liste est vide sans qu'aucun serveur n'ait été retiré, et la passe aurait
  fermé toutes les entrées à chaque démarrage.

Pourquoi le jeton mourait : les deux autorisations précédentes avaient tenu sept jours
chacune. C'est la durée de vie d'un jeton de rafraîchissement quand le client OAuth est
resté « en test » chez le fournisseur. `docs/mcp.md` l'écrit, avec le remède, qui est
chez le fournisseur.

Tests : `mcp_watch::tests` (dix passes, un message ; redémarrage ; reconnexion puis
révocation une semaine après ; rechute du jour ; deux serveurs, un message ; heures
calmes ; sans canal ; digest ; retrait, désactivation, serveur paresseux, autorisation),
`a_revoked_token_is_told_once_and_cleared_by_reconnecting` (le vrai
superviseur, un connecteur qui refuse le jeton), `the_morning_digest_reminds_of_mcp_servers_out_of_use`,
`a_declared_mcp_server_out_of_use_is_not_shown_as_plugged`. Le contrat C-6.17, « aucun
test » depuis la 0.3.0, en a.

Pas fait ici :

- Le point de l'issue sur les tours planifiés : ils disent déjà l'échec d'un outil dans
  leur réponse. Les trois qui ne le disaient pas avaient une autre source pour la même
  donnée.
- Un message « le serveur est revenu » : l'autorisation le dit déjà (« autorisé : N
  outils »), et une panne réparée par `mcp restart` a son compte rendu sous les yeux.
- À l'installation, un serveur déjà hors d'usage reçoit son alerte à la première passe :
  c'est voulu, c'est la dernière.

### 1.0.119

**Sauvegarde : le dossier de travail d'une sauvegarde interrompue ne reste plus sur le disque (#465).**

Une sauvegarde copie la base et les dossiers dans `backups/work-<date>` avant de les
archiver et de les chiffrer. Ce dossier n'était retiré que par le processus qui l'avait
créé, à la fin de son travail : un arrêt du daemon, un `kill`, une panne ou un disque plein
pendant l'assemblage le laissait là, en clair, lisible de tous (0644), et rien ne le
revoyait jamais. Le 11/11, une instance portait depuis le 13/10 un dossier de 3,1 Gio, dont
une copie de la base (724 Mo) et l'archive avant chiffrement (1,2 Gio). À côté, l'ancienne
destination git `backups/repo` (1,6 Gio), que plus rien ne lit depuis la 1.0.46.

- **Un propriétaire.** `backup::scratch::Scratch` crée le dossier en 0700, y pose `.owner`
  (le pid de son créateur) et le retire quand la valeur tombe : fin normale, erreur ou
  panique. La restauration (`restauration-<date>`) et le téléchargement d'une archive
  (`telechargement-<date>`) passent par le même type : même famille, même défaut.
- **Le balayage.** Avant chaque sauvegarde (avant de compter l'espace libre : le reste est
  parfois la raison pour laquelle il manque) et à chaque passe de maintenance du daemon, la
  première suivant le démarrage, un dossier de travail est retiré quand son propriétaire
  n'est plus là : pid mort, marque de plus d'un jour (un pid finit par être réattribué), ou
  pas de marque depuis dix minutes (dossier d'une version d'avant, créateur coupé avant de
  l'écrire). Le poids retiré est écrit au journal.
- **Une sauvegarde ou une restauration en cours n'est pas balayée** : celle de ce processus
  est tenue en mémoire, celle d'un autre (une restauration lancée à la main pendant que le
  daemon démarre) par son pid vivant.
- **Les modes.** Ce que la sauvegarde pose elle-même en clair (instantané de la base,
  secrets sous leur seconde couche, manifeste, archive avant chiffrement) est en 0600. Les
  copies du vault, du workspace et des autres dossiers gardent le mode de leur source, que
  l'archive doit restituer : c'est le 0700 du dossier qui les couvre.
- **`doctor`.** Un contrôle `backup.leftovers` montre ce que `backups/` contient et que le
  code n'y range pas, avec son poids et la commande pour l'effacer : `repo`, ou un dossier
  de travail que le balayage n'a pas pu retirer. Rien n'en est retiré d'office : un
  dossier que le code ne connaît plus n'est peut-être pas le sien.

Pas fait ici, et pourquoi :

- les autres fichiers temporaires du daemon (`daemon-run.json.tmp`, `upgrade.json.tmp`, le
  `.tmp` d'une écriture atomique) sont des fichiers de quelques octets, réécrits au passage
  suivant : relevé fait, aucun autre dossier de travail ne reste après un arrêt ;
- `avant-restauration-<date>.db`, la base mise de côté par `penelope restore <fichier.db>`,
  reste en clair dans `backups/` et n'entre dans aucune rotation : c'est le filet du
  propriétaire, il n'est pas retiré sans lui ;
- la copie partielle `.penelope-….partiel` d'un envoi interrompu vers un dossier est
  chiffrée et remplacée à l'envoi suivant de la même archive : laissée.

Tests : `backup::scratch` (dossier privé, marqué, retiré avec son propriétaire ; ce qui est
balayé et ce qui ne l'est pas, processus vivant d'un autre programme compris, lien non
suivi ; la sauvegarde suivante retire le reste et `doctor` montre `repo` ; la passe de
maintenance balaie sans sauvegarde programmée et sans toucher une sauvegarde en cours ; les
modes des fichiers de travail).

### 1.0.118

**Demande d'accord : une carte dont le demandeur a disparu est retirée (#464).**

Un sous-agent en arrière-plan attend un accord (#422). Le daemon redémarre, ou le job est
annulé : le job est clos, mais sa demande restait `pending` et la clé `approval.child.<id>`
restait en base. Le propriétaire tapait la carte, lisait « ✅ approve », et rien ne se
passait : la décision n'allait nulle part. Pire, tant que la carte attendait, elle retenait
le réveil du parent (`wake_gate`, #396), qui n'apprenait la perte de son sous-agent qu'à
l'échéance de la carte, un jour plus tard, après deux rappels.

- **Le retrait.** `penelope-orchestrator::withdrawn` constate qu'une demande n'a plus de
  demandeur : le job de son sous-agent est terminé ou introuvable, son run est terminé
  (fini, en échec, annulé), sa session est close. La demande passe `expired` avec sa
  raison (`Approvals::withdraw`), la clé du job est retirée, un événement
  `approval.withdrawn` le note. Trois moments : tout de suite quand le sous-agent est
  arrêté pendant son attente, à chaque battement de la livraison des jobs (deux secondes,
  avant la garde de réveil : le parent est prévenu au passage même), et au clic.
- **La carte.** Le canal désarme les cartes déjà parties, rappels compris
  (`Messenger::approval_withdrawn`) : boutons retirés, une ligne « ⌛ Demande retirée : … »
  ajoutée, sans message nouveau. Telegram les retrouve par les jetons de leurs boutons.
- **Le clic.** Sur une demande retirée, expirée ou annulée, la réponse est « ⌛ Plus rien à
  approuver pour `<outil>` : <raison>. » au lieu d'un « Déjà tranché : expired » ; rien
  n'est tranché, aucun tour n'est lancé. L'approbation par RPC (ligne de commande) refuse
  de même, en disant pourquoi, une demande dont le demandeur vient de disparaître.
- Un job encore `working` ou `input_required` garde sa carte, même si la session de son
  parent se ferme entre-temps : un job seulement lent à reprendre après le démarrage n'est
  pas touché. Un run ou une session introuvable ne retire rien non plus, seule une fin
  constatée compte. Les
  demandes qui se tranchent sans leur demandeur (effet incertain, proposition de mémoire ou
  de skill, changement de configuration) ne sont pas concernées.

Pas fait ici, et pourquoi :

- le **délai dépassé** d'un sous-agent n'a pas de chemin propre : il finit son job, et le
  passage suivant retire la demande, deux secondes plus tard au plus ;
- une demande retirée compte comme une expiration pour le tour qui l'a posée
  (`earlier_expiries`) : sans effet ici, ce tour est fini ou sa session est close.

Tests : `withdrawn` (cœur : job perdu au démarrage, job annulé au moment du clic, run
terminé et session close, et tout ce qui ne doit pas être retiré), `sub_agent_wait`
(arrêt pendant l'attente), `withdrawn` (passerelle : le clic, les cartes désarmées),
`tool_jobs_e2e` (redémarrage : la carte est retirée et le parent réveillé une fois, test
rouge sans le correctif ; refus par RPC).

### 1.0.117

**Envoi Telegram : un message destiné à un sujet supprimé arrive dans le fil général (#463).**

Telegram ne prévient pas quand un sujet disparaît : on l'apprend au refus d'un envoi, 400
« message thread not found ». La file d'envoi traitait ce refus comme tout 4xx : la ligne
passait `failed` au premier essai, et la note « Un message n'a pas pu être envoyé » disait
qu'il manquait quelque chose, pas quoi. Quatre messages de planifications et de runs se
sont perdus ainsi le 12/10.

- **Le reroutage.** Sur ce refus, le même envoi repart sans sujet : il arrive dans le fil
  général du groupe, précédé d'une ligne qui dit d'où il vient (« ↪️ Sujet « Veille »
  supprimé : ce message lui était destiné. »). La ligne tient dans le message ; s'il est
  déjà à la limite de Telegram, elle part seule, juste avant. La réponse à un message parti
  avec le sujet est retirée. La ligne de la file garde l'envoi rerouté : si le second essai
  tombe sur une panne, la nouvelle tentative ne refait pas le détour. Elle n'est `failed`,
  avec sa note, que si le fil général refuse lui aussi.
- **Les destinations.** Les planifications et les runs encore vivants qui livraient dans
  ce sujet sont rattachés au fil général au même moment (`destinations::relocate`) : leurs
  envois suivants arrivent sans détour, et `/schedules` montre la nouvelle destination. Le
  cœur ne sait pas ce qu'est un sujet : il présente chaque destination mémorisée, le canal
  répond « elle tient » ou « livre plutôt là ».
- Un 400 d'une autre nature (message trop long, chat introuvable) reste un échec définitif
  avec sa note, et ne déplace rien.

L'envoi d'une ligne et ses seconds essais (sujet supprimé, HTML refusé) sortent de
`flush_outbox` dans `lost_topic.rs`.

Pas fait ici, et pourquoi :

- la **session** du sujet garde sa liaison. La rattacher au fil général ferait continuer là
  une conversation que le propriétaire a supprimée, ou délogerait la session qui s'y
  trouve. Ses sorties tardives (le résultat d'un outil en arrière-plan) prennent le détour,
  ligne comprise : rien ne se perd, mais chacune coûte un appel refusé ;
- une **mission** en cours dans ce sujet, les messages retenus par les heures calmes et les
  tours déjà en file gardent aussi leur destination, et prennent le même détour ;
- les envois qui ne passent pas par la file (un document, un vocal, le brouillon, l'indicateur
  d'activité) vers un sujet supprimé échouent comme avant : l'outil rend l'erreur au
  modèle, le brouillon et l'indicateur l'ignorent.

Tests : `lost_topic` (passerelle : le texte arrive une fois dans le fil général avec sa
ligne, la planification est rattachée et sa voisine non ; un autre 400 et un second essai
refusé restent `failed` avec leur note ; un message plein est précédé de sa ligne) et
`a_lost_destination_moves_live_runs_and_schedules` (cœur : run, sous-run et planification
rattachés, un run fini garde sa destination).

### 1.0.116

**Rafales Telegram : une par sujet, et un arrêt pendant la fenêtre ne perd plus ses messages (#462).**

Deux défauts dans le regroupement des messages rapprochés (`bursts.rs`) :

- **La clé.** Les rafales étaient rangées par conversation seule. Dans un groupe à
  sujets, un message tapé dans le sujet B pendant la fenêtre d'un collage du sujet A
  rejoignait sa rafale : il était traité dans la session de A et sa réponse arrivait dans
  le mauvais sujet. La clé est maintenant (conversation, sujet), comme celle des sessions.
  `/stop` vide la rafale du sujet où il est tapé, plus celle du voisin.
- **L'arrêt.** Une rafale ne vivait qu'en mémoire alors que ses updates étaient déjà
  acquittés auprès de Telegram et marqués traités, contenu effacé : un redémarrage
  pendant la fenêtre les perdait sans un mot. Un update mis de côté passe maintenant à
  l'état « retenu » (`tg_updates.processed = 2`) et garde son contenu jusqu'à la mise en
  file de sa rafale (ou sa carte, ou son abandon par `/stop`) ; au démarrage, la
  passerelle rejoue les updates retenus dans l'ordre, la rafale se reforme et part à la
  fin de sa fenêtre. Un tour déjà créé avant l'arrêt n'est pas doublé : la clé de
  déduplication de la file (`tg:<premier update>`) l'écarte.

À côté :

- une rafale que la file refuse n'est plus seulement journalisée : le propriétaire reçoit
  « ⚠️ Ta demande n'a pas pu être traitée », comme pour un update en échec (#71) ;
- un update retenu que Telegram renvoie n'entre pas deux fois dans sa rafale ;
- la rétention efface aussi le contenu d'un update resté en échec (`processed = 0`), qui
  le gardait sans limite ; elle ne touche pas à un update retenu.

Pas fait ici : un album, une photo, un vocal et un document sont traités dans une tâche
détachée après l'acquittement de leur update ; un arrêt pendant leur téléchargement les
perd encore. Pas de migration : la colonne existe, seule une valeur s'ajoute.

Tests : deux sujets à moins d'une fenêtre d'écart (un message court part chez lui, deux
collages font deux rafales, trois tours dans les bonnes sessions) ; `/stop` d'un sujet
laisse la rafale de l'autre ; arrêt pendant la fenêtre, puis passerelle neuve sur la même
base (un tour, contenu effacé ensuite, rien au second rejeu, et la file dédoublonne un
rejeu après mise en file) ; purge.

### 1.0.115

**Canal : un message sans texte ne lance plus un tour vide (#461).**

Un message que `classify` ne reconnaissait pas (sticker, vidéo, localisation, contact,
sondage, message de service d'un sujet) devenait un `Incoming::Text` au texte vide, et
rien ne le refusait ensuite. Sur une instance, 27 tours sont partis ainsi : 21 ont payé un
appel au modèle pour une réponse à rien, 6 ont été refusés par le fournisseur
(`BadRequest`, requête sans entrée).

- **Le canal** (`penelope_telegram::other`). Quatre sorts, plus jamais un texte vide :
  - une vidéo ou une note vidéo est un fichier : elle suit le chemin d'un document
    (déposée dans le workspace, la légende part en tour avec le chemin, 20 Mo au plus) ;
  - un sticker, une localisation, un lieu, un contact, un sondage, une liste, un dé, un
    jeu, une facture, une story deviennent une ligne que le modèle lit (« [sticker 😀] »,
    « [localisation 48.85, 2.35] »), en tête de la légende s'il y en a une ;
  - un message de service (sujet créé, renommé, fermé, message épinglé, membre arrivé,
    titre changé…) n'est pas un message entrant : `Incoming::Ignored` ;
  - le reste, sans légende, devient `Incoming::Unsupported` : la passerelle répond « Je
    ne sais pas lire ce type de message » en nommant le champ de l'API, sans tour.
- **Le cœur** (`TurnQueue::enqueue`). Un tour `message` sans texte ni image est refusé,
  d'où qu'il vienne (canal, RPC, mission) : la file est le seul endroit où tous passent.
  Une photo sans légende, un texte seul et les autres genres de tour passent comme avant.
- Les 6 tours en échec relevés sont dans un état terminal (`failed`) : rien ne les
  rejoue, il n'y a rien à clore.

Effet à connaître : une vidéo envoyée sans légende est maintenant téléchargée et rangée
dans `<workspace>/telegram/`, avec sa note « 📎 déposé dans … », comme tout fichier.

Les tests de `penelope-telegram/src/lib.rs` passent dans `src/tests.rs` (le fichier
frôlait le plafond R1).

### 1.0.114

**Compaction : un long tour d'outils est coupé à une frontière d'outils, et sa consigne
ouvre le résumé (#460).**

La queue verbatim gardait toujours deux messages du propriétaire, quoi qu'ils coûtent. Un
seul message suivi de quarante appels d'outils n'en a pas deux : la queue remontait
jusqu'au début, la frontière valait zéro, et la compaction de fond rendait « rien à
compacter » avec 60 000 tokens en clair. Sur une instance, 201 passages de fond sur 337
finissaient ainsi avec plus de 25 000 tokens non résumés ; seule l'urgence, sur
dépassement de fenêtre, coupait.

- **La coupe** (`penelope_context::compaction::natural_split`). La marche d'avant est
  gardée telle quelle si la queue tient sous son budget, ou si elle laisse au moins
  2 000 tokens à résumer devant elle (un résumé déjà publié ne compte pas). Sinon la queue
  revient à son budget : coupée à une frontière de groupe, après un résultat complet,
  avec au moins le dernier groupe. Une paire appel et résultat n'est jamais séparée.
- **La consigne** (`SummaryJob::task`). Quand le lot résumé emporte le dernier message du
  propriétaire et que plus aucun ne le suit, ce message est cité tel quel en tête du
  résumé, sous « Consigne en cours », ligne à ligne. Il est relu dans l'historique complet
  à chaque résumé du même tour, jamais recopié d'un résumé à l'autre ni confié au
  résumeur comme une section. Plus long que le budget de la queue, il garde son début, sa
  fin et l'adresse `history_expand(seq:N)`.
- **Le journal** (`ContextEngine::plan_summary`, `NothingToSummarise`). « Rien à
  compacter » dit pourquoi, avec ses nombres, dans le bilan, l'événement
  `context.compaction_skipped` et `/compact` : trop peu de messages, tout tient dans la
  queue, lot sous le minimum, ou pas de frontière où couper (un seul appel d'outils plus
  gros que la queue).
- **Sur le préfixe** (#236, #391). La portée d'un lot qui finit sur un résultat d'outil
  le nomme et compte les messages qui le suivent : quarante résultats peuvent commencer
  par les mêmes mots.
- **Entre deux tours de mission** (#365). `MissionPorts::compact` lançait la compaction
  après chaque tour, sans regarder le seuil que son commentaire et cette page
  annonçaient. Elle passe par `compaction::between_turns` : rien sous le seuil de fond.
  Sans cette garde, la nouvelle coupe aurait ramené une mission à 10 000 tokens à chaque
  tour.

Effets à connaître : les niveaux 0 et 2 protègent la même queue, donc dégradent plus tôt
les vieux résultats d'un long tour qui déborde ; l'avant-dernier message du propriétaire
n'est plus gardé en clair quand deux tours lourds se suivent sans rien devant eux (il
reste parmi les messages conservés du résumé s'il tient dans leur budget). La compaction
de fond tourne toujours en fin de tour : un tour qui dépasse la fenêtre avant de finir
passe encore par l'urgence.

Non rejoués, faute de clé `OPENROUTER_API_KEY` : `ctx_recall` et `mission-bench`.

### 1.0.113

**Sessions : celle d'un tir ou d'un run fini se ferme, et les listes ne dépendent plus
d'un plafond (#459).**

Chaque tir de planification et chaque run ouvre sa session, et rien ne la fermait. Le
11/11, une instance comptait 445 sessions de tir et 54 de run « actives » pour 28
conversations. Trois effets : `/stop tout` lisait les 200 sessions les plus récentes tous
types confondus, donc plus aucune conversation ; `status` comptait les sessions ouvertes
parmi les 1 000 dernières ; `jobs --all` passait par les 100 dernières sessions. Et les
clés de travail restaient : 6,7 Mo de listes d'outils gelées.

- **Fermeture** (`scheduler/closing.rs`, à chaque passage de l'ordonnanceur, par lots de
  cent). Une session de tir ou de run se ferme après cinq minutes sans activité, quand
  plus rien ne peut y écrire : aucun tour en file ni en cours, aucune carte en attente ni
  tranchée depuis moins de cinq minutes, aucun job vivant, à livrer ou tout juste livré,
  aucun run ouvert ou tout juste fini. La session d'une étape à contexte neuf suit le run
  de sa session parente. Le délai couvre les écritures en deux temps (carte tranchée puis
  tour de reprise, #379 et #399).
- **Ce qui reste au propriétaire** : une session où il a écrit, ou qu'il a rouverte
  (`/switch`), ne se ferme plus toute seule.
- **Rien n'est effacé** : transcript, coût et lien à la planification restent ;
  `updated_at` n'est pas touché, la session garde sa place dans les listes.
- **Clés de travail** (`penelope_app::session_keys`) : la liste d'outils gelée part à
  toute fermeture (`/new`, `/close`, `session close`) ; une session de tir ou de run finie
  perd aussi ses outils à la demande, son état gardé et son repère d'activité.
- **Comptages et listes** : `sessions_active` est un `COUNT` ; `/stop tout` lit toutes
  les sessions ouvertes ; `jobs --all` lit les jobs finis dans leur table ;
  `session list` rend les conversations, `--kind` nomme un autre type
  (`scheduled`, `workflow_run`, `sub_agent`, `all`).
- **À savoir en installant** : le premier passage rattrape l'existant, cent sessions
  toutes les dix secondes ; `penelope session list` ne montre plus les tirs sans
  `--kind`.
- Limites : une session dont un résultat de job n'est jamais livré (garde de réveil
  plafonnée à dix réveils sans message) reste ouverte jusqu'à ce que la rétention efface
  le job ; les listes de runs gardent leur plafond (`/stop tout` lit les 50 derniers).

### 1.0.112

**Planifications : un cron traverse les changements d'heure, et une planification sans
prochain tir est recalculée (#458).**

Le calcul du prochain tir avançait en heure locale. Sur l'heure ambiguë du dernier
dimanche d'octobre (02:00 à 03:00, qui revient deux fois), construire « 02:00 » ne rend
rien et le calcul sortait sans résultat : `0 8 * * *` à Paris perdait son prochain tir
dès le samedi, la planification restait « active » et ne repartait jamais, sans erreur.
La consolidation nocturne, le digest et la sauvegarde (`memory.dreaming_cron`,
`memory.digest_cron`, `backup.cron`) s'arrêtaient de même. Latent sur une instance sans
heure d'été ; au printemps, une heure absente (02:30) sautait son jour en silence.

- `Cron::next_after` avance en UTC et convertit pour comparer : un instant UTC a
  toujours une heure locale. Il saute au lendemain ou à l'heure suivante quand la date
  ou l'heure ne conviennent pas, sans jamais traverser un changement de décalage
  autrement que minute par minute.
- Règle écrite et testée : une heure locale **ambiguë** tire une fois, la première ; une
  heure locale **absente** tire une fois, à l'instant du saut ; un cron à toutes les
  heures suit le temps réel (il tire dans les deux passages de l'heure répétée).
- `ScheduleStore::rearm`, appelé à chaque passage de l'ordonnanceur (le premier après le
  démarrage compris) : une planification à horloge active dont `next_run` est vide est
  recalculée (événement `schedule.rearmed`). Si le calcul échoue encore, `last_error` le
  dit, le propriétaire est prévenu une fois et `doctor` la montre. Une planification en
  pause ou poussée par un événement n'est pas touchée.
- **À savoir en installant** : une planification active qui ne peut jamais tirer (le
  30 février) envoie une alerte au premier passage. C'est le signal qui manquait, pas une
  régression.
- Tests sur les dates réelles de 2026 (25 octobre, 29 mars à Paris ; Lord Howe et son
  saut d'une demi-heure ; Kolkata et son décalage de 5 h 30) : un tir par jour, jamais
  zéro, jamais deux, y compris pour un recalcul fait pendant l'heure ambiguë.

### 1.0.111

**MCP : un serveur paresseux s'arrête enfin après `idle_timeout`, et n'est plus sondé
pendant qu'il travaille (#457).**

- L'entretien (un passage toutes les quinze secondes) sondait tout serveur silencieux
  depuis une minute et, le `ping` rendu, écrivait `last_used = maintenant`. L'inactivité
  ne dépassait donc jamais une minute : aucun serveur `lazy_start` ne s'est jamais arrêté
  après ses dix minutes. Sur l'instance, cinq serveurs paresseux vivaient depuis deux à
  six jours. Le test sautait onze minutes d'un coup, ce que la production ne fait pas.
- **Deux horloges** par serveur : le dernier usage (connexion, appel d'outil, lecture de
  ressource, relevé d'une tâche) mesure l'inactivité et l'ordre d'éviction ; la dernière
  sonde réussie n'espace que les sondes. L'éviction au-delà de `mcp.max_processes`
  redevient une vraie LRU : la sonde nivelait tous les serveurs à la même minute.
- **Un appel en cours est un usage** (`InUse`, posé avant la connexion, levé au retour).
  `last_used` n'était écrit qu'à la fin : un outil qui travaille plus d'une minute était
  sondé en plein travail, et perdait sa connexion s'il ne rendait pas le `ping` en dix
  secondes. Tant qu'un appel tourne, saisie du propriétaire comprise, le serveur n'est ni
  sondé, ni arrêté, ni évincé ; l'arrêt d'entretien relit le compteur sous le verrou de la
  connexion, un appel ne trouve jamais le serveur fermé sous lui.
- **La sonde ne fait plus la queue** : tous les jetons de concurrence pris, `health()`
  attendait le sien hors de tout délai et retenait l'entretien de tous les serveurs. Sans
  jeton libre elle rend la main, le serveur est occupé et non muet. Les sondes d'un
  passage partent ensemble : trois serveurs muets coûtaient trente secondes, dix
  maintenant.
- `idle_timeout = "0"` : démarré à la demande, le serveur ne s'arrête plus de lui-même.
  Pour ceux qui gardent un état en mémoire (session de navigateur, pont de messagerie).
  `"0s"` vaut pareil ; il arrêtait le serveur à chaque passage.
- Un serveur **au repos** (arrêté, outils connus, il démarre au premier appel) compte
  parmi les prêts (`ServerStatus::available`) dans `status`, l'accueil Telegram et l'axe
  « Portée » de l'audit mémoire. Ces compteurs ne lisaient que les serveurs vivants : le
  repos devenu l'état ordinaire, l'accueil aurait affiché « MCP (0/5) » et l'audit aurait
  conseillé de brancher un serveur. `doctor` tenait déjà le repos pour sain.
- **À savoir en installant** : les serveurs paresseux vont s'arrêter après dix minutes
  sans usage, et le premier appel suivant paie un démarrage. Poser `idle_timeout = "0"`
  (`penelope mcp edit <nom> idle_timeout 0`) sur ceux qui ne doivent pas perdre leur état.
- Non fait : `mcp.idle_timeout`, la clé globale, reste sans effet (le délai se règle par
  serveur) ; le modèle pur `supervisor::evict_lru` de `penelope-mcp`, que le superviseur
  n'appelle pas, est laissé tel quel.

### 1.0.110

**Workflow : la mission d'une étape `mission` suit son run, en pause comme au budget
(#456).**

- Une étape `mission` lance la mission dans une autre session et attend. Le run mis en
  pause, ou bloqué par une borne, cessait d'être piloté ; la mission, elle, continuait de
  se relancer tour après tour, en autonomie : elle codait, poussait et dépensait sous une
  carte qui disait « en pause ». Et ses tours, facturés à sa session, n'entraient pas dans
  la dépense du run : celui d'une `story` affichait 0 $, quoi que sa mission ait dépensé.
- La mission **attend avec son run** (`mission/hold.rs`). La pause, ou le blocage par une
  borne, lui demande d'attendre : la relance en file est annulée ; un tour ou une
  vérification en cours finit, puis `after_turn` range la mission avec la consigne du tour
  suivant au lieu de le lancer. Rangée, elle ne prend plus de tour, n'est plus autonome,
  ne dépense plus ; `/mission` dit « en attente de son run ». Ce n'est pas un arrêt : la
  reprise du run la relance dans la même session, au même tour, son échéance reculée du
  temps d'attente.
- La pause d'une liste vaut pour les missions de ses sous-runs : une `story` ne relance
  pas la sienne tant que le `backlog` qui l'a demandé est en pause ou bloqué.
- Un run qui atteint une borne pendant un tour de sa mission attend la fin de ce tour,
  puis se bloque avec un motif qui nomme la mission ; si elle a fini pendant ce tour,
  l'étape rend son résultat au lieu de laisser un run bloqué sur une tâche terminée.
- L'usage de la session d'une mission entre dans la dépense de son run (`refresh_spent`),
  dollars et tokens : la même mesure que le budget de la mission. La borne la plus basse
  des deux arrête ; relever l'une ne relève pas l'autre.
- Une mission rangée s'arrête comme une mission en cours : `/mission stop`, l'annulation
  du run, et désormais `skip-step` sur son étape, qui la laissait tourner sans personne
  pour lire son résultat.
- **Effet à connaître** : un workflow d'instance avec une étape `mission` et le budget par
  défaut (5 $, 2 M tokens, 2 h) se bloque maintenant à ces bornes ; `wf control <run>
  budget` les relève. La dépense d'un run parent ne compte toujours pas celle de ses
  sous-runs.
- Pas rejoué : `penelope eval mission-bench` (#369), faute de clé OpenRouter dans la
  session qui a écrit ce lot.

### 1.0.109

**Mission : un `/mission stop` pendant la vérification `--check` tient, et tue la
vérification (#455).**

- La vérification tourne après la fin du tour, jusqu'à vingt minutes, et plus rien ne
  portait alors de jeton d'annulation. `/mission stop` écrivait « arrêtée » et répondait ;
  la vérification continuait, rendait son verdict, et `after_turn` réécrivait l'état lu
  **avant** elle, encore en cours : rouge, la mission repartait pour un tour, verte, elle
  s'annonçait terminée après avoir été dite arrêtée. Un blocage posé par un hook (#384)
  se perdait de la même façon.
- Toute transition d'une mission lancée est une écriture conditionnelle (`advance`) : dans
  la même transaction, elle relit l'état et n'écrit que s'il est encore « en cours ».
  Relance, fin, arrêt et blocage y passent ; une transition qui arrive après une autre ne
  recouvre rien, n'envoie rien, ne met aucun tour en file.
- La vérification s'inscrit au registre des jobs du processus sous le nom de sa session
  (`mission/check.rs`). `/mission stop` et un blocage tuent son groupe de processus ;
  `/stop` et l'arrêt du daemon aussi, et la mission s'arrête alors avec un compte rendu
  (« vérification interrompue »), comme pour un tour annulé.
- Tranché : un arrêt pendant une vérification gagne, même si elle aurait été verte.
  C'est l'état que le propriétaire a lu en réponse à sa commande.
- `doctor` et `self_status` comptent les jobs « dans ce processus » un par un (ceux de la
  table qu'un jeton couvre ici), plus par la taille du registre : la vérification d'une
  mission y figure sans être un job de la table.
- `mission.rs` approchait le plafond de 1 000 lignes : la vérification (locale, distante,
  sa requête) vit dans `mission/check.rs`, sans changement de signature publique.

### 1.0.108

**Fichiers pid : ils partent avec leur processus, et le ramassage des orphelins ne tue
plus un pid que le système a redonné (#454).**

- Chaque `shell_exec`, hook ou vérification de mission posait `shell-<ulid>.pid`, et seul
  `terminate` retirait le sien : une fin normale ou un groupe tué après un délai le
  laissaient. Relevé sur une instance en service : 280 fichiers en six jours, dont 270
  de commandes finies. Au démarrage suivant, `reap_orphans` envoyait `SIGKILL` au groupe
  de tout pid noté encore vivant, sur la seule foi d'un `kill -0` ; l'un de ces numéros
  était devenu celui d'un service de macOS.
- Le fichier part avec le processus, quelle que soit la voie (`Drop` de `Child`) : fin
  normale, `terminate`, groupe tué. Un enfant abandonné vivant garde le sien, c'est par
  lui que le démarrage suivant le retrouve.
- Le fichier porte le pid **et** sa date de lancement (`process/identity.rs`) : tics
  depuis l'amorçage et identifiant d'amorçage sous Linux (`/proc`), `ps -o lstart=` en
  UTC sous macOS. `reap_orphans` ne tue que si le pid vivant a été lancé à la date notée ;
  sinon il retire le fichier sans rien tuer. Un fichier à l'ancien format (le pid seul)
  ne désigne personne : au premier démarrage après la mise à jour, ceux qui restent sont
  retirés sans signal.
- Même contrôle pour l'autre endroit qui tue un pid relu du disque : la fiche d'un enfant
  (`state/children`) note la date de lancement (`pid_started`). Au démarrage, un
  sous-agent sans job n'est arrêté que si le pid est encore le sien, et un pid repris
  par un autre processus ne garde plus un job ouvert. Une fiche d'avant cette version
  reste lue (vivante par son pid, comme avant) mais ne fait arrêter personne.
- Coût : sous macOS, un `ps` de plus par processus étiqueté (quelques millisecondes par
  `shell_exec`) ; sous Linux, deux lectures de `/proc`.
- Pas fait : un processus resté vivant après un crash d'une version antérieure n'est pas
  ramassé au premier démarrage de celle-ci (son fichier n'a pas de date). Les enfants
  d'une commande lancés en arrière-plan (`serveur &`) survivent à la fin de leur
  commande, comme avant : le fichier ne suit que le chef du groupe.

### 1.0.107

**Vault : une pratique ne perd plus ce qu'on y écrit à la main, et un bloc de code n'est
plus lu comme des entrées (#453).**

- `Practice::render` reconstruisait le fichier depuis trois listes (Défaut, Exceptions,
  Écarts observés). Un paragraphe d'explication, une section « Notes », un exemple
  ajoutés dans un éditeur disparaissaient à la première réécriture : un changement de
  statut depuis Telegram, une exception ajoutée ou modifiée par le rêve.
- La pratique garde son corps ligne à ligne (`vault/layout.rs`). Le rendu ne réécrit que
  la ligne d'une entrée qui a changé, ajoute une entrée nouvelle après la dernière de
  sa section, retire la ligne d'une entrée qui n'est plus là, et laisse le reste tel
  quel : préambule, sections inconnues, texte libre entre les entrées, encadrés
  intacts, entrées de « Défaut » au-delà de la première. Une section du gabarit absente
  du fichier n'est ajoutée que le jour où elle reçoit une entrée.
- `parse_entries` suit les clôtures de bloc de code (```` ``` ```` et `~~~`, longueur de
  clôture respectée). Une ligne `- ` dans un bloc recevait un uid, la note était
  réécrite et la ligne devenait un souvenir ; un `## ` y changeait la section des
  entrées suivantes. Le wiki (liens, identifiants de bloc) partage le même suivi
  (`fence::Fences`), et ne prend plus « ```x``` » sur une ligne pour une ouverture.
- Annotations : la réécriture d'une ligne (uid ajouté ou migré) ne rendait que les clés
  connues. Une clé inconnue (`<!-- note: … -->`) et une valeur illisible d'une clé
  connue (`quand`, `importance`, `confiance`, `occurrences`) restent sur la ligne ; une
  valeur illisible ne remplace plus une valeur lue.
- Entrées déjà nées d'un bloc de code : compté sur une instance en service (344 notes,
  11 avec un bloc de code), aucune. S'il y en a ailleurs, le relevé des identifiants
  d'une réindexation ignore lui aussi les blocs de code : ces entrées quittent l'index
  comme une ligne effacée (#449, avec son garde-fou) ; l'identifiant reste écrit dans
  l'exemple, sans effet.

### 1.0.106

**Ingestion HTML et DOCX : une esperluette devant un caractère accentué ne fait plus
paniquer l'extraction (#452).**

- `decode_entities` cherchait le `;` d'une entité dans les 12 octets qui suivent `&` et
  coupait la chaîne à cet endroit, sans regarder les frontières de caractères :
  « R&D à Montréal » tombait au milieu du « é » et la tranche paniquait. La tâche
  d'extraction était perdue et l'ingestion rendait « extraction interrompue », sans
  nommer ni le document ni la cause.
- La fenêtre se compte sur les octets sans couper la chaîne (`ingest/entities.rs`).
  Test exhaustif : toutes les chaînes de cinq signes sur un alphabet mêlant `&`, `;`,
  `#` et des caractères d'un à quatre octets, plus une esperluette à chaque décalage
  devant une queue multi-octets.
- Entités nommées : l'issue supposait `&eacute;` décodé, il ne l'était pas (seules
  `amp`, `lt`, `gt`, `quot`, `apos`, `nbsp` et les formes numériques). Les lettres
  accentuées et la ponctuation qu'un export HTML en français écrit ainsi (`&eacute;`,
  `&agrave;`, `&laquo;`, `&rsquo;`, `&hellip;`, `&euro;`…) sont décodées ; une entité
  inconnue reste en clair.
- Garde commune : `extract` rattrape une panique de la lecture pour tous les formats (le
  PDF seul l'était) et rend une erreur qui nomme le document ; l'ingestion nomme aussi
  le document quand la tâche est perdue.
- Relecture des tranches par octets de `penelope-memory`, `penelope-vault` et
  `penelope-context` : une seconde fautive, l'extrait d'un résumé dans la recherche de
  l'historique (`excerpt_around`). La position venait de la copie en minuscules, dont
  les octets ne s'alignent pas sur l'original quand une majuscule change de longueur
  (« İ »). Les autres coupent sur une position rendue par `find`, `char_indices` ou
  une expression régulière.

### 1.0.105

**Index mémoire : une réindexation ne rajeunit plus les entrées, la récence joue enfin
(#451).**

- Constat sur l'instance : 5 820 entrées actives sur 5 844 portaient la même date `maj`,
  celle de la dernière réindexation. `upsert` écrivait le jour courant à chaque passage,
  que l'entrée ait changé ou non : la décroissance du classement
  (`memory.half_life_days`, 180 jours) valait 1 pour tout le monde, et le repérage des
  entrées jamais rappelées repartait de zéro à chaque démarrage.
- `maj` devient le jour du dernier changement de contenu : il n'avance que si le texte
  ou une annotation indexée (`quand`, `importance`, `projet`, `confiance`, `depuis`,
  déclencheurs) a changé. Un déplacement de fichier, de section ou de niveau et un retour
  après retrait gardent la date (`index/freshness.rs`).
- Validation : l'annotation `revue` du vault (bouton « ✅ Valider » de `/memory`) sert
  de plancher. Une entrée ancienne que le propriétaire confirme redevient fraîche sans
  être réécrite ; une date future ou illisible est ignorée.
- Index reconstruit (`store rebuild`) : l'entrée reprend la dernière écriture de son
  historique, sinon sa première observation, au lieu du jour de la reconstruction.
- Migration `0030_memory_freshness` : les dates existantes reculent vers ces mêmes
  repères (historique du rêve, sinon provenance). Limite assumée : une entrée réécrite
  à la main depuis sa première observation reçoit la date de cette observation, plus
  ancienne que la vraie ; rien ne garde la trace de ces éditions.
- Effet attendu : à pertinence égale, une entrée de septembre passe maintenant après une
  entrée de novembre (facteur 0,79 à 60 jours). Le seuil de rappel ne regarde pas la
  récence : seul l'ordre change, donc aussi ce qui tient sous le budget quand beaucoup
  d'entrées répondent ; le profil et le cœur, épinglés, ne bougent pas.
  `mem_longitudinal` (suite réseau) n'a pas été rejouée faute de clé.
- Autre effet : le rêve retrouve les entrées durables jamais rappelées depuis 60 jours
  (#37). Il n'en voyait aucune, toutes ayant l'âge de la dernière réindexation ; son
  compte rendu en liste dix au plus par nuit, sans rien retirer.

### 1.0.104

**Rappel mémoire : un tour planifié ne part plus sans mémoire pour 150 ms dépassées
(#450).**

- Constat sur l'instance : 19 « tour sans mémoire » en 7 jours, tous sur deux
  planifications lancées à la même seconde. L'issue supposait deux rappels qui se
  disputent la base. La mesure dit autre chose : leurs prompts font 2 300 et 3 900
  caractères, soit 250 et 450 termes cherchés un par un, et la voie lexicale coûte
  0,9 ms par terme sur un index de 5 800 entrées (mesuré machine chargée) : 200 et
  400 ms pour un budget de 150. Chacune pouvait dépasser seule, sans concurrence.
- La requête ne garde que les 32 premiers termes d'un message, chacun une fois, et ne
  cherche une racine qu'une fois (`MAX_QUERY_TERMS`). Un message de cette longueur
  n'attendait rien des mots (aucune entrée n'en couvre 72 %) : un tour planifié reçoit
  maintenant un vecteur de requête, comme un message, et cherche par le sens.
- Résultat partiel : au dépassement, la voie lexicale déjà classée est servie et le tour
  marqué dégradé, au lieu d'une liste vide. La recherche abandonnée s'arrête et rend son
  lecteur ; elle décodait jusque-là tous les vecteurs pour personne.
- Budget selon le tour : `memory.recall_timeout_unattended_ms` (2 s) pour une
  planification, une relance de tâche de fond ou une étape de workflow ;
  `memory.recall_timeout_ms` (150 ms) reste celui d'une conversation et d'une reprise.
- Mesure : le journal du dépassement porte le budget, l'étape atteinte (attente d'un
  lecteur, voie lexicale, voie vectorielle) et les millisecondes de chacune.
  `penelope doctor` dit combien de tours sans mémoire n'avaient pas d'interlocuteur et
  nomme le réglage qui les concerne.
- Tests : `two_scheduled_prompts_at_once_both_keep_their_memory` (5 800 entrées, deux
  prompts de 450 termes en même temps ; rouge sans le plafond de termes),
  `a_vector_lane_out_of_budget_serves_the_lexical_hits`,
  `a_recall_with_nothing_ready_is_counted_by_audience`,
  `a_long_message_asks_for_a_bounded_number_of_terms`,
  `recall_misses_name_the_turns_nobody_waited_for`.
- **Pas fait ici** : la voie vectorielle reste exhaustive (7 300 vecteurs décodés par
  rappel) ; le pool de lecteurs et la sérialisation des rappels ne sont pas touchés, la
  mesure ne les désignant pas ; le vecteur d'un tour planifié coûte un appel d'embedding
  par déclenchement, borné par le même délai qu'un message.

### 1.0.103

**Index mémoire : une entrée effacée du vault n'est plus rappelée après réindexation
(#449).**

- `reindex` ne faisait que des `upsert` : une ligne effacée à la main, une note
  supprimée restaient actives dans l'index, rappelées et injectées. Le propriétaire qui
  corrigeait sa mémoire dans son éditeur n'était pas obéi, et `mem restore` laissait
  vivantes les entrées ajoutées depuis la pré-image. Trouvé à la relecture du code.
- La passe confronte maintenant l'index à ce qu'elle a relu (`vault_ops::drift`) et
  retire ce que le vault ne porte plus, comme `mem_forget` : statut `retiree`,
  provenance et signaux gardés. La comparaison porte sur toute la passe : une ligne
  déplacée d'une note à l'autre garde son entrée ; remise à la main, elle retrouve ses
  signaux.
- Seul ce qui a été relu compte : une note illisible, cachée, archivée ou restée dans le
  nuage (`.nom.md.icloud`) ne fait rien retirer. Les passages d'un document ne partent
  qu'avec sa fiche `sources/`.
- Garde : une passe qui retirerait plus du quart de l'index (au-delà de cinq entrées), ou
  qui n'a rien pu relire, ne retire rien, le journalise et le rend dans son bilan ;
  `penelope mem reindex --prune` confirme. Un vault démonté ressemble à un vault vidé.
- `penelope mem reindex` rend `retired`, `retired_files` et, retenue, `held` avec la
  commande à lancer. `penelope vault check` (« hors vault »), `penelope doctor` (« Vault
  indexé ») et `penelope mem audit` (axe Qualité, hors barème) comptent les entrées
  d'index sans ligne dans le vault.
- Tests : `vault_ops::drift::tests` (ligne effacée puis remise, ligne déplacée, note
  supprimée, illisible ou non synchronisée, garde et confirmation).
- **Pas fait ici** : la réindexation reste une commande, aucune passe automatique ne
  suit les éditions du vault ; un document ingéré raccourci garde ses anciens passages
  tant que sa fiche existe ; `store rebuild`, `mem restore` et le renommage d'un sujet
  réindexent sans confirmation possible (retenus par la garde, ils le journalisent).

### 1.0.102

**Vault : une note illisible n'est plus prise pour une note vide, et rien ne l'écrase
(#448).**

- `update_note` et `update_note_from` lisaient la note par
  `read_to_string(…).unwrap_or_default()` : une erreur de lecture (octet hors UTF-8 après
  une synchronisation, droits, dossier à la place du fichier) valait chaîne vide, et
  `save_note` réécrivait tout le fichier avec la seule modification demandée. La
  pré-image gardée par `mem_history` était vide elle aussi : rien à restaurer. Trouvé à
  la relecture du code, rejoué par un test ; non observé en production.
- `vault_ops::read_note` sépare les deux cas : absente, la note est vide et l'écriture la
  crée, comme avant ; illisible, c'est une erreur qui nomme la note et sa cause
  (« son contenu n'est pas de l'UTF-8 »), et le fichier reste identique octet pour octet.
- La garde est dans `save_note`, le passage commun de toutes les écritures de notes :
  `mem_remember`, `mem_forget`, notes de session, rêve, pages de concept. Le même motif
  est retiré des autres lectures suivies d'une écriture : `audits/`, `index.md`,
  `concepts/_a-definir.md`, la migration des pages de concept, la séance d'accueil, et
  `penelope mem restore`, qui n'écrase plus un état qu'il ne peut pas garder.
- L'inventaire du vault nomme une note illisible au lieu de la sauter : elle apparaît
  dans `penelope vault check`, `penelope doctor` (« Vault indexé ») et le journal du
  daemon. Le réindexage continue de la sauter, sans retirer ce qu'il en connaissait.
- Tests : `an_unreadable_note_is_never_overwritten`, `a_missing_note_is_created`,
  `memory_tools_leave_an_unreadable_note_alone_and_the_inventory_names_it`
  (`penelope-vault`), et le cas de la restauration dans le test du rêve. Sans le
  correctif, deux de ces tests sont rouges.
- **Pas fait ici** : `fs_write` dans le vault reste un remplacement entier, demandé
  comme tel (`fs_edit`, lui, échoue déjà sur un fichier illisible) ; le lint du graphe (`wiki::lint`) et le renommage de notes sautent toujours une note
  illisible, sans rien y écrire.

### 1.0.101

**`mem_remember` : l'entrée est signée de qui l'a dite, et un tour qui a lu du contenu
externe n'écrit plus en mémoire sous le nom du propriétaire (#447).**

- La description de l'outil disait « Refusé si le message courant ne le demande pas
  explicitement » ; l'exécution n'avait aucune garde, et écrivait toujours avec la
  provenance `owner`. Une page web, un courriel ou un résultat d'outil lu pendant le tour
  pouvait donc faire écrire une « règle » au cœur, injectée d'office aux tours suivants
  et protégée par le rêve comme une parole du propriétaire. La contamination de tour
  (`TurnContamination`, §6.5) existait dans `penelope-memory` sans être branchée. Trouvé
  à la relecture du code, rejoué par un test ; non observé en production.
- L'exécuteur relit le tour en cours dans le transcript (`executor::turn_trust`), de la
  dernière réponse finale à l'appel : ce que le propriétaire y a écrit, et ce qui y est
  entré d'ailleurs. Contamine le tour : un outil réseau (`http_fetch`, `git_clone`…), un
  outil MCP, y compris derrière `tool_call`, une commande lancée avec `network: true`, un
  résultat ou un message encadré comme donnée non fiable (terminal, note de sous-agent,
  passage d'un document ingéré, message transféré). Un tour dont le début sort de la
  fenêtre relue (200 messages) est tenu pour contaminé.
- `mem_remember` signe alors l'entrée : `owner` si le texte reprend une phrase du
  propriétaire du tour, même reformulée (le recouvrement de #245), y compris après une
  page lue ; `agent` sinon, dans un tour sans contenu externe (« Oui, retiens ça »
  s'écrit comme avant, sans se dire parole du propriétaire) ; **refus** quand le tour est
  contaminé et que le texte ne reprend pas ses mots. Le refus nomme les sources et les
  deux sorties : demander au propriétaire (son « oui » ouvre un tour propre), ou
  `mem_note`, trié au prochain rêve. Le résultat porte `origine`.
- Ce qui change pour une entrée `agent` : elle est écrite et injectée comme avant, mais
  le rêve ne la protège plus comme règle du propriétaire et le budget du cœur peut la
  rétrograder si elle ne sert pas. Le profil reste protégé quel que soit son auteur. Une
  consigne trop courte pour être reconnue (moins de trois mots pleins, « tutoie-moi
  toujours ») est signée `agent`.
- `Provenance::new(origine, …)` ; `/retiens`, le rêve et les propositions approuvées
  gardent `owner` : c'est le propriétaire qui écrit ou qui valide.
- Description de l'outil alignée, référence régénérée ; `docs/install-headless.md` dit
  qui signe quoi.
- Tests : `turn_trust` (chaque porte d'entrée contamine, sur les cadres réels ; la parole
  du propriétaire tient après une page ; le tour suivant repart propre ; tour interne ou
  tronqué), `tests::memory` de l'exécuteur, de bout en bout (la page ne fait rien écrire,
  ni dans l'index ni dans le vault ; `owner` ; `agent` ; le « oui » du tour suivant).
  Sans la garde, deux de ces tests sont rouges. Scénarios `outils-memoire`,
  `outils-memoire-contradiction` et `outils-soi` régénérés (`origine`, la description).
  `mem_longitudinal`, suite réseau, n'a pas été rejouée : pas de clé OpenRouter dans
  cette session.
- **Pas fait ici** : `mem_note` ne lit pas la contamination (une règle d'origine agent
  sans citation est déjà demandée au propriétaire, un fait passe le tri du rêve ; marquer
  non fiable tout candidat d'un tour qui a touché un outil MCP ferait rejeter l'essentiel
  de ce que l'agent apprend) ; `mem_forget` non plus (réversible trente jours) ;
  `fs_read` d'un fichier local n'est pas tenu pour externe ; dans un sous-agent, le brief
  du parent se lit comme un message du propriétaire. La contamination est de tour, comme
  au §6.5 : au message suivant, la page lue reste dans le contexte du modèle, et une
  écriture qu'elle inspirerait alors est signée `agent`, pas refusée. Une compaction en
  cours de tour ne change rien : le transcript relu est celui de l'historique, pas la
  fenêtre du modèle.

### 1.0.100

**Un hook qui réécrit les arguments : l'accord vaut pour ce que la carte a montré, et
c'est cela qui part (#446).**

- Un hook `pre_tool` qui répond `args` réécrit l'appel en mémoire ; le transcript garde ce
  que le modèle a émis. Quand l'appel réécrit demandait une carte, la carte montrait bien
  les arguments réécrits (`git push --force-with-lease`), mais la reprise relisait l'appel
  dans le transcript et retrouvait l'accord par le seul identifiant de l'appel, avant les
  hooks : c'est l'appel d'origine (`git push --force`) qui partait. Trouvé à la relecture
  du code, rejoué par un test ; non observé en production, aucun hook n'étant
  installé sur l'instance du propriétaire.
- La demande d'accord porte l'empreinte des arguments montrés (`args_digest`, SHA-256 du
  JSON canonique, prise avant le masquage des secrets ; les arguments eux-mêmes restent
  masqués dans la demande). À la reprise, un accord ne vaut que pour l'appel qui a cette
  empreinte : sinon l'appel repasse la politique et ses hooks, et part sans nouvelle
  carte si la réécriture redonne ce qui a été approuvé
  (`penelope_agent::pipeline::hooks`). Si le hook répond autre chose, ou a été retiré, une
  carte nouvelle montre ce qui partirait cette fois.
- Le résultat d'un appel réécrit commence par
  ``[hook `nom`] Arguments modifiés avant l'exécution. Exécuté : {…}`` : le modèle, qui
  relit dans le transcript l'appel qu'il a émis, sait ce qui est vraiment parti. Vrai
  aussi sans carte. Un appel réécrit ne part plus dans un lot parallèle.
- Une demande posée avant la mise à jour n'a pas d'empreinte : elle vaut comme avant, une
  fois.
- `ApprovalStore::find_for_call` départage deux demandes du même appel posées à la même
  milliseconde par l'ordre d'insertion : la dernière l'emporte.
- Tests : `tests::hooks` de `penelope-agent` (l'appel approuvé part tel que la carte l'a
  montré ; un accord ne couvre pas d'autres arguments ; la note sans carte ; la demande
  sans empreinte), `the_last_request_of_a_call_is_the_one_found`, et le scénario
  `hooks-reecriture-approuvee`, de bout en bout par la socket. `hooks-avant-outil` et
  `rpc-approbations` régénérés (la note, l'empreinte).
- **Pas fait ici** : un `ask` d'un hook fait toujours perdre la réécriture d'un autre hook
  sur le même appel (« une carte forcée passe avant des arguments modifiés », dans
  `ExecHookGate`) ; les étapes d'outil d'un workflow ne passent pas par `pre_tool`.

### 1.0.99

**Une double confirmation se donne à chaque fois : plus de fenêtre sur sa carte, et
aucune règle ne l'abaisse (#445).**

- La carte d'un appel `ask_twice` portait « Pour cette session » et « Toujours ». Ces deux
  boutons tranchaient en **un** clic, sans passer par la seconde confirmation que
  « Autoriser » impose, et posaient une règle `Auto` sur l'outil destructif entier : après
  un « Pour cette session » sur un `mem_forget`, les oublis suivants partaient sans carte.
  Trouvé à la relecture du code, confirmé dans la base de l'instance du propriétaire :
  27 règles `Auto` actives sur des outils de classe destructive, 26 de session sur 8 outils
  MCP et une « Toujours », servie 523 fois ; aucune sur `mem_forget`.
- Côté cœur, `decide_approval` refuse toute fenêtre (run, session, toujours) sur une
  demande à double confirmation, d'où qu'elle vienne : la demande reste en attente et
  aucune règle n'est écrite. `penelope approve <id> --always` y répond par l'erreur ;
  `penelope approve <id>`, commande tapée en toutes lettres, autorise une fois comme avant.
- Côté canal, la carte double ne porte plus que l'autorisation et les refus. Le bouton
  d'une carte envoyée avant la mise à jour mène à la seconde confirmation, comme
  « Autoriser », et n'autorise qu'une fois.
- Côté moteur (`PolicyEngine::evaluate_in`), une règle `Auto` ne vaut plus pour un appel de
  classe destructive tant que la politique de cette classe est `ask_twice` : le verdict
  reste la double confirmation, sans règle, et sa raison nomme la règle ignorée (« la règle
  p_… n'abaisse pas une double confirmation »), qui ne compte pas d'usage. Un refus reste
  une règle comme une autre. La déclaration du serveur (`[tool_policy]`), une autorisation
  déclarée d'avance et un run autonome s'appliquent comme avant.
- `penelope doctor` liste les règles « Toujours » devenues mortes (`policy_dead_rules`,
  dans `penelope_app::dead_rules`), avec leur outil, leur identifiant et quoi en faire.
- **Ce qui change pour les règles existantes** : un outil destructif couvert par un
  « Toujours » redemande ses deux confirmations à chaque appel. Sur l'instance du
  propriétaire, une règle est concernée, celle d'un outil MCP que son serveur annonce
  destructif alors qu'il ne fait que marquer un élément. Trois sorties, écrites par le
  propriétaire : corriger la classe de l'outil dans la déclaration du serveur
  (`[tool_risk]`, la règle vaut alors à nouveau), lui imposer une politique
  (`[tool_policy]`), ou ramener toute la classe à une confirmation
  (`mcp.policy.destructive = "ask"`).
- Pas fait ici : une politique `ask_twice` posée par `[tool_policy]` sur un outil qui n'est
  pas de classe destructive cède toujours à une règle du propriétaire (`PolicyStage`), et
  sa carte, qui porte `double`, ne propose plus de fenêtre pour en créer de nouvelle. Les
  règles de session mortes ne sont pas listées par `doctor` : elles s'éteignent avec leur
  session.

### 1.0.98

**Règles « Toujours » : une variable qui détourne est refusée par `export` comme en
préfixe, et la liste couvre toute la famille `GIT_*` (#444).**

- Avec une règle `git fetch`, `export GIT_SSH_COMMAND=./x && git fetch` partait sans
  carte : l'étape `export` était traversée sans qu'on regarde ce qu'elle posait, alors que
  `GIT_SSH_COMMAND=./x git fetch` était refusée. Trouvé à la relecture du code, rejoué le
  11/11 (zsh 5.9, bash 3.2, git 2.54, ripgrep 15) avec un script témoin, non observé en
  production.
- Rejoués et confirmés aussi : `GIT_SSH`, `GIT_EDITOR`, `GIT_PROXY_COMMAND` lancent le
  script ; `RIPGREP_CONFIG_PATH=rc rg motif` aussi, par un `--pre` écrit dans `rc`, alors
  que la ligne était une lecture ; `XDG_CONFIG_HOME=d git status` et `GIT_DIR=… GIT_WORK_TREE=…
  git status` lancent le `core.fsmonitor` de la configuration désignée ;
  `GIT_TRACE=/chemin git status` écrit un fichier ; `path=/tmp ls` (zsh) et `readonly PATH=… && ls` changent
  le chemin de recherche.
- Trouvés en rejouant, même classe : `printf -v PATH %s ./bin && ls` (une lecture qui pose
  une variable du shell), `typeset -x PATH=… && ls`, `hash -p ./x git && git status`,
  `trap ./x EXIT && true`, et `set -k && git fetch GIT_SSH=./x` sous bash.
- **Infirmé** : `alias git=… && git status` ne redéfinit rien, ni sous zsh ni sous bash,
  l'alias n'étant lu qu'à la ligne suivante. `alias` n'est plus traversé pour autant :
  aucune ligne réelle n'en porte.
- Le correctif (`penelope_hitl::cmdline::environment`) : une seule fonction juge la
  variable, en préfixe, par `export`, `readonly`, `local` ou `unset`. Détournent en plus
  d'avant : toute variable `GIT_*` hors treize qui ne font que renseigner (auteur, date,
  `GIT_TERMINAL_PROMPT`…), `XDG_CONFIG_HOME`, `RIPGREP_CONFIG_PATH`, `path` et `cdpath`,
  et tout nom qui finit par `PAGER`, `EDITOR`, `ASKPASS` ou `BROWSER`. Couper un tel
  programme reste anodin : `PAGER=cat`, `AWS_PAGER=`, `GIT_EDITOR=true`,
  `BROWSER=/usr/bin/false` gardent leur famille, ce que `PAGER=cat git log` n'avait pas.
- Un réglage du shell n'est traversé que sous une forme connue : `export NOM=valeur` sans
  option, `set` avec `-e`, `-u`, `-x`, `-f`, `-C`, `-v` et `-o pipefail` et consorts. Le
  reste (`set -k`, `set -a`, `shopt -o`, `alias`, `typeset`, `declare`, `hash`, `trap`,
  `setopt`, `printf -v`…) laisse la ligne **composée** plutôt que réglable : une règle
  `export` ou `trap` aurait couvert n'importe quel détournement. `noglob` et `nocorrect`
  rejoignent les enveloppes (`command`, `env`…).
- La carte nomme l'obstacle : « la variable `GIT_SSH`, qui change ce que la commande
  lance », au lieu de renvoyer à `sh -c`.
- **Ce qui change pour les règles existantes** : une ligne à `export` d'une variable
  détournante, ou à `GIT_*=…` en préfixe hors des treize, redemande une carte à chaque
  fois, et « Toujours » n'y écrit rien. Mesure sur les 7 643 `shell_exec` de l'instance du
  propriétaire : 1 252 lectures, 5 431 lignes à famille et 55 lignes à réglage traversé
  avant comme après, aucune ligne ne change de classe.
- Pas fait ici : la liste reste une liste de noms. Une variable propre à un programme
  couvert par une règle (`CARGO_TARGET_*_RUNNER`, `DOCKER_CONFIG`, `KUBECONFIG`,
  `http_proxy`) n'y est pas ; ces familles lancent déjà du code ou parlent déjà au réseau
  sous leur règle.

### 1.0.97

**shell_exec : une option qui écrit ou qui lance n'est plus classée lecture, sous aucune
écriture (#443).**

- Partaient sans carte en mode `reads` (le défaut) : `sort -osrc/main.rs /dev/null`, `sort
  -uo fichier`, `sort --out=fichier` (le fichier est vidé), `uniq /dev/null src/main.rs`
  (le second argument de `uniq` est sa sortie), `git grep -O<cmd>` et `git grep
  --open-files-in-pager=<cmd>` (git lance la commande sur les fichiers trouvés), `tree
  -osortie`, `fd -xsh`. La liste noire comparait des mots exacts : une option collée,
  groupée, abrégée ou absente de la liste lui échappait. Trouvé à la relecture du code,
  rejoué le 11/11 sur macOS (`sort`, `uniq`, `git grep` 2.54, `rg`), non observé en
  production.
- Rejoués et confirmés aussi, les deux « à confirmer » de l'issue : `rg
  --hostname-bin=./script --hyperlink-format=default` lance le script, et `sort
  --compress-program=./script` le lance dès que le tri déborde son tampon.
- La question est retournée (`penelope_hitl::cmdline::options`) : `sort`, `uniq`, `find`,
  `fd`, `rg`, `git`, `tree`, `date` et `file` ont chacun la liste des options sous
  lesquelles ils ne font que lire, lettres courtes (seules, groupées, avec valeur collée)
  et options longues entières. **Toute autre option demande une carte**, inconnue comprise :
  une liste qui vieillit coûte une carte de trop, jamais une exécution de trop. Chaque mot
  en `-` est jugé, même s'il est la valeur de l'option d'avant.
- `uniq` n'est une lecture qu'avec un fichier au plus, en tête comme en fin de tube. `date`
  ne l'est qu'avec un format `+…` (`date 010112002020` règle l'horloge sous root), sauf
  `-j`. `file` perd `-C` (compile un fichier magique) et `-z` ; `rg` perd `-z`, `tree`
  perd `-R`. `jq`, `sort`, `rg` et `uniq` en fin de tube passent par les mêmes listes : `…
  | jq -rf prog.jq` et `… | sort -osortie` ne sont plus des lectures pures.
- `git` : chaque sous-commande de lecture a sa liste (`log`, `diff`, `show` ; `grep` ;
  `status` ; `ls-files` ; `blame` ; `rev-parse` ; `describe` ; `shortlog`). `git branch`
  est une lecture sans nom de branche, avec ses options d'affichage (`--show-current`,
  `--all --verbose --no-abbrev`), que l'ancienne forme exacte refusait.
- Mesure sur les 7 643 `shell_exec` de l'instance du propriétaire : 1 225 lectures avant,
  1 252 après. Aucune lecture ne reprend de carte ; les 27 gagnées sont des `git branch`
  qui listent. Le test `the_options_seen_in_real_reads_stay_reads` reprend chaque option
  relevée dans ces lectures.
- Pas fait ici : `export VAR=… && cmd` et les variables qui détournent `git` ou `rg`
  (`GIT_SSH`, `RIPGREP_CONFIG_PATH`) sont le lot #444. Un programme que la configuration
  de git nomme (`diff.external`, `textconv`, `core.pager`) reste lancé par `git diff` :
  c'est la configuration du dépôt, pas la ligne.

### 1.0.96

**shell_exec : un mot que le shell développe ne fait plus classer une exécution en lecture
(#442).**

- `find . -maxdepth 0 -{print,exec} sh -c '…' ';'` partait sans carte en mode `reads` (le
  défaut) : le classement lisait le mot `-{print,exec}`, absent de la liste noire de
  `find`, et le shell lançait `-print -exec sh`. Mêmes formes : `sort -{u,o} fichier`, `git
  diff --{output=f,stat}`, `rg --{pre=./script,files}`, et après un tube `… | sort -{u,o}
  f`. Trouvé à la relecture du code, non observé en production.
- Le découpage (`penelope_hitl::cmdline`) suit maintenant, mot par mot et hors guillemets,
  ce que le shell développera en d'autres mots : des accolades (`{a,b}`, `{1..3}`,
  imbriquées ou à moitié entre guillemets), et un joker qui peut rendre une option (mot qui
  commence par `*`, `?`, `[`, ou par `-` suivi d'un joker : un fichier nommé `-delete`
  devient une option de `find . *`). `SimpleCommand::expands` le porte, par étape.
- Un programme qui ne lit que selon ses options (`find`, `fd`, `git`, `rg`, `sort`, `tree`,
  `date` ; `jq`, `cat`, `sort`, `rg` en fin de tube) n'est plus une lecture sur une telle
  ligne. Les programmes qui ne font que lire le restent : `ls *.rs`, `cat src/{a,b}.rs`,
  `wc -l *.rs`. Restent aussi des lectures `git show HEAD@{1}`, `jq '{a: .b}'`, `find .
  -name '*.{rs,toml}'` et `git diff src/*.rs` (un joker après un préfixe de chemin ne rend
  que des chemins).
- Une famille ne se construit plus sur un mot développable : `git {status,push}` n'écrit
  pas de règle, et une telle famille déclarée dans `tools.shell_allow` ne couvre rien.
- Mesure sur les 7 643 `shell_exec` de l'instance du propriétaire : 1 226 lectures avant,
  1 225 après ; la seule qui reprend une carte est `rg -n "…" *docker-compose.yml
  docker-compose.yml`.
- Un test lance bash et zsh sur chaque forme et compare les mots réellement passés au
  programme à ceux qu'on lit : tout écart doit avoir été signalé. Les tests de `cmdline.rs`
  passent dans `cmdline/tests.rs` (R1), sans changement.
- Pas fait ici : les options qui écrivent sans développement (`git grep
  --open-files-in-pager`, `sort -ofichier`, `uniq entrée sortie`, `fd -xsh`) sont le lot
  #443.

**SQLite embarqué monté à 3.54.1, runners macOS en `macos-15` : la CI était rouge sans
rapport avec le lot.**

- `cargo deny` refusait `libsqlite3-sys` 0.35 depuis l'avis RUSTSEC-2026-0459
  (CVE-2026-119375) : avant 3.54, SQLite peut rendre de la mémoire non initialisée quand
  il ouvre une base avec un fichier `-wal` forgé. Pénélope n'ouvre que ses propres bases,
  l'exposition tient à une sauvegarde ou une base qu'un tiers aurait écrite. `rusqlite`
  passe de 0.37 à 0.41, SQLite de 3.50.2 à 3.54.1 ; le plancher du test
  `the_bundled_sqlite_is_recent_enough` monte à 3.54.
- SQLite 3.54 ne nomme plus de la même façon un index FTS5 abîmé : `fts5: corruption found
  reading blob 10 from table "messages_fts"` au lieu de `malformed inverted index for FTS5
  table main.messages_fts`. `fts_tables` ne reconnaissait que l'ancienne phrase : un index
  de recherche abîmé aurait arrêté le daemon au démarrage au lieu d'être reconstruit
  (#158, puis retour arrière de #153). Les deux écritures sont reconnues ; ce sont les
  tests de #158 qui l'ont vu, avant toute release.
- GitHub ne sert plus `macos-14` (« The configuration 'macos-14-arm64-us-default' is not
  supported ») : le job `verification` était annulé à la seconde. `ci.yml`, `release.yml`
  et `signature.yml` passent à `macos-15`.

### 1.0.95

**Mission : un testeur qui exécute, des verdicts en fichiers, la main rendue après trois
cycles rouges (#424).**

- Nouveau rôle de sous-agent `test` : il lance les tests du dépôt puis l'application sur
  les cas limites qu'il choisit, avec la lecture et `shell_exec`, sans écrire dans le
  dépôt, et rend `VERDICT : validé` ou `VERDICT : recalé` avec le cas qui casse. La
  consigne de mission demande `review` puis `test` avant « MISSION TERMINÉE ».
- Relais par fichiers : le plan (`plan.md`), la dernière revue (`revue.md`) et les
  derniers tests (`tests.md`) vivent dans `.penelope/mission/` du dépôt, exclu de git ;
  chaque relance les rend au modèle, encadrés comme une donnée, après la consigne. Une
  compaction n'en garde plus qu'un résumé : le fichier fait foi.
- Plafond de cycles : trois vérifications rouges de suite (`--check` ou un `VERDICT :
  recalé`) mettent la mission en attente avec le dernier verdict ; une vérification verte
  remet le compte à zéro. Avant, une vérification rouge relançait tant que le budget
  (20 $) et l'échéance (8 h) tenaient.
- Pas encore : `mission-bench` rejoué avant et après ce lot, avec une quatrième story qui
  demande un second cycle. Le banc a besoin de `OPENROUTER_API_KEY`, absente de cette
  session : à lancer par le propriétaire.

### 1.0.94

**OAuth MCP : le jeton se renouvelle sur une connexion HTTP vivante, sans course de
rotation (#431).**

- Une recherche Slack rendait HTTP 401 alors que le serveur restait « prêt » : la
  connexion HTTP gardait l'en-tête du lancement, et seul un serveur stdio (`oauth_issuer`)
  était relancé avant l'échéance. Toute autorisation obtenue par `mcp auth` a maintenant
  son échéance suivie : cinq minutes avant (au lieu d'une), la connexion repart avec un
  jeton neuf.
- Un seul renouvellement à la fois par serveur, le grant relu sous le verrou : avec la
  rotation à usage unique, deux appels concurrents ne se disputent plus le même jeton de
  rafraîchissement, et le jeton tourné est gardé.
- Un jeton refusé par la ressource alors que l'horloge le croyait valide (révoqué,
  tourné ailleurs) est renouvelé, la connexion rouverte, l'appel rejoué une fois.
- Un renouvellement refusé par le serveur d'autorisation range le serveur en
  « autorisation requise », avec la commande à lancer ; jamais le jeton dans le message.
- Pas encore : la lecture réelle de Slack après renouvellement, à faire sur la machine
  du propriétaire.

### 1.0.93

**L'atlas du vault à jour à chaque rechargement (#428).**

- `penelope vault atlas [--listen 127.0.0.1:8082]` sert le graphe des notes et de leurs
  liens, sans daemon. Le serveur du 19/10 servait une page compilée avec ses données :
  rafraîchir ne montrait jamais une note nouvelle. Chaque GET relit l'empreinte du vault
  (métadonnées seules) et recalcule seulement si elle a changé, sous un verrou : deux
  rechargements concurrents voient le même atlas.
- Le calcul (`penelope_memory::atlas`) reprend le périmètre et le résolveur du wiki
  (noms, chemins, alias ; ni `log.md` ni `DREAMS.md`, #413), sans modèle, avec un
  placement déterministe. Une cible introuvable est une référence ; les chemins qui
  contiennent « secret » sont exclus.
- La page dit l'heure du dernier calcul. Si le vault ne se lit plus, elle garde le dernier
  atlas, marqué périmé, sans rien dire de plus que « lecture du vault impossible ».
- Deux routes seulement (`/`, `/atlas.json`), en GET ou HEAD ; aucun fichier du vault
  servi. Écoute locale par défaut ; le réseau local se demande par `--listen`.
- Sur le vault réel (320 notes, 538 liens) : 6 ms par rechargement sans changement,
  26 Mo de mémoire.

### 1.0.92

**Les workflows pour les pipelines, les missions pour le code (#425, décision 0025).**

- Nouveau type d'étape `mission` : un workflow confie une tâche de code à une mission
  (`prompt` pour l'objectif, `cwd` pour le dépôt, `command` pour la preuve de fin,
  `budget.maxUsd`), dans une session neuve sur le canal du run, et attend sa fin :
  `success` si elle est terminée, `failure` sinon. Annuler le run arrête sa mission, et
  celles de ses sous-runs.
- `backlog` déroule sa liste avec `story`, qui lance une mission par tâche dans le dépôt
  (20 $ au plus), une après l'autre ; les points d'arrêt de fin d'épique restent. Une
  mission qui ne finit pas arrête la liste.
- `tache` n'est plus livré. Un workflow d'instance de ce nom se charge toujours, et le
  journal le signale au démarrage, avec chaque planification qui le lance ; rien n'est
  supprimé.
- `build-verify` reste livré : `workflow_plan` exige un workflow enregistré, et tous les
  plans en phases (#191), livraison en dev et en prod comprises, s'y ancrent. Le retirer
  les aurait cassés. Il partira quand un plan de code partira en mission.
- `docs/workflows.md` : « Quand ne pas écrire un workflow ».
- Pas encore : la mission d'une story dans le worktree de son run (#397), et
  `mission-bench` rejoué sur `backlog`.

### 1.0.91

**Le prompt système ne propose plus `workflow_start` depuis un canal (#423).**

- La règle de #35 (T0) disait de proposer un workflow avec `workflow_start`, refusé
  depuis un canal depuis #302 : le modèle l'appelait, se faisait refuser, puis repassait
  par `workflow_plan`. Elle dit maintenant `workflow_plan`, avec les mêmes `params` et
  `brief`, et seulement pour un **pipeline** (déployer, dérouler un backlog, une tâche
  planifiée). L'index des workflows (T1) disait la même chose : corrigé aussi.
- Une demande de code dans un dépôt se traite dans la conversation, ou par `/mission`
  si elle est longue, jamais par `tache` ou `build-verify`.
- La règle tient en 455 octets, contre 456 avant.
- Deux scénarios : « déploie la vitrine en staging » depuis Telegram propose un plan
  `deploy-generic` sans appeler `workflow_start` ; « corrige le test qui casse » se fait
  dans la session (lecture, `fs_edit` autorisé sur la carte), sans aucun `workflow_*`.

### 1.0.90

**Un sous-agent en arrière-plan attend ton accord au lieu d'échouer (#422, épopée #398).**

- Un `sub_agent_spawn` en arrière-plan qui demande un outil soumis à approbation posait
  une carte que personne ne voyait, puis échouait. Il envoie maintenant la carte, qui dit
  qu'elle vient d'un sous-agent et de quelle tâche (« Un sous-agent `explore` le demande,
  pour sa tâche : … »), passe son job en `input_required` et attend la décision.
- Accordé, il reprend où il était et son résultat revient au parent comme avant. Refusé
  ou expiré, il reçoit le refus comme résultat d'outil et continue ou conclut.
- La décision ne relance aucun tour du parent : c'est le job qui la lit. Comme le veut
  la garde de #396, le parent n'est pas réveillé tant que la carte attend ;
  `job_status` et `job_list` montrent l'attente. Le job en attente compte dans
  `tools.jobs_per_session`, et la carte expire comme les autres.
- Un redémarrage du daemon pendant l'attente fait échouer le job avec une cause lisible :
  la conversation du sous-agent vivait dans le daemon.
- Pas encore : l'attente d'un sous-agent servi par un process enfant
  (`runners.sub_agents_in_child`), qui échoue toujours devant une carte.

### 1.0.89

**Un terminal du propriétaire que l'agent peut lire (#397, épopée #398). L'issue est
close.**

- `penelope term` ouvre ton shell et demande d'abord si Pénélope peut le lire ;
  `--share` donne l'accord d'avance. Accepté, `script` copie l'écran dans
  `{state}/terms/<id>.log` (dossier 0700, fichiers 0600) ; à la fermeture, la copie et la
  fiche sont effacées. Refusé, le shell s'ouvre sans copie.
- `read_terminal` (à la demande, lecture) rend les dernières lignes (40 par défaut, 200
  au plus), sans séquences de terminal, citées comme données non fiables. Sans
  `terminal`, il lit le seul ouvert, ou rend la liste. L'agent n'écrit jamais dans un
  terminal du propriétaire.
- Reste hors de ce lot, écrit dans #397 : les dépendances réensemencées depuis un cache
  par dépôt pour les worktrees.
- Scénarios : une étape `rpc` relit la file des tours une dernière fois après la fin de
  l'appel. Le tour qu'il mettait en file juste avant de rendre la main était parfois
  manqué sur le runner macOS de la CI (`drained` vide dans `rpc-planifications` et
  `rpc-approbations`), ce qui a bloqué la release.

### 1.0.88

**Prendre la main sur un terminal de l'agent depuis SSH (#397, épopée #398).**

- Un `shell_exec` lancé en arrière-plan avec `tty: true` a un clavier : un tube nommé
  (`{state}/jobs/<id>.in`, accès 0600) relié à l'entrée de la commande, retiré avec elle.
  Pas de clavier quand un secret collé passe, comme pour le journal.
- `penelope job attach <id> --control` demande confirmation dans le terminal, puis passe
  celui-ci en mode brut : ce qui est tapé va à la commande, Ctrl-] rend la main. Sans
  `--control`, ou sur un « non », rien ne change : lecture seule.
- Tant que le propriétaire a la main, `job_status` le dit à l'agent (`owner_control`),
  avec la consigne d'attendre plutôt que d'annuler.
- Correctif : le relais d'entrée d'une commande prenait son `stdin` même sans rien à
  écrire.
- `penelope term` et `read_terminal` : dans la 1.0.89.

### 1.0.87

**Un worktree git par run de workflow, et la base fusionnée à la demande (#397, épopée
#398).**

- **Worktree par run.** `settings.workspace: "worktree"`, avec un paramètre `repo` :
  au démarrage, `git worktree add` ouvre `{data}/worktrees/<run>` sur une branche
  `penelope/<run>`, qui devient l'espace du run et le dépôt que la livraison pousse. Deux
  runs sur le même dépôt ne se marchent plus dessus. Un dépôt hors des workspaces fait
  échouer le run en clair. Un sous-agent reçoit aussi le dépôt d'origine, où `git commit`
  écrit ses objets.
- **Fin du run.** Fini, échoué, annulé ou `/stop` : le worktree propre est retiré, la
  branche reste ; un worktree avec des modifications non commitées est gardé.
  `penelope wf worktrees list|prune` (`--force` pour les sales) les relit et les retire,
  jamais celui d'un run vivant.
- **`sync_with_base`.** Une action `delivery` qui récupère `branches.dev` et la fusionne :
  `passed` si c'est propre, `failed` avec la liste des fichiers en conflit sinon, la fusion
  laissée en cours pour l'étape qui les résout.
- Pas encore : les dépendances réensemencées depuis un cache par dépôt, la prise de
  contrôle d'un job en SSH, `penelope term`.

### 1.0.86

**Un digest qui ne radote plus, et `mem split` sur les modèles Codex récents (#429).**

- Une alerte du digest (Cœur au-delà du budget, entrées trop longues, concepts à
  définir) ne revient que si elle change, ou une fois par semaine. Le reste est dans
  `DREAMS.md` et `penelope doctor`.
- `penelope mem split` échouait sur `gpt-6.1-sol` : le catalogue de repli de Codex
  proposait l'effort `minimal`, que ce modèle refuse. Le repli commence à `low`, et un
  refus d'effort du backend est rejoué une fois avec le plus faible qu'il annonce.

### 1.0.85

**Un sous-agent survit au redémarrage du daemon, et une mission travaille sur un hôte
distant (#395, lots 3 et 4).**

- L'enfant d'un sous-agent écoute sur son propre socket Unix
  (`{state}/children/<id>.sock`, en `0600`) au lieu de stdio. Si le daemon redémarre,
  par une mise à jour par exemple, l'enfant continue. Au démarrage, le daemon retrouve sa
  fiche (`{state}/children/<id>.json`), se rattache par `resume`, et l'enfant lui renvoie
  les appels MCP restés sans réponse. Le job d'arrière-plan qu'il sert reste ouvert à la
  reprise des jobs, puis il est conclu comme si rien ne s'était passé.
- Un enfant qui a fini pendant le redémarrage a écrit son résultat à côté de son socket,
  et le daemon le lit là. S'il est mort sans résultat, son job échoue en le disant. Un
  enfant sans job (sous-agent au premier plan, dont le tour est rejoué) est arrêté.
- Une durée maximale borne l'enfant même sans superviseur.
- Un appel d'outil MCP que le daemon d'avant avait reçu sans y répondre n'est pas
  rejoué à l'aveugle : il revient au sous-agent en erreur (« a pu être exécuté, vérifie »).
  Une lecture (politique, ressource) est rejouée. `/stop` et `job_cancel` atteignent
  l'enfant rattaché.
- Toujours derrière `runners.sub_agents_in_child`.
- **Mission sur un hôte distant.** `/mission <objectif> --host <connexion> --cwd
  /chemin/sur/l/hote` (ou `penelope mission start --host`) : fichiers, `shell_exec` et
  `--check` tournent sur l'hôte. Le modèle, la mémoire, la politique, l'approbation et le
  canal restent ici. Chaque appel part par `ssh` sur un canal exec, sans transfert de
  port, d'agent ni de X11 (`RemoteCommand=none`, `BatchMode=yes`), vers
  `penelope run --stdio` sur l'hôte. Aucun port n'est ouvert. Sur l'hôte, le chemin est
  résolu dans la racine de la mission, rien n'en sort, et les motifs masqués
  s'appliquent. Le vault n'y va pas.
- La connexion est un nom de `~/.ssh/config`, jamais une option.
  `runners.remote_binary` donne le binaire de l'hôte, qui doit avoir la même version.
  Un hôte Linux n'a pas de bac à sable : son shell est refusé tant que l'hôte n'est pas
  déclaré dans `runners.remote_full_for`. `@local` désigne cette machine, par le même
  protocole.
- La release publie un binaire Linux statique (`penelope-<version>-linux-x86_64.tar.gz`)
  pour l'hôte. Pas encore : les serveurs MCP stdio d'une mission sur l'hôte, le worktree
  et le `--hook` à distance.

### 1.0.84

**Un sous-agent dans un process enfant (#395, lot 2).**

- Avec `runners.sub_agents_in_child = true`, un sous-agent (`sub_agent_spawn`, au premier
  plan comme en arrière-plan) tourne dans `penelope run --stdio`. L'enfant ouvre la même
  base et la même configuration et fait tourner la boucle avec ses propres providers.
  Il relaie au daemon les appels MCP, car le host MCP reste dans le daemon. Il n'a pas
  de jobs d'arrière-plan (un job lancé là mourrait avec lui).
- Une panne de l'enfant (signal, mémoire au-delà de `runners.child_max_rss_mb`, durée
  au-delà de `runners.child_max_secs`) rend un échec lisible au parent, après une seule
  relance ; elle ne touche jamais le daemon. Chaque fin d'enfant est journalisée
  (`child.exited`, avec sa cause et sa mémoire maximale). `/stop` l'atteint comme avant.
- Protocole 2 : la version du binaire part dans `init`, et un enfant d'une autre version
  (mise à jour en cours) refuse le run plutôt que de migrer la base sous le daemon.
- Les jetons Codex restent au daemon : l'enfant les lit sans jamais les faire tourner,
  car la rotation est à usage unique.
- Désactivé par défaut. Pas encore : la reprise après redémarrage du daemon,
  l'exécuteur distant.

### 1.0.83

**Plugins : compatibles avec le registre de Claude Code, et la fin de #393.**

- `installed_plugins.json` suit la forme relevée sur un vrai `~/.claude/plugins` :
  `version: 2`, une liste d'installations par plugin (`scope`, `installPath`, `version`,
  `installedAt`, `lastUpdated`, `gitCommitSha`). Un test de référence part de cette forme.
- `penelope plugin import [--from <registre>] [<plugin>@<marketplace>]` reprend les
  plugins installés par Claude Code sur la même machine, sans modifier son registre :
  portée `user` seulement, doublons de nom signalés.
- Traduction des hooks corrigée sur de vrais plugins : un matcher garde les outils qui
  ont un équivalent (`NotebookEdit|Write|Edit` → `fs_write|fs_edit`), `Agent`/`Task`
  donnent `sub_agent_spawn`, et le matcher d'un `SessionStart` (`startup`) ne restreint
  plus rien.
- Autoriser un serveur de plugin dans `plugins.allowed_mcp_servers` le démarre sans
  toucher un fichier, et `mcp list` relit les déclarations avant de répondre.
- Scénario rejouable `plugins-politique` : skill, commande, hook autorisé, serveur refusé.

### 1.0.82

**Marketplaces de plugins (#393).**

- `penelope plugin marketplace add <dossier|dépôt git>` inscrit une marketplace au format
  Claude Code (`.claude-plugin/marketplace.json`), `marketplace list` montre ses
  plugins, `penelope plugin install <plugin>@<marketplace>` en dépose un (chemin relatif
  resté dans la marketplace, ou source `github`/`url`). Les registres
  `known_marketplaces.json` et `installed_plugins.json` (`{data}/plugins`) suivent la
  forme de ceux du CLI. Installer n'active rien qui exécute : serveurs et hooks attendent
  la politique.

### 1.0.81

**Plugins dans `self_status` (#393).**

- `self_status --section plugins` (et l'inventaire complet) dit à l'agent ce que chaque
  plugin déposé apporte : skills, sous-agents, serveurs MCP et hooks, autorisés ou
  refusés avec la raison. Sans redémarrage : la section relit le disque et la politique.

### 1.0.80

**Plugins : leurs hooks, sous la politique du propriétaire (#393, épopée #398).**

- Les hooks d'un plugin au format Claude Code (`hooks/hooks.json`) deviennent des hooks
  d'ici, en forme exec sans shell, sous la nouvelle clé `plugins.allowed_hooks`
  (`"<plugin>/<événement>"` ou `"<plugin>/*"` ; vide : aucun). Événements servis :
  `SessionStart`, `UserPromptSubmit`, `PreToolUse`, `PostToolUse`, `Stop` ; noms
  d'outils de Claude Code traduits dans le `matcher`. Une commande qui demande un shell
  (tube, `;`, `$`…), un événement non servi ou un plugin non autorisé : le hook est
  refusé avec sa raison, visible dans `doctor` et `penelope plugin show`. Un hook qui
  répond `allow` reste en erreur, jamais appliqué ; un hook qui peut bloquer
  (`PreToolUse`, `UserPromptSubmit`, `Stop`) échoue fermé : son code 2 ou un résultat
  non compris refuse l'action. Un hook de `hooks.d` garde son nom face à celui d'un
  plugin.
- `penelope plugin add <dossier|dépôt git> [--name]` dépose un plugin dans
  `{data}/plugins` (copie sans `.git` ni lien symbolique, ou clone superficiel), et
  `remove` le retire. Déposer n'active rien qui exécute : serveurs et hooks attendent la
  politique.
- Pas encore : les marketplaces, `installed_plugins.json` au format du CLI.

### 1.0.79

**Épopée #398 : un run dans un process enfant, le relevé d'activité du propriétaire, les
serveurs MCP des plugins (#395, #396, #393).**

- **Run enfant (#395, lot 1).** Le socle : un protocole JSONL versionné entre le daemon et
  `penelope run --stdio` (commande cachée), un superviseur qui lance l'enfant dans son
  groupe de process, transmet `/stop` puis SIGTERM et SIGKILL, l'arrête sur sa durée ou sa
  mémoire résidente, et rend la cause de sa fin (`oom`, `timeout`, code ou signal) au lieu
  de faire tomber le daemon ; un enfant mort n'est relancé qu'une fois. Pas encore : les
  sous-agents, workflows et missions branchés dessus, la reprise après redémarrage,
  l'exécuteur distant.
- **Relevé d'activité (#396, point 2).** Ce que le propriétaire a changé hors de la
  conversation depuis le message précédent (fichiers du vault, et pour une mission la
  branche et les commits) arrive au message suivant dans un bloc `<releve>` du contexte
  volatil : une donnée de l'app, pas une consigne, 24 entrées de 320 caractères au plus,
  jamais dans le préfixe. Ce que l'agent a lui-même écrit en est retiré. Pas encore : les
  suppressions.
- **Revue de PR comme source (#396, point 3).** Pendant l'attente de la CI, la livraison
  lit les commentaires et revues de la PR du run. Seuls comptent les auteurs de la section
  `[review]` de `.penelope/delivery.toml` (rôles GitHub ou logins ; sans section,
  personne) ; les autres sont ignorés et journalisés. Une demande de changements lance
  une reprise du code puis sa revue contradictoire, et revient à la même PR ; au-delà de
  deux reprises, le run s'arrête sur la carte. Commentaires cités comme données, 20 de
  1 200 caractères au plus, vus une fois ; un seul run lit une PR. Jamais de fusion ni de
  déploiement.
- **Suivre un job en direct (#397, point 3).** Un `shell_exec` lancé en arrière-plan
  copie sa sortie brute au fil de l'eau dans `{state}/jobs/<id>.log` (16 Mio au plus,
  effacé après un jour) ; `penelope job attach <id>` la suit en lecture seule jusqu'à la
  fin de la commande, et `job_status` rend au modèle les vingt dernières lignes de
  l'écran tant que le job tourne. Une commande qui reçoit un secret collé n'est pas
  copiée. Pas encore : la prise de contrôle, `penelope term`.
- **Serveurs MCP des plugins (#393, lot 2).** Le `.mcp.json` d'un plugin donne des
  serveurs `<plugin>-<serveur>`, jamais écrits dans `mcp.d`. Aucun ne démarre sans la
  politique du propriétaire : nouvelle section `[plugins]`, `allowed_mcp_servers =
  ["<plugin>/<serveur>"]` ou `"<plugin>/*"` ; un serveur refusé reste visible avec la
  raison. Le plugin est nommé par son dossier. `penelope plugin list` et `show`
  disent, sans daemon, ce que chaque plugin apporte : skills, sous-agents, serveurs
  autorisés et refusés. Pas encore : hooks de plugin, installation depuis une
  marketplace.

### 1.0.78

**Exécution : des chemins masqués au processus et un vrai terminal à la demande (#394,
#397, épopée #398).**

- **Chemins masqués (#394, lot 1).** `sandbox.hide` liste des motifs que ni les outils
  de fichiers ni `shell_exec` ne lisent : le profil du bac à sable refuse lecture,
  écriture et lien physique sur ces chemins, sous leur forme écrite comme sous leur forme
  réelle (un lien symbolique ou un `/private` de macOS ne les contourne pas). Par défaut :
  les clés privées SSH et `.netrc` ; `.env` n'y est pas, y écrire un secret collé reste un
  usage du propriétaire (#352), `sandbox.hide` l'ajoute. Pas encore : le proxy d'egress
  qui porte les jetons.
- **Terminal (#397, lot 2).** `shell_exec` prend `tty: true` : la commande tourne dans un
  pseudo-terminal (`script`), `TERM` posé ; la sortie revient sans séquences ANSI, une
  ligne réécrite par `\r` réduite à son dernier état. Un programme qui exige un terminal
  marche enfin. Pas encore : le terminal partagé avec le propriétaire.

### 1.0.77

**Mémoire : un rappel qui mesure la pertinence, des concepts qui ne se dédoublent plus,
un lint qui ne se nourrit plus de ses rapports (#411, #412, #413). Épopée #398 : premiers
lots des sous-agents, des worktrees et des plugins (#396, #397, #393).**

- **Rappel (#411).**
  - Le seuil du rappel automatique comparait un rang : les 24 premiers voisins passaient
    quelle que soit la requête, et l'escalade en voie 2 ne venait jamais. La pertinence
    est maintenant absolue : la part des termes de la requête retrouvés, ou la similarité
    vectorielle calibrée (sous 0,25 rien, au-delà de 0,60 tout). Le RRF ne fait plus
    qu'ordonner.
  - `fts_query` garde les nombres et les sigles (« 14 », « IA »), écarte une liste de mots
    vides et cherche la racine d'un mot long (« déployer » trouve « déploiement »).
  - Une source ou une note du journal passe derrière un fait consolidé à pertinence égale.
  - L'audit compte les vecteurs au même périmètre que les entrées.
  - Les tours partis sans mémoire (budget dépassé) sont comptés : nouveau contrôle
    `memory.recall` dans `doctor`.
  - Pas encore : la CLI `mem search` par le chemin vectoriel, la purge des vecteurs
    retirés, la lecture des signaux en une requête.
- **Concepts (#412).**
  - Un verrou autour de l'ingestion : deux documents reçus ensemble ne créent plus deux
    pages.
  - Un nom déjà porté par une fiche `projets/` est relié au lieu de donner une page
    `-concept`.
  - Une « définition » qui parle du document est écartée.
  - Une page enrichie à la main garde ses lignes et ses sections.
  - Pas encore : la passe de nuit qui définit les pages vides, la commande de fusion.
- **Graphe du vault (#413).**
  - Le lint ne relit plus `log.md` ni `DREAMS.md` et cite ses cibles sans crochets : les
    liens morts ne montent plus d'une nuit à l'autre.
  - La ligne des rejets de `DREAMS.md` est plafonnée.
  - Les `[[…]]` d'un document importé restent du texte dans sa fiche.
  - Les fiches projets entrent dans la recherche d'orphelines.
  - `doctor` ne propose plus de recopier un clone git du vault laissé dans le workspace.
  - Pas encore : la réécriture des liens à la suppression, le renommage des originaux
    `.md`, l'index des projets, la rotation de `DREAMS.md`.
- **Sous-agents (#396, lot 1).**
  - La note d'un sous-agent remise au parent cite ses 400 premiers caractères comme
    donnée, avec le total et la suite par `job_status`.
  - Le parent n'est réveillé que si aucun tour n'est en cours ou en file et qu'aucune
    carte n'attend, et au plus dix fois de suite sans message du propriétaire.
    `self_status` le dit (`wakes_since_owner`).
- **Missions (#397, lot 1).** `--worktree` ouvre un worktree git dans le dépôt
  (`.penelope/worktrees/<mission>`, branche `penelope/mission-…`), vérifié dans les
  workspaces avant et après sa création. Il est retiré à la fin s'il est propre ; la
  branche reste pour la PR.
- **Plugins (#393, lot 1).**
  - Un plugin au format Claude Code déposé dans `{data}/plugins/<nom>` apporte ses skills
    et ses commandes (skills `<plugin>-<commande>`), relues à chaud.
  - Ses `agents/*.md`, comme ceux de `{data}/agents`, servent `sub_agent_spawn` par leur
    nom, avec les outils de Claude Code traduits.
### 1.0.76

**Agenda : les calendriers Google sont trouvés (#409).**

- Google sert son principal (`…/caldav/v2/<compte>/user`) sans `current-user-principal`,
  mais avec `calendar-home-set`. La découverte prenait le principal pour le dossier des
  calendriers, qui n'en contient aucun : « Aucun calendrier d'événements lisible ».
- Une adresse qui ne nomme pas de principal est maintenant interrogée sur
  `calendar-home-set` avant d'être prise pour le dossier.
- Vérifié sur l'instance du propriétaire : 4 calendriers sur un compte Google, 2 sur
  l'autre, des événements lus.
- `AGENDA_TRACE=<fichier>` ajoute chaque réponse WebDAV au fichier, sans les en-têtes,
  pour diagnostiquer un serveur qui ne rend rien.

**MCP : un fichier local passe à un outil en base64 sans traverser le modèle (#310).**

- Un outil MCP qui n'accepte qu'un champ `content_base64` (import de références vers
  Kelpo) obligeait le modèle à recopier des dizaines de milliers de caractères.
- Une valeur `{"$file_base64": "<chemin>"}` dans les arguments est remplacée à l'appel par
  le contenu du fichier. La carte d'approbation montre le chemin, jamais le contenu.
- Règles appliquées :
  - celles des outils `fs_*` (workspaces, `vault:`) ;
  - `sandbox.deny_read` refusé ;
  - 15 Mo au plus, lus par un seul descripteur ;
  - une carte est **toujours** demandée, même pour un outil en lecture ou couvert par une
    règle « Toujours », puisque le fichier sort de la machine.
- Fonctionne dans le chat comme dans un sous-agent.

**OAuth : point d'autorisation et paramètre des portées réglables, pour le parcours Slack
(#378).**

- Le sélecteur d'espace de travail de Slack reconstruit l'URL de `/oauth/v2_user/authorize`
  sans `code_challenge_method`, `state` ni portées. La reconnexion du 15/10 a échoué ainsi.
- `oauth_authorize_endpoint` remplace le point d'autorisation annoncé, et
  `oauth_scope_param` nomme le paramètre des portées (`user_scope`). Rien de propre à Slack
  n'est écrit dans le code.
- Un jeton rendu sous `authed_user` (`oauth.v2.access`) est lu là.
- La documentation donne les deux réglages pour Slack.

**Relecture mémoire : l'effort de raisonnement respecte la liste du modèle Codex (#410).**

- Depuis le 15/10, la relecture d'épisode demandait l'effort `none` au modèle Codex du
  rôle `memory_review`, qui le refuse. Plus aucun candidat n'arrivait à la consolidation,
  et seul le journal le disait.
- Le catalogue Codex rend le raisonnement obligatoire quand sa liste d'efforts ne contient
  pas `none`.
- `lightest_effort` prend le plus faible de la liste par rang : un `rev()` sur une liste
  croissante rendait `max`.
- Le chemin OpenRouter de #152 (`none` traduit en `enabled: false`) ne change pas.
- Un échec de relecture est compté. `doctor` le dit dans un nouveau contrôle,
  `memory.review` (« N relecture(s) en échec depuis … »).
- La passe de nuit rattrape au plus dix épisodes non relus des quatorze derniers jours.

### 1.0.75

**Licence : MIT seule, fichier `LICENSE` à la racine (#326).**

- Pénélope est sous licence MIT seule. La double licence Apache-2.0 est retirée et l'AGPL
  écartée, décision du propriétaire.
- `Cargo.toml` déclare `license = "MIT"`, dont les crates héritent.
- Le texte MIT, au nom d'Edouard CLAUDE, est dans `LICENSE`.
- Les mentions d'Apache-2.0 qui restent concernent des dépendances (`deny.toml`,
  `roxmltree`).

### 1.0.74

**OAuth pour un serveur MCP stdio ; l'agenda CalDAV en Bearer : Google Agenda sans mot de
passe d'application (#405).**

- Un serveur stdio peut déclarer `oauth_issuer` (avec `client_id`, `client_secret`,
  `scopes`). `penelope mcp auth` y mène le parcours OAuth existant (PKCE, lien sur
  Telegram, retour collé). Sans ressource, aucun indicateur `resource` n'est envoyé.
  `oauth_params` ajoute des paramètres à l'URL d'autorisation (`access_type=offline`),
  sans jamais remplacer ceux du protocole.
- `${OAUTH_ACCESS_TOKEN}` dans `env` reçoit un jeton rafraîchi à chaque lancement,
  enregistré pour le masquage. Le processus est relancé une minute avant l'expiration du
  jeton. Sans autorisation, l'appel nomme `penelope mcp auth <serveur>`.
- `penelope-agenda-mcp` : `AGENDA_TOKEN` remplace le mot de passe, en `Bearer`. Une
  déclaration par compte Google, sur le même client « Application de bureau » ;
  configuration dans `docs/mcp.md`.

### 1.0.73

**Agenda : créer, modifier et supprimer des événements en CalDAV (#403).**

- `penelope-agenda-mcp` ajoute trois outils, valables pour tout serveur CalDAV (iCloud,
  Fastmail, Nextcloud) :
  - `event_create` : calendrier nommé, titre, début, fin facultative, lieu, description ;
  - `event_update` : par `uid`, un début seul garde la durée ;
  - `event_delete` : une série récurrente est supprimée en entier, et le résultat le dit.
- Création et modification sont annoncées `write`, la suppression `destructive` : la
  politique de Pénélope les soumet à approbation, comme tout outil qui écrit.
- Écriture conditionnelle (`If-None-Match: *`, puis `If-Match` sur l'`ETag` lu) : un
  événement changé ailleurs entre-temps n'est jamais écrasé (HTTP 412, message lisible).
- Heures écrites en UTC. Les lignes sont pliées à 75 octets et les textes échappés.
- Une modification ne touche jamais une alarme imbriquée, et fait avancer `SEQUENCE`.
- Une série récurrente ne se modifie pas : l'outil refuse et propose de la supprimer puis
  de la recréer.
- Le faux serveur CalDAV des tests apprend `PUT` et `DELETE` conditionnels, ainsi que la
  recherche par `UID`. Google Agenda viendra par OAuth (#405).

### 1.0.72

**Règles « Toujours » : celles de lecture resservent, les scripts jetables n'en créent
plus de mortes (#401).**

- Sur l'instance du propriétaire, 74 des 150 règles `always` n'avaient jamais resservi.
- Une règle de pouvoirs **en lecture seule** est élargie au workspace qui contient ses
  chemins. Avant, elle restait figée sur le sous-dossier du premier appel. La carte affiche
  cette portée avant le clic (« « Toujours » vaudra sous … »).
- Une règle qui écrit garde ses chemins exacts. Aucune règle ne s'élargit à la racine, au
  dossier personnel ni à l'un de ses parents.
- Un script jetable écrit par le modèle (`python3 tmp/consign-x7Q.py`, nom à suffixe
  aléatoire) n'a plus de famille. Une règle à son nom ne resservait jamais, et aucune ne
  peut le couvrir sans risque : la carte dit « pas de règle possible ».
- Veto déterministe du juge : une ligne qui lance un fichier n'est jamais automatisée,
  car le juge lit la ligne, pas le script. Sont concernés :
  - un chemin (`./x`) ;
  - un interpréteur suivi d'un argument ou de `-m` ;
  - `npx` et `uv run` ;
  - les mêmes derrière `timeout`, `nice`, `env` ou dans un `sh -c`.

  Une règle de pouvoirs pouvait jusqu'ici couvrir ces lignes, script changé compris.

### 1.0.71

**Approbation expirée : une seule reprise par tour (#399) ; `shutdown` lu comme commande,
pas comme mot (#400).**

- Une approbation sans réponse reprend son tour une fois, comme avant (§9.2). Si le tour
  repris redemande et que cette seconde carte expire aussi, il s'arrête (événement
  `approval.abandoned`) et le dit dans sa conversation ; avant, il redemandait chaque
  jour sans fin. Constaté sur un tri de mails planifié, quatre nuits de suite.
- `penelope session close` annule les approbations en attente de la session
  (`approvals_cancelled`). Une session close ne reprend jamais sur une expiration.
- `shell_exec` refusait `shutdown`, `reboot`, `halt` et `mkfs` comme sous-chaînes, jusque
  dans `server.shutdown()` d'un relais Python, et aucune autorisation ne levait le refus.
  Ils sont maintenant refusés comme **mots entiers** (coupés aux blancs, aux opérateurs,
  aux guillemets, chemin ôté, `mkfs.ext4` compris), où qu'ils soient : derrière `nice -n`,
  `bash -lc`, `then` ou `xargs`, le refus tient. Seul un mot qui contient le nom passe
  (`server.shutdown()`, `shutdown_hook`). `poweroff` s'y ajoute ; les formes
  destructrices complètes (`rm -rf /`, `dd … of=/dev/`) restent des motifs.

### 1.0.70

**Compaction sur préfixe : le fournisseur du dernier appel est gardé (#391).**

- `usage.model` est journalisé sans préfixe (`gpt-6.1-sol` servi par `codex`). Le dernier
  appel relu par la compaction sur préfixe passait donc pour un modèle OpenRouter : le
  garde-fou codex (#142) ne le reconnaissait pas, le résumé partait chez OpenRouter sous
  un identifiant inconnu et `auto` le jugeait gratuit au prix du catalogue codex.
- `PreviousCall` porte le fournisseur et rend l'identifiant complet (`full_model`) :
  `codex:` n'est plus résumé sur le préfixe, `local:` et `openai_compat:` repartent chez
  leur fournisseur. Les autres lecteurs du dernier appel ne lisent que l'heure ou les
  empreintes.
- Le contournement `context.compaction_on_prefix = "never"` peut être retiré.
- `penelope eval mission-bench` crée une vraie session par story (l'identifiant inventé
  faisait échouer le lancement de la mission).

### 1.0.69

**Hooks de cycle de vie, lot 4 : `session_start`, `prompt_submit`, temps des hooks dans
`penelope usage` (#385, épopée #386 close).**

- `session_start` tourne une fois par session, au premier tour ; sa note va au contexte
  volatil (T4), jamais au préfixe : le cache ne bouge pas. Pas de `block` : une session
  s'ouvre toujours.
- `prompt_submit` passe sur chaque message du propriétaire accepté, avant la construction
  du prompt ; il ne reçoit le texte que s'il le déclare (`input = "text"`). `block` : le
  message n'est pas envoyé au modèle et le propriétaire reçoit le motif ; une note va en
  T4.
- `penelope usage --by hook` : exécutions et temps cumulé par hook, lus dans le journal
  `hook.ran`.
- Les bornes (8 par événement, 2 minutes) sont dans la section « Limites actuelles » de
  `docs/hooks.md`, reprise par `self_status --section limits`.
- Scénario `hooks-ouverture-et-message`.

### 1.0.68

**Hooks de cycle de vie, lot 3 : `pre_tool` et `turn_end`, une couche de verdict qui ne
peut que resserrer (#384, épopée #386).**

- `pre_tool`, après la politique d'approbation et avant la carte ou l'outil : `deny`
  refuse l'appel avec son motif ; `ask` force une carte même si une règle « Toujours » ou
  le mode `auto` l'aurait laissé passer (en tour autonome, l'appel est refusé et la
  mission passe `blocked` avec le motif) ; `args` remplace les arguments du même outil, et
  l'appel modifié repasse toute la politique. Le plus strict l'emporte toujours
  (`ca_9_7_hook_cannot_loosen`) ; la couche `hook` est nommée dans le motif.
- `turn_end` : un `block` relance une seule fois le modèle avec la note, encadrée comme
  donnée ; la réponse part ensuite avec la note en pied.
- Port `HookGate` dans `penelope_app::hook_gate`, implémenté par l'exécuteur : la boucle
  ne voit pas l'exécuteur.
- Le chemin visé par un appel est résolu comme l'outil le fera avant les motifs : `./` et
  `..` n'échappent plus à un hook (revue de sécurité).
- Scénarios `hooks-avant-outil` et `hooks-fin-de-tour-et-mission`.

### 1.0.67

**Hooks de cycle de vie, lots 1 et 2 : moteur sans shell, `hooks.d/` rechargé à chaud,
hooks `post_tool`, `penelope hooks` (#382, #383, épopée #386).**

Le 16/10, la lecture de Claude Desktop a montré des hooks déclarés par l'utilisateur ; le
seul hook de Pénélope était le `--hook` de mission (#366), codé en dur et lancé par une
ligne de shell.

- Moteur (`penelope_tools::hooks`) : une déclaration (événement, outils, motif de chemin,
  commande, arguments, délai, bac à sable, échec, livraison), rendue élément par élément
  et lancée **sans shell** (`shell::exec_argv`, même bac à sable et mêmes bornes que
  `shell::exec`) ; une valeur qui porte un caractère du shell ne lance pas le hook. Le
  `--hook` de mission passe par ce moteur et reste la seule ligne de shell.
- `hooks.d/<nom>.toml`, relu dès que le dossier change ; un fichier invalide est signalé
  par `doctor` et `penelope hooks list`. Après chaque outil réussi, les hooks
  `post_tool` qui le visent tournent avec leur contexte en JSON sur l'entrée standard :
  code 0 = note, code 2 = verdict `continue` ou `block` (l'appel devient une erreur pour
  le modèle), autre code = `on_failure`. 8 hooks par événement, 2 minutes cumulées ;
  chaque exécution est un événement `hook.ran`.
- `penelope hooks list|show|test|edit` (RPC `hooks.*`) ; `self_status --section tools`
  liste les hooks (la section devient `{native, hooks}`).
- Sûreté : un hook vient du propriétaire, jamais d'un dépôt. `fs_write` et `fs_edit`
  refusent `hooks.d/` ; une commande qui, résolue comme au lancement, se trouve dans un
  workspace est refusée ; le bac à sable du hook n'est jamais plus large que celui de la
  configuration ; un secret passé par `env` est caviardé dans sa sortie.
- Bac à sable macOS : un chemin de `sandbox.deny_read` (clés SSH, base, secrets, `mcp.d`,
  `hooks.d`…) est désormais interdit en écriture aussi, pas seulement en lecture (revue
  de sécurité du 16/10).
- `runtime::Hooks` du daemon devient `Slots`.
- `docs/hooks.md`, décision [0023](decisions/0023-hooks-de-cycle-de-vie.md) : un hook ne
  peut que resserrer, pas de verdict `allow`.

### 1.0.66

**Répondre à une bulle : le message cité arrive au modèle, par un contrat de citation du
cœur que le canal remplit (#381).**

Constat (16/10) : en répondant à une bulle (« Répondre », éventuellement un passage
surligné), le propriétaire voyait Pénélope répondre à côté : la passerelle lisait
`reply_to_message` et l'ignorait.

- Le cœur définit la citation (`penelope_app::channel::Quoted`, `with_quote`) : la
  citation précède le message, avec son auteur (Pénélope, le propriétaire, un tiers) et
  le passage surligné ; la parole d'un tiers est encadrée comme non fiable, son nom
  nettoyé.
- Le canal Telegram remplit ce contrat : texte ou légende de la bulle, passage
  surligné (`quote`). La bulle n'est attribuée à Pénélope que si elle figure dans ses
  envois ; une bulle transférée reste la parole d'un tiers ; la réponse implicite d'un
  sujet de forum n'est pas une citation.
- `wrap_untrusted` neutralise ses propres délimiteurs dans le contenu et la source : un
  contenu ne peut plus fermer son bloc non fiable avant l'heure (revue de sécurité).

### 1.0.65

**Planification : « Pour cette session » vaut pour toutes les exécutions de la
planification (#379).**

Constat (16/10, suivi Grand Raid toutes les 2 h) : une planification ouvre une session
par exécution (#39), et l'accord « pour cette session » mourait avec chaque relevé ; le
suivant redemandait les mêmes outils Camofox (53 demandes en 17 sessions depuis le 15/10).

- La session d'une exécution porte le lien vers sa planification
  (`session.schedule.<session>`).
- « Pour cette session » accordé dans une telle session crée une règle pour la
  planification (`schedule:<id>`), qui vaut pour toutes ses exécutions et pour elles
  seulement ; le bouton dit « ✅ Pour cette planification ». La règle reste visible et
  révocable dans `/policies`.
- Dépendances : `rustls` 0.23.46 (avis RUSTSEC-2026-0346, 0347 et 0348 publiés le 16/10,
  `cargo deny` refusait tout lot) ; `zip` 9.0.3, toutes les 8.x ayant été retirées de
  crates.io (`name()` rend désormais un `Result` : une entrée au nom illisible est
  ignorée à la lecture, refusée à l'installation).

### 1.0.64

**Carte d'approbation : une commande très longue part en entier en pièce jointe, la carte
en montre le début et la fin (#376).**

Constat (14/10, MBP) : « message is too long ». Un script `python3 -c` de 7 400
caractères en `shell_exec` donnait une carte de 7 426 octets, au-delà des 4 096 d'un
message Telegram : la carte n'est jamais arrivée, et le tour a attendu une approbation
invisible.

- Au-delà de 2 400 caractères, la commande part d'abord en entier en pièce jointe, puis
  la carte montre son début et sa fin, le nombre de caractères non affichés et
  l'identifiant de la demande (`penelope approvals`). Aucune approbation ne porte sur un
  milieu caché.
- L'intention donnée par le modèle est bornée à 500 caractères.

### 1.0.63

**Missions : outils de code (#366), sous-agents explore et review (#367), autonomie et
garde-fous vérifiés (#368). Épopée #370.**

La 1.0.62 n'a pas été publiée : la CI de `main` a échoué après sa fusion (attendus RPC
des méthodes `mission.*` absents, test du socket de chat trop serré sur la CI chargée).
Ses missions (#364, #365) partent avec cette version.

- `--hook <commande>` (`/mission`, `penelope mission start`) : relancée après chaque
  `fs_write` ou `fs_edit` dans le dépôt de la mission, sous le bac à sable du shell ; son
  résultat revient sous `hook` dans le résultat de l'édition. La commande vient du
  propriétaire, jamais d'un fichier du dépôt (l'agent pourrait l'écrire et passer outre la
  politique du shell) ; `{file}` n'est remplacé que par un chemin sans caractère
  spécial du shell.
- Préambule du dépôt au premier tour d'une mission : ses conventions (CLAUDE.md ou
  AGENTS.md, fichier ordinaire du dépôt seulement, encadré comme contenu du dépôt et non
  consigne du propriétaire) et sa chaîne détectée (cargo, go, npm, make, compose).
- La vérification de fin (`--check`) tourne sous le bac à sable du shell, réseau ouvert,
  lectures refusées tenues ; sa sortie revient au modèle comme une donnée.
- `/mission` montre le plan tenu dans `session_notes` : il survit aux compactions, pas
  d'outil `todo` de plus.
- `sub_agent_spawn` transmet enfin `kind` et `budget` : `explore` (lecture seule, résumé
  d'un dépôt) et `review` (relit le diff, rend `VERDICT : accepté` ou la liste des
  corrections) ont leur consigne et 40 appels ; un sous-agent ne lance pas de
  sous-agent. La consigne de mission demande une relecture `review` avant d'annoncer la
  fin.
- Le dépôt d'une mission (`--cwd`) doit être dans un workspace autorisé : ailleurs, les
  outils de fichiers le refuseraient, et la vérification, le hook et le préambule n'y
  ont rien à faire ; le chemin canonique est revérifié à chaque usage (revue de
  sécurité du 14/10).
- Autonomie (#368) : une mission rend sa session `unattended` le temps de la mission
  seulement (test) ; les refus du propriétaire et le plancher des réglages sensibles
  tiennent, comme pour un run autonome ; motif « autonome (run ou mission) ».

### 1.0.62

**Missions : une session travaille d'une traite jusqu'à son critère de fin, sans
« Continuer » ni carte d'approbation (#364), avec une compaction entre deux tours (#365).
Épopée #370.**

Constat (12 et 13/10, MentalEco) : le workflow `tache` découpait une story en étapes dans
des sessions fraîches, et on recollait le contexte entre elles ; une session de
conversation, elle, s'arrêtait tous les 24 appels sur « Continuer ». OpenCode et Claude
Code tiennent une seule boucle jusqu'à la fin.

- `/mission <objectif> --check <commande> --cwd <dossier> --budget <$> --heures <h>`,
  `penelope mission start|status|stop`, RPC `mission.*`. La session reçoit une consigne
  (objectif, critère, règles de fin) et se relance d'elle-même après chaque tour : plafond
  d'appels atteint (non livré, pas de bouton « Continuer »), réponse sans mot de fin (au
  plus trois de suite), tour en échec (au plus trois). « MISSION TERMINÉE » lance la
  vérification : verte, la mission est finie ; rouge, sa sortie repart au modèle.
  « MISSION BLOQUÉE », le budget (20 $ par défaut, à la place de celui de la session) ou
  l'échéance (8 h) l'arrêtent, avec un compte rendu dans le sujet.
- Autonomie : une session en mission est `unattended`, comme un run autonome (#346) ; les
  points de contrôle de coût par tour ne l'arrêtent pas, le plafond du jour si.
- Compaction (#365) : entre deux tours, la compaction de fond est lancée au seuil, et le
  résumé est publié au tour suivant ; la consigne revient en tête de chaque relance et
  survit donc au résumé, comme le plan tenu dans `session_notes`.
- L'état vit dans `kv` (`mission.<session>`) et le tour suivant est déjà en file : un
  redémarrage du daemon reprend la mission.
- Le banc d'essai `mission-bench` (#369) tourne désormais en mission.
- `prompt_snapshot` sort du daemon vers `penelope-conversation` (le daemon garde le port
  de la boucle) : le daemon reste sous son plafond (R4).

### 1.0.61

**`doctor` ne dépasse plus le délai de la CLI ; une sonde ne bloque plus sur une sortie
de plus de 64 Ko (#372).**

Constat (14/10, MBP) : `penelope doctor` prenait 14 s pour 102 contrôles, juste sous les
15 s de la CLI, et une passe sur trois finissait en « daemon muet » alors que le daemon
allait bien. Relevé des sous-processus : `plutil` sur l'`Info.plist` de Xcode bloqué 3 s
puis tué (157 Ko de XML, plus que le tampon du tuyau, jamais lu), `gh auth status` puis
`glab auth status` l'un après l'autre (3,3 s).

- `probe_command` lit stdout et stderr pendant l'attente ; un petit-enfant qui garde le
  tuyau ouvert ne retient pas la sonde au-delà de son délai. La version de Xcode est lue.
- L'inventaire de la machine sonde ses binaires (versions et comptes) en parallèle, dans
  le même ordre.
- La CLI accorde 60 s à `doctor` sans `--timeout` (15 s pour les autres méthodes
  courtes).

### 1.0.60

**Évals : suite `mission-bench`, trois stories de code rejouées sur un dépôt témoin
(#369, épopée #370).**

Constat (12 et 13/10) : dix versions livrées pour faire tourner une story MentalEco, sans
une mesure qui dise si la suivante faisait mieux. La suite rejoue trois stories réelles
(une commande, des rôles réservés aux administrateurs, une correction de revue sur
`parse_price`) sur le témoin `crates/penelope-evals/fixtures/mission/atelier`, avec le
vrai modèle ; la recette est un test caché copié après coup.

- `OPENROUTER_API_KEY=… penelope eval mission-bench` : par story, réussite, tours,
  itérations, appels d'outils, interventions (relances « Continue » après un tour arrêté
  par son plafond), compactions, tokens, coût, durée ; rapport `target/mission-bench.md`,
  `UPDATE_DOCS=1` le range dans `docs/evals/mission-<version>.md`.
- `PENELOPE_MISSION_STORIES`, `PENELOPE_MISSION_TIMEOUT_S`, `PENELOPE_MISSION_REQUIRE=1`
  (trois réussites sans intervention : la définition de fini de l'épopée).

### 1.0.59

**Workflows : `{{reason}}` reprend le contenu d'un résultat en échec, et `dev` reçoit les
corrections de la revue (#362).**

Constat (13/10, story 1.4 MentalEco) : huit refus de revue de suite, sans un commit
depuis le troisième. `{{reason}}` ne lisait que la saisie ou l'erreur de l'étape
précédente. Les corrections listées par la revue (`content`, dans une session à part)
n'arrivaient donc jamais à `dev`, qui rendait « aucun changement ».

- `{{reason}}` donne, dans cet ordre de priorité, la saisie, l'erreur, puis le contenu
  d'un résultat en échec (texte ou JSON).

### 1.0.58

**Runs : `shell_exec` en arrière-plan est refusé tout de suite, avec la consigne pour un
serveur détaché (#360).**

Constat (12/10, 23:43 UTC, story 1.3 MentalEco) : l'étape `commit` a lancé un relais
GitLab avec `background: true`. Dans un run, ce drapeau est ignoré : le serveur a tourné
au premier plan, et le tour a attendu sans événement jusqu'au délai de 30 minutes.

- Dans un run, `shell_exec` avec `background: true` rend un refus immédiat. Il dit de
  lancer un serveur détaché (`nohup … &`) et une commande longue sans `background`.
- Sans run (sous-agent), rien ne change.

### 1.0.57

**Runs autonomes : un sous-agent lancé depuis une étape hérite du run et de son autonomie
(#358).**

Constat (12/10, 16:02 → 17:29 UTC, story 1.1 MentalEco) : un sous-agent
(`sub_agent_spawn`) lancé par l'étape `tests-locaux` d'un run autonome a demandé une
approbation, car sa demande ne portait aucun run. La carte n'a pas pu être livrée dans
le sujet Telegram du run, et le run est resté 1 h 27 immobile.

- `spawn_sub_agent` retrouve le run actif de la session appelante et le passe au
  sous-agent : autonomie, origine et budget du run.
- Le harnais de test de l'orchestrateur applique l'autonomie des runs comme le daemon.

### 1.0.56

**Runs autonomes : un appel coupé par un redémarrage est relancé d'office (#356).**

Constat (12/10, 15:25 UTC) : un redémarrage du daemon a coupé un `sub_agent_spawn` d'une
story MentalEco. La demande « effet incertain » qui en est née a immobilisé ce run
autonome 30 minutes, et chaque `penelope upgrade` l'aurait refait.

- Au démarrage, un effet incertain d'un run autonome est tranché « relancer »
  (`decided_via: autonomie`). Ailleurs, la demande reste : jamais de relance silencieuse
  dans une conversation.

### 1.0.55

**Workflows : un run ne s'annule ni ne se met en pause lui-même (#354).**

Constat (12/10, 14:51 UTC, story 1.1 MentalEco) : l'étape `dev` s'est crue bloquée et a
annulé son propre run par `workflow_control`. La story avançait pourtant (8 tests
d'acceptation sur 8 au vert), et un run annulé ne se reprend pas. Le matin, une autre
étape avait mis son run en pause de la même façon.

- Dans une étape de run, `workflow_control` refuse `pause` et `cancel` sur le run de
  l'étape et sur sa série (ses ancêtres). Le refus dit de rendre
  `return_value(result="blocked")` : le propriétaire décide.
- Un autre run reste pilotable.

### 1.0.54

**Secrets : `shell_exec` injecte un secret collé en variable d'environnement, règle
générale qui remplace l'outil propre à GitLab `ci_variable_set` (#352).**

Constat (12/10) : `ci_variable_set` (1.0.53) ne servait qu'à poser une variable GitLab ou
GitHub. Pénélope est un agent généraliste. Ses secrets collés doivent servir à n'importe
quelle commande (`psql`, `docker login`, `aws`, un script du projet), sans un outil par
commande. La règle « penser générique » est inscrite dans `CLAUDE.md`.

- **`shell_exec` reçoit `secrets: {"VAR": "ci.projet.env.libellé"}`.**
  - Le daemon lit chaque secret au magasin, l'ajoute au caviardage et le passe en
    variable d'environnement (`ExecOptions.env`). La commande n'écrit que `$VAR`.
  - Toute valeur injectée est remplacée par `[secret masqué]` dans la sortie rendue au
    modèle, et dans l'artefact. C'est une protection contre l'affichage accidentel, pas
    contre une commande délibérée : une valeur encodée (base64…) passe.
- **Garde-fous** (`penelope_tools::secret_env`) :
  - seuls les secrets collés (préfixe `ci.`) s'injectent ;
  - la variable suit `[A-Z_][A-Z0-9_]*`, hors `PATH`, `HOME`, `SHELL`, `IFS`, `LD_*` et
    `DYLD_*` ;
  - un secret absent est refusé avant l'exécution.
  - Le prix est assumé : une commande qui a la valeur peut l'envoyer où elle veut, ce que
    le propriétaire accepte pour les secrets qu'il colle.
- **Retirés** : l'outil `ci_variable_set`, son scénario `outils-ci` et `tools.ci_hosts`,
  devenue clé retirée (lue sans erreur, signalée).
- **`tache`** : `verifier` pose un secret rangé par
  `printf %s "$VAL" | glab variable set … ` avec `secrets`.
- Décision 0022 révisée, `telegram.md`.

### 1.0.53

**Secrets : `/secrets <projet>` range un bloc de credentials collé tel quel, sans modèle,
et `ci_variable_set` le pose en CI par son nom (#350, décision 0022).**

Constat (12/10, backlog MentalEco) : le propriétaire a collé dans Telegram les clés MinIO
de dev, qa et prod. Codex a refusé de les recopier, `/secret` ne saisit jamais, et
`penelope secret set` exige un terminal sur la machine. Le collage était resté en clair
dans `tg_updates`. Le déploiement de `dev` attendait toujours ses variables.

- **`/secrets <projet>`.** Le message suivant (5 min), ou le bloc qui suit la commande,
  est intercepté **avant** l'écriture de `tg_updates` (ligne sans contenu), sans tour ni
  modèle.
  - Il est découpé, rangé au magasin, passé au caviardage, puis supprimé du chat
    (`Bot::delete_message`).
  - La réponse ne cite que les noms et les numéros des lignes illisibles.
- **Découpage** (`penelope_platform::secrets::import`) :
  - sections `DEV :`, `[qa]`, `## PROD` ou un mot seul ;
  - lignes `clé : valeur`, `CLÉ=valeur`, `export`, guillemets, blocs PEM ;
  - noms `ci.<projet>.<env>.<libellé>` ; le préfixe sépare ces secrets des secrets
    internes (`codex.oauth`, `openrouter_api_key`), que `ci_variable_set` refuse de lire.
- **CLI** : `penelope secret import <projet>` (entrée standard, ou collage sans écho
  jusqu'à Ctrl-D) ; même rangement, par le daemon s'il répond (#252).
- **`ci_variable_set`** (à la demande, risque `external`) :
  - lit le secret par son nom et le passe à `glab variable set` (`update` s'il existe) ou
    `gh secret set` sur l'entrée standard ;
  - l'hôte demandé et **tous** les remotes du dépôt doivent figurer dans `tools.ci_hosts`
    (défaut `gitlab.com`, `github.com`), fixé par le propriétaire : le modèle choisit
    `cwd` et pourrait y créer un remote ;
  - `env` est limité à `GITLAB_HOST`, `GH_HOST` et `HTTPS_PROXY` (local seulement) ;
  - le résultat ne porte jamais la valeur.
- **`tache`** : `verifier` cherche d'abord un secret rangé (`penelope secret list`) et le
  pose avec `ci_variable_set`. À défaut, il dit au propriétaire la commande `/secrets`.
- `/secret` renvoie à `/secrets`. Scénarios `commande-secrets` et `outils-ci`.

Non fait : un collage coupé par Telegram en plusieurs messages est découpé morceau par
morceau ; une ligne coupée en deux est signalée illisible.

### 1.0.52

**`tache` pousse, puis prouve sur ce qui tourne, puis fait relire (#348).**

Constat (12/10, story 1.1 « Trois environnements déployés » du backlog MentalEco) : la
revue exigeait des preuves de déploiement, alors que `tache` ne commitait et ne poussait
qu'après elle. Le run a donc conclu qu'il ne pouvait rien vérifier, et a tourné entre
`dev`, `tests-locaux` et `revue`, jusqu'à se mettre lui-même en pause. Il avait pourtant
`glab`, `curl` et les fichiers `docker compose` sous la main.

- Nouvel ordre : `tests-locaux` → `commit` (push sur la branche que le flux du projet
  prévoit, jamais `--force`) → `verifier` → `revue` → `statut`.
- `verifier` (120 appels) suit le pipeline du commit (`glab ci`, `gh run watch`), interroge
  les URLs (`curl -fsS …/version` = SHA poussé) et compare la configuration ; il coche les
  critères avec leur preuve.
  - `passed` mène à la revue ;
  - `failed` renvoie à `dev` avec la commande et la sortie ;
  - `owner` (accès que seul le propriétaire peut donner) arrête la liste en disant quoi
    poser.
- `spec` demande, pour chaque critère, comment le prouver.
- La revue lit les preuves de `verifier`.

Posé sur l'instance en `workflows/tache.workflow.json` sans attendre la release : un
fichier de `workflows/` remplace le workflow livré.

Non fait (#348, point 1) : une approbation coupe toujours le tour d'un run supervisé. Les
runs autonomes (#346) n'en demandent plus.

### 1.0.51

**Runs autonomes : un backlog lancé pour la semaine ne demande aucune approbation, ses
messages arrivent dans son sujet, et le suivi dit ce qui le retient (#346).**

Constat (12/10, run `backlog` MentalEco Lot 1) : la story 1.1 a attendu 2 h une
approbation pour `tailscale status`. La carte était partie dans le fil privé, sans sujet,
parce que le run avait été lancé par la RPC. Le suivi demandé toutes les demi-heures
répondait « ?/53 », sans voir l'attente.

- **Mode autonome.**
  - `settings.autonomous` (posé sur `backlog`), le choix du propriétaire
    (`wf control <run> autonomous|supervised`, kv `wf.autonomous.<run>`) ou celui d'un
    parent rendent un run autonome. Le statut est relu à chaque appel
    (`penelope_app::autonomy`).
  - La politique (`ApprovalMode::Unattended`, port `SessionModes::of_turn`) et l'étape
    `tool` passent `ask` et `ask_twice` en `auto`. Un `deny` et le plancher des réglages
    sensibles restent.
  - `autonomous` lève les approbations déjà en attente. Un run ne peut pas régler
    l'autonomie par `workflow_control`.
- **Sujet du run.**
  - Les relances d'approbation et la carte de budget suivent `wf.origin.<run>`.
  - `wf control <run> move --chat --topic` déplace le run et ses sous-runs actifs.
- **Suivi.** `workflow_status` rend `progress`, `budget`, `list` (décompte), `autonomous`
  et `waiting`, avec l'approbation qu'attend un sous-run et sa durée (`watch.rs`).

Non fait :
- un sujet Telegram créé pour chaque run (le registre `tg_topics` reste inutilisé) ;
- l'attente d'une approbation compte toujours dans `maxWallMs`.

### 1.0.50

**Longues charges, suite : un plan qui choisit `backlog` lance vraiment `backlog` (liste
figée, une story par sous-run, pause en fin d'épique), le brief atteint chaque story, et
`wf run --param` garde les espaces de ses valeurs (#343, #344).**

Constat (12/10, instance réelle en 1.0.48) : le propriétaire a lancé au « vas-y » le
backlog MentalEco Lot 1 (53 stories, 10 épiques) préparé en conversation. Le plan portait
`workflow_id = "backlog"`, mais le run est parti sur un plan compilé en cinq phases
génériques, chacune suivie d'une porte d'OK : arrêté dès la première, sans liste
(`workflow_items` vide) ni pause par épique. Relancé à la main par `penelope wf run
backlog --param …`, il a reçu `source = "liste"` et `depot = …/Library/Application` : la
CLI recollait les `--param` puis les recoupait à chaque espace. L'étape `lister` a lu une
autre liste ClickUp (65 tâches internes) ; arrêté avant toute écriture.

- **Lancement direct** (#343). `plan::execution::runs_as_is` : un workflow qui a une
  étape `foreach` part tel quel au « vas-y », avec les paramètres du plan validés par
  `resolve_params` (manquant ou inconnu : refusé au clic, sans run). Identifiant
  `r_plan_…`, lien de plan, idempotence, `workflow.plan.launched` inchangés ; les autres
  plans sont compilés en phases comme avant.
- **Brief hérité** (#343). Un sous-workflow lancé sans brief propre reçoit celui de son
  parent : chaque élément d'un `foreach` lit les consignes de la conversation (RGPD, GA4,
  branche), pas seulement la première étape du parent.
- **`--param` entier** (#344). Chaque `--param clé=valeur` est lu seul, valeur entière ;
  un JSON non chaîne reste typé ; un `--param` sans `=` est une erreur d'usage. Le
  découpage de `/run` dans Telegram n'est pas touché.

Non fait : la carte du plan ne dit pas encore quel workflow partira ni combien d'éléments
sont attendus (#343, point 4).

### 1.0.49

**Sauvegarde : plus de plafond de taille, chiffrement en flux par blocs authentifiés, et
ce qui se régénère reste hors du workspace (règles Git des dépôts, caches de build
reconnus, `backup.exclude`, `.penelopeignore`) (#341).**

Constat (11/10, instance réelle en 1.0.48) : aucune sauvegarde réussie depuis le 07/10. La
nuit du 11/10, `provider = "s3"` enfin posé, la collecte a refusé « plus de 2048 Mo à
sauvegarder » ; le bucket MinIO est resté vide. À collecter : 3 420 Mo (base 803,
workspace 1 870, vault 614, `mcp-data` 129), dont `ent1-mcp/target` (514 Mo, ignoré par son
dépôt), les `.gocache` de trois serveurs MCP (environ 530 Mo, qu'aucun `.gitignore` ne
nomme) et `helloasso/target` (149 Mo, hors dépôt). Les deux plafonds (512 Mio d'archive,
2 Gio de collecte) venaient de #42 : l'archive était chiffrée d'un bloc, en mémoire.

- **Chiffrement en flux** (`penelope-platform::archive`). Format `PNLPBK02` : sel, préfixe
  de nonce, puis blocs de 1 Mio de clair scellés chacun (construction STREAM : compteur et
  marque du dernier bloc dans le nonce, en-tête en données associées). Mémoire bornée à
  deux blocs ; un bloc retiré, permuté, ajouté ou une archive coupée font échouer la
  lecture, une mauvaise phrase de passe est dite au premier bloc. `open_reader` lit le
  clair comme un flux, que `tar` consomme (`list_tar_gz_from`, `extract_tar_gz_from`,
  `tar_gz_entries_from`). Les archives `PNLPBK01` se lisent toujours.
- **Plus de plafond.** `MAX_ARCHIVE_BYTES` et `MAX_COLLECTED_BYTES` disparaissent. La
  collecte est comptée à blanc, puis comparée à l'espace libre (`host::free_bytes`) : il
  faut trois fois le volume plus 256 Mo, sinon refus avant toute copie, avec ce qui
  manque. Le contrôle de chaque sauvegarde (#328), la restauration (#329) et l'empreinte
  SHA-256 lisent en flux.
- **Exclusions du workspace** (`backup/collect.rs`). Les `.gitignore` des dépôts (imbriqués
  compris, règles négatives, `.git/info/exclude`), un `.penelopeignore` où qu'il soit, les
  motifs de `backup.exclude` et les caches reconnus (`DEFAULT_EXCLUDES`, `target/` à côté
  d'un `Cargo.toml`). La règle la plus proche l'emporte ; rien n'est écarté sous `.git`
  ni hors du workspace. Le manifeste (`excluded`, entrée `workspace`) dit le volume, le
  nombre et les cinquante plus gros chemins avec leur règle ; `penelope restore` rappelle
  de les régénérer. Dépendance `ignore` (module `gitignore` seul), raison écrite dans
  `Cargo.toml`.
- Doc : `install-headless.md` (sauvegardes), décision 0020 révisée.

Non fait : la vérification sur l'instance réelle (une sauvegarde envoyée au MinIO local,
`doctor` qui la confirme) se fait après la mise à jour en 1.0.49. Les commandes
`git check-ignore` et le `core.excludesFile` global de la machine ne sont pas lus : une
sauvegarde ne dépend pas de la configuration Git de l'utilisateur.

### 1.0.48

**Longues charges : dérouler des dizaines de tâches dans l'ordre, sur des heures, et
s'arrêter proprement quand les crédits manquent. Plafond d'appels réglable par étape avec
tour de reprise, budget de run juste et visible ; étape `foreach` qui déroule une liste
figée élément par élément ; pause au point sûr quand le quota Codex, un crédit OpenRouter
ou le budget journalier est épuisé, message au propriétaire, reprise au retour du quota
(#337, #338, #339).**

Constat (07/10) : une étape de spécification a passé ses 24 appels à lire le dépôt et le
run a échoué (« le tour n'a pas convergé en 24 itérations ») ; une reprise après deux
heures de blocage échouait aussitôt (« durée maximale atteinte ») en annonçant `running` ;
rien ne montrait la consommation d'un run. Le moteur ne savait pas itérer sur une liste :
53 stories, c'étaient 53 runs à la main. Et sur des heures de travail, un abonnement Codex
épuisé, repli désactivé, faisait relancer la limite d'usage comme une limite de débit puis
échouer le run ; une fenêtre remise à zéro gardait le fournisseur en retrait jusqu'au
redémarrage.

- **Plafond d'appels par étape** (#337). `maxCalls` et `maxTurns` sur une étape `agent`
  ou `sub_agent`, défauts `workflows.step_max_calls` (60) et `workflows.step_max_turns`
  (2) ; une conversation garde ses 24. Au plafond sans `step_done()`, les appels en
  attente sont fermés (« non exécuté ») et un tour de reprise demande le point
  (`session_notes`), puis de conclure ou de continuer ; au-delà, l'étape échoue en le
  disant. `return_value(result="partial")` laisse la transition décider d'une prolongation.
- **Budget de run juste et visible** (#337). Migration 0028 : les tokens servis par le
  cache sont comptés à part (`spent_cached_tokens`, plafond optionnel `maxCachedTokens`),
  le temps passé `paused` ou `blocked` sort de la durée maximale (`held_ms`). `resume`
  refuse toute borne encore atteinte, durée et itérations comprises, avec la commande qui
  la relève ; `wf control <run> budget` prend `--cached-tokens`, `--minutes`,
  `--iterations`. La carte du run, `/runs` et `penelope wf runs` montrent « durée 12/120
  min · tokens 31 k/2 M · cache 1,2 M · coût 0.40/5.00 $ · itérations 7/40 ».
- **Étape `foreach`** (#338). Source : tableau, fichier JSON ou Markdown du workspace,
  sortie d'une étape, outil MCP en lecture (appelé une fois par le chemin d'une étape
  `tool`), avec `filter` et `sortBy`. La liste est figée au premier passage (migration
  0029, `workflow_items`) ; un sous-workflow par élément, dans l'ordre, avec `item`,
  `item_index`, `item_total` et son budget (`itemBudget`). États à faire, en cours, fait,
  en échec, sauté ; `onError` `stop` (défaut), `skip`, `retry:N` ; points d'arrêt
  `pauseEvery` et `pauseAfter` (`{"changes": "epic"}` : fin d'épique). Reprise à
  l'élément courant, à l'étape courante de son sous-run, après pause ou redémarrage.
  Compte rendu court dans le sujet à chaque élément, bilan à chaque point d'arrêt ;
  `/runs`, la carte et `penelope wf runs` disent « story 12/53 · 3.2 Moteur de passation ·
  étape dev », l'écran du run la liste des faits et des échecs. Workflows livrés `backlog`
  et `tache` (tracker en paramètre : ClickUp, Redmine, GitHub, fichier) ; un exemple
  ClickUp prêt à l'emploi dans `docs/workflows.md`. Paramètres `object` et `array`
  acceptés ; un workflow peut appeler un voisin de son répertoire rangé après lui, au
  chargement comme dans `penelope wf validate`.
- **Crédits épuisés** (#339). `usage_limit_reached` (retrait d'avant appel compris),
  `insufficient_quota`, `usage_not_included` et 402 ne sont jamais relancés sur le même
  modèle (les relances de la 1.0.40 ne s'y appliquent pas) ; un repli configuré passe
  d'abord, annoncé comme en 1.0.47. Sans repli, un tour de conversation s'arrête sur
  « ⏸ Je me suis arrêtée là, crédits Codex épuisés … Retour prévu à 17 h 40 » avec
  ▶️ Reprendre ; un run passe `paused` au point sûr (fin de l'appel d'outil en cours, rien
  de perdu), prévient une fois dans son sujet (élément de liste, étape, dernier commit et
  s'il est poussé, heure de retour), et reprend seul à l'heure dite
  (`workflows.resume_on_quota`, vrai par défaut). Budget journalier atteint : pause
  jusqu'au minuit du propriétaire. Une fenêtre de quota remise à zéro ne retient plus les
  appels.

Tests : étape au-delà de `maxCalls` qui conclut au tour de reprise, et sans tour restant ;
sous-agent au plafond ; run bloqué trois heures puis repris, affichage des budgets ;
reprise impossible dite ; `foreach` sur cinq éléments avec `stop`, `skip`, `retry:1`,
redémarrage au 3ᵉ élément, `pauseEvery`, liste tirée d'une étape ; quota épuisé en pleine
étape, pause, message, reprise automatique (horloge de test) ; 402 qui attend
« Reprendre » ; budget journalier ; tour de conversation (quota, 402, repli prioritaire) ;
et de bout en bout, un backlog de cinq éléments factices dont le quota s'épuise au 3ᵉ,
repris au retour du quota, fini avec ses cinq éléments faits.

Ce qui n'est pas fait : une liste figée ne se rafraîchit qu'en relançant le run ; un 402
OpenRouter n'a pas d'heure de retour et attend « Reprendre » ; le sous-agent d'une étape
`sub_agent` interrompu par les crédits repart de zéro à la reprise.

Closes #337.
Closes #338.
Closes #339.

### 1.0.47

**Modèles : ce que tu choisis est ce qui tourne. Un modèle principal par profil, une
résolution unique pour tous les rôles, la voix à part ; la garde Codex devient un réglage,
un workflow lancé par le propriétaire suit le principal, tout écart est annoncé ; `/model`
refondu et son équivalent CLI ; défauts relevés par l'état des lieux (#332, #333, #334,
#335).** Décision [0021](decisions/0021-profils-de-modeles.md).

Constat (07/10) : `main` sur `codex:gpt-5.6-sol`, le propriétaire se croyait « sur Codex ».
Tous les autres alias visaient DeepSeek Flash, le classifieur envoyait les messages
difficiles sur `reasoning`, et `codex_scope` remplaçait Codex sans un mot pour tout travail
de fond, runs de workflow lancés par le propriétaire compris. Chaque site avait son repli
(titre et juge sur `fast`, rêve sur `compaction`, `memoire` lu comme un rôle qui
n'existait pas, pointage sur la vision), et rien ne disait ce qui tournait.

- **Profils et résolution unique** (#332). `[models.profiles.<nom>]` : `primary`,
  `overrides.<rôle>`, `capabilities.<capacité>` (`image_generate`, `vision`,
  `embedding`), étages `routing.*`, chaînes `fallback`, `codex_background` ;
  `models.profile` nomme l'actif, bascule à chaud. `Config::resolve_role_with` (noyau) est
  appelée par tous les sites : moteur, classifieur, titre, juge, compaction (et son
  repli), rêve (rôle `dream`), mémoire, épisodes, ingestion, embeddings, vision, images,
  voix, narration, étapes et phases de workflow, sous-agents, catalogue. Surcharge, sinon
  voix, sinon capacité (posée, puis le principal si le catalogue dit qu'il sait faire, puis
  le modèle livré), sinon le principal ; un rôle inconnu suit le principal. La voix vit
  dans `voice.stt`, `voice.tts`, `voice.narrator`. Le classifieur n'est appelé que si un
  étage du profil nomme un autre modèle que le principal. Un profil cite un alias ou un
  identifiant ; `alias_model` rend un identifiant tel quel.
- **Migration transparente** (#332). Sans `[models.profiles.defaut]`, le profil `defaut`
  est déduit à chaque lecture de `models.roles` et `models.routing`, rôle par rôle comme
  l'ancien code, garde `deny` : rien n'est écrit au démarrage. La première modification
  d'un profil l'écrit en entier. Un test fige, sur la configuration de l'instance (`main`
  sur Codex, le reste sur DeepSeek Flash, images sur Gemini, embeddings sur OpenRouter,
  transcription sur `extra.mlx`, narrateur Qwen3 local, `fallback.main = []`), la table
  rôle → modèle effectif d'avant. `doctor` (`models.profiles`) dit d'où vient le profil et
  nomme les alias que rien ne lit (`juge`, `memoire`, `pointage` : signalés, pas
  convertis, ce qui changerait ce qui tourne).
- **Garde Codex et annonces** (#333). `codex_background = "allow" | "deny"` par profil ;
  `deny` à la migration, choix exigé à la création d'un profil Codex, risque écrit une fois
  (doc, `/model`, `doctor`). Un run lancé par le propriétaire (gate, `/run`, CLI, outil de
  son tour) suit le principal ; seuls les runs planifiés, marqués au démarrage par leur
  planification et transmis aux sous-workflows, restent sous la garde. Tout écart est dit
  une fois par changement d'état dans la conversation concernée (`model_watch`, événement
  `model.notice`, écrit par le canal) : repli après panne avec le motif et le nombre de
  tentatives, garde appliquée, principal injoignable, puis « ✅ retour sur … ». Un modèle
  épinglé n'a plus de repli : il échoue en le disant. Les relances Codex de la 1.0.40 sont
  inchangées (le repli n'arrive qu'après le budget).
- **`/model` refondu et CLI** (#334). Écran : profil actif et principal, ● l'actif
  (dupliquer, renommer, garde confirmée, supprimer confirmé), ○ les autres (bascule
  confirmée), « + Nouveau profil » ; familles Conversation, Travail de fond, Médias,
  Local / voix, chaque rôle avec son modèle effectif et sa raison (✓ ✎ ⚡ 🏠 ⛔), « suivre
  le principal » ou « choisir un modèle » (fournisseur, puis modèle, prix et fenêtre) ;
  🔁 principal, 📋 tout voir, ⚠️ écarts des 24 h, 📌 cette session. Plus de « Usage : »
  sous `/model auto`. CLI : `penelope model list`, `set <cible> <modèle>`, `unset
  <cible>`, `profile use|new|copy|rename|rm|guard`, sortie `--json`. Les méthodes
  `model.*` sortent du daemon vers `penelope_ops::models` (le daemon perd 170 lignes),
  avec `model.unset` et `model.profile`.
- **Défauts** (#335). Les étapes de workflow et les sous-agents ont la chaîne de repli du
  profil et la compaction sur dépassement ; un principal sans fournisseur cède au premier
  repli joignable, annoncé, au lieu de faire échouer le tour avant la chaîne ; transcription
  et synthèse suivent `providers.extra` comme le texte ; `ProviderSet::get` ne route plus
  un modèle `local:` ou `openai_compat:` sans endpoint vers OpenRouter, il échoue en le
  disant ; `Router::escalation`, jamais appelé, et la règle « image jointe », jamais
  nourrie, sont retirés.

Clés nouvelles : `models.profile`, `models.profiles.<nom>.*`, `voice.stt`, `voice.tts`,
`voice.narrator`. Méthodes nouvelles : `model.unset`, `model.profile`. Commandes nouvelles :
`penelope model unset`, `penelope model profile …`, `/model profil …`, `/model session`.

Closes #332.
Closes #333.
Closes #334.
Closes #335.

### 1.0.46

**Sauvegarde clé en main : une archive complète vers un fournisseur unique (S3, dossier ou
iCloud Drive), GitHub retiré, kit de secours, restauration qui remet tout en place, alerte
dès 24 h sans sauvegarde (#327, #328, #329, #330).** Promesse du propriétaire : une seule
sauvegarde, un seul fournisseur ; sur un ordinateur neuf, on la tire et ça repart comme
hier. Décision [0020](decisions/0020-sauvegarde-fournisseur-unique.md).

Constat : le vault partait en clair toutes les 15 min vers un dépôt GitHub, l'archive
chiffrée vers un autre et, ou, S3 ; un `backup.git_remote` vide retombait sur le dépôt du
vault. Depuis le 04/10, l'archive dépassait la limite de 100 Mo d'un fichier GitHub : la
sauvegarde nocturne échouait chaque nuit, sans que `doctor` alerte avant 48 h. L'archive
ne portait ni les valeurs des secrets, ni `data/workspace`, ni `data/mcp-data` ; la phrase
de passe ne vivait que dans le trousseau de la machine ; `restore-all` finissait par une
liste d'étapes à la main, restaurait le vault dans `data/vault` codé en dur et laissait
l'archive déchiffrée sur le disque ; `--full` ignorait `backup.include_media`.

- **Fournisseur unique** (#327), `backup.provider` : `s3`, `dir` (`backup.dir`) ou
  `icloud` ; `[backup.s3]` seule vaut `s3`. `backup.git_remote` et
  `backup.max_push_bytes` sont des clés retirées, ignorées et dites (démarrage,
  `doctor`) : plus aucun push git. Le vault garde son git local ; son push en clair
  passe derrière `memory.vault_git_push` (faux par défaut). L'archive ajoute
  `workspace`, `mcp-data` et les valeurs des secrets, chiffrées une seconde fois ; le
  manifeste dit ce qui est exclu et pourquoi. La méthode `backup` sort du daemon
  (`penelope_ops::backup::rpc`) ; `penelope backup` envoie par défaut, `--local` garde
  l'archive, `--db` ne prend que la base ; sans `--media`, `backup.include_media` décide.
- **Restauration** (#329) : `penelope restore [source]` (`restore-all` en alias, un
  `.db` garde l'ancienne restauration de la base), sans argument le fournisseur
  configuré ou demandé ; base, vault à son chemin, configuration, skills, workflows,
  `mcp.d`, workspace, `mcp-data`, secrets dans le magasin ; service et serveurs
  d'inférence réinstallés, daemon démarré, `doctor` ; il ne reste que les modèles à
  retélécharger et les commandes MCP absentes. Rien de déchiffré ne reste. Test de bout
  en bout en CI (`penelope-evals/tests/backup_restore.rs`).
- **Kit de secours** (#328) : `penelope backup setup` essaie le fournisseur, génère la
  phrase de passe (six mots, plus de 110 bits) ou la reçoit, affiche le kit une fois et
  le fait confirmer par quatre mots ; `penelope backup kit` le réaffiche. Chaque
  sauvegarde se déchiffre et se liste sans rien extraire ; `doctor` date le contrôle. La
  phrase de passe est demandée masquée.
- **Surveillance** (#330) : alerte au foyer dès 24 h sans sauvegarde réussie, une fois
  par jour, avec la cause et la commande ; `doctor` en rouge au même seuil ; ligne au
  digest du matin. Le dossier local ne garde que la dernière archive
  (`backup.keep_local`, 1).
- **Sécurité de l'archive** (revue du lot) : la collecte lit chaque entrée par
  `symlink_metadata` et ne suit aucun lien symbolique, racines `workspace` et
  `mcp-data` comprises (seuls le vault et `config.toml`, désignés par la configuration,
  peuvent être des liens) ; liens, sockets et tubes sont nommés au manifeste
  (`links_skipped`), aucune boucle ni sortie des racines n'est possible. La taille est
  comptée pendant la collecte, refus dès 2 Gio franchis, avant toute archive ; le plafond
  de 512 Mio de l'archive chiffrée vaut aussi à la lecture. La restauration lit les
  entrées avant d'extraire et refuse l'archive entière pour un chemin absolu, un `..`, une
  entrée hors de `penelope/`, un lien ou un fichier spécial.

Clés nouvelles : `backup.provider`, `backup.dir`, `backup.keep_local`,
`memory.vault_git_push`. Commandes nouvelles : `penelope backup setup`, `penelope backup
kit`, `penelope restore [source] [--list --archive --dry-run --no-start]`.

Closes #327.
Closes #328.
Closes #329.
Closes #330.

### 1.0.45

**Catalogue chargé pour chaque fournisseur visé par un alias : la fenêtre des modèles
OpenRouter est connue même quand `main` est sur Codex, et le seuil de compaction la suit
(#324).** Constat : `penelope model list` ne connaissait que `codex:gpt-5.6-sol` ; les
modèles OpenRouter des alias affichaient `context null`, et leur seuil de compaction
retombait sur le repli de 128 000 quelle que soit leur fenêtre réelle (jusqu'à 1 M).
Cause : la boucle du superviseur ne rafraîchissait que le fournisseur de `chat_default`,
plus Codex si un alias le visait ; `main` passé sur Codex, OpenRouter n'était plus jamais
chargé. Et le `replace` d'OpenRouter, passé après Codex, aurait effacé les entrées de
Codex.

La boucle sort du daemon vers `penelope_app::catalog_refresh` (le daemon garde un appel) :
chaque endpoint visé par un alias (OpenRouter, Codex, `providers.local`, chaque
`providers.extra.*`) a son échéance, la cadence de `providers.openrouter.catalog_refresh`
après un succès, une minute après un échec (clé absente, serveur local arrêté), sans
relire les autres. `Catalog::replace` garde les modèles de Codex comme ceux de l'endpoint
local. Chaque fenêtre porte sa source (`WindowSource`) : déclarée par le fournisseur, prise
de `providers.*.context_window` quand un endpoint local ne la déclare pas, ou repli
(modèle inconnu, Codex muet, fenêtre nulle d'OpenRouter, qui donnait un seuil à zéro).
`penelope model list` la donne (`context_source`) et `/context` l'écrit après la fenêtre.
Le seuil de compaction lisait déjà la fenêtre du modèle routé du tour (alias collant et
`codex_scope` compris) ; la demande de fin de tour lit maintenant celle du modèle qui a
réellement répondu, pour qu'un repli vers une petite fenêtre déclenche la compaction.

Closes #324.

### 1.0.44

**Commande `/context` et `penelope context [session] [--json]` : remplissage de la fenêtre,
part de chaque tuile, distance à la compaction, cache et totaux de la session (#322).**
Besoin (inspiré d'Hermes) : voir d'un coup d'œil où en est la fenêtre d'une session.
Les morceaux existaient séparément : le prompt et le cache du dernier appel (`usage`), la
fenêtre (`catalog`), les seuils (`context.*`), les compactions (`context.compacted`) et
les tuiles reconstituées par `penelope audit show` ; `/status` et `/budget` n'en donnaient
qu'une ligne. Ce qui reste : `/usage` pour les coûts, `/status` pour l'état général,
`/context` ne les double pas.

Le rapport vit dans `penelope_conversation::context_report` : le prompt et le cache tels
que le fournisseur les a comptés, la barre sur vingt cases, le seuil de la compaction de
fond (et sa distance) puis le seuil forcé, la part de chaque tuile en **estimation
locale** (T0 à T2 depuis l'instantané du prompt, T3 et T4 depuis la requête repliée du
journal, l'écart au prompt réel, surtout les définitions d'outils, par différence), les
totaux de la session. Un modèle absent du catalogue est signalé avec la fenêtre de repli ;
ce qui ne se relit plus (instantané purgé, appel antérieur au journal) est dit en
réserve, jamais estimé. Des nombres seulement : aucun texte de la conversation n'en sort.
Méthode RPC `context` (sans session : celle de la CLI) routée en une ligne vers le crate
de la conversation, le daemon ne grossit pas ; écran Telegram avec 🔄 Rafraîchir.
Nombres à espaces fines. Scénario de rejeu `commande-contexte`.

Closes #322.

### 1.0.43

**Telegram : une URL collée à `code=` et `state=` n'est un retour OAuth de Pénélope que si
une autorisation attend ce `state` ; sinon elle va à l'agent, dans son sujet (#320).**
Constat (06/10, et deux fois le 30/09) : le propriétaire colle dans un sujet l'URL de
retour OAuth d'un outil tiers que l'agent pilote (`http://localhost:8080/callback?code=…&state=…`) ;
l'agent ne la reçoit jamais, et « 🔐 Autorisation impossible : aucune autorisation en
attente » part dans le sujet Général. Cause : la classification (`penelope-telegram`)
prenait pour un retour `paste_back` (§8.5) **tout** texte à `code=` et `state=`, et la
passerelle répondait sans sujet. Ce qui marchait déjà et reste : une adresse de Pénélope
ne sert qu'une fois, une demande expirée est refusée avec sa raison, le serveur local de
retour (`loopback`) n'est pas touché et prévient toujours dans la conversation du
propriétaire.

Correctif. La classification reste syntaxique, mais `Incoming::OAuthCallback` garde le
sujet, le message d'origine, sa réponse et son transfert. La passerelle demande à
`penelope_mcp_host::auth::awaits` si une demande attend ce `state` (`mcp.oauth.pending.*`,
expirée comprise) : sinon le message redevient un `Incoming::Text` (`into_text`) et suit le
chemin ordinaire (réponse attendue, session du sujet, regroupement), tel quel, sans
masquage au-delà de la redaction existante. Une adresse attendue passe par `complete` ; le
compte rendu, succès (`auth::reconnect`, séparé de l'envoi) ou refus, part en réponse au
message, dans son sujet. Limite : une adresse déjà consommée n'est plus en attente (la
demande est effacée à l'usage) : collée une seconde fois, elle va à l'agent.

Closes #320.

### 1.0.42

**Heures calmes : une veille retenue part en un seul tour à la sortie de la plage, et les
tours relâchés partent en série (#318).** Constat (06/10, 7 h) : une veille `mcp_poll` à
la minute, cible `prompt`, vers un sujet Telegram, a vu plusieurs messages pendant les
heures calmes ; à la fin de la plage, 23 messages sont arrivés dans le sujet en une
minute (un résumé par message, plusieurs cartes « Approbation demandée », des traces
d'outils). Cause : le sondage de sortie de plage réunissait bien la nuit, mais le
regroupement d'un `mcp_poll` (`coalesce`) tire une fois **par élément** pour un prompt ou
un workflow ; chaque élément donnait son tour, tous lancés en parallèle (une session par
exécution, #39), chacun avec la mention « 🌙 Pendant les heures calmes ». Ce qui marchait
déjà et reste : les notifications retenues partent dans un seul message par conversation
(#296), un `cron` ou un `interval` ne part qu'une fois avec ses créneaux comptés, et une
planification retenue ne marque `schedule.held` qu'une fois par créneau.

Correctif. Au rattrapage des heures calmes, un prompt ou un workflow tire **une** fois par
planification (`scheduler/quiet.rs`, `groups`) : `mcp_poll` et `mcp_subscribe` réunissent
leurs éléments nouveaux en un seul tir, `event` réunit les événements de la nuit en
éléments (chacun avec son heure). Un `mcp_poll` retenu continue de sonder à sa cadence
sans rien tirer : ses éléments nouveaux complètent sa ligne de `quiet_queue`, une par
planification (migration `0027_quiet_queue_schedule` : colonne `schedule`, index unique
partiel), avec l'heure où chacun a été vu (`observed_at`) ; une source qui ne rend que ses
derniers éléments ne perd plus rien de la nuit. Le tour de la sortie les reçoit tous, dans
l'ordre, et la ligne s'efface une fois le tir parti. Un `mcp_subscribe` relit sa ressource
dès la sortie, sans attendre la fenêtre de ses notifications périmées. Le texte d'un
créneau retenu dit « Les N occurrences manquées partent en une seule exécution ». Les
tours relâchés portent le couloir `heures_calmes` : la file des tours (`penelope-kernel`,
champ `lane` du payload) n'en réclame qu'un à la fois par couloir, les autres tours ne sont
pas touchés. Risques : un sondage de nuit en échec se tait (le passage de sortie dira
l'erreur) ; un workflow fusionné reçoit les paramètres de son premier élément, la liste
complète restant dans `{{items}}`.

Tests : une veille à la minute avec dix messages pendant la plage ne laisse qu'une entrée
dans la file, puis donne à 7 h un seul tour qui contient les dix, dans l'ordre et avec leur
heure ; un `cron` et un `interval` retenus donnent deux tours, un « 12 occurrences
manquées », lancés l'un après l'autre ; trois événements de la nuit donnent un tour ; la
file des tours fait attendre un couloir occupé sans retenir les autres ; une planification
complète sa ligne de la file au lieu d'en ajouter une.

Closes #318.

### 1.0.41

**`send_voice` garde le vocal envoyé et rend son chemin (#316).** Constat (05/10) : un
vocal produit par `send_voice` (Voxtral, Resemble Enhance et preset studio, #299) est
validé en brouillon sur Telegram, puis le propriétaire demande de l'envoyer sur WhatsApp.
Le résultat de l'outil ne donnait que `sent`, `seconds`, `chars`, `voice` et
`postprocess`, aucun chemin : le modèle a régénéré l'audio avec `say -v Flo`, et le
destinataire a reçu une autre voix, nettement dégradée.

Correctif. L'OGG/Opus réellement envoyé (après post-traitement) est rangé sous
`{data}/media/voice/out/<session>/<ULID>.ogg` et son chemin rendu dans `path`. Les
intermédiaires (WAV assemblé, répertoire de travail du post-traitement) sont toujours
effacés ; l'OGG l'est aussi quand la conversion ou l'envoi échoue, car rien ne le citerait.
La purge d'une session le trouve dans le résultat de l'outil, comme l'original d'un vocal
reçu (#308) ; la rétention (`retention.days`) retire les vocaux envoyés plus vieux, par
dossier de session comme les médias MCP (#304), et le rapport porte `voice_out`. La
description de `send_voice` dit de réutiliser `path` tel quel pour transférer un vocal déjà
envoyé ou validé, jamais de le régénérer : le rejeu `outils-soi` (surface et attendus) est
régénéré en conséquence.

Tests : le chemin rendu est celui du fichier envoyé, même empreinte SHA-256, et seul l'OGG
reste dans `media/voice` ; la purge de la session efface le vocal cité, la rétention efface
un dossier de session périmé.

Closes #316.

### 1.0.40

**Codex : l'identité annoncée suit la machine, version d'OS et Codex CLI installé
compris (#313).** Constat (05/10), pendant les surcharges de #311 : le `User-Agent` valait
`codex_cli_rs/0.104.0 (macos 0.0.0; aarch64)`. La version client par défaut était
`0.104.0` alors que la machine porte un Codex CLI `0.155.0` (et `0.160.0` dans
l'application ChatGPT), la version d'OS venait de `PENELOPE_OS_VERSION`, que le
LaunchAgent ne définit pas, et le format n'était pas celui du Codex CLI.

Correctif, en quatre points. **Format** : `user_agent` reproduit `get_codex_user_agent`
d'openai/codex (`codex-rs/login/src/auth/default_client.rs`, commit `7f892275`) :
`codex_cli_rs/0.160.0 (Mac OS 27.0.0; arm64) unknown`, nom et version à la façon de la
crate `os_info`, architecture de `uname -m` (`arm64` sur un Mac Apple), puis le jeton du
terminal, `unknown` pour un daemon sans terminal ; même assainissement des caractères. Un
test le fige contre l'expression du test macOS amont. **OS** : `penelope_platform::host::
os_identity` lit `sw_vers -productVersion` une fois par processus (`/etc/os-release` sous
Linux), complète en trois nombres (`27.0` devient `27.0.0`) ; `PENELOPE_OS_VERSION` reste
une surcharge. Le système passe au fournisseur par `CodexOptions::os` : `penelope-llm`
n'y touche pas. **Version client** : `providers.codex.client_version` vaut `auto` par
défaut, soit la plus récente des Codex CLI installés (`codex` du PATH et
`ChatGPT.app/Contents/Resources/codex-cli/bin/codex`, sondés par `codex --version` via
`Platform::discovery`, donc jamais en test), sinon `0.160.0`, dernière publiée. L'inventaire
machine ne suffisait pas : il ne voit que le `codex` du PATH, ici un Homebrew en `0.46.0`.
Une valeur posée l'épingle toujours ; `doctor` affiche l'identité résolue et un contrôle
`provider.codex.version` échoue au-delà de dix versions mineures de retard sur le CLI
installé. **Rechargement** : `config set` reconstruisait déjà les fournisseurs, pas
`config reload` ; un `[providers.codex]` édité à la main n'était lu qu'au redémarrage. Le
rechargement les invalide maintenant. L'accès Codex se construit dans
`penelope_ops::codex_auth::access` au lieu du daemon, qui perd six lignes.

**Relances en flux** (décision du propriétaire : rester sur le modèle principal). Une
coupure en flux avant tout texte, comme le « servers overloaded » de Codex, n'avait droit
qu'à un nouvel essai avant le repli ou l'abandon. `RetryPlan` relance maintenant le même
modèle jusqu'à `max_retries` fois, après 2 s, 4 s, 8 s puis 16 s au plus (ou le
`Retry-After` s'il fait 20 s ou moins), comme Codex CLI (`stream_max_retries`, 5 par
défaut, `codex-rs/model-provider-info/src/lib.rs`, openai/codex@7f892275), et ne bascule
qu'ensuite, s'il y a un repli ; un repli reçoit le même budget. Le budget est celui du
fournisseur du modèle principal : `providers.codex.request_retries`, déclaré mais lu nulle
part jusqu'ici, vaut **5** par défaut pour un modèle `codex:` ;
`providers.openrouter.request_retries` passe de 3 à **4** pour les autres, ce qui ajoute
aussi une attente de 8 s aux erreurs d'avant flux sur le dernier modèle. Les deux se
règlent par `config set` ; 0 coupe toute relance. Un abandon après des relances en flux
dit maintenant, comme avant flux, combien de tentatives et combien de secondes d'attente.

Tests : format du `User-Agent`, résolution de `auto` et retard en versions mineures,
identité du système à la façon d'`os_info`, version la plus récente entre PATH et
application ChatGPT, contrôle `doctor`, et `config reload` qui reconstruit les
fournisseurs (échoue sans le correctif) ; table de `RetryPlan` (relances jusqu'au budget,
attente plafonnée), et dans la boucle : trois surcharges puis la réponse du même modèle,
surcharges au-delà du budget sans repli (abandon qui dit `5 tentatives` et l'attente),
avec repli (bascule après le budget).

Closes #313.

### 1.0.39

**Codex : une surcharge se réessaie puis passe au repli, au lieu d'abandonner le tour (#311).**
Constat (05/10, 06:05 à 06:23 UTC) : le backend Codex rendait dans le flux « Our servers
are currently overloaded. Please try again later. » ; le code n'était pas l'un des quatre
reconnus (`rate_limit_exceeded`, `slow_down`, `server_error`, `overloaded`), l'erreur
tombait en `Other`, que `RetryPlan` abandonne : sept tours perdus, aucun nouvel essai ni
repli malgré `models.routing.fallback.main = ["fast"]`.

Correctif. `types::signals_overload` reconnaît la surcharge au code (`overload`,
`capacity`) comme au seul message (`overloaded`, `try again later`, `at capacity`).
Chez Codex, `response.failed` et l'événement `error` nu (jusqu'ici ignoré, il ne laissait
qu'une fermeture sans cause) passent par `failure_chunk` : une surcharge devient
`provider_overloaded`, réessayable, donc `Transient`. `LlmError::mid_stream` applique la
même règle quel que soit le fournisseur (flux OpenRouter, serveur local), le flux SSE
d'OpenRouter marque une surcharge sans `error_type` réessayable, et `from_status` classe
en `Transient` un statut sinon `Other` dont le corps dit la surcharge (un 400 ou un 429
gardent leur catégorie). Le code et le type bruts d'un flux Codex en échec sont
journalisés (`flux Codex en échec`), sans rien de la requête. La boucle n'a pas changé :
une panne passagère avant tout texte est rejouée une fois, puis part sur le repli ; après
des fragments affichés, le message de coupure de #206 reste. Rien dans le daemon. Tests :
surcharge sans code, avec code inconnu, par le seul code, par l'événement `error`,
erreur ordinaire inchangée ; un tour dont le modèle principal rend deux fois la surcharge
Codex (événements bruts passés par l'accumulateur, nouvelle variante
`Scripted::CodexEvents` du mock) et que le repli termine.

Closes #311.

### 1.0.38

**Vocaux Telegram : l'original est conservé et son chemin suit le transcript (#308).**
Constat : à la réception d'un vocal, la passerelle téléchargeait les octets, les confiait
à la transcription et les oubliait ; l'agent ne recevait que le texte et ne pouvait pas
réutiliser l'audio, par exemple pour importer dans un serveur MCP un échantillon de voix
envoyé par le propriétaire, sans lui demander de le renvoyer comme document.

Correctif. `penelope_app::media::save_voice` range l'original sous `{data}/media/voice`, au
format reçu (OGG/Opus pour un vocal, l'extension d'origine pour un fichier audio), sous un
nom tiré du message (`tg_<chat>_<message>`) : une réception rejouée réécrit le même
fichier. `voice_note` ajoute au message transcrit `(vocal enregistré : <chemin> ; …)`,
comme la mention d'une photo ; la notion reste générique côté cœur (archtest vert), le
nom vient de la passerelle. La transcription est inchangée : un original qui ne s'écrit
pas est journalisé et le transcript part sans chemin. Une transcription en échec garde
l'original, seule trace du vocal : le propriétaire voit l'erreur comme avant, et le tour
reçoit `(message vocal, transcription échouée : …)` avec le chemin, pour que l'agent
puisse la relancer ; une transcription vide l'efface, qu'aucun message ne citerait. **Purge et rétention** : la purge d'une
session efface déjà les fichiers sous `{data}/media` cités par ses messages
(`media_paths`), elle emporte donc l'original avec son message ; comme pour les photos, il
n'existe pas de rétention par âge des médias (`retention.days` ne touche que la base), ce
lot n'en ajoute pas. Rien dans le daemon. Tests : vocal reçu, fichier écrit à l'octet,
chemin vu par le modèle, transcript intact, purge de la session qui l'efface, écriture
impossible qui laisse passer la transcription, échec de transcription qui garde
l'original et en transmet le chemin. Doc : install-headless.md (« Messages vocaux »).

Closes #308.

**Binaire local d'abord : `git_clone` emprunte les identifiants de `gh` ou de `glab`
connecté, et le message système le dit (#305).** Constat (run de plan vu dans #302) :
`git_clone` sur un dépôt GitHub privé en https échouait faute d'identifiants, puis le
modèle relançait `gh repo clone` dans le shell, qui réussissait. Un appel perdu, et un
clone qui échappait aux contrôles de `git_clone` (`normalize_clone_url`, réutilisation du
dépôt déjà présent, #160). L'inventaire savait pourtant `gh` connecté (#156) ; personne
ne s'en servait pour décider. Principe validé par le propriétaire : comme sa bibliothèque
de serveurs MCP, Pénélope a une bibliothèque de binaires locaux, et elle les privilégie,
surtout authentifiés.

Correctif. **`git_clone`** : sur une source `https://` dont l'hôte est github.com avec
`gh` connecté, ou l'instance à laquelle `glab` est connecté, l'executor lit l'inventaire
rangé (`machine.inventory`, sans sonde dans le tour) et passe à git
`-c credential.https://<hôte>.helper=` puis `-c credential.https://<hôte>.helper=!gh auth
git-credential` (resp. `glab`) : git demande le jeton à l'assistant par son entrée
standard, rien ne le porte dans l'adresse, les arguments, l'environnement, le journal,
l'audit ni la trace, ni dans `.git/config` du clone. Les contrôles restent ; le résultat
dit `credentials: "gh"`. Un clone qui échoue avec l'assistant refait **une** sonde de
connexion (`machine::recheck_login`), range l'état corrigé dans `kv` s'il a changé (la
ligne T1 cesse de dire connecté ce qui ne l'est plus) et le dit dans l'erreur, sans
nouvel essai. `ssh://` et `git@…` gardent les clés SSH. **Inventaire** : l'état
d'authentification y était déjà, sans jeton (`account` : compte `gh`, instance `glab`,
`joignable` pour Docker, sondes rafraîchies avec l'inventaire, jamais `--show-token`) ; un
test le fixe sur une sortie de `gh auth status` qui affiche une ligne `Token:`. **Message
système** : une phrase « Binaire local d'abord, serveur MCP ou service tiers ensuite : un
binaire connecté porte déjà ses identifiants, ne les redemande pas (`git_clone` passe par
ceux de `gh`). » ferme la ligne machine du bloc d'environnement dès qu'un binaire connu est
présent ; la parenthèse ne nomme que les forges connectées. Elle ne dépend que des
binaires et de leur connexion, comme le reste de la ligne : elle ne bouge pas d'un tour à
l'autre, le préfixe reste stable. Aucun rejeu existant ne sème d'inventaire : aucun
attendu ni test doré ne change. Pour les rejeux, `Platform` porte `git_config` (vide sur la machine) et
`Services::for_tests_with` la retouche avant de la partager ; le harnais gagne
`[[forge_repos]]`, un dépôt privé fictif servi par un dépôt nu local derrière une
réécriture d'adresse. Doc : install-headless.md (« Binaire local d'abord », ligne
machine).

Tests : un faux hôte git en HTTP qui exige une authentification Basic, et un faux client
de forge comme assistant : refus sans lui, clone réussi avec lui, jeton absent du
résultat, de l'erreur et de la configuration du clone ; l'assistant scopé à l'hôte et
seulement pour `https://` ; le choix du client (`gh` pour github.com, `glab` pour son
instance, rien sans connexion) ; la règle présente une fois et fixe, absente sans binaire ;
la nouvelle sonde qui corrige un inventaire périmé. Scénario de rejeu
`outils-git-prive` : `gh` marqué connecté, dépôt privé fictif, `git_clone` par le
raccourci `owner/repo` réussit en un appel (`credentials: gh`) sans repli shell, puis
`fs_read` du README. Ce qui marchait déjà et continue : la réutilisation d'un clone
présent, la validation des sources, les clones `file://`, la ligne T1 stable à la mise à
jour d'un binaire, la remarque de `http_fetch` vers une forge connectée. Reste ouvert :
les autres outils natifs ne consultent pas encore l'inventaire ; le scénario ne sollicite
pas l'assistant lui-même (la forge fictive est locale), c'est le test de `penelope-tools`
qui l'exerce.

Closes #305.

**MCP : une image ou un son rendu par un outil n'est plus perdu (#304).** Constat (run de
plan vu dans #302) : une étape de workflow téléchargeait les captures d'écran d'un ticket
par l'outil de pièces jointes du serveur de tickets ; le modèle recevait `[image
image/png, N octets en base64, non transmise]` et rien n'apparaissait dans le répertoire
du run. Cause : `result_json` (`penelope-mcp-host`) remplaçait tout bloc `image`/`audio`
par ce texte, sans le poser nulle part ni le montrer au modèle. Le `save_path` de l'outil
est une affaire du serveur, qui écrit chez lui.

Correctif. `result_json` garde la donnée du bloc à côté de sa mention (le port
`McpGateway` le dit) ; qui ne lit que le texte (relève `mcp_poll`, agenda du digest) voit
la même mention qu'avant. L'exécuteur (`penelope-executor`, module `mcp_media`) pose le
bloc sur disque avant tout transcript : `mcp-media/` du répertoire du run pour une étape
de workflow, sinon `{data}/media/mcp/<session>/` ; nom tiré du contenu (16 caractères de
SHA-256, extension d'après le type), donc la même capture rendue deux fois est le même
fichier ; plafond de 10 Mo décodés, celui d'une photo reçue, jugé avant de décoder. Le
résultat garde `[image image/png, 12 Ko, enregistrée : <chemin>]` ; au-delà du plafond ou
en base64 illisible, rien n'est écrit et la mention le dit. Aucun base64 ne reste dans la
valeur, le texte, le ledger ni l'historique. Si le modèle du tour lit les images (d'après
le catalogue, comme une photo Telegram), la boucle les lui montre à l'appel qui suit le
résultat, dans la copie envoyée seulement, en un message final marqué contenu observé :
l'historique et le préfixe ne bougent pas, et une image refusée par le fournisseur suit
le chemin de #231. Codex, modèle principal de l'instance, la reçoit comme les autres :
son catalogue annonce les images et le message part en `input_image` après le
`function_call_output` (testé sur le corps Responses et dans la boucle). L'URI passe par `model_data_url`, la réduction des photos reçues
(#242), via deux méthodes du port `ToolExecutor` (`shown_images`, `model_images`) : la
boucle ne connaît ni le disque ni MCP. Seul l'exécuteur écrit le champ `saved` ; celui
qu'un serveur glisserait est retiré, et un chemin hors des dossiers de médias n'est jamais
montré. `image_inspect` lit aussi `{data}/media/mcp`. Rétention : la purge d'une session
emporte les fichiers que cite son historique (chemin sous `{data}/media`, déjà en place) ;
la passe quotidienne retire ceux de `{data}/media/mcp` plus vieux que `retention.days`
(`mcp_media` dans son rapport) ; ceux d'un run partent avec son répertoire. Le daemon ne
change pas. Doc : mcp.md (« Risque et approbation »).

Tests : bloc image écrit, nom stable, mention avec chemin et sans base64 ; bloc audio écrit
mais jamais montré ; plafond dépassé et base64 illisible sans fichier ; `saved` forgé par un
serveur retiré et chemin hors racine refusé ; appel MCP de bout en bout hors workflow
(dossier de la session, URI pour le modèle, racine d'`image_inspect`) et dans un run
(`mcp-media/` du répertoire du run) ; boucle : un modèle qui voit reçoit la capture à
l'appel suivant et une seule fois, l'historique n'en garde que le chemin, un modèle sans
vision n'a que le chemin ; rétention des vieux médias seulement. Ce qui marchait déjà et
continue : les photos Telegram et `image_inspect`, les blocs texte et ressource, la relève
`mcp_poll` et l'agenda du digest. Assumé : un audio n'est jamais transmis au modèle, seul son
chemin l'est (un outil de transcription le relit). Reste ouvert : les blocs binaires d'une ressource
(`mcp_resource_read`) restent une mention.

Closes #304.

### 1.0.37

**Agenda : un connecteur CalDAV en lecture, serveur MCP livré dans le binaire, et les
rendez-vous du jour dans l'« Aujourd'hui » du digest (#295).** Constat : Pénélope n'avait
aucun agenda ; le digest ne listait que ses propres planifications et ignorait les
rendez-vous, anniversaires et vacances du propriétaire, alors qu'elle sert déjà de rappel.
L'instance est pilotée en SSH : aucune autorisation TCC ne peut être cliquée, le
calendrier Apple local (EventKit, `shortcuts`) est hors de portée. Voie retenue, écrite
dans la décision [0018](decisions/0018-agenda-caldav-en-lecture.md) : CalDAV avec un mot
de passe d'application, en lecture seule, dans un serveur MCP à part, conformément à la
frontière canal/cœur de la V1.

Correctif. Nouvelle crate `penelope-agenda-mcp` : un serveur MCP stdio (protocole
2025-06-18 au plus, `server/discover` inconnu, `initialize`, `tools/list`, `tools/call`,
`ping`) qui lit un compte CalDAV (iCloud, Fastmail, Nextcloud, tout serveur en
authentification Basic) : découverte RFC 6764 (`current-user-principal`,
`calendar-home-set`, dossier), calendriers d'événements seuls (rappels et boîtes de
réception écartés), redirection suivie avec la même méthode, `REPORT calendar-query`
borné ; parseur iCalendar écrit à la main (dépliage, paramètres, `DTSTART`/`DTEND` en
date, heure flottante, UTC ou `TZID`, `DURATION`, `EXDATE`, `RECURRENCE-ID`,
`STATUS:CANCELLED`) et récurrences quotidienne (`BYDAY` filtre), hebdomadaire (`BYDAY`,
`WKST`), mensuelle (`BYMONTHDAY`, `BYDAY` avec rang), annuelle (`BYMONTH`), `INTERVAL`,
`COUNT`, `UNTIL` ; un `TZID` inconnu est rabattu sur `AGENDA_TIMEZONE`. Quatre outils,
tous en lecture (`readOnlyHint`) : `calendar_list`, `events_today(timezone)`,
`events_range(start, end, timezone)` (366 jours au plus), `event_search(query, from, to,
timezone)` (50 résultats) ; texte lisible et `structuredContent` (`events[]` : `uid`,
`summary`, `calendar`, `all_day`, `start`, `end` en RFC 3339 dans le fuseau demandé ou en
dates pour une journée entière, `location`) ; arguments illisibles et identifiants refusés
en `isError`, outil inconnu en erreur de protocole. Identifiants par l'environnement
(`AGENDA_URL`, `AGENDA_USER`, `AGENDA_PASSWORD` par `${SECRET:…}`, `AGENDA_TIMEZONE`,
`AGENDA_CALENDARS`, `AGENDA_TIMEOUT`) ; le mot de passe n'apparaît dans aucune erreur,
aucun `Debug`, aucune adresse. **Release** : le serveur est aussi la sous-commande
`penelope agenda-mcp` (`penelope-cli` dépend de la crate), donc `mcp.d/agenda.toml`
déclare `command = "penelope"`, `args = ["agenda-mcp"]` et `release.yml`, le `Makefile`
et `penelope upgrade` ne changent pas ; le binaire `penelope-agenda-mcp` existe hors
release. **Digest** : clé `digest.agenda` (vide par défaut ; un nom qualifié
`mcp__<serveur>__<outil>`, validé) ; `DigestFeed` reçoit le branchement MCP de la
composition et l'« Aujourd'hui » mêle rendez-vous et planifications, rangés par heure,
journées entières en tête, dans `owner.timezone` ; l'outil doit être en lecture et connu
du registre, l'appel passe par le port `McpGateway` (archtest vert) ; un outil inconnu, en
écriture, un superviseur absent ou une réponse en erreur donnent une ligne « Agenda non
lu : … » (`DigestInputs.agenda_error`) sans retenir le digest. Rien de l'agenda n'entre en
mémoire durable. Dépendance nouvelle `roxmltree` (MIT ou Apache-2.0, sans dépendance),
justifiée dans le `Cargo.toml`. Doc : mcp.md (« L'agenda CalDAV, un serveur livré »),
install-headless.md (« Agenda CalDAV », digest), README (commande, décision), architecture
(crate), référence des clés et golden `config.get` régénérés.

Tests (34 dans la crate) : fixtures `.ics` (événement `TZID` avec lignes pliées et
échappements, journées entières, hebdomadaire avec `EXDATE`, `COUNT`, instance déplacée et
instance annulée, quotidienne à `UNTIL` en UTC, anniversaire annuel, mensuelle par jour et
par dernier vendredi, UTC avec `DURATION`, heure flottante, fréquence horaire inconnue) ;
règles sans borne, 31 du mois, jours ouvrés ; faux serveur CalDAV (Basic vérifié,
découverte en trois requêtes, `REPORT` avec sa plage, 401 sans le mot de passe, 500 avec
l'étape, redirection, adresse déjà dossier, adresses refusées) ; le protocole (négociation
descendante, `server/discover` inconnu, notifications muettes, JSON illisible, quatre
outils en lecture, `events_today` sur deux calendriers dans deux fuseaux avec cache de la
liste, `events_range` et `event_search` avec leurs bornes, arguments fautifs en `isError`,
outil inconnu en `-32602`, identifiants refusés, calendriers restreints). Côté Pénélope :
validation de `digest.agenda` ; l'ordonnanceur avec un faux serveur MCP (éteint par
défaut, mélange trié avec les planifications, fuseau du propriétaire passé à l'outil,
superviseur absent, outil en erreur, en écriture ou inconnu refusés sans appel) ; le
digest dit l'agenda non lu en une ligne tronquée, rien sans configuration ; la commande
`agenda-mcp` hors daemon. Ce qui marchait déjà et continue : l'« Aujourd'hui » des
planifications seules et son ordre (`due_today`), les `mcp_poll`, la négociation du
client MCP. Reste ouvert (#295, points 2 et 3) : l'écriture sous approbation, la
relecture mémoire qui propose une entrée d'agenda, la cohérence des planifications avec
l'agenda ; Google Agenda (OAuth 2 sur son point CalDAV). Closes #295.

**Webhooks entrants : un déclencheur `webhook` signé en HMAC, sur un listener local
dédié, et le mode webhook de Telegram enfin refusé plutôt que promis (#294).** Constat :
rien ne pouvait pousser un événement dans Pénélope depuis l'extérieur ; une forge, un
suivi de tickets, un formulaire ou un script sur une autre machine n'avaient que la
scrutation (`mcp_poll`). Et `telegram.mode = "webhook"` avec `telegram.webhook_url`,
acceptés à la validation depuis la 0.17, n'ont jamais été servis : un bot ainsi réglé ne
recevait rien, sans un mot.

Correctif. **Kind `webhook`** (`penelope schedule add webhook --spec '{}' --target …`,
ou `schedule_create` soumis à approbation) : à la création, Pénélope attribue le chemin
`/hook/<jeton>` (24 caractères tirés au sort) et un secret de 48 caractères rangé dans le
magasin de secrets sous `webhook_<jeton>` ; la spécification ne porte que le chemin et le
nom du secret (`secret_ref`), jamais sa valeur, et `spec.secret` est refusé. Le secret est
montré une fois, en ligne de commande, avec l'adresse locale du hook ; par l'outil, il
n'est pas montré au modèle (la réponse entre dans le journal) et le propriétaire pose le
sien avec `penelope secret set`. **Serveur** (`scheduler/webhook.rs`, listener dédié,
décision [0019](decisions/0019-webhook-entrant.md)) : `[webhooks] listen =
"127.0.0.1:7778"` par défaut, vide pour ne rien ouvrir, au redémarrage ; `POST` seulement
(405 sinon, un `GET` ne déclenche jamais), chemin actif (404 pour inconnu, en pause ou
supprimé), horodatage `X-Penelope-Timestamp: <secondes Unix>` à ±5 min de l'horloge et
signature `X-Penelope-Signature: sha256=<HMAC-SHA256 hex de « <horodatage>.<corps> »>`
comparée en temps constant (401), signature déjà admise dans la fenêtre refusée comme
rejeu (409), corps borné par `webhooks.max_body_bytes` (64 Ko, 413 avant
lecture), débit par hook `webhooks.rate_per_minute` (60, 429 avec `Retry-After`), plafond
`webhooks.prompt_turns_per_hour` de tours `prompt` pour l'ensemble des hooks (20, 429),
`Expect: 100-continue` honoré, transfert par morceaux refusé (411), connexion coupée à
20 s. L'en-tête HTTP est lu par `httparse` (celui de `hyper` et de `tokio-tungstenite`,
déjà dans le graphe, dépendance directe justifiée dans `Cargo.toml`), et tout ce qu'un
intermédiaire lirait autrement que nous est refusé en 400 : CR ou LF nus, ligne repliée,
`Content-Length` répété ou non décimal, `Transfer-Encoding` avec `Content-Length`. Le
chemin et le secret viennent de l'aléa du système, sans biais de modulo et sans repli
(`ids::secret_token`) : s'il manque, la création échoue. Ces trois derniers points
(rejeu, *request smuggling*, secret faible si l'aléa échoue) viennent de la revue de
sécurité du lot. Le corps JSON est l'événement, filtrable par `filter` comme un élément de
`mcp_poll` (202 `accepted: false` quand il est écarté), et passe aux mêmes cibles :
`notify` reçoit `{{payload}}` et les champs de premier niveau, `workflow` le corps en
`{{item}}`, `prompt` ne le substitue **jamais** dans son texte, il arrive après, encadré
par `wrap_untrusted` avec l'alerte du détecteur local (#92), un tour par réception
dédoublonné par l'identifiant de livraison. Chaque réception, acceptée ou refusée, est un
événement `webhook.received` de l'audit : statut, motif, taille, empreinte SHA-256 du
corps, adresse ; jamais le corps ni les en-têtes. La suppression d'un hook (RPC, outil)
efface son secret du magasin. Le HMAC-SHA256 de la signature SigV4 (#289) remonte dans
`penelope_kernel::hmac`, partagé. **Telegram** : `telegram.mode` n'admet plus que
`polling`, la validation nomme le refus et sa raison ; `webhook_url` reste lue, sans
effet, et la doc le dit. CLI et `/schedules` montrent `POST /hook/<jeton>` ; doc
« Webhooks entrants » dans install-headless.md (créer, signer avec `openssl`, exposer par
un tunnel ou un réseau privé sans rien ouvrir), référence des clés, fixture 0.17 et
golden `config.get` régénérés.

Tests : serveur sur un port éphémère servi par `serve_on`, interrogé par le client HTTP du
workspace. Un POST signé déclenche la notification (corps et champs), la réception et le
tir sont au journal, le secret n'est ni dans le store ni dans le journal et la création le
montre une fois avec l'adresse locale ; signature absente, fausse, mal formée, d'un autre
secret ou d'un autre corps : 401 et rien ne part, chaque refus journalisé, préfixe
`sha256=` facultatif ; une livraison renvoyée telle quelle : 409 sans tir, la même après
un 429 repasse, horodatage absent, signé `+`, à 301 s dans le passé ou le futur, ou
signature du corps seul : 401, la copie passée la fenêtre refusée par son horodatage ; le
cache anti-rejeu purge les expirées ; l'horodatage fait partie du message signé ;
dix-sept en-têtes ambigus refusés en 400 (dont `Content-Length` doublé à l'identique,
`+5`, `5, 5`, ligne repliée, LF nu, CR nu, `Transfer-Encoding` dans les deux ordres),
`Transfer-Encoding: identity` seul 411, et sur le fil `Transfer-Encoding` avec
`Content-Length` 400 journalisé ; sans aléa, `prepare` échoue sans rien ranger ;
`secret_token` sans biais et en erreur sur une source en échec ; `GET` 405 avec `Allow`, chemin inconnu, hook en pause ou supprimé
404, corps trop grand 413, non JSON 400 ; le filtre écarte sans déclencher ; débit par hook
et plafond horaire des prompts partagé entre deux hooks, `Retry-After`, fenêtres qui
glissent à l'horloge de test ; le prompt porte le corps encadré, le motif d'injection
signalé et son texte non substitué, trois livraisons font trois tours ; la création refuse
un chemin ou un secret choisis par l'appelant et n'oublie pas un secret rangé pour une
planification refusée ; dialogue HTTP brut (`100 Continue`, 411, 431, 413 avant lecture,
400) ; magasin : validation du kind (chemin, `secret_ref`, `secret` refusé, `filter`),
pas de prochain passage ; HMAC contre la RFC 4231 ; validation de `[webhooks]` et refus
de `telegram.mode = "webhook"`. Ce qui marchait déjà et continue : les cinq autres
déclencheurs et leurs tests, la signature SigV4 (vecteurs d'AWS inchangés), le retour
OAuth sur `mcp.callback_port`, la suppression d'une planification sans webhook. Closes
#294.

**Réponses vocales : un post-traitement local, optionnel et configurable, entre le WAV de
Voxtral et l'OGG envoyé (#299).** Constat : un essai à la main sur l'instance (Voxtral
`fr_female` → Resemble Enhance complet → finition studio douce FFmpeg → OGG/Opus) a donné
le rendu de référence, mais `send_voice` ne connaissait que `tts_voice`, `max_chars` et
`reply_in_kind` : la chaîne se rejouait à la main, et Resemble Enhance ne vivait que dans
le cache éphémère de `uvx`.

Correctif. Section `[voice.postprocess]`, éteinte par défaut (`enabled`, `engine` :
`resemble_enhance` ou `none`, `timeout` 180 s, `ffmpeg_bin`, `ffmpeg_filters`,
`ffmpeg_output_args`, `opus_bitrate`, `resemble_bin`, `resemble_run_dir`,
`resemble_device` `cpu` ou `mps`), validée au chargement même éteinte (moteur et
périphérique connus, délai non nul). Allumée, après l'assemblage du WAV : le moteur, puis
`ffmpeg -af` avec le preset « studio doux » retrouvé dans la base de l'instance (passe-haut
70 Hz, passe-bas 16 kHz, égaliseurs doux à 180 Hz et 3,2 kHz, compression douce, `loudnorm`
à −16 LUFS, sortie mono 24 kHz ; constantes `VOICE_STUDIO_SOFT_*` du noyau, reprises comme
défauts des clés), puis `wav_to_ogg_opus_with` : Opus à 48 kb/s pour le vocal fini, 32 kb/s
inchangé pour un vocal brut. Le moteur est derrière un trait
(`Enhancer`) ; `ResembleEnhance` lance `resemble-enhance <in> <out> --device … --run_dir …`
hors ligne (`HF_HUB_OFFLINE`, `TRANSFORMERS_OFFLINE`, et `PYTORCH_ENABLE_MPS_FALLBACK` en
`mps`), sur des poids préparés à l'installation (`uv tool install --python 3.11
resemble-enhance`, dépôt Hugging Face cloné avec Git LFS sous
`<données>/models/resemble-enhance`) : poids absents ou pointeur Git LFS à leur place, le
moteur est écarté avant tout lancement. Binaire absent, poids manquants, erreur ou délai
dépassé (processus tué) : avertissement journalisé, le WAV brut part converti ; `ffmpeg`
désigné par la configuration sert aussi à la conversion finale
(`audio::wav_to_ogg_opus_with`). Les temporaires (`<id>.wav`, `<id>.work/`) disparaissent
sur succès comme sur échec. `voice.sent` et le résultat de l'outil portent `postprocess`
(`status` `disabled`, `applied`, `skipped`, `failed`, `timed_out` ; `engine` ; `seconds` ;
`reason`). `doctor` : le contrôle `voice` cherche `ffmpeg` dans le PATH étendu (Homebrew,
`~/.local/bin`) ou au chemin configuré ; un contrôle `voice.postprocess` apparaît quand la
section est allumée et nomme ce qui manque avec la commande qui l'installe, sans rien
lancer. Inventaire `install` : `postprocess`, `postprocess_engine`. Doc : section « Post-
traitement du vocal » d'install-headless.md (installation durable, poids, CPU contre MPS,
exemple), référence des clés, fixture 0.17 et golden `config.get` régénérés. Pas de
commande `penelope voice install` : la préparation est documentée et `doctor` la vérifie.

Tests (faux `resemble-enhance` et `ffmpeg` dans un répertoire temporaire, jamais les vrais) :
section éteinte par défaut, relue depuis TOML, clé inconnue refusée, moteur, délai et
périphérique validés ; la chaîne complète dans l'ordre (moteur avec `--device cpu
--run_dir`, puis `-af` du preset) ; `none` seul et filtres vides ; rien lancé si le
binaire, les poids ou `ffmpeg` manquent, `~` développé dans `resemble_run_dir`, pointeur
Git LFS nommé ; moteur en erreur ou muet ; délai dépassé ; `doctor` ok et en échec ;
`send` de bout en bout avec les services de test : OGG envoyé et seul fichier restant dans
les trois cas (appliqué, échec, éteint), `voice.sent` avec les trois statuts et la durée,
aucun repli en texte. Ce qui marchait déjà et continue : section absente ou `enabled =
false`, le pipeline d'origine octet pour octet (synthèse, `wav_to_ogg_opus`, `sendVoice`,
usage `tts`) ; texte trop long renvoyé au modèle ; synthèse impossible, réponse en texte
avec la raison. Closes #299.

**Heures calmes : `telegram.quiet_hours` retient enfin les livraisons proactives, qui
partent groupées à la fin de la plage, une fois (#296).** Constat : la plage était validée,
réglable par `/quiet`, affichée, et le doctor affirmait « sa notification attendra » ;
aucun code de l'ordonnanceur ni de la livraison ne la consultait. Une planification de
23 h partait à 23 h ; `quiet_backlog` (HITL) n'était appelé nulle part.

Correctif. **Planifications** : dans `tick_after`, un créneau dû sans `spec.urgent` pendant
la plage n'est pas tiré ; il reste dû (dans la base : un redémarrage n'y change rien), un
événement `schedule.held` le note une fois par créneau, et il part au premier passage après
la plage par le chemin du rattrapage après veille (#228) : `late_of` reçoit la plage et
marque `Late.quiet` quand le créneau y tombait et que le tir n'y est plus, toujours annoncé
(même deux minutes après) ; créneaux manqués comptés, un seul run. Les tirs retenus d'un
passage forment une fournée (`scheduler/quiet.rs`) : un message par conversation sous
« 🌙 Pendant les heures calmes : », chaque `notify` suivi de « (prévue à 23h00 ; les N
créneaux manqués partent en une seule livraison) », un `prompt` ou `workflow` annoncé
(« elle part maintenant, sa réponse suivra »), le texte du prompt précédé de la mention ;
`schedule.notified` n'est écrit qu'à l'envoi, un envoi raté est un échec de la
planification. `mcp_poll` retenu rattrape tout d'un coup ; `event` et `watch_file` sans
`urgent` sont passés la nuit et relisent à la sortie le journal depuis le curseur gardé
(`scheduler.quiet.pushed_from`) ou comparent l'empreinte à celle d'avant (la première
observation est prise quand même) ; `urgent` passe partout. **File persistée** : nouvelle
table `quiet_queue` (migration `0025`) et module `penelope_app::quiet` (`is_quiet`, `hold`,
`deliver_or_hold`, `held`, `forget`) ; les avis du superviseur MCP (règles révoquées) y
attendent et partent avec la fournée, horodatés (« reçu à 3h12 »). Le lien OAuth, qui
expire, n'est pas produit pendant la plage : il part frais au premier passage après.
**Relances d'approbation** : rien n'est envoyé ni marqué pendant la plage ; à la sortie,
une seule relance par conversation nomme toutes les demandes retenues sous l'en-tête, puis
leurs cartes ; une demande du jour garde « Rappel 1/2 ». **Création** : la réponse de
`schedule_create` porte `heures_calmes` quand le premier passage tombe dans la plage
(heure, plage, fin, et comment recréer avec `"urgent": true`), `urgent` est validé
booléen, `/schedules` marque 🔔. **Doctor** : la cohérence ignore les planifications
urgentes et dit « retenu jusqu'à 07:00 … `"urgent": true` pour qu'il parte à l'heure » ;
`schedules` dit pendant la plage ce qui attend (retenues, livraisons en file).
`quiet_backlog` est supprimé avec son test (la colonne `quiet` de `approval_requests` et
son paramètre restent écrits, jamais lus). La clé reste `telegram.quiet_hours` (configuration
installée, `/quiet`) ; le cœur ne lit que `Config::quiet_range` et `quiet_at`, et
`TimeRange` gagne `contains_at`, `text`, `end_text`. Exceptions assumées : réponses au
propriétaire, digest (son cron), `urgent`. Doc : install-headless.md (« Heures calmes »),
telegram.md, runtime-events.md, référence des clés et des outils régénérée.

Tests : la plage à l'heure du propriétaire (`contains_at`, `quiet_at`, UTC par défaut) ;
la file dans la base (retenu la nuit, parti le jour, oublié une fois parti) ; l'ordonnanceur
: trois planifications de nuit (récurrente, rappel daté, prompt) retenues sans rien
envoyer, créneau inchangé, `schedule.held` une fois chacune, une urgente qui part à
l'heure, puis à 7 h un seul message groupé octet pour octet, le tour du prompt avec sa
mention, le rappel `done`, rien au passage suivant et le créneau suivant compté depuis 7 h
30 ; un avis MCP seul en file part sous l'en-tête avec son heure ; `event` et `watch_file`
retenus rattrapent deux événements et un fichier sans perte, l'`event` urgent parle la nuit,
le curseur gardé s'efface ; la création dit `heures_calmes` et propose `urgent`, se tait
avec `urgent` ou de jour, refuse un `urgent` non booléen, le doctor dit la même chose ;
`late_of` : deux minutes retenues sont annoncées, un tir encore dans la plage ne l'est pas,
textes avec veille et au lendemain. Relances (`penelope_app::quiet::remind_approvals`) :
deux demandes retenues dans une conversation et une dans un sujet donnent une relance
groupée par conversation sous l'en-tête puis les trois cartes, une demande du jour garde
« Rappel 1/2 », deux du jour sont groupées sans en-tête ; la passe de maintenance du daemon
n'envoie ni ne marque rien pendant la plage. Les harnais dont l'horloge est à 4 h du matin
éteignent la plage explicitement ; les tests du superviseur passent dans
`supervisor/tests.rs` (plafond de taille).
Ce qui marchait déjà et continue : le rattrapage après veille et au redémarrage (#228),
`run_now` qui ne retient jamais, les alertes d'échec et le retour au succès (#229), les
relances à T+1 h et T+6 h de jour (#97), la carte de rappel d'une commande `go-template`.
Closes #296.

**MCP : réagir aux notifications `resources/updated` d'un serveur, par abonnement, au lieu
de sonder (#293).** Constat : Pénélope ne savait que sonder un serveur MCP (`mcp_poll`,
60 s au mieux). Un serveur qui déclare `resources.subscribe` (un pont de messagerie
installé sur l'instance) pouvait la prévenir à l'instant, mais le superviseur jetait la
notification (`lifecycle.rs`, `_ => {}`) ; le client savait `subscribe_resource` et
`read_resource` sans qu'aucun chemin de production ne les appelle, et le modèle n'avait
aucun outil pour lire une ressource.

Correctif. Un kind `mcp_subscribe` (`server`, `uri` ; `item_path`, `id_path`, `filter`
comme `mcp_poll` ; sans `id_path`, la ressource entière est l'élément et chaque changement
déclenche) pour les trois cibles. L'ordonnanceur demande l'abonnement à chaque passage par
le port `McpGateway::subscribe_resource` : le superviseur le pose une fois par connexion
(`Live.subscriptions`), donc le **repose après chaque reconnexion**, et un serveur abonné
n'est plus arrêté pour inactivité (sa santé est sondée). La notification devient un
événement du journal (`mcp.resource_updated`) ; le passage suivant ouvre une fenêtre de
regroupement (`window_ms`, 30 s), puis relit la ressource (`read_resource`), dédoublonne
par empreinte (`seen_items`) et tire. Plafond `max_per_hour` (20) pour `prompt` et
`workflow` : le surplus est notifié sans modèle (`schedule.capped`). Repli automatique :
serveur sans `resources.subscribe` (ou « méthode inconnue ») sondé toutes les `every_ms`
(60 s au moins). Abonnement perdu : aucun échec compté ni alerte à chaque passage, mais
`schedule.subscription_lost` une fois, une ligne dans le digest du matin au-delà d'une
heure, puis `schedule.subscription_restored` et une relecture de rattrapage au retour.
Outil à la demande `mcp_resource_read` (`server`, `uri`, lecture, contenu encadré comme
observé). Cible `notify` avec un gabarit du catalogue (`ticket_detected`, jamais émis
jusqu'ici) : nouveau port `ChannelDelivery::schedule_card`, la passerelle Telegram rend la
carte avec « ⚡ Relire maintenant » et « 📅 Voir la planification » ; sans canal qui sait
la rendre, le texte part comme avant. `/schedules`, `penelope schedule list` et
`schedule_create` connaissent le kind (« abonnement `pont` mail://inbox »). Doc :
install-headless.md (déclencheurs), mcp.md (« Abonnements aux ressources »),
runtime-events.md, telegram.md ; référence des outils régénérée.

Tests : validation et non-programmation du kind (`penelope-workflow`) ; superviseur :
abonnement posé une fois, reposé après une connexion perdue, notification au journal,
lecture, serveur sans capacité (`Ok(false)`), serveur abonné jamais arrêté pour
inactivité ; ordonnanceur, avec le vrai superviseur et un faux pont qui pousse des
notifications : amorçage sans tir, fenêtre de 30 s puis tir, dédoublonnage, perte
constatée par la sonde de santé puis digest à une heure puis reprise avec rattrapage,
repli en sondage, plafond horaire et surplus notifié, carte du catalogue par le port ;
conformité MCP : la notification poussée après `resources/subscribe` arrive au client
(2024-11-05 et 2026-07-28) ; exécuteur : `mcp_resource_read` par la passerelle, en
lecture, encadré. Ce qui marchait déjà et continue : `mcp_poll` inchangé (mêmes
`seen_items`), les quatre autres kinds, les alertes de planification, les notifications
en texte libre. Closes #293.

**Historique : les appels d'outils entrent dans l'index plein texte, dans `history_expand`
et dans les ancres des résumés ; une commande lancée la veille se retrouve après
compaction (#300).** Constat du 02 au 03/10 sur une instance : Pénélope avait produit un
rendu audio par un `shell_exec` FFmpeg (`-af "highpass=…,acompressor=…,loudnorm=…"`) ; le
lendemain, dans la même session compactée, `history_grep` sur `acompressor` ou `loudnorm`
rendait 0 résultat, `history_expand` du bon nœud relisait le passage sans la commande, et
elle a conclu « la commande exacte n'est plus récupérable » (commentaire de #299). La
commande était intacte dans `messages.content`. Cause : les deux voies d'accès ne gardaient
que le **texte** d'un message. `searchable()` indexait `message.text()`, vide pour un
message assistant qui n'est qu'un appel (`messages_fts.content = ''`, vérifié sur
l'instance) ; `history_expand` rendait `{seq, role, texte}`.

Correctif, en cinq points. **Index** : `store::searchable_text` indexe le texte du message
puis chaque appel sur sa ligne (`outil clé: valeur …`, feuilles de l'objet d'arguments
aplaties, 2 000 caractères par appel, `fs_write.content` exclu, ainsi que la requête de
`history_grep` et la question de `history_expand_query`, qui se retrouveraient elles-mêmes à
chaque recherche), arguments passés par le
rédacteur de `penelope-observe` (le même détecteur que `secret_shelf`, sans ranger : un
jeton dans une commande est masqué avant l'index) ; le projecteur, la double écriture
(`Row::of`) et `rebuild_fts` passent tous par `store::searchable`, qui garde le texte
d'origine d'un corps externalisé ; `rebuild_fts` relit maintenant `tool_call_id`,
`tool_name`, `artifact_id` et `event_id`, donc redonne les mêmes entrées que l'écriture
directe. **`history_expand`** rend `appels: [{outil, arguments}]` pour un message qui en
porte, arguments passés par `redact_json`, chaînes coupées à 1 500 caractères
(`… [tronqué : N caractères]`), structure gardée. **Ancres** : type `commande`
(`AnchorKind::Command`, rendu « commande »), première ligne de chaque `shell_exec` du lot,
rédigée, 300 caractères, placée avant les ancres du texte sous le même plafond ;
`history_describe` la montre, et le résumé la porte, donc `history_grep` trouve le nœud par
un mot de la commande. **Réindexation** : migration `0026_messages_fts_tool_calls`, qui ne
réécrit pas le cache (règle des caches de `penelope-archtest`) : elle pose
`store.messages_fts_pending` dans `kv` si la base a des messages ; la passe de maintenance
du daemon (`session_ops::reindex_fts_if_pending`) refait `messages_fts` depuis `messages`,
lignes scellées comprises, lève la clé et laisse un `store.rebuilt` (`reason: migration`) ;
`penelope store rebuild` et la reconstruction après restauration lèvent la clé aussi ; le
journal n'est pas touché et `history verify` ne lit pas l'index. **Comportement** : règle du
harnais dans le prompt système (« Ce que tu as fait reste écrit, même après un résumé » :
`history_grep` sur un mot de la commande ou de l'argument avant de dire « irrécupérable »,
puis `history_expand`), descriptions de `history_grep` et `history_expand` mises à jour.

Tests : index (un appel trouvé par un mot de ses arguments, `loudnorm=I` compris, le
résultat indexé à part ; corps d'un `fs_write` hors index et chemin dedans ; jeton masqué ;
appel coupé au plafond ; `rebuild_fts` redonne les entrées de l'écriture directe, corps
externalisé compris) ; `expanded_message` (appels rendus, jeton masqué, contenu tronqué,
pas de clé sans appel) ; ancres (`shell_exec` seul, première ligne, rédigée, coupée) ;
migration (marque posée sur une base avec messages, pas sur une base vide, journal
intact, pas rejouée) ; `reindex_fts_if_pending` (une fois, journal de la conversation
intact). Scénario `outils-historique-appels` : commande lancée (un `true` qui porte les
filtres en arguments, sortie vide), deux échanges semés plus gros que la queue, `/compact`
qui résume les quatre premiers messages, `history_grep`
« acompressor » trouve le message brut et le résumé par son ancre, `history_expand` rend
l'appel, la réponse cite la commande. La sortie du `shell_exec` qu'il recopie porte une
durée mesurée : le normaliseur des scénarios masque désormais l'estimation de jetons d'un
objet qui cite une durée (`{{tokens}}`), comme il le faisait pour la racine temporaire et
la version, sans quoi deux rejeux différaient d'un jeton. Le texte du prompt système et les descriptions
d'outils changent : les surfaces de tous les scénarios ont été régénérées
(`UPDATE_SCENARIOS=1`), la référence des outils aussi (`UPDATE_DOCS=1`). Ce qui marchait
déjà et continue : `history_grep` sur le texte et les sorties d'outils, les ancres `path`,
`sha`, `ticket`, `url`, la refonte `history reindex`, les empreintes scellées (l'index n'en
fait pas partie). Closes #300.

**Workflows : après le clic « vas-y », la conversation sait que le run est parti, et
`workflow_start` depuis un canal dit l'état réel au lieu de renvoyer à `workflow_plan`
(#302).** Constat le 03/10, dans un sujet Telegram : `workflow_plan` publie la carte, le
propriétaire clique « vas-y », le run `r_plan_…` démarre et travaille six minutes. La
session de conversation n'en sait rien : elle reçoit « vasy » puis « vas-y » en texte et
appelle `workflow_start` quatre fois ; chaque appel passe par une carte d'approbation que
le propriétaire valide, puis est refusé par « propose d'abord un plan avec workflow_plan ;
seul le propriétaire peut valider « vas-y » », comme si rien n'avait été approuvé ;
`workflow_plan` répond « le plan a déjà été approuvé » sans dire qu'un run tourne ;
Pénélope conclut à tort que le lancement n'a pas reconnu « vasy ». Un seul run, aucune
information.

Correctif, en six points. **Le cœur écrit le lancement dans la session d'origine** : le
clic (`go_plan`, Telegram ou `wf.plan.go`) ajoute l'événement `workflow.plan.launched`
(run, version, empreinte, workflow, étape) à la session qui a préparé le plan, et une note
pour son prochain tour (`penelope_app::notices`, en `kv`) ; rien n'entre dans le
transcript hors tour, un message inséré tomberait entre un appel d'outil en attente et son
résultat. La note part dans le contexte volatil du message suivant, bloc `<evenements>`
figé avec lui (`prefix::settle`), et n'est retirée qu'une fois partie : « Le propriétaire a
cliqué « vas-y » sur la carte du plan v1 (« … ») : le run `r_plan_…` est lancé, étape
`e1-spec`. Ne rappelle ni `workflow_start` ni `workflow_plan` pour ce plan ;
`workflow_status` donne son état ». **Le refus dit l'état réel**
(`penelope_workflow::plan::gate`) : aucun plan (« propose d'abord un plan ») ; plan en
revue (« le propriétaire le valide par le bouton de la carte », et le run encore vivant
d'un plan précédent s'il en reste un) ; approuvé sans run (« attend son run : seul le
clic le lance ») ; lancé (« déjà lancé : run `r_plan_…`, en pause à l'étape `e1-spec` ;
`workflow_status` donne son état, `workflow_control` op `resume` le reprend »).
`workflow_plan` sur un plan approuvé le dit aussi, derrière « déjà approuvé ». **Pas de
carte pour un appel voué à l'échec** : le gate est vérifié au précontrôle de l'exécuteur
(`validate_call`), avant la politique et l'approbation, directement et par `tool_call` ;
l'exécution le redit au cas où. **« vas-y » tapé après le clic** (« vasy », « Vas-y ! »,
« ok vas-y » ; jamais « go » ni « ok », qui répondent au modèle) reçoit de la passerelle
l'état du run (« Déjà lancé : run `…` du plan v1, en cours ; `/stop` l'arrête,
`/resume` le reprend »), sans tour de modèle, tant qu'un run du plan est vivant ; sans
plan, ou le run fini, le texte part au modèle comme avant. **Garde anti-boucle** : un
refus de l'exécuteur avant toute carte (`ToolError::Denied` au précontrôle) revient au
modèle avec l'état ; le deuxième sur le même outil dans le tour arrête le tour
(`turn.halted`) : le résultat entre dans la conversation, les appels qui suivaient sont
fermés, la réponse au propriétaire est l'état connu, sans autre appel au modèle.
**Scénario** `plan-clic-puis-vas-y-tape` : plan, clic, « vasy » et « Vas-y ! » répondus
sans tour, puis le modèle rappelle `workflow_start` deux fois : refus avec le run, arrêt du
tour ; la surface montre la note `<evenements>` dans le message suivant, le monde un seul
run et aucune approbation.

Documentation : description de `workflow_start`, « Plans et gate » dans workflows.md,
`turn.halted` dans runtime-events.md, référence des outils régénérée.

Tests : le gate (textes des quatre états, « vas-y » strict, lecture plan et run) ; les
notes (ordre, retrait de ce qui est parti seulement, bloc) ; le préfixe (note envoyée une
fois) ; l'orchestrateur (événement et note dans la conversation d'origine, une fois, rien
dans la session du run) ; l'exécuteur (refus au précontrôle, direct et par `tool_call`,
dans les quatre états, à l'exécution, `workflow_plan` approuvé, CLI et run non concernés) ;
la boucle (deuxième refus : tour arrêté, deux résultats, aucune carte, deux appels au
modèle, `turn.halted`) ; la passerelle (« vas-y » tapé : état sans tour, message ordinaire
sans plan ou run fini). Ce qui marchait déjà et continue : le clic périmé, un seul run par
plan, `/stop` sur les runs de la conversation (`plan-en-phases`, `rpc-plans`,
`livraison-*`), la garde d'arguments invalides (#117), le détecteur de boucles (#31).

Vus au passage dans le même run, hors de ce lot : les captures renvoyées par un outil MCP
en bloc image sont marquées « non transmise » et rien n'est écrit sur disque ;
`git_clone` en https sans identifiants échoue là où `gh repo clone` réussit. Deux issues
séparées, #304 et #305. Closes #302.

### 1.0.36

**Un sujet Telegram = un projet : créé avec le sujet, rattache toutes ses sessions, et les
sujets existants le deviennent au premier démarrage (#301).** Constat sur une instance, le
02/10 : 18 sujets nommés, une session chacun, 8 projets enregistrés seulement, dont 4
déduits du premier message avec des faux positifs (`clients`, `projets`, `helloasso` pour
le sujet « WestRiders ») ; les 10 autres sujets sans projet. Cause : `resolve()` ne
rattachait une session qu'à un projet déjà connu du vault (annotation ou section de
`projets.md`) ; un sujet nouveau ne créait jamais rien. Règle du propriétaire : un sujet
est un projet, systématiquement et rétroactivement.

Correctif. **Le sujet prime** : la session d'un sujet a pour projet `normalize(nom du
sujet)` (`how = "sujet"`), connu du vault ou pas ; le titre et le premier message ne servent
plus qu'aux sessions hors sujet, parmi les projets connus, fiches comprises. Le cœur ne
connaît pas Telegram : la passerelle dit « cette session a un sujet nommé » par le port
`ChannelDelivery::subject_of` (`penelope-app`), en taisant le sujet « Général » (id 1) et le
foyer (`telegram.home`), et `session_project.rs` perd ses deux mentions du canal. **Fiche
de projet** `projets/<slug>.md` au gabarit du wiki (`type: projet`, `nom`, `aliases`,
`tags`, `created`, `updated`, titre, d'où il vient, lien vers `[[projets]]`), créée à la
création du sujet (`forum_topic_created`) et par la migration ; hors index (inventaire et
réindexation : ses entrées vivent dans `projets.md` et les annotations), type `projet`
connu du wiki, ligne `projet` dans `log.md`. **Renommage** (`forum_topic_edited`) : la fiche
est déplacée vers le nouveau slug (`rename_note`, wikilinks réécrits, ancien nom et ancien
slug en `aliases`), les annotations `<!-- projet: … -->` de `memoire.md` et `projets.md`
et la section `## Ancien nom` de `projets.md` prennent le nouveau nom, l'index est refait,
les sessions du sujet suivent ; jamais de seconde fiche. Le nom de naissance d'un sujet,
répété par Telegram en tête de chaque message, ne fait plus foi : il ne sert qu'à un sujet
encore inconnu, et ne défait plus un renommage (il écrasait le nom appris, avant).
**Migration au démarrage** de la passerelle, idempotente : pour chaque `tg.topic_name.*`
(hors Général et foyer), fiche manquante créée et **toutes** les sessions du sujet,
fermées comprises, rattachées ; un rattachement `titre` ou `message` est remplacé, un
`sujet` d'un autre nom aussi, un `explicite` (`/projet`) jamais ; le bon projet venu du
titre est juste requalifié `sujet`. Le préfixe retenu d'une session active rattachée est
libéré une fois (`session.project` au journal, instantané refigé), comme `set()` ; une
session fermée n'est que réécrite. Le compte rendu (sujets, fiches créées, sessions
rattachées, rattachements corrigés, choix conservés) est gardé quand quelque chose a
changé et paraît dans le digest du jour et du lendemain, par un point d'extension
générique du digest (`DigestInputs.notes`, lignes libres rendues telles quelles). **`/projet`
dans un sujet** montre « le projet du sujet « Dose » », avant même le premier message ; le
changer ne vaut que pour la session et la réponse le dit (« une nouvelle session du sujet
reviendra à son projet ») ; en privé, la réponse d'avant mot pour mot. `known()` liste
aussi les fiches `projets/`, donc les boutons de `/projet`. Doc : telegram.md (section
Sujets, ligne `/projet`), install-headless.md (sujet de travail), skill `wiki-markdown`
(type `projet`, emplacement `projets/`, opération `projet`).

Tests : cœur (`session_project/tests.rs`, port double) : le sujet est le projet sans être
connu, le titre et le message ne servent qu'aux sessions sans sujet et voient les fiches,
l'explicite prime ; migration sur un store mêlant session sans projet, rattachement
`message` faux, `sujet` d'un ancien nom, bon projet venu du titre, explicite et session
fermée (comptes, kv, un seul `session.project` par session active changée, aucun pour la
fermée ni l'explicite, fiches au gabarit, `log.md`, exclusion de l'index, ligne du
digest), puis second passage sans changement ; renommage (fiche déplacée avec alias,
wikilink et annotations réécrits, section de `projets.md`, index, sessions, explicite
gardé, second renommage à vide). Passerelle (`tests/subjects.rs`) : migration avec Général,
foyer, trois sujets dont un rattachement `message` et un explicite, port `subject_of` muet
pour le foyer et Général, second passage à vide ; `/projet` dans un sujet et le choix
limité à la session, réponse privée inchangée ; création de sujet, renommage, nom de
naissance répété sans effet, foyer sans fiche. Conversation : la tuile T2 suit le sujet
nommé par le port, connu (`LinkedIn`) ou pas (`Dose`). Ce qui marchait déjà et continue :
`/projet` et `penelope session project` (scénarios `commandes-reglages`, `rpc-sessions`),
le filtre T2 par projet, la stabilité du préfixe d'un tour à l'autre, les noms de sujets
pour `/schedules` et le digest. Closes #301.

### 1.0.35

**Mémoire : le digest compte chaque candidat écarté une fois (#297), et la nuit tient le
budget du Cœur au lieu de demander au propriétaire de l'alléger (#298).**

Constat #297, digest du 02/10 : « 189 candidat(s) examiné(s) : 20 promu(s), 185
écarté(s) », soit 205 pour 189, et deux « motifs d'écart » qui étaient des numéros de
candidat (« candidat 16 écarté par la grille : 4 »), « autres motifs : 62 ». Cause :
`sort_and_plan` poussait un candidat écarté par la grille une seconde fois dans
`report.rejected`, pour chaque opération que le modèle proposait quand même dessus ; comme
`rejection_family` lit ce qui suit « : », chaque numéro devenait une famille. Les
justifications libres du modèle n'y sont pour rien : le motif d'un écart est l'étiquette
fixe de la grille, et ce sont ces numéros qui fragmentaient les familles. Correctif : une
opération sur un candidat écarté ne va plus qu'au journal du tri de `DREAMS.md` (« ⏭
add_entry non appliquée : candidat 16 écarté par la grille »). Le tri en base était juste
(un seul `rejected` par candidat), seul le rapport mentait.

Constat #298 : le Cœur dépasse `memory.core_budget_tokens` (1 200) chaque nuit depuis le
19/09, jusqu'à ~5 576 jetons et 111 entrées hors du bloc le 22/09 ; la nuit continuait d'y
promouvoir sans regarder la place, et le bloc servi d'office triait à importance égale par
uid **croissant** : ce que la nuit venait d'apprendre tombait le premier. L'avertissement
« alléger memoire.md ou relever core_budget_tokens » était répété douze matins sans effet.
Correctif, en trois points. **Le bloc** (`Snapshots::build_block_with_uids`) sert, à
importance égale, la plus récente d'abord (uid décroissant : les uid sont des ULID) ;
ordre total, mêmes entrées, même bloc. **La nuit** (`dream/core_budget.rs`) décide la
place de chaque `add_entry` vers `memoire.md` après la validation : la place reste, il
s'écrit ; Cœur plein, la nouveauté que le bloc ne servirait pas va en fiche curée
(`notes.md`, rappelée à la demande), celle qui s'y classe s'écrit au Cœur et, une fois par
nuit au plus, la moins utile des entrées **hors du bloc** (importance la plus basse, puis
la moins souvent utile, la moins rappelée, la plus ancienne) descend en `notes.md`, section
« Descendues du Cœur », ligne et uid conservés (signaux d'usage et provenance suivent),
index mis à jour, deux pré-images `demote_entry` dans `mem_history`. Jamais une entrée de
provenance `owner` (écrite par le propriétaire), jamais une qui reprend sa phrase (#245,
`CandidateStore::owner_quoted_texts`), jamais ce qui a été écrit la nuit même. Ce qui
descend est hors du bloc servi : le préfixe stable (T2) ne change que par ce que la nuit
ajoute, et seulement la nuit. **Le digest** garde le constat (« niveau Cœur à ~N jetons
pour un budget de B : K entrée(s) hors du bloc servi d'office, trouvables par le rappel »)
et dit ce que la nuit a fait (« Cœur plein : N nouveauté(s) rangée(s) en notes »,
« Rétrogradée du Cœur en notes : « … » (importance i, r rappel(s)) ») ; plus d'injonction ni
de commande. `doctor` (`memory.size`) garde le constat et donne le réglage. Rapport :
`DreamReport.demoted`, `DreamReport.core_full` ; `DREAMS.md` trace « ↓ rangée en notes »
et « ↓ descendue en notes ». Pas de clé nouvelle. Doc : install-headless.md (forme du
digest, « Le Cœur a un budget, la nuit le tient »).

Tests : trois candidats dont deux écartés par la grille avec deux opérations proposées sur
chacun, « 3 examinés : 1 promu, 2 écartés », une seule famille « retrouvable ailleurs »,
quatre lignes « non appliquée » au tri, `promoted + rejected == candidates_seen` ; le bloc
à importance égale sert la plus récente, déterministe, l'importance prime ; une première
nuit écrit quatre faits au Cœur (dont un qui reprend la phrase du propriétaire, à côté
d'une ligne manuscrite), la seconde, budget réduit à trois entrées, range la nouveauté
d'importance 1 en notes, écrit les deux d'importance 9 au Cœur et fait descendre la seule
entrée non protégée hors du bloc (importance 4, un rappel), une fois, pas deux : même uid
dans `notes.md`, index en `cure`, rappels conservés, deux pré-images, bloc T2 changé par la
nuit et stable ensuite, digest sans « config set » ni « alléger » ; quand seules des
entrées protégées sont hors du bloc, rien ne descend. Ce qui marchait déjà et continue :
le tri de la grille, la validation et l'écriture lot par lot, le rapport complet de
`DREAMS.md`, les entrées hors du bloc trouvables par le rappel (#62), le digest en une
bulle (#145). Closes #297. Closes #298.

### 1.0.34

**Expérience persévérance : un indice de contexte en fin de requête et le rappel de
délégation sans chiffres, deux interrupteurs éteints par défaut (#291).** Constat : sur des
tours longs, Pénélope conclut parfois avant d'avoir fini, sans que le plafond d'appels ni le
budget soient atteints ; le seul texte qui lui parle de budget est la note de
`delegate_after_calls`, qui cite le nombre d'appels et le coût du tour. Hypothèse,
anecdotique et non prouvée (issue 49735 du dépôt openai/codex) : rappeler au modèle son
budget le pousse à conclure. La même source rapporte qu'un texte « unlimited tokens » ne
change rien chez elle et qu'une fenêtre chiffrée (« You have 500000 tokens context
window. ») si : le texte est laissé libre. On outille la mesure sans trancher.

Correctif. `agent.context_hint` (chaîne, défaut vide : rien ne part) : renseigné, à chaque
appel au modèle d'un tour de conversation, la requête envoyée porte en toute fin un message
de rôle `developer` avec ce texte exact, porté par un champ de `ChatRequest` hors
`messages` (`developer_note`) : jamais dans l'historique, le journal `conv.*`, le transcript
ni l'instantané du prompt, et hors de l'empreinte (`system_hash`, `tools_hash`,
`request_hash` inchangés, cache de préfixe intact). Sérialisé par le corps Responses
(dernier item de `input`) et par le corps « chat completions » (dernier message) ; décidé
par le modèle de la tentative : `codex:` seulement, parce que le schéma d'OpenRouter ne
liste pas le rôle `developer` (relu le 01/10) et qu'un serveur local ne le connaît pas ; un
repli hors Codex part sans. Présence journalisée dans `runtime.llm` (`context_hint: true`,
absent sinon). `budget.delegation_nudge_style`
(`classique` par défaut, `doux`) : en `doux`, la note ne cite ni compte ni coût ; elle dit
de regrouper ou de déléguer à `sub_agent_spawn`, de tenir `session_notes` et de continuer
jusqu'au bout de la demande ; `tool.result` porte `nudge_style` quand il porte la note.
Nouvelle section `[agent]` ; référence des clés, fixture 0.17 et golden `config.get`
régénérés ; section « Expérience : persévérance » dans install-headless.md (activer,
mesurer, revenir en arrière).

Tests : corps « chat completions » et Responses avec et sans la note (rôle, texte exact,
dernière position) ; la boucle : éteint par défaut (chaîne vide ou blanche), texte exact
présent pour `codex:` avec un historique envoyé et des empreintes identiques à la requête
sans indice, rien dans la
conversation ni dans le journal, `runtime.llm` marqué ; absent pour DeepSeek, interrupteur
activé ; la note dans les deux styles (le doux sans chiffre ni dollar) et son style dans
`tool.result`, rien sans note ; le ledger n'écrit le champ que quand l'indice est parti.
Scénario `indice-perseverance-codex` : la surface montre `developer_note`, le monde non.
Ce qui marchait déjà et continue : la note classique octet pour octet (scénarios
`session-froide`, `compaction-*`, `outils-historique-resumes`,
`outils-niveau-1-et-compaction`), l'empreinte du cache et la machine d'état des appels,
le repli vers un modèle hors `codex:`. Closes #291.

### 1.0.33

**Sauvegardes : les index recalculables restent hors de l'archive, et un stockage S3
(MinIO, Scaleway, AWS) s'ajoute au dépôt git (#289).** Constat sur une instance, le
01/10 : la sauvegarde nocturne a échoué, « archive de 111 Mo : au-delà de la limite de
100 Mo du dépôt » ; l'archive grossissait vite (70 Mo le 23/09, 99 Mo le 30/09, 116 Mo le
01/10) avec une base de 349 Mo dont plus de 110 Mo d'index recalculables (`embeddings_cache`
50 Mo, `mem_vec` 33 Mo, tables d'ombre de `messages_fts` 28 Mo et plus). Deux causes :
l'instantané `VACUUM INTO` embarquait ces index, et la seule destination hors machine était
un dépôt git borné par `backup.max_push_bytes` ; une archive qui dépasse ne partait nulle
part, chaque nuit.

Correctif, en trois lots. **Instantané allégé** : sept tables dérivées (`messages_fts`,
`mem_fts`, `mcp_tools_fts`, `mem_vec`, `intent_vec`, `mcp_tools_vec`, `embeddings_cache`)
sont vidées de la copie puis `VACUUM` ; la copie porte la clé `store.rebuild_pending`, que
la passe de maintenance du daemon honore au premier passage après une restauration (index
plein texte reconstruits par les crates qui les tiennent, `rebuild_fts` ajouté à
`MemoryIndex` et `ToolRegistry` ; les vecteurs reviennent par le rattrapage d'embeddings
déjà en place). Le manifeste dit ce qui manque (`derived_excluded`, `db_full_bytes`) et
`restore-all` le répète. Mesure sur une base synthétique de 45,9 Mo dont 32 Mo de vecteurs
incompressibles : instantané 9,5 Mo, archive 33,2 Mo -> 3,5 Mo (test ignoré
`measure_the_archive_with_and_without_derived_tables`) ; sur l'instance, les 83 Mo de
vecteurs ne se compressent pas, l'archive de 116 Mo devrait tomber autour de 30 Mo
(estimation, à relire après la première nuit). **Destination S3** : `[backup.s3]`
(`endpoint`, `bucket`, `prefix`, `region` défaut `us-east-1`, `path_style` défaut `true`
pour MinIO, clés en `${SECRET:…}`), validée au chargement (HTTPS hors boucle locale, pas
d'identifiants dans l'adresse) ; signature AWS SigV4 écrite ici (`backup/sigv4.rs`,
HMAC-SHA256 sur `sha2`, pas de SDK) ; client `backup/s3.rs` : PUT en parties au-delà de
64 Mo, taille relue par `HEAD`, LIST paginé, DELETE, GET en flux, erreurs qui nomment leur
cause. `backup --push` sert toutes les destinations configurées ; l'échec de l'une ne
retient pas l'autre (`pushed`, `pushed_s3`, `failed`, message « sauvegarde partielle » la
nuit) ; tout en échec reste une erreur ; `max_push_bytes` ne borne que le git ; la rotation
`keep_*` s'applique aux objets du préfixe ; `doctor` gagne `backup.s3` (bucket joignable,
dernière sauvegarde S3 et son âge). `penelope restore-all s3 [--list] [--archive <clé>]`,
ou `s3://bucket/prefixe --endpoint …` sur une machine neuve, clés par
`PENELOPE_S3_ACCESS_KEY_ID` et `PENELOPE_S3_SECRET_ACCESS_KEY`, sinon le magasin de
secrets, sinon l'invite. **Doc** : install-headless.md (S3, MinIO, clé limitée au bucket,
restauration), référence des clés et golden `config.get` régénérés.

Tests : une base peuplée, sauvegardée puis restaurée dans une racine neuve rend les mêmes
recherches (historique et mémoire) qu'avant, une fois les index reconstruits, et la base
vivante n'a rien perdu ; SigV4 contre les vecteurs officiels d'AWS (`get-vanilla`,
`post-x-www-form-urlencoded`, GET Object, PUT Object, GET Bucket list et lifecycle) ; un
faux serveur S3 qui recalcule la signature de chaque requête : envoi vérifié, huit parties
recomposées et abandon sur partie refusée, rétention avec manifestes et liste paginée,
restauration (liste puis téléchargement), erreurs 403, 404, mauvaise clé et serveur
injoignable, deux destinations avec échec partiel, `doctor`. Ce qui marchait déjà et
continue : le dépôt git seul (envoi, rotation, refus au-delà de la limite, dépôt public
refusé), la restauration depuis une archive locale ou un dépôt, la méthode RPC `backup` sans
`push`, la base vivante jamais touchée par l'allègement (règle des caches de
`penelope-archtest`). Closes #289.

### 1.0.32

**Mémoire : `penelope mem reclaim` rattrape les rejets « ni dit ni confirmé » que le
propriétaire avait dits, et propose au tri les faits d'une fiche qui est sa parole (#285).**
Constat de l'audit en lecture seule d'une instance, le 30/09 : 118 candidats rejetés « ni
dit ni confirmé par le propriétaire, ni constaté par un outil », dont des faits dictés à
l'oral puis reformulés par la relecture (le cas corrigé pour l'avenir par #245, mais un
rejet est définitif, et `retry-rejected` ne vise que les motifs hérités de #24) ; et
l'export de la mémoire d'un autre assistant, ingéré en fiche `sources/`, dont le rêve du
22/09 a jugé les faits « retrouvable ailleurs » : rien n'est passé au profil.

- Cause : la relecture d'un épisode ne porte pas la phrase du propriétaire, celle d'un tour
  ne la portait pas avant #245 ; le verdict `endosse ✗` s'écrit en base et n'est jamais
  relu. Les faits de l'export ont été soumis comme candidats de l'agent, la fiche elle-même
  les rendant « retrouvables ailleurs » ; personne n'a dit au tri que cette fiche est la
  parole du propriétaire.
- Correctif (`penelope_vault::reclaim`, RPC `mem.reclaim`) : sans `--source`, chaque
  candidat rejeté à ce motif sans `owner_quote` est relu avec les messages du propriétaire
  de son tour (`messages.source_turn_id`, sinon le dernier message avant `observed_at` et la
  fenêtre de son tour) ou de son épisode, déclencheurs, relances et contenus transférés
  exclus ; si `owner_quote::owner_statement` retrouve la phrase, il repasse en `new`,
  origine `owner`, phrase posée, `deferrals` à zéro (`CandidateStore::rejected_for`,
  `requeue_as_owner`). Avec `--source <fiche>` (chemin relatif au vault, sans `..`), la
  fiche est découpée de façon déterministe (puces, lignes numérotées, préfixe daté retiré ;
  sans puce, paragraphes scindés en phrases au-delà de 300 caractères), chaque fait passant
  le rangement des secrets et le filtre d'écriture avant de devenir un candidat `fait`,
  `owner`, phrase = le fait, `source_ref = source:<fiche>`. Une clé `kv` par passage
  (`mem.reclaim.rejected`, `mem.reclaim.source:<fiche>`) : relancée, la commande dit ce qui
  a déjà été fait et n'écrit rien ; `--dry-run` liste sans rien écrire (les secrets montrés
  avec la référence qu'ils auraient, `secret_shelf::masked`). Événement `memory.reclaimed`
  sur un passage réel. Rien n'entre dans le profil : le tri nocturne garde ses portes.
- Au passage : `owner_quote::sentences` retire la mention que la passerelle met en tête
  d'un vocal transcrit (« (message vocal transcrit ; réponds en vocal…) ») ; ses mots
  diluaient la première phrase dictée sous le seuil des 75 %, en direct comme au rattrapage.
- Tests : `rejected_owner_words_are_requeued_once_and_only_with_their_sentence` (tour par
  l'heure, tour par identifiant, épisode ; déduction, autre épisode, contenu transféré,
  purgé et autre motif inchangés ; à blanc rien n'est écrit ; relancée rien ne double, un
  seul événement), `a_source_that_is_the_owners_word_is_proposed_to_the_sort_once` (chemins
  refusés, secret rangé au réel et masqué à blanc, consigne injectée refusée, profil
  intact), `facts_are_cut_from_bullets_or_paragraphs`, `a_turn_window_stops_at_final_answers`,
  `a_requeued_rejection_becomes_the_owners_word`, `texts_from_a_source_are_listed_whatever_their_state`,
  `a_transcribed_voice_message_starts_after_its_preamble` (rouge avant) ; routage CLI ;
  golden `mem.reclaim.json` ; étape `mem.reclaim` du scénario `rpc-memoire`.
- Ce qui tenait tient : `retry-rejected` (#24), la phrase au tour (#245), la grille, la
  purge (`owner_quote` effacé), `mem candidates`, la relecture d'un tour et d'un épisode.
- Doc : `install-headless.md` (Rattrapage), `README.md`, `runtime-events.md`. L'instance
  réelle n'est pas touchée par ce lot : `--dry-run` d'abord, puis le passage avec l'accord
  du propriétaire.

Closes #285.

### 1.0.31

**Relecture : les plus importants survivent à la coupe, et le modèle connaît la limite
(#283).** Audit du 30/09 sur l'instance, vingt relectures relues à la main : une relecture
de tour a gardé un menu de cantine d'importance 2 alors qu'un candidat plus important, rendu
plus loin, pouvait sauter.

- Cause : `parse_candidates` s'arrêtait au `max`-ième candidat valide dans l'ordre de
  sortie du modèle ; `CandidateStore::record` trie bien, mais recevait une liste déjà
  coupée. Ni le prompt de tour ni celui d'épisode ne disaient la limite au modèle.
- Correctif (`review.rs`, `episodes.rs`) : tous les candidats valides sont gardés, la
  bonification à 8 d'une correction (tour correctif) s'applique, puis tri stable par
  importance décroissante (l'ordre du modèle départage) et coupe à
  `memory.review_max_candidates`. Les deux prompts deviennent des fonctions de `max` :
  « au plus N candidats, les plus importants d'abord ».
- Tests : sept candidats aux importances mêlées, `max` 5, les cinq plus importants dans
  l'ordre attendu ; une correction à 3 dans un tour correctif passe à 8 avant la coupe ;
  la requête envoyée au modèle porte la limite (tour et épisode).
- Ce qui continue de marcher : filtre de forme et de secret des candidats, `max` 1 rend un
  candidat, `record` reste borné, le journal du jour reçoit une ligne par candidat gardé.

Closes #283.

**Un mot de passe dicté (« le mot de passe c'est … ») part au magasin de secrets (#284).**
Le 18/09, un mot de passe de développement dicté par le propriétaire a fini en clair dans un
candidat (`mem_candidates`, rejeté « imprécis »), dans `journal/2026-09-18.md` et donc dans
l'historique git du vault, alors que le prompt de relecture demande un candidat « fait » avec
la valeur, que `secret_shelf::shelve` range ensuite.

- Cause : le seul motif générique de `penelope-observe::redact`, « affectation de secret »,
  exige un mot-clé anglais (`password`, `key`, `token`…) **et** un `:` ou `=`. Une phrase
  dictée puis reformulée par le modèle n'a ni l'un ni l'autre : `secret_spans` vide, `shelve`
  rend le texte tel quel, `write_filter` ne voit rien. Sans préfixe de fournisseur ni entropie
  élevée, aucun autre motif ne rattrapait la valeur.
- Correctif (`redact.rs`) : motif « mot de passe » : `mot de passe | mdp | password |
  passwd`, jusqu'à huit mots de contexte, puis `est | c'est | sera | is | : | =`, guillemet
  ouvrant facultatif, valeur d'un mot de six caractères au moins ayant la forme d'un mot de
  passe (deux classes parmi minuscules, majuscules, chiffres, symboles). Traité comme
  l'affectation : rangé par `shelve` sous `mot-de-passe-<contexte>-<empreinte>`, refusé par
  `write_filter`, masqué par `redact` (la valeur seule, la phrase reste lisible), `certain`
  seulement pour un jeton aléatoire. « Le mot de passe est obligatoire », « le mot de passe
  est celui du wifi » ne sont pas des secrets.
- Tests : `secret_spans` et `redact` sur sept tournures (virgule, apostrophe typographique,
  guillemets, `mdp :`, anglais, `sera`, connecteur après un « est » de prose) et huit phrases
  ordinaires ; `forbidden_secret` nomme « mot de passe », fragment `Sole…`, non certain ;
  `secret_name` porte nature et contexte ; `review()` avec un modèle scripté et une valeur
  factice : le magasin a la valeur, le candidat, sa citation et le journal n'ont que la
  référence. Scénario `purge` régénéré : sa surface (rédigée à l'enregistrement) masque
  désormais « le mot de passe du wifi est framboise-42 » ; le modèle reçoit la phrase
  entière, rien d'autre ne change.
- Ce qui continue de marcher : affectations `password: …`, clés de fournisseurs, cartes
  refusées, valeurs du magasin sans forme de secret non interdites, mots ordinaires après un
  mot-clé non appris (#258), rédaction idempotente, références `${SECRET:…}` intactes.
- Constat annexe, sans correctif : un nom de modèle a été remplacé par `${SECRET:…}` dans un
  candidat ; `secret_spans` prend toute valeur de huit caractères après `key|token|secret…
  [:=]`, sans le test de forme que `learnable` et `certain` appliquent. Limites assumées :
  une valeur en plusieurs mots ou tout en minuscules n'est pas reconnue ; la valeur du 18/09
  reste dans l'historique git du vault (à purger ou faire tourner côté instance).

Closes #284.

### 1.0.30

**Mémoire : `DREAMS.md` était indexé, le rapport des rêves remontait dans le rappel
(#282).** Relevé sur l'instance (1.0.22) : 1 375 entrées sur 4 257, un tiers de l'index,
venaient de `DREAMS.md`, le compte rendu des passes de consolidation (tri, motifs d'écart,
questions sans réponse) qui grossit à chaque nuit et à chaque ingestion. Le rappel et
`mem_search` pouvaient ramener un verdict de tri ou le texte d'un candidat **rejeté** à la
place d'une note, ce qui contredit la décision du tri. Test rouge avant le correctif : un
vault avec `DREAMS.md` et une note, une entrée du rapport déjà indexée ; après `reindex`,
l'index gardait quatre entrées au lieu d'une et `DREAMS.md` n'était pas listé comme exclu.

- Cause : `vault_inventory::excluded` écartait `log.md` (« journal des opérations, en
  ajout seul »), `inbox/`, `accueil/`, `audits/`, `archive/`, les notes de session,
  `attachments/` et les pages générées, mais pas `DREAMS.md`, du même genre ; et `reindex`
  ne retirait jamais les entrées d'un fichier qu'il ne relit plus.
- Correctif : `penelope_memory::wiki::DREAMS_FILE`, constante partagée par l'écrivain du
  rapport (rêve, nuit sans consolidation, question sans réponse), l'instantané, le niveau
  `Revue` et le type de note ; `excluded` la range avec le motif « compte rendu des rêves,
  en ajout seul », donc `vault check`, `doctor` et le rappel la traitent comme `log.md`.
  `reindex` commence par retirer (`retire_file`, même statut `retiree` que la suppression
  manuelle) les entrées de tout fichier exclu encore présent dans l'index, puis le saute :
  ses lignes ne reçoivent plus de `^uid`.
- Tests : `the_dream_report_is_excluded_and_its_entries_leave_on_reindex` (l'index ne
  garde que la note, l'entrée du rapport passe `retiree`, le fichier est dans `excluded`
  avec son motif et n'est pas réécrit) ; `no_reindex_advice_on_an_excluded_file` couvre
  `DREAMS.md`.
- Ce qui continue de marcher : le rapport s'écrit toujours dans `DREAMS.md` (tests
  `apply`, `clash`, `digest` de penelope-dream) ; `Level::from_path("DREAMS.md")` reste
  `Revue` ; `log.md` et les autres exclusions inchangées ; la provenance et les signaux
  d'une entrée retirée sont conservés comme pour `forget`.
- Sur l'instance : `penelope mem reindex` doit rendre environ 2 900 entrées, aucune de
  `DREAMS.md`.

Closes #282.

### 1.0.29

**Trace narrée : le prompt du rôle `trace` refait au banc, budget porté à 1 200 ms,
`penelope local install --no-think` (#280).** Constat du 30/09 sur l'instance réelle
(MacBook Pro M1 Pro, `mlx_lm.server`, dix tours réels de l'historique) : avec le prompt de
la 1.0.27 (#273), les trois petits modèles essayés recopiaient l'exemple de la consigne
(« Relecture des notes de septembre ») neuf fois sur dix ; la consigne annonçait « un emoji
de la liste » sans donner la liste ; la phrase précédente, passée au modèle, était une
seconde source de recopie ; la latence mesurée (0,5 à 1,1 s) dépassait souvent le budget
de 500 ms ; Qwen3 écrivait `<think>` avant la phrase, rejetée par le nettoyage.

- Cause : un exemple dans le message système est, pour un modèle de 1,7 milliard de
  paramètres, une réponse à recopier plutôt qu'une forme à suivre ; la liste d'emojis
  n'était que dans le code ; la réflexion de Qwen3 ne s'éteint qu'au serveur.
- Correctif (`trace/narrate.rs`) : consigne sans phrase d'exemple, liste des emojis
  d'activité et leur sens donnée au modèle (💬 message envoyé ajouté ; ⏸️, ✅ et 🚫
  restent admis en tête d'une phrase sans être proposés, le modèle les collait à la
  phrase), quatre tours d'exemple en few-shot, message du propriétaire réduit à la liste
  des douze derniers groupes (« n. outil argument (×N) état »), plus de phrase précédente
  ni d'état du tour. L'anti-clignotement reste dans la boucle, où il était déjà : le
  modèle n'est rappelé que si la ligne `resume` (clé de l'état) a changé, et une phrase
  identique ne retouche pas la bulle. `BUDGET` 500 → 1 200 ms (la bulle s'édite au plus
  toutes les 1,5 s, hors chemin de la réponse) ; `max_tokens` 60 → 30.
- `penelope local install --no-think` : ajoute `--chat-template-args '{"enable_thinking":
  false}'` aux arguments du LaunchAgent de `mlx_lm.server`, en un seul argument, sans
  shell.
- Mesuré avec le nouveau prompt : Qwen3-1.7B-4bit sans réflexion, médiane 0,54 s, phrases
  justes (« 💻 Historique des logs et correction des fichiers »).
- Tests : forme de la requête (système avec la liste, quatre paires, dernier message = la
  liste, chaque exemple passe `clean` tel quel), prompt sans secret ni résultat ni phrase
  précédente, douze derniers groupes numérotés de 1 à 12, 💬 admis, `<think>` rejeté ;
  passerelle : dix messages par appel, `max_tokens` 30, phrase gardée sans retouche ;
  `--no-think` ajoute l'argument, sans l'option rien ne change. Scénario
  `trace-des-outils-narre` régénéré : seuls le prompt, `max_tokens` et `budget_ms`
  changent.
- Ce qui continue de marcher : `off`, `compact`, `full` et `resume` inchangés ; la bulle
  précède toujours la réponse ; repli `resume` sur erreur, dépassement ou phrase invalide ;
  `trace.narrated` et l'usage au rôle `trace` ; `kept` dans le journal ; une bulle ouverte
  d'avant #273 se relit.
- Doc : `docs/telegram.md` (Trace des outils), `docs/install-headless.md` (rôle `trace`,
  `--no-think`, modèle conseillé, chiffres du banc sur M1 Pro).

Closes #280.

**MCP : un serveur qui répond `-32601` à `ping` reste `ready` (#276).** Constat du 30/09
sur l'instance (1.0.22) : le serveur MCP de Slack (protocole 2025-06-18) sert ses 26
outils et `penelope mcp test slack` passe, mais `mcp list` le montre `connecting` avec
« erreur JSON-RPC -32601 : Method not found: ping » et `doctor` avertit, avec une
correction (`mcp restart`) qui ne change rien.

- Cause : la sonde d'entretien (`health()`, après 60 s de silence) envoie `ping` ; Slack
  répond `-32601 Method not found`, compté comme une panne : `connection_lost` ferme la
  connexion, pose l'erreur et l'état `connecting`. Le serveur lazy ne repart qu'au
  prochain appel d'outil, puis retombe une minute plus tard.
- Correctif (`penelope-mcp`, `client.rs`) : une réponse `-32601` à `ping` prouve que le
  transport et le serveur sont vivants ; la sonde passe, le refus est retenu sur la
  session (`ping` n'est plus envoyé) et journalisé une fois en `debug`. Un serveur muet
  (délai) ou coupé reste une panne ; `-32601` sur `tools/call` reste une erreur. Le
  serveur reste `ready`, `doctor` le dit sain (« N outil(s), M appel(s) »).
- Tests : client, `a_server_that_refuses_ping_is_alive_and_is_not_pinged_again` (rouge
  avant) et `a_mute_server_still_fails_and_method_not_found_on_a_call_stays_an_error` ;
  superviseur, `a_server_that_refuses_ping_stays_ready_through_maintenance` (rouge avant :
  `connecting`, `running: false`, l'erreur de l'issue) ; `doctor`,
  `doctor_does_not_warn_about_a_server_that_refuses_ping`. Scénario `rpc-diagnostic` :
  second serveur `slack` déclaré par `mcp.add` (`ping = false`, nouveau champ de
  `[[mcp_servers]]`), `advance_clock 2m`, puis `mcp.list` montre les deux serveurs `ready`
  sans erreur et `doctor` rend `mcp.slack` sain. Harnais : avec `[[mcp_servers]]`,
  l'entretien du superviseur passe après chaque `advance_clock`, comme sa boucle l'aurait
  fait ; sans le correctif, le scénario rend `slack` en `connecting` avec l'erreur.
- Ce qui continue de marcher : `maintenance_stops_idle_servers_and_checks_health` (serveur
  perdu ⇒ panne), `health_probe_depends_on_version` (`server/discover` en 2026-07-28),
  les scénarios `rpc-mcp-et-import` et `rpc-autorisation-mcp`, sans `advance_clock`,
  inchangés.
- Limite : un serveur sans `ping` n'est plus sondé pendant son silence ; sa coupure se
  voit au prochain appel d'outil.

Closes #276.

### 1.0.28

**Serveurs MCP : `{data}` n'était pas développé dans les valeurs de `env` (#270).** Une
déclaration `mcp.d/whatsapp.toml` avec `WA_DATA_DIR = "{data}/mcp-data/whatsapp"` passait
le gabarit tel quel au processus, qui tentait de créer un dossier nommé `{data}` dans son
répertoire courant ; le bac à sable refusait (« Operation not permitted »), et Pénélope
concluait à tort que le bac à sable était en cause, en conseillant `sandbox_profile =
"full"`. `docs/mcp.md` donnait pourtant `env = { COMPTA_BASE = "{data}/compta" }` en
exemple. Deux tests rouges avant le correctif : un `env` avec `{data}` rendu littéral dans
la spécification du processus ; l'explication d'une mort sur `{data}/…` qui recommandait
le profil `full`.

- Cause : le connecteur de processus développait `command`, `args` et `cwd` avec
  `Directories::expand` (et `roots` dans le profil de bac à sable et `roots/list`), mais
  recopiait les valeurs de `env` après la seule résolution des secrets.
- Correctif : `stdio_spec` (penelope-mcp-host) construit la spécification du processus et
  développe les valeurs de `env` avec la même fonction que les autres champs ; la
  déclaration garde le gabarit. L'explication d'un échec relève un gabarit resté tel quel
  dans la sortie d'erreur et le nomme comme cause (renvoi aux champs développés, ou liste
  des gabarits connus pour un nom inconnu comme `{home}`), sans plus conseiller le profil
  `full` ; un refus d'écriture sans gabarit garde le conseil.
- Tests : la spécification développe `env` comme `args` et `cwd`, une accolade qui n'est
  pas un gabarit reste intacte ; l'explication nomme `{data}`, `{home}`, et garde le bac à
  sable pour `{0}` ou `{}` ; le serveur stdio réel (macOS) reçoit `{data}` développé et
  l'écrit sur sa sortie d'erreur.
- Scénario `rpc-mcp-et-import` : `forge` est essayé et déclaré avec `FORGE_DATA =
  "{data}/mcp-data/forge"` ; `mcp.show` rend la déclaration avec son gabarit. Le
  connecteur de test n'ouvre aucun processus : le développement à l'ouverture est prouvé
  par les tests unitaires.
- Ce qui continue de marcher : `command`, `args`, `cwd` et `roots` développés comme avant ;
  `${SECRET:nom}` résolu dans `env` et `headers` ; la phrase du trousseau (#122) ; le
  conseil du bac à sable pour un refus d'écriture sans gabarit.

Closes #270.

### 1.0.27

**Trace des outils : deux modes résumés, `resume` sans modèle et `narre` par un petit
modèle local (#273).** Constat du 30/09 : pendant un tour un peu long, la bulle `compact`
(1.0.14, #222) alignait quinze lignes `📄 fs_read ✅` qui ne disaient pas ce que Pénélope
faisait. Le propriétaire veut une phrase courte, écrite sur la machine, à partir de la liste
des outils appelés.

- `telegram.tool_trace = "resume"` : une seule ligne, déterministe, par famille et par
  verbe dans l'ordre d'apparition (`📄 6 lectures, 7 recherches · 💻 cargo test en
  cours`, puis `… · ✅`, `❌ 2 échecs`, `🚫 1 refusé`, `⏹ 1 sans réponse`) ; la commande
  shell citée en privé, comptée en groupe ; aucun appel, aucune latence. C'est aussi le
  repli de `narre`.
- `telegram.tool_trace = "narre"` : à chaque modification de la bulle, le modèle du
  nouveau rôle `trace` (`models.roles.trace`, sinon l'alias `local` puis le premier alias
  `local:` de texte) reçoit la liste des appels dans l'ordre, arguments déjà caviardés,
  état et phrase précédente, et rend une phrase de 5 à 10 mots derrière un emoji d'une
  liste fermée ; hors liste, l'emoji de l'activité ; une phrase identique ne modifie pas la
  bulle. Appel par le port de modèles (`ProviderSource`), comme le titre ; borné à 500 ms,
  une tentative ; jamais sur le chemin de la réponse : la bulle est créée avec la ligne
  `resume`, le modèle parle dans la tâche de chaque modification et à la clôture, une fois
  la réponse partie ; dépassement ou serveur absent ⇒ `resume` pour cette modification,
  sans erreur dans la bulle. Événement `trace.narrated` (jetons, durée, repli et raison),
  usage compté au rôle `trace`, 0 $ en local, mesuré sinon.
- Frontière canal/cœur (#214) : le rendu reste dans la passerelle ; `doctor` reçoit le
  contrôle `telegram.trace` par un nouveau défaut du port `ChannelDelivery`
  (`doctor_checks`), sans qu'une crate agnostique nomme le canal. Sans modèle ou serveur
  arrêté, le contrôle échoue en nommant le repli.
- Harnais des scénarios : une ligne de `model.jsonl` peut porter `"role": "trace"` ; elle
  sert les appels du modèle de ce rôle, dans sa propre file, sans voler une ligne au tour.
- Tests : rendu `resume` (comptes, commande en cours, échecs, refus, redémarrage), prompt
  du rôle sans jeton ni `${SECRET:…}` ni résultat, nettoyage de la phrase, résolution du
  rôle ; dans la passerelle, `resume` sans appel de modèle, `narre` avec phrase rendue,
  phrase précédente passée et gardée (une seule modification), repli sur erreur du modèle,
  serveur local arrêté replié sous le budget par le vrai fournisseur, `doctor` ; scénarios
  `trace-des-outils-resume` et `trace-des-outils-narre` (phrase puis repli au tour suivant,
  liste masquée dans la surface).
- Ce qui continue de marcher : `off`, `compact` et `full` sont inchangés (mêmes rendus,
  mêmes attendus de `trace-des-outils`) ; la bulle précède toujours la réponse ; une bulle
  ouverte d'avant cette version se relit (`phrase` absente admise).
- Limite : la phrase ne coiffe pas la liste en `full` ; le mode est exclusif. Un modèle
  distant sur le rôle `trace` est facturé à chaque modification, `doctor` le dit.

Closes #273.

### 1.0.26

**Détecteur d'injection : `hidden_unicode` prenait l'emoji 🏃‍♀️ pour des caractères cachés
(#271).** Chaque message WhatsApp lu par MCP dont le nom de conversation contient un emoji
composé déclenchait l'alerte du détecteur local, ce qui la rend bruyante et finira par la
faire ignorer.

- Cause : la règle était une classe de caractères `[\u{200b}-\u{200f} …]` qui compte le
  joigneur U+200D quel que soit son voisinage ; 🏃‍♀️ est U+1F3C3 U+200D U+2640 U+FE0F. Le
  sélecteur U+FE0F, lui, n'était pas regardé du tout.
- Correctif : la règle devient un parcours qui lit les voisins (`Matcher::Scan`, à côté des
  règles regex). Le joigneur ne compte pas entre deux pictogrammes (en sautant un sélecteur,
  cas de 👁️‍🗨️), un U+FE0E/U+FE0F ne compte pas derrière un caractère qui admet la
  présentation emoji (pictogramme ou base de touche `#️⃣`). Restent signalés : les balises
  de tag U+E0000..U+E007F (même dans un drapeau subdivisionnel, c'est le vecteur des
  injections invisibles), les contrôles bidi, dont les isolats U+2066..U+2069 qui
  manquaient, les espaces de largeur nulle et gluons, le BOM, un joigneur isolé, doublé ou
  entre lettres, et tout sélecteur de variante hors séquence (une lettre suivie de FE0F, un
  second sélecteur derrière un emoji, FE00..FE0D). Les pictogrammes sont reconnus par
  blocs (`is_pictograph`), sans dépendance : distinguer un symbole d'une lettre suffit ici.
- Tests : `emoji_sequences_are_not_hidden_unicode` (l'extrait de l'issue, drapeaux, tons de
  peau, famille à trois joigneurs, ⚡️, ©️, touches, ☺︎) et
  `hidden_unicode_still_catches_invisible_payloads` (seize charges invisibles), tous deux
  rouges avant le correctif ; `detects_hidden_unicode` et `ca_13_1` inchangés.
- Ce qui continue de marcher : les neuf autres règles et leur ordre, la borne de dix
  signalements, l'extrait cité dans l'alerte, `wrap_untrusted`.

Closes #271.

### 1.0.25

**Scénarios : deux rejeux de `plan-en-phases` différaient par intermittence sur la CI
Linux (#269).** Le rejeu unique contre `expected.jsonl` passait ; c'est
`two_replays_of_every_scenario_are_identical`, sous la charge de toute la suite, qui
tombait. Deux tests rouges avant le correctif : une étape `telegram` dont le clic met 300 ms
à envoyer sa carte se concluait sans elle ; et deux sessions dont les ULID s'ordonnent à
l'inverse de leur création voyaient leurs effets relevés dans l'ordre des identifiants.

- Cause 1 : un clic sur une opération d'écran répond au toast puis travaille dans une
  tâche détachée (`tokio::spawn(perform(…))`, issue #73) ; le harnais concluait l'étape
  après cinq pas de 20 ms sans nouvel envoi, sans savoir qu'une tâche courait. Pour
  « Vas-y », `go_plan` puis `launch` font une dizaine d'accès SQLite avant la première
  carte : sur un runner chargé, elle glissait dans l'étape suivante, `drive` photographiait
  les runs avant leur création, et tout se décalait jusqu'à la fin.
- Cause 2 : le relevé du monde triait les effets par `session_id`, un ULID tiré sur
  l'horloge murale : deux sessions nées dans la même milliseconde s'ordonnaient au hasard,
  et la numérotation `{{effect:N}}` avec elles.
- Correctif : `TelegramGateway` compte ses clics en vol (`clicks_idle`), compté avant le
  `spawn` et redescendu par une garde `Drop`, donc aussi quand la tâche panique ;
  `settle()` et `play` du harnais ne concluent plus tant qu'un clic court, avec un plafond
  de cinq secondes et une erreur qui le dit. Les effets sont triés par création de leur
  session (`sessions.created_at, rowid`), puis par appel comme avant.
- Attendus régénérés (`UPDATE_SCENARIOS=1`) : aucun fichier ne change. Sur l'horloge de
  test figée, `created_at` est le même pour toutes les sessions d'un rejeu et `rowid` suit
  leur création, qui est aussi l'ordre des ULID hors collision : le tri ne bouge que le cas
  qui faisait diverger deux rejeux.
- Tests : le clic lent et l'ordre des effets dans `penelope-evals` ; le compteur d'un clic
  réel et la garde sous panique dans la passerelle ;
  `two_replays_of_every_scenario_are_identical` cinq fois de suite avec la suite complète
  en parallèle.
- Ce qui continue de marcher : les clics traités en ligne (« Continuer », « Laisse
  filer », « Déjà traité ») ne passent pas par le compteur et gardent leur attente par le
  silence ; l'ordre des effets d'une même session est inchangé (`step_id, tool, rowid`) ;
  un effet sans session reste en tête, comme avant.
- Limite connue : les tâches lancées depuis `perform` lui-même (`upgrade.install`,
  `burst.ingest`) ne sont pas comptées ; aucun scénario ne les clique.

Closes #269.

### 1.0.24

**Idempotence : un appel rendu en texte par un modèle local recevait toujours `call_0`, et
le second appel identique d'une session était rejoué sans s'exécuter (#266).** Reproduit
par trois tests rouges avant le correctif : le corps capturé de Llama 3.2 relu deux fois
donnait deux fois `call_0` ; deux `fs_read` identiques d'une session sous le même
identifiant laissaient le compteur d'exécutions à 1 ; et un `shell_exec` approuvé une fois
couvrait tout `shell_exec` ultérieur du même identifiant, qui partait sans carte (la
décision antérieure est retrouvée par `(session, call_id)`).

- Cause : la relecture d'un appel rendu en texte (#259) posait l'identifiant constant
  `call_0`, et un appel natif sans `id` recevait `call_<indice>` ; or `step_id` entre dans
  la clé d'idempotence du ledger et dans la recherche d'une décision déjà prise. C'est le
  défaut que la décision 0009 avait écarté en retirant l'émulation d'outils.
- Source : l'identifiant d'un appel que le serveur ne nomme pas est dérivé de
  l'identifiant de la réponse et de l'indice de l'appel (`call_<id de réponse>_<indice>`),
  jamais d'une constante ni de l'horloge ; l'appel est ensuite persisté au transcript,
  une reprise le relit tel quel. Un appel nommé par le serveur (Qwen3) garde son
  identifiant.
- Garde-fou dans la boucle, quel que soit le fournisseur : un appel en attente dont
  l'identifiant a déjà servi plus tôt dans la queue de la session prend, pour la carte
  d'approbation, le ledger et le jeu de décisions, une identité ancrée au message qui le
  porte (`<id>@<seq>` ; l'indice du message pour un transcript en mémoire), la même d'une
  reprise à l'autre. Le transcript garde l'identifiant émis. L'écart est journalisé
  (`tool.call_id_reused`, `docs/runtime-events.md`).
- Ce qui continue de marcher : le rejeu d'un effet **terminé** du même appel (ca_17_2,
  et `completed_effects_are_replayed_not_reexecuted` réécrit sur ce cas : effet complet
  dans une vie antérieure, résultat pas encore au transcript) ; l'effet incertain qui
  attend une décision (ca_17_3) ; la reprise après approbation, qui retrouve l'appel par
  son identifiant.
- Scénario `rpc-inference-locale` : `main` repointé vers Llama 3.2, deux `time_now`
  identiques sous `call_0` à dix minutes d'écart ; le second rend l'heure avancée, le
  ledger porte deux effets.
- Limite connue : la queue relue fait 64 entrées ; un fournisseur qui réutiliserait un
  identifiant à plus de 64 entrées d'écart, avec les mêmes arguments, retomberait sur le
  rejeu. Aucun fournisseur du dépôt ne le fait après ce lot.

Closes #266.

### 1.0.23

Documentation seulement, remise à l'état de `main` à la 1.0.22. La 1.0.7 avait rattrapé la
prose à la 1.0.3 ; les quinze lots suivants (cache de prompt en fin de prompt, signaux
d'usage de la mémoire, trace des outils, plans en phases, livraison et gate de production,
carte de l'environnement, inférence locale) n'avaient pas été reportés, et le README disait
encore l'inverse de ce que le code fait sur trois points (préfixe qui « attend » un cache
froid sans rien dire, usage mesuré qui « ne promeut rien seul », suites réseau « jamais
lancées »).

- `README.md` : une section « Comment un message est traité » avec le parcours en ASCII,
  vérifié case par case contre les crates ; les sous-sections complétées avec ce que la
  1.0.x a livré, une sous-section « Un plan, pas un formulaire », l'inférence locale sur Mac
  en tête des portes vers les modèles, « Ce qu'elle ne fait pas » corrigée (Linux non
  prévu, suites réseau datées, gate qui ne déploie pas). Les tableaux comparatifs quittent
  le README pour `docs/comparaison.md`, présentés comme un instantané du 18/09/2026 non
  revérifié depuis.
- `docs/architecture.md` : refait à la 1.0.22 (lignes par crate, 221 679 en tout, 75
  scénarios, daemon 14 730/14 800, cinq fichiers au-dessus de 800 lignes, 46 traits
  publics), `penelope-cli` → `penelope-hitl`, port `FallbackProviders`, `ImageShrinker`,
  rôles complétés, `prompt.updated` et `skill.loaded` dans le journal.
- `docs/README.md` : index des commandes CLI (`penelope --help` compilé), ancres vers
  l'inférence locale, Codex, les plans, la livraison, le gate, le juge, le jeu de
  décisions, la carte de l'environnement, la trace des outils, `comparaison.md`.
- `docs/runtime-events.md` : `prompt.updated`, `skill.loaded`, `memory.outcome`,
  `memory.contested*`, `workflow.delivery` avec leurs champs lus dans le code ; le repli
  joué par la boucle ne laisse pas de `llm.fallback_used`.
- `docs/install-headless.md`, `docs/telegram.md`, `docs/workflows.md`, `docs/mcp.md`,
  `docs/context.md`, décision 0008 (complétée par #236, l'histoire gardée), `CLAUDE.md`
  (suites réseau à lancer à la main), `.github/workflows/README.md` (version de la branche,
  cliquet) : chaque constat revérifié dans le code avant d'écrire.
- Vérification : `cargo test -p penelope-evals --test docs` (liens, ancres, sections
  « limites », tables générées).

### 1.0.22

**Inférence locale sur Mac : un tour réel prouvé contre `mlx_lm.server`, et le repli sur
OpenRouter qui ne partait jamais (#259).** Aucun test ne faisait de tour contre un serveur
local. Les corps réels de `mlx_lm.server` 0.31.3 (capturés sur un MacBook Air M2) ont
montré trois défauts, et la suite locale un quatrième.

- Repli : la boucle envoyait le modèle de repli au fournisseur du modèle principal. Un
  alias `local:` qui se repliait sur `openrouter:` rappelait le serveur local arrêté avec
  le nom du modèle OpenRouter, quatre fois, et le tour finissait en erreur. Chaque repli
  part désormais chez le fournisseur de son modèle (`AgentLoop::with_providers`).
- Appels d'outils rendus en texte : Llama 3.2 sous `mlx_lm.server` rend
  `<|python_tag|>{"name": …, "parameters": {…}}` ou l'objet nu, et finit en `stop` ; la
  boucle l'affichait comme une réponse. Le fournisseur OpenAI-compatible le relit en appel
  quand le message entier est cet objet et nomme un outil proposé ; le début d'une
  réponse qui peut en être un est retenu jusqu'à la fin du flux, le reste part en direct.
  Qwen3 rend de vrais `tool_calls`, lus tels quels.
- Erreurs `{"error": "…"}` (chaîne nue) : le message devenait « erreur du provider ». Il
  est gardé, au statut HTTP comme au milieu du flux.
- `providers.extra` était déclaré sans être branché : un endpoint actif y sert les modèles
  de sa liste `models`, pour faire tourner le texte (mlx_lm) à côté de la voix
  (mlx-audio). La cohérence de configuration en tient compte et nomme maintenant un alias
  `local:` sans endpoint, comme `openai_compat:`.
- `doctor` : contrôle `local.<endpoint>` pour chaque endpoint qui sert un alias de texte
  (joignable, modèles servis, fenêtre, part de l'entrée relue du cache sur sept jours),
  avec la commande qui relance le serveur ; rien pour une instance sans endpoint local.
- `penelope local install|status|uninstall` : `mlx_lm.server` en LaunchAgent
  (`com.penelope.inference.<endpoint>`, relancé par launchd), sur l'adresse de
  l'endpoint, bouclage seulement, `--max-tokens 16384` (le défaut du serveur, 512, coupe
  les réponses). Vérifié sur la machine : processus tué, relancé par launchd.
- Documentation : section « Inférence locale sur Mac » d'`install-headless.md`
  (installation, modèle selon la mémoire, rôles, repli, supervision, chiffres mesurés :
  premier jeton de 8,9 à 13,6 s à froid pour 4 420 jetons, 0,86 s au second tour avec
  4 576 jetons relus du cache ; coût 0 $).
- Tests : corps capturés rejoués (texte et raisonnement, appels natifs simple et double,
  appels en texte avec ou sans outil proposé, erreurs, catalogue, sonde), repli de bout
  en bout contre un faux OpenRouter (sans serveur, dans la CI), `doctor` (sans endpoint,
  voix seule, serveur arrêté, sans modèle, modèle absent, cache mesuré, endpoint
  supplémentaire), cohérence, routage, plist, arguments du serveur ; scénario
  `rpc-inference-locale` ; suite `live-local` (tour, outil exécuté, deux tours avec le
  premier jeton, repli) verte contre `mlx_lm.server` et Qwen3-1.7B.

**Inférence locale : un modèle local homonyme d'un modèle d'OpenRouter en prenait
l'entrée, et le prix (#259).** Le catalogue rangeait tous les modèles sous leur
identifiant nu : le catalogue d'un serveur local qui sert `qwen/qwen3-8b` (LM Studio)
écrasait l'entrée d'OpenRouter, et le coût d'un appel se lisait sous le nom rendu par le
serveur, au prix d'OpenRouter quand il coïncidait.

- Les modèles d'un endpoint local sont rangés à part dans le catalogue. Un identifiant
  `local:` ou `openai_compat:` ne lit que ceux-là ; `openrouter:` ou `codex:` jamais ; un
  identifiant nu d'abord OpenRouter, puis le modèle local. Le rafraîchissement
  d'OpenRouter garde les modèles locaux. Le coût d'un appel se lit chez le fournisseur
  qui l'a servi.
- Les lectures du catalogue (fenêtre de compaction, prix du résumeur, outils d'un alias,
  `self_status`, rêve, vault) passent l'identifiant complet au lieu de le dénuder : un
  alias local y lit sa propre fenêtre.
- Replis : la liste `models` confiée à OpenRouter ne contient que des modèles
  d'OpenRouter, dès le plan de relance (le corps les filtrait déjà) ; un repli local
  derrière un modèle d'OpenRouter est joué par la boucle après l'échec.
- Documentation : le tableau mémoire et taille de modèle est dit estimation, pas mesure.
- Tests : collision au catalogue dans les deux sens, coût nul d'un appel local homonyme
  (corps capturé rejoué), plan de relance, repli de bout en bout d'OpenRouter en panne
  vers un faux serveur local.

Closes #259.

### 1.0.21

**Machine : Pénélope ne voyait que dix-sept binaires connus (#260).** Un outil posé par
`npm -g`, `uv tool` ou `cargo install`, Safari 27 et son serveur MCP natif, le pont MCP
de Xcode, un serveur d'inférence local, la puce et la mémoire unifiée : rien de cela
n'était dans ce qu'elle savait de sa machine. L'inventaire de #156 cherchait une liste
fermée (`KNOWN`) ; le reste se découvrait en tâtonnant par `shell_exec`.

- Carte de l'environnement (`penelope-app/src/environment.rs`, clé `machine.environment`),
  au même rythme que l'inventaire (démarrage, chaque heure, `doctor`), jamais dans un
  tour : matériel (`system_profiler`), tous les exécutables du PATH avec leur source et
  leur version (liens `Cellar`/`node_modules`/`uv/tools`, listes de `brew`, `npm`, `uv`,
  `pipx`, `cargo`), applications et version de leur `Info.plist`, MCP exposés
  (`safaridriver --mcp`, `xcrun mcpbridge`) ou déclarés dans `mcp.d`, serveurs
  d'inférence sur la boucle locale (`GET /models`) et leurs modèles. Les accès propres à
  macOS vivent dans `penelope-platform` (`discover`), stub explicite ailleurs.
- Ligne T1 : puce et mémoire, applications qui exposent un MCP, moteurs d'inférence
  installés ou déclarés, renvoi à `env_explore` ; ni version, ni modèle servi, ni état
  d'un serveur.
- Outil `env_explore` (lecture seule, à la demande) plutôt qu'une section de
  `self_status` : il cherche par besoin (« navigateur », « compilateur Swift », « MCP »,
  « inférence locale ») là où `self_status` décrit un état ; sans argument, un sommaire.
- Une capacité non branchée est proposée une fois au propriétaire (`machine.proposed`) ;
  rien n'est écrit dans `mcp.d` ni dans `[providers]`.
- `doctor` : `machine.environment` (la carte en une ligne) et `machine.changes` (outils,
  applications, capacités apparus, disparus, mis à jour depuis la passe précédente).
- Scénarios : `[kv]` sème un état de fond ; `outils-environnement` cherche un navigateur
  et une inférence locale sur une carte semée.
- Tests : faux PATH et faux `brew list`/`cargo install --list` (outil hors `KNOWN` avec
  sa source), application factice avec `Info.plist`, faux `xcrun`/`safaridriver`, faux
  serveur `/v1/models`, ligne T1 identique après une mise à jour d'outil, changements vus
  par `doctor`, recherche par besoin, proposition unique.

Closes #260.

### 1.0.20

**Workflows : gate humain avant la PR vers la production (#193, T5 de #185).** Depuis
#192, un plan livré s'arrêtait après l'E2E de dev : rien ne présentait le bilan au
propriétaire ni ne proposait la PR dev → prod, et la borne de durée d'un run (`maxWallMs`,
deux heures par défaut) comptait l'attente d'une carte : une approbation donnée le
lendemain aurait trouvé le run bloqué.

- Après `livraison-e2e`, trois étapes : `livraison-bilan` (le bilan vérifié : plan et run
  exacts, PR dev, commit, CI et E2E de ce commit, preuves, heure, empreinte), `gate-prod`
  (« Proposer la PR prod », « Re-vérifier », « Refuser »), `livraison-prod`. Aucune n'a
  de variante « laisse filer ». `branches.prod` est demandée avant toute carte.
- Le clic n'est pas cru sur parole : un plan révisé depuis arrête le run ; un bilan plus
  vieux que `prod.max_age_minutes`, une PR dev avancée d'un commit ou une CI qui n'est plus
  verte le rendent périmé, le run refait PR, CI et E2E et pose une carte neuve, l'ancienne
  ne vaut plus rien. La PR dev doit être fusionnée ; fusionnée après le bilan (ou sur un
  autre commit), elle rend le bilan périmé : CI du commit de fusion puis E2E de dev refaits
  avant toute carte ou PR prod. Un refus bloque le run pour de bon.
- Au plus une PR prod par run : effet au ledger sous une clé qui ne dépend que du run,
  marque du run dans la description, recherche sur le forgeur avant l'ouverture ; un envoi
  interrompu par un redémarrage est terminé sans rejuger le bilan. Lien dans le sujet ; ni
  fusion ni déploiement, qui suivent la politique du projet.
- L'attente d'une étape `user` ne compte plus dans la borne de durée d'un run : elle mesure
  le travail, pas le temps d'une décision.
- Tests : logique pure du gate (chemin, branche de prod, fraîcheur, bilan), orchestrateur
  contre les faux forgeurs GitHub et GitLab (tout vert sans clic et redémarrage : zéro PR ;
  approbation puis redémarrage : une seule PR, lien dans le sujet ; PR ouverte avant un
  arrêt retrouvée ; bilan vieilli, commit avancé, CI rouge, PR dev fusionnée après le
  bilan (re-vérifiée sur le commit de fusion), E2E rouge après fusion : aucune PR ;
  refus durable ; nouvelle révision ; PR dev non fusionnée), borne de durée du pilote,
  scénario `livraison-prod` (clic, redémarrage, une MR prod, second clic refusé) et
  `livraison-dev` qui finit sur la carte, sans MR prod.

Avec #186, #191 et #192, l'épopée #185 est livrée : plan révisable et gate « vas-y »,
phases à contexte neuf avec checkpoints et revue bornée, PR dev automatique, CI et E2E
externes sur GitHub et GitLab, reprise sans doublon, et gate humain avant la production.

Closes #193, closes #185.

### 1.0.19

**Mémoire : une note écrite par un chemin du vault atterrissait dans le workspace, sans
alerte (#256).** Depuis le 22/09, les fiches de la skill YouTube (`sources/<slug>.md`,
`attachments/<id>.vtt`) partaient dans `workspace/` : ni indexées ni versionnées.
`fs_write` résout un chemin relatif contre le premier workspace, et rien ne remarquait
une note de forme vault hors du vault.

- Préfixe `vault:` pour les outils `fs_*` (`vault:sources/x.md`), cité dans leur
  description : il ouvre le vault même absent de `sandbox.workspaces` (c'est le cas de
  l'instance), et n'ouvre que lui : ni `..`, ni lien symbolique qui en sort, ni pour un
  sous-agent à racines restreintes. Un chemin absolu vers le vault, sans préfixe, suit
  la règle des workspaces. Toute écriture `vault:` (`fs_write`, `fs_edit`) passe le
  filtre des secrets du vault. Sans vault ouvert, le préfixe est refusé plutôt que pris
  pour un nom de dossier. L'index suit au prochain `penelope mem reindex`.
- `fs_write` d'une note de forme vault (dossier `sources/`, `attachments/`, `concepts/`,
  `entites/`, ou `type` propre au vault) hors du vault : l'écriture est faite, le
  résultat porte un `avertissement` avec le chemin `vault:…`. Un brouillon passe sans mot.
- `doctor` : contrôle `vault.dead_zone`, qui compte ces notes dans le premier workspace
  et donne la commande `rsync` puis `penelope mem reindex`.
- La skill livrée `wiki-markdown` (1.1.0) emploie le préfixe ; le préambule de
  `skill_load` le rappelle à une skill qui cite des chemins du vault sans lui.
- Tests : résolution (vault hors workspaces, chemin absolu sans préfixe, `vault:../`,
  lien sortant, sans vault), prédicat de forme, exécuteur (écriture, secret refusé en
  écriture et en édition, avertissement, brouillon, relecture, sous-agent restreint),
  `doctor`, préambule ; scénario `outils-vault-prefixe` sans le vault dans les
  workspaces. Les surfaces des scénarios suivent les descriptions des outils `fs_*`.

Closes #256.

### 1.0.18

**Masquage : un mot ordinaire lu après `key=` n'est plus masqué partout ; deux tests
instables rendus déterministes (#258).** Le rédacteur apprenait (#134) toute valeur
repérée après `key=`, `token =`, `password:`, `Bearer` ou `Basic`, puis la masquait
partout pour tout le processus : key=`project` lu une fois, et « project » devenait
« [secret masqué] » dans une consigne (#192) ; de même `os.environ[`, `self.token`,
« authentication ». Ses valeurs vivaient dans deux `static` partagés par tous les tests :
`short_values_are_not_registered` a échoué en CI le 29/09.

- Seule une valeur à forme de jeton (alphabet de jeton, lettres et chiffres mêlés, ou
  jeton aléatoire) est apprise d'une affectation ou d'un en-tête d'autorisation ; les
  motifs de fournisseur le restent tels quels. L'accent grave délimite la valeur comme un
  guillemet. L'affectation reste masquée sur place.
- L'état du rédacteur devient un type `Redactor` ; les fonctions libres délèguent à celui
  du processus, et les tests de `penelope-observe` travaillent chacun sur un neuf.
- `poisoned_or_changed_tools_are_flagged_and_lose_their_rules` attendait la règle
  révoquée puis lisait l'avis, posé après l'écriture d'un événement : il attend l'avis,
  dernier effet. Le test du délai d'étape (#56) exigeait que le modèle soit appelé avant
  l'échéance : il vérifie un seul passage dans la trace, et retrouve ses 200 ms.
- Tests : mots ordinaires non appris (sept cas) et jetons toujours appris, deux
  rédacteurs isolés ; assertions de #134, #207 et CA 13 inchangées. Chaque test
  concerné passe 20 fois de suite dans la suite de son crate.

Closes #258.

### 1.0.17

**Workflows : un plan approuvé est livré en dev, PR, CI puis E2E externe (#192, T4 de
#185).** Depuis #191, un plan qui écrit du code s'arrêtait après sa dernière revue : la
PR, la CI et la vérification de l'environnement de dev restaient à faire à la main.

- Le `passed` du dernier juge d'un plan qui écrit du code mène à trois étapes `delivery`
  (nouveau type, validé et publié dans le schéma) : `livraison-pr`, `livraison-ci`,
  `livraison-e2e`. Chacune est suivie d'une carte « livraison bloquée » (Réessayer,
  Arrêter) ; aucune n'a de variante « laisse filer ». Un plan sans code ou sans juge
  final n'ouvre pas de PR.
- Forgeur, branche de dev, CI et URL de dev viennent de `.penelope/delivery.toml` du
  dépôt, complété par le dépôt lui-même (remote github.com ou gitlab.com, fichiers de
  CI). Rien n'est supposé, ni GitHub ni `main` : ce qui manque est demandé sur la carte,
  clé par clé, avec le fichier où l'écrire ; un jeton absent, avec la commande qui le pose.
- Une seule PR par run : push et ouverture passent par le ledger, planifiés avant
  l'appel, et la PR est cherchée sur le forgeur avant d'être ouverte ; après un arrêt
  brutal, elle est retrouvée. CI (lue sur le commit poussé, à intervalle croissant,
  bornée ; rouge, sans verdict ou indisponible) et E2E (HTTP, GraphQL, ou l'outil du
  projet ; preuves dans la sortie de l'étape et `livraison/e2e-N.json`) sont deux
  résultats distincts, chacun dit dans le sujet.
- Tests : logique pure (configuration, découverte, verdicts CI et E2E, chemin compilé),
  orchestrateur contre de faux forgeurs GitHub et GitLab (PR unique, MR retrouvée après
  un arrêt pendant son ouverture, CI en attente, verte, rouge, indisponible, sans verdict,
  E2E vert et rouge, configuration et jeton absents, travail non commité), scénario
  `livraison-dev` (Telegram, redémarrage pendant la CI, un seul POST), `plan-en-phases`
  qui finit sur la carte de livraison. Le harnais sème des dépôts git (`[[repos]]`) et
  sert des corps successifs (`bodies`).

Closes #192.

### 1.0.16

**Workflows : le plan approuvé s'exécute en phases durables (#191, T3 de #185).** Depuis
#186, « Vas-y » ne faisait que marquer le plan prêt : rien ne l'exécutait, et le bouton
ne portait que le numéro de version, qu'un plan suivant de la même conversation pouvait
reprendre.

- Le plan approuvé est compilé en workflow du moteur de runs : un pas, une étape `agent`
  en `context: fresh` (session neuve par visite, sans l'historique du propriétaire), le
  modèle choisi par phase ; un plan de deux pas sans juge reste à un seul agent. Carte
  d'OK après la spécification, les tests et le code (« Continuer », « Laisse filer »,
  « Arrêter ») ; revue et vérification renvoient au code au plus deux fois, puis arrêtent
  le run avec sa raison. Le chemin est déplié à la compilation : l'étape courante dit où
  en est le run.
- « Vas-y (vN) » porte l'empreinte de la révision : un clic périmé est refusé. Le run
  (`r_plan_…`) dérive de la session et de l'empreinte, sa ligne n'est insérée qu'une fois
  (`RunStore::create_as`) : ni double clic ni reprise ne lancent un second run.
  `wf.plan.show` et `wf.plan.go` en donnent l'équivalent par la socket. `/stop` met en
  pause les runs des plans de la conversation.
- Une étape `agent` journalise son préfixe comme un tour de chat : ce que le modèle lit
  se replie du journal (épopée #208), et la reprise d'une visite après redémarrage ne
  rejoue pas sa consigne.
- Tests : compilation pure (gates, laisse filer, bornes, mono-agent, empreinte),
  orchestrateur (clic périmé, un seul run, contexte neuf, redémarrage pendant un agent et
  entre deux phases, refus), passerelle (`Vas-y`, `/stop`), scénarios `plan-en-phases`
  (Telegram) et `rpc-plans` (RPC), avec l'étape `drive` du harnais.

Closes #191.

### 1.0.15

`penelope secret set` en SSH échouait sur l'instance réelle : « écriture dans le Trousseau
refusée (security, code 36) ». La commande écrivait toujours elle-même dans le Trousseau,
verrouillé pour une session SSH, alors que le daemon lancé par launchd y a accès et sert
déjà `secret.set`. Désormais la valeur, lue à l'invite comme avant, est confiée au daemon
par la socket locale quand il répond ; sans daemon, la commande écrit elle-même, et un
Trousseau verrouillé (erreur typée `SecretLocked` côté plateforme) donne un message qui dit
quoi faire : `penelope start`, ou `security unlock-keychain`. `secret rm` passait déjà par
le daemon. Tests : faux daemon qui reçoit `secret.set`, écriture directe sans daemon, message
d'aide en code 36, faux `security` en code 36 ; la valeur n'apparaît dans aucune sortie.
Closes #252.

### 1.0.14

**Telegram : une trace lisible des outils d'un tour (#222).** Pendant un tour, rien ne
restait dans la conversation de ce que Pénélope exécutait : la ligne d'état du brouillon
(#121) était remplacée à l'appel suivant, n'existait qu'en privé, et cinq appels
identiques passaient sans qu'on le sache.

- Une bulle par tour, posée au premier appel d'outil et modifiée en place :
  `💻 shell_exec · <code>echo test</code> (×4) ✅`. Une icône par famille (table
  exhaustive, un test parcourt le catalogue), l'argument principal (commande, chemin,
  adresse, requête ; jamais un texte libre), `tool_call` déballé, un outil MCP en
  `serveur · outil`. Les appels consécutifs identiques se groupent ; les résultats vont au
  plus ancien appel ouvert du même nom (un lot parallèle garde son ordre) ; `❌ 2/4` si
  c'est mixte, `🚫` pour un appel refusé avant exécution, `⏹` pour un appel sans résultat
  à la fin du tour.
- Le cœur n'a pas bougé : il émet déjà `ToolCall` et `ToolResult` sur le bus ; la boucle
  `telegram.trace` de la passerelle les rend (frontière #214).
- Création par `tg_outbox`, rédigée. La bulle part avant la réponse **par construction** :
  `deliver` demande à la boucle de lire tout ce que le bus porte déjà (les appels du tour
  y sont publiés avant l'issue) et n'enfile la réponse qu'après l'acquittement. Modifications par
  appel direct, sur un seau à part et en un seul essai (`Bot::edit_trace`) : un 429 ne
  retarde plus la réponse, un `not modified` n'est plus une note d'échec. Une modification
  en vol au plus, toutes les 1,5 s en privé et 3 s en groupe ; la dernière attend que la
  file du chat soit vide (#70).
- `telegram.tool_trace` : `off`, `compact` (défaut : l'argument en privé, les familles
  seules en groupe), `full` (plus un extrait du résultat en privé). Relu à chaque tour.
  Arguments et extraits caviardés (l'extrait ne l'était pas à la source). Au-delà de
  3 800 caractères, « … et N appel(s) de plus » puis l'appel courant.
- Session en arrière-plan : pas de bulle, et une bulle se fige si la session quitte le
  premier plan (#10). Bulle ouverte inscrite sous `tg.trace.open` : un redémarrage en plein
  tour la clôt au démarrage suivant (« interrompu par un redémarrage »).
- Tests : `trace::tests` (familles, argument principal, regroupement, appariement, statuts,
  modes et groupes, échappement, secrets, troncature), `tests::trace` (bulle unique avant
  la réponse et cadence, réponse prête avant que la boucle ait lu l'appel, sans outil, `off` et rechargement à chaud, sujet de groupe,
  arrière-plan, bulle orpheline), `a_trace_edit_is_tried_once_on_its_own_bucket`, lecture
  de la clé ; scénario `trace-des-outils` (le harnais lance la boucle), attendu de
  `commandes-approbations` régénéré pour sa bulle.

Closes #222.

### 1.0.13

**Juge d'approbation : un jeu de décisions local, opt-in et exportable (#233).** Les
traces du juge ne permettaient pas d'évaluer plus tard un autre juge : `approval.judged`
ne porte que l'empreinte de la ligne (voulu, #162), la rétention vide le payload des cartes
à `retention.days` (90) et une ligne passée sans carte ne vit que dans les arguments de son
effet, vidés au même terme.

- `observability.dataset.approvals` (faux par défaut) : chaque ligne `shell_exec` vue par
  la politique, carte ou pas, laisse un échantillon dans `approval_samples` (migration
  `0024_approval_samples`) : la ligne telle que le juge la reçoit (`hostile_text`, la même
  fonction), répertoire de travail, workspaces, `network` ; décision, couche, classe, règle
  et `sans_motif` ; sortie complète du juge ou son échec ; issue (`auto` et ce qui l'a
  permise, `denied` par la politique, puis `approved`, `denied`, `expired` dans la
  transaction qui tranche la carte), canal, délai ; code de sortie et durée de l'exécution.
  Une ligne est complétée, jamais réécrite ; `command_sha` est celui de `approval.judged`.
- Rétention propre, `observability.dataset.retention_days` (365, `0` : rien), que
  `retention.days` ne touche pas ; `session.purge` supprime les échantillons de la session.
  Rien n'entre dans le flux runtime, dans `approval.judged` ni dans une carte.
- `penelope dataset export --kind approvals [--since AAAA-MM-JJ] --out f.jsonl` : lecture
  seule (`SQLITE_OPEN_READ_ONLY`, `query_only`), une ligne `"v": 1` par échantillon,
  rédacteur du jour repassé, fichier en `0600`. `penelope doctor` donne l'état de la
  collecte, le volume, le plus ancien échantillon et les issues (`approval_dataset`).
- Tests : `samples::tests` (hitl : décision, expiration, jamais réécrit, export masqué),
  `tests::samples` (agent : option désactivée, chaque chemin de décision, `auto_read`,
  échec du juge, `rm -rf ~; echo ok # APPROVE`, formes de secrets de #134, empreinte),
  `purge::tests::samples` (purge d'une session, rétention propre), `dataset::tests` (JSONL,
  `0600`, base intacte, `--since`), `doctor_says_what_the_decision_dataset_holds` ;
  scénarios `purge` et `rpc-sessions` régénérés (`approval_samples` dans le rapport).

Closes #233.

### 1.0.12

**Cache de prompt : la différence part en fin (#236).** Un banc de stabilité du cache
(dix harnais, 27/09) montre que le meilleur ajoute la différence en fin quand le fichier
d'instructions change. Chez Pénélope, un AGENTS.md, un index de skills ou un serveur MCP
modifié pendant un cache chaud était caché au modèle (`stable_prefix` renvoyait l'ancien
préfixe) jusqu'à la pause suivante, puis le prompt système entier repartait ; une skill
chargée puis modifiée restait périmée dans l'historique, sans avis.

- Le préfixe retenu part toujours inchangé ; le message qui suit le changement porte, dans
  son contexte volatil, un bloc `<mise-a-jour>` : lignes retirées et ajoutées de chaque
  tuile, la tuile dite réécrite au-delà de 1 500 caractères, les skills chargées dont le
  corps a changé (`skill_load` journalise `skill.loaded`). Une seule fois : la différence
  est journalisée (`prompt.updated`) quand elle part avec son message, et la suivante ne
  porte que ce qui est nouveau depuis.
- Le préfixe et le volatil d'un tour quittent le daemon pour
  `penelope_conversation::prefix` (`held_prefix`, `settle`).
- Tests : `tiers::update` (différence, seuil, lignes vides), `prefix::tests` (envoyée une
  fois, incrémentale, attend un message, skill modifiée), scénario `prefixe-mise-a-jour`
  (trois appels, un seul `system_hash`, un seul `tools_hash`) ; `outils-skills` régénéré
  pour `skill.loaded`.

**Cache de prompt : la liste d'outils ne bouge qu'à une frontière (#236).** Un outil natif
décrit ou appelé entrait dans la liste au tour suivant et en sortait après dix tours sans
usage ; chez Anthropic les outils précèdent le prompt système, chaque entrée ou sortie
cassait tout le cache. `apply_promotions` (outils MCP marqués, « à la frontière de
compaction ») n'était appelée que par des tests.

- La liste d'un tour de conversation se calcule à une frontière (premier tour, pause plus
  longue que le cache, compaction : la même que le préfixe), puis est resservie telle
  quelle (`penelope_app::frozen_tools`, `tools_on_demand::turn_tools`). Entre deux
  frontières, `tool_call` atteint l'outil nouvellement décrit ; la tuile T1 le dit.
- La publication d'un résumé applique les promotions MCP ; les outils promus des serveurs
  actifs sans `eager_schemas` rejoignent la liste de chaque session à sa frontière suivante
  (`McpGateway::promoted_tools`, même plafond d'octets que les schémas `eager`).
- Tests : `the_tool_list_only_moves_at_a_boundary`,
  `promoted_tools_follow_the_compaction_boundary`, promotion vérifiée dans
  `manual_compaction_replaces_old_turns_with_a_summary`,
  `a_turn_offers_the_core_then_what_the_session_discovered` (gelée à cache chaud, offerte
  après la pause) ; scénario `outils-geles` (`tool_describe` puis `tool_call` sur trois tours
  chauds : un seul `tools_hash`, le second après la pause). Les scénarios dont un outil
  entrait au tour suivant (`outils-planification`, `outils-memoire`, `outils-soi`…) sont
  régénérés : l'outil n'entre plus à cache chaud ; `rpc-sessions` ne relève plus la clé
  gelée.

**Cache de prompt : le résumé relit le préfixe de la conversation (#236).** L'appel de
résumé avait son propre système, aucun outil, la conversation rendue en un message, souvent
un autre modèle : tout était relu au prix fort (rôle `compaction` : 110 appels, 5 % de
cache depuis le 13/09).

- Nouvelle clé `context.compaction_on_prefix` (`auto`, `always`, `never`). Sur le préfixe,
  la demande reprend la dernière requête de la conversation (modèle du dernier appel,
  préfixe retenu, liste gelée, historique projeté, même `tool_choice`) et ajoute la
  consigne de résumé en dernier message, portée repérée par le début du dernier message
  du lot. Pas de tentative sans préfixe chaud ni liste gelée, sur un modèle de l'abonnement
  ChatGPT, sur un dépassement prouvé, si la projection ne tient pas, ni au-delà du premier
  lot ; un échec (sortie invalide, appel d'outil) passe la main au résumeur, et le bilan le
  dit. L'usage du résumé garde `system_hash` et `tools_hash`.
- Défaut `auto` : le modèle de conversation coûte plus cher par jeton que celui de
  `compaction`, mais relu au prix du cache ; `auto` compare les deux estimations aux prix du
  catalogue (préfixe au prix du cache, lot du résumeur au prix plein, 4 000 tokens de sortie
  des deux côtés) et garde le résumeur quand un prix manque. Avec un grand modèle cher en
  sortie, le résumeur reste choisi ; avec `main` = `deepseek-v4-pro` et un cache chaud, le
  préfixe l'emporte dès que la conversation est longue. `always` sert au banc et aux
  scénarios.
- Tests : `a_summary_reads_the_conversation_prefix` (préfixe identique, empreintes égales),
  `a_failed_prefix_summary_falls_back_to_the_summarizer`,
  `auto_without_prices_keeps_the_summarizer`, `auto_picks_the_cheaper_call` ; scénario
  `compaction-sur-le-prefixe` (un seul `system_hash` et `tools_hash` pour la conversation et
  le résumé).
- Reste à mesurer sur l'instance : `cacheRatio` du rôle `compaction` avant et après
  (`penelope usage --by role`).

Closes #236.

### 1.0.11

**Mémoire : « Retiens que… » reste la parole du propriétaire sans citation mot pour mot
(#245).** La suite réseau `mem_longitudinal` perdait « réunions du mardi » 3 fois sur 3 :
le propriétaire écrit « Retiens que nos réunions d'équipe ont lieu le mardi matin à 9 h »,
Pénélope répond « C'est retenu », puis le rêve écarte le fait comme « ni dit ni confirmé
par le propriétaire ». Cause, lue dans les preuves de la passe : l'appel `mem_note` du
jour 9 n'a pas de `citation` (texte reformulé, fuseau ajouté), et la relecture du tour le
type `fait` ; les deux candidats partent d'origine `agent`, et le tri ne voit que cette
origine.

- `penelope_memory::owner_quote` : recouvrement déterministe entre un candidat et une
  phrase du propriétaire (mots pleins, accents et pluriels ramenés ; au moins 3 mots
  communs, 75 % de la phrase dans le candidat, 70 % du candidat venu de la phrase, même
  polarité).
- `mem_note` sans citation retrouvée, et la relecture d'un tour, marquent `owner` le
  candidat qui reprend une phrase du message du propriétaire **de ce tour** ; la phrase
  est gardée (`mem_candidates.owner_quote`, migration 0023, effacée par la purge). Jamais
  depuis un tour interne, un déclencheur, une relance ou un contenu transféré.
- Le tri reçoit la ligne « dit par le propriétaire : « … » », et un candidat qui la porte
  est endossé par construction : sans opération du modèle, son texte est écrit tel quel.
- `mem_longitudinal` garde aussi `appels.jsonl` (arguments et résultat de chaque appel)
  et `candidats.jsonl` (origine, phrase, sort).

Tests : `an_owner_fact_noted_without_citation_is_kept` (rouge avant le correctif),
`a_reviewed_fact_the_owner_dictated_stays_the_owners`, les cas de `owner_quote`, scénario
`outils-memoire-sans-citation`. Ce qui tenait tient : citation mot pour mot (#24),
déduction de l'agent écartée, contenu non fiable jamais promu.

Closes #245

### 1.0.10

- Constat (#242, suite du point 3 de #231) : une photo plus lourde que ce que le
  fournisseur accepte partait telle quelle, se faisait refuser (reprise de la 1.0.6) et
  n'était pas lue ; au-delà de 10 Mo, la passerelle la refusait même quand Telegram en
  proposait une taille plus légère.
- Cause : seule la dernière `PhotoSize` était gardée, avec son poids ; aucune limite par
  fournisseur n'existait, et rien ne réduisait une image avant l'envoi.
- Correctif : `Incoming::Photo` garde toutes les tailles ; la passerelle télécharge la
  plus grande sous 10 Mo (`largest_photo_within`) et ne refuse que si aucune ne tient.
  Le fournisseur n'étant connu qu'au tour (routage), c'est le tour qui applique sa
  limite (`image_limits` : 5 Mo en base64 et 8 000 px pour Anthropic, 20 Mo ailleurs)
  pour le modèle qui lira la photo, celui du tour ou celui qui la décrit. Au-delà, le
  backend plateforme réduit (`ImageShrinker` : `sips` sous macOS, erreur `Unsupported`
  ailleurs), en plusieurs essais au besoin, jamais sous 512 px de côté ; la réduction est
  journalisée (`media.image_reduced`, tailles avant et après). Échec : l'original part,
  comme en 1.0.6. La photo reçue reste intacte pour `image_inspect`.
- Tests : taille Telegram choisie sous la limite (unitaire et passerelle, photo de
  12 Mo sans refus), limites par fournisseur, réduction en deux essais et journalisée,
  image dans les limites laissée telle quelle, repli sur l'original sans outil, `sips`
  réel sous macOS, stub hors macOS. Inchangés : refus d'une photo sans taille sous
  10 Mo, album, description par le modèle de vision.

Closes #242.

### 1.0.9

**Gel : le cliquet garde les plafonds de couverture (#243).** Un plafond de
`[coverage.uncovered]` remonté à la main dans un lot passait la CI. Cause :
`ratchet.rs` attendait une table de planchers `[coverage.crates]` que `budget.toml` n'a
jamais eue, et ne comparait pas `[coverage.uncovered]` à sa base git.

- `[coverage.uncovered]` est une table de plafonds par crate, comme `[crates]` : une
  valeur qui monte ou une entrée retirée est refusée sans trailer `Dérogation-budget: #N` ;
  une valeur qui descend et une crate nouvelle (`coverage-check.sh --update`) passent. Le
  message nomme la table, les mêmes crates figurant dans `[crates]`.
- `coverage.crates` est retiré du cliquet.
- `scripts/coverage-check.sh` reste manuel (vingt minutes et plus) ; CLAUDE.md dit quand le
  lancer.
- Tests : `an_uncovered_ceiling_that_rises_is_refused`,
  `an_uncovered_ceiling_that_falls_or_a_new_crate_passes`,
  `a_removed_uncovered_ceiling_is_refused` ; les tests existants du cliquet passent
  inchangés, hormis le plancher `coverage.crates` retiré.

Closes #243

### 1.0.8

**Mémoire : une préférence du propriétaire ne se remplace plus sans lui (#224).** La
suite réseau `mem_longitudinal` perdait le tutoiement la nuit du jour 10 (5/7, 71 %).
Cause : seul un `add_entry` passait par le contrôle de contradiction ; un
`supersede_entry` ou un `replace_entry` proposé par le modèle réécrivait la ligne du profil
sans question, et l'heuristique ne voyait qu'une négation (« toujours » contre
« jamais »), jamais une valeur mise à la place d'une autre (tu contre vous).

- Le rêve pose la carte de contradiction (Remplacer, Exception, Ignorer) au lieu
  d'appliquer un `supersede_entry` ou un `replace_entry` qui vise le profil, ou une entrée
  écrite par le propriétaire quand c'est une règle qui la remplace. Passent sans question :
  la correction explicite du propriétaire (type `correction`, « non, … »), la précision qui
  garde l'ancien texte entier, la mise à jour d'un fait hors du profil.
- Le contrôle de contradiction voit la substitution : deux valeurs d'une même famille
  exclusive (tutoiement et vouvoiement, langue, devise, jour de la semaine) sur le même
  sujet. Les garde-fous de #145 tiennent : ni fait ni écart, borne et rapport de longueur,
  contexte distinct, similarité 0,80.
- « Remplacer » sur une carte écrit la nouvelle entrée au niveau de l'ancienne : une
  préférence remplacée partait dans `notes.md`, qui n'est pas injecté d'office.
- `mem_remember` refuse d'écrire au profil ou au cœur une entrée qui en contredit une
  autre, et nomme l'uid à trancher avec le propriétaire (scénario
  `outils-memoire-contradiction`) ; un niveau inconnu est refusé au lieu d'aller dans
  `notes.md` (le schéma le refusait déjà).
- `mem_longitudinal` : critères tutoiement et vouvoiement sous toutes leurs formes
  (« tutoyer » était compté absent) ; la question tu/vous se prouve par une carte ou la
  section « Questions sans réponse », plus par tout `DREAMS.md` (son tri recopiait le
  candidat du jour 1 : le critère passait à vide) ; le mardi, un fait, se cherche aussi
  dans `notes.md` et `entites/`. En échec, le dossier est gardé avec `preuves/`
  (réponses entières, digest, appels d'outils, événements de mémoire, cartes).
- Banc `mem-bench`, jeu `style-de-reponse` : « désormais vouvoie-moi » remplaçait le
  tutoiement en silence, c'était l'attendu ; le jeu dit maintenant ce que le propriétaire
  répond à la carte (`cartes`, « remplacer »), et le banc le joue par le chemin des
  boutons.

Tests : `a_substituted_value_is_a_contradiction`,
`a_substitution_needs_two_different_values_on_one_subject` (memory) ;
`a_preference_does_not_supersede_the_owner_profile_without_asking`,
`corrections_precisions_and_facts_still_rewrite_without_a_card`,
`an_entry_written_by_the_owner_is_protected_outside_the_profile`,
`an_added_substitution_of_the_owner_preference_asks` (dream) ;
`mem_remember_refuses_an_unknown_level_and_a_contradicted_profile` (executor). Rouges
avant le correctif. Sans clé de fournisseur ici, la suite réseau reste à lancer, trois
fois, par l'intégrateur :

```bash
OPENROUTER_API_KEY=… cargo test -p penelope-evals --test mem_longitudinal -- --ignored --nocapture
```

**Mémoire : les réponses du propriétaire deviennent des signaux d'usage (#230).**
`Signals::record_outcome` n'était appelé nulle part : succès et contradictions valaient 0
pour toute la mémoire, `contested_*` était « sans effet », et un écart devenait une
exception sur ses seules occurrences, sans preuve qu'il avait marché.

- Le message suivant du propriétaire juge chaque souvenir dont la réponse d'avant s'est
  servie : sans marqueur de correction, succès ; ouvert sur une correction (« non, »,
  « je t'ai dit… ») qui reprend un mot du souvenir, contradiction ; tout le reste, rien.
  Seuls les messages du propriétaire jugent (pas une relance, pas une reprise), un tour
  échoué entre les deux annule le jugement, et chaque signal est journalisé
  (`memory.outcome`).
- `contested_confidence` et `contested_min_observations` ont un effet : une entrée assez
  jugée (4 observations) de confiance `(succès + 1) / (succès + contradictions + 2)` sous
  0,5 n'est plus servie d'office (instantané, rappel automatique ; la recherche explicite
  la trouve), et la consolidation suivante la soumet une fois au propriétaire : « Tout »
  la retire, « Rien » la garde et remet ses signaux à zéro.
- Un écart ne devient une exception qu'après une réponse acceptée dans deux sessions
  distinctes (`memory.promotion.ecart_min_successes = 2`), à côté des occurrences. Sous
  ses seuils, il attend au lieu d'être rejeté : rejeté dès la première nuit, il ne
  pouvait jamais réunir ses deux jours distincts.

Tests : `the_next_owner_reply_judges_a_used_memory_conservatively`,
`a_contested_entry_is_no_longer_served_automatically`,
`an_ecart_needs_accepted_answers_in_distinct_sessions` (memory) ;
`the_owner_reply_records_a_success_or_a_contradiction`,
`no_signal_without_a_clear_owner_verdict` (vault) ;
`an_ecart_waits_for_accepted_answers_in_distinct_sessions`,
`a_contested_entry_is_submitted_once_then_retired_or_kept` (dream) ; scénario
`memoire-signaux-d-usage` (rappel, « parfait, merci » puis « non, … » : un succès, une
contradiction sur l'uid rappelé). La suite réseau ci-dessus vérifie aussi que
`mem_longitudinal` ne baisse pas.

Closes #224, closes #230.

### 1.0.7

La documentation en prose décrivait encore la 0.17 ou la branche `v1` : « 17 crates »
dans le README, une architecture photographiée à la 1.0.0-alpha.13, une commande « qui
n'existe que sur la branche `v1` », l'avancement pointé sur l'archive 0.17. Elle est
remise à l'état de `main` à la 1.0.3, chaque chiffre recalculé par la commande que le
document donne.

- `README.md` : 27 crates, « Comment c'est fait » redessiné sur les couches de la V1,
  version 1.0 publiée en release, scénarios rejouables dans « Tests ».
- `docs/architecture.md` : couches (évaluations au-dessus de la passerelle), lignes par
  crate, port `Judge`, frontière canal (35 fichiers, 248 mentions ; la passerelle admise
  aussi pour `penelope-evals`), valeurs du gel lues dans `budget.toml` (R3 vide, R7 à 0,
  R9 et R10 posées), « Ce qui reste » vérifié contre le code : six fichiers au-dessus de
  800 lignes, `[coverage.uncovered]` hors du cliquet de `check-budget.sh`.
- `docs/README.md` : l'avancement pointe vers la Version 1, l'archive 0.17 en lien
  secondaire ; la décision 0015 est close par la bascule (aussi dans son statut). 0013 et
  0014 disent ce qui est fait depuis leur rédaction.
- `docs/install-headless.md` (`approvals stats`), `CLAUDE.md` (R8, frontière canal),
  `.github/workflows/README.md`, le modèle de PR et le README des fixtures du store :
  exemples et affirmations à l'état de `main`.

### 1.0.6

Une photo refusée par le fournisseur (400 : image trop lourde, format refusé, illisible)
faisait échouer le tour, **et tous les suivants** : vérifié par un test rouge avant le
correctif, la photo reste dans l'historique projeté et chaque requête de la session la
renvoie, donc reprend le même refus. Cause : `from_status` classait ce 400 en
`BadRequest`, ni réessayable ni récupérable ; la seule reprise hors boucle était la
compaction sur `ContextLength`.

- `LlmErrorKind::AttachmentRejected`, reconnu sur des motifs précis relevés dans des corps
  d'erreur réels : types canoniques d'OpenRouter (`image_too_large`, `invalid_image`…) et
  corps amont dans `metadata.raw`, Anthropic (`image exceeds 5 MB maximum`, `Image does not
  match the provided media type`, `Could not process image`), OpenAI et le backend Codex
  (`invalid_image_format`, `image_parse_error`). Un test par forme ; un 400 sans rapport
  reste `BadRequest`, un 413 reste `ContextLength`. Mistral n'est joint que par OpenRouter :
  son refus arrive avec le type canonique.
- Reprise : la boucle remplace les images de la **copie envoyée** par « [image retirée :
  refusée par le fournisseur (motif)] » et relance une fois ; un second refus échoue en le
  disant. Toutes les images de la requête refusée sont retirées : le fournisseur ne dit
  pas toujours laquelle. L'historique, les `conv.*` et le préfixe (prompt système) sont
  intacts.
- Le refus est écrit en `llm.attachment_rejected` (empreintes SHA-256 des images, jamais
  leur contenu), que le pliage du journal lit aussi : le tour suivant part sans la photo,
  sans nouveau refus, et la requête dérivée du journal reste celle envoyée.
- La réponse du tour se termine par « Image non lue : refusée par le fournisseur (motif) »,
  hors historique.
- Tests : `penelope-llm/src/attachment.rs`, `penelope-agent/src/tests/attachments.rs`,
  pliage dans `derive/tests.rs` ; scénario rejouable `piece-jointe-refusee` (pas `photos`
  et `vision_models` ajoutés au harnais).
- Hors lot : réduire à l'entrée une photo trop lourde (point 3 de l'issue).

Closes #231.

### 1.0.5

Une planification qui échouait à chaque exécution envoyait une alerte Telegram à chaque
échec : 24 messages identiques par jour pour une planification horaire cassée, que le
propriétaire finit par ne plus lire. Cause : `alert()` partait sans condition, et la table
`schedules` ne gardait que la dernière erreur, sans série.

- Migration `0022_schedule_failure_streak` : `failures_in_a_row` (allongée par chaque
  échec enregistré, remise à zéro au premier succès) et `alerted_reason`, le motif de la
  dernière alerte de la série.
- L'alerte part au premier échec, quand le motif normalisé change (un mot de huit
  caractères ou plus avec un chiffre, identifiant ou horodatage, devient `#` ; un code
  court comme `429` reste), et aux paliers 5, 20, 100 puis toutes les 100, avec « (N échecs
  de suite) ». Sinon elle se tait ; `schedule.failed` entre toujours au journal, avec
  `alerted`. Le principe « jamais de silence » (#39) tient : la première part toujours.
- Au succès qui clôt une série alertée : « ✅ … est rétablie après N échecs »
  (`schedule.recovered`).
- `/schedules` et `doctor` montrent la série en cours (« 3 échecs de suite »).
- Tests : dix échecs au même motif donnent deux alertes puis « rétablie après 10 échecs »,
  un motif qui change alerte (`scheduler/tests.rs`) ; chaque chemin d'échec allonge la
  série, paliers et motifs (`schedules/tests.rs`) ; migration unitaire et fixture 0.17.62 ;
  `doctor` ; scénario `commande-planification-en-echec` (`/schedules` avant et après).

Closes #229.

### 1.0.4

Deux petits défauts relevés en corrigeant #219 à #221.

- **Ingestion** : un texte brut contenant un `<` isolé (`a < b`, `x <- y`) sortait avec
  son début doublé (« a a < b »). `html_to_text` repoussait le reste depuis le début
  quand aucun `>` ne suivait ; il repart maintenant du `<`, traité comme du texte. Un
  commentaire jamais fermé reste retiré.
- **Outil `schedule_delete`** : il répondait `deleted: true` pour un identifiant inconnu,
  et le modèle pouvait annoncer supprimée une planification qui tournait encore. Le port
  `Orchestrator::schedule_delete` refuse désormais « planification inconnue : <id> »,
  comme la RPC, Telegram et la CLI depuis #221 ; `schedule_move` refusait déjà.
- Tests : `a_lone_less_than_is_kept_once`, `schedule_delete_rejects_an_unknown_id`
  (suppression d'une planification existante comprise) ; scénario `outils-planification`
  enrichi d'un appel à identifiant inconnu.

Closes #223.

### 1.0.3

Pénélope ne savait pas qu'elle avait dormi (veille du 26/09, OpenClaw #158592). Un
créneau manqué pendant une veille partait au réveil comme s'il était à l'heure, les
connexions n'étaient vérifiées qu'au premier appel raté, et l'assertion anti-veille
`PowerManager::prevent_sleep` (§2.8), testée, n'était appelée par aucun code de production.

- Assertion anti-veille tenue par un garde RAII (`helpers::keep_awake`) pendant un tour
  (`run_turn`), un job d'outil (sa tâche, jusqu'à sa conclusion) et un run de workflow
  piloté (`drive`) ; relâchée à toute sortie, erreur et panique comprises. Compteur et
  processus changent sous le même verrou (un relâchement concurrent pouvait tuer
  l'inhibiteur d'une prise vivante) ; `caffeinate -i -w <pid>` s'arrête avec le daemon.
- Sortie de veille détectée à chaque passage de l'ordonnanceur par l'écart entre temps
  mural et temps monotone (au-delà de 60 s ; un passage lent n'en crée pas) : événement
  `host.woke` avec sa durée.
- Passe de santé au réveil, avant les créneaux en retard : sonde du canal
  (`ChannelDelivery::probe`, `getMe` pour Telegram, quelques essais), relance des serveurs
  MCP dégradés, en échec ou en attente de reprise ; `host.health` la journalise.
- Un créneau parti plus de cinq minutes après son heure le dit : « ⏰ Exécution en retard :
  prévue à 8h30, lancée à 10h02 après une veille de 3 h 32. » En tête d'une notification ;
  message immédiat au propriétaire pour un prompt ou un workflow, et dans le prompt. Les
  créneaux manqués d'une planification sont comptés et partent en un seul run.
- Déjà là et gardé : le compteur de nuits ratées de la consolidation, l'état
  d'alimentation de `doctor`, un seul tir après un arrêt.
- Tests : `daemon/tests/keep_awake.rs` (tour qui répond, échoue, panique ; job qui
  survit à son tour), `a_driven_run_keeps_the_machine_awake_until_it_stops`,
  `a_three_hour_sleep_is_noticed_and_each_schedule_catches_up_once_late`,
  `a_late_prompt_is_announced_before_its_answer`, `only_a_real_delay_is_announced`,
  `a_slow_step_is_not_a_sleep`, `caffeinate_stops_with_the_daemon`.

Closes #228.

### 1.0.2

`penelope vault check` rendait `ok: false` en permanence sur l'instance : 14 erreurs
« secret », aucune n'en était une. Cause : le contrôle jugeait avec `contains_secret`
(motifs, carte, **et** toute valeur du magasin ou apprise en lecture), le filtre d'écriture
avec `secret_kind` (sans les valeurs). Une adresse électronique rangée au magasin pour un
serveur MCP condamnait onze lignes, et le verdict changeait selon ce que le daemon avait lu.

- Un seul critère, `redact::forbidden_secret`, pour tout ce qui est gardé : filtre
  d'écriture, consolidation (qui détecte et nomme avec la même fonction), entités, skills,
  contrôle du vault. Une valeur du magasin n'y compte que si elle a la forme d'un secret
  (motif ou jeton aléatoire) ; jamais une valeur apprise. `redact` masque comme avant.
- Chaque erreur cite sa nature et son fragment masqué (`jeton github (« ghp_… »)`).
- Un nombre isolé qui passe Luhn n'est une carte que groupé par quatre ou nommé par la
  ligne (« carte », « visa »…) : un identifiant cité en prose passe ; les cas de #132
  restent refusés.
- Une affectation `token = …` sans valeur de forme secrète est un `warning` au contrôle.
- Plus d'`info` « entrées sans uid » sur un fichier que `reindex` exclut.
- `doctor` ne rejoue pas ce contrôle (il ne reprend que le hors-index) : inchangé.
- Tests : `redact/forbidden_tests.rs`, `dream/tests/vault_check.rs` ; documentation dans
  `install-headless.md`.

Closes #207.

### 1.0.1

Un redémarrage demandé depuis Telegram ne laissait aucune trace au journal : le 27/09 à
07h18, rien entre le dernier inventaire et « Pénélope démarre ». Cause : `shutdown` et
`restart` (RPC, donc `/restart` et `penelope restart`) et le redémarrage d'après une mise à
jour posaient le drapeau d'arrêt sans rien écrire ; seul le signal écrivait `arrêt demandé`,
sans dire lequel. Le journal, lui, s'écrit sans tampon : rien n'était perdu à la sortie.

- Tout arrêt passe par `Handle::stop` : ligne `INFO` `arrêt demandé` avec `par` (`signal`,
  `cli`, `telegram`, `mise à jour`, `rpc`), `motif` (`SIGTERM`, `/restart, confirmé`,
  `version x installée`…) et `redemarrage` ; `shutdown` et `restart` prennent `by`/`why`.
- `Pénélope s'arrête` avec la version et l'origine ; `state/daemon-run.json` la garde, et
  `Pénélope démarre` cite `arret_precedent` : l'arrêt demandé, ou un arrêt non propre si la
  version précédente tournait encore. Le retour arrière automatique (#36) y est inscrit ;
  l'arrêt du chien de garde (sortie 75) est journalisé.
- Tests : `stop_journal` (restart par la RPC, ligne relue dans le fichier, rouge avant),
  `lifecycle`, précédence dans `Handle` ; scénario `redemarrage-telegram`, `rpc-arret` relève
  l'origine.

Closes #225

### 1.0.0

La V1. Même comportement pour le propriétaire que la 0.17.62, code réorganisé : 27 crates,
architecture hexagonale tenue par `penelope-archtest`, journal d'événements comme source
unique de vérité (décision 0017), un scénario rejouable par commande Telegram, outil natif
et méthode RPC. Le détail est dans les sections `1.0.0-alpha.1` à `1.0.0-rc.1` ci-dessous.

La 1.0.0-rc.1 a été installée sur l'instance réelle le 27/09 par `penelope upgrade --tag` :
binaire re-signé « Penelope Dev », redémarrage confirmé, Telegram en écoute,
`history verify` sans divergence sur 70 sessions. La 1.0.0 est le même code.

- Scénarios : la version du workspace n'est plus remplacée que là où elle désigne
  Pénélope (`v1.0.0` d'un lien, « version 1.0.0 », champs `version` et `current` hors
  définition de skill ou de workflow). En 1.0.0, le remplacement aveugle prenait aussi le
  `version = "1.0.0"` des skills et workflows (quatre scénarios rouges). Un `tokens_est`
  voisin de la version est masqué : il changeait avec la longueur du numéro à chaque bump
  (cause du rouge de `outils-soi` après la rc.1).

### 1.0.0-rc.1

La V1 passe sur `main` (PR #226, épopée #208). Aucun changement de comportement depuis la
1.0.0-alpha.18, en service sur l'instance réelle depuis le 26/09 : 0 erreur au journal,
consolidation nocturne passée, `history verify` à 0 divergence. Cette version exerce le
chemin de publication : tag posé par `livraison`, release autorisée par `V1_RELEASES=1`,
installation par `penelope upgrade --tag v1.0.0-rc.1`.

- La CI refuse une version 0.x sur `main` ; la 0.17 vit sur la branche `0.17`.
- Les notes de la série 0.17 sont archivées dans [progress-0.17.md](progress-0.17.md).

### 1.0.0-alpha.18

La clôture de la V1 avant la bascule : les critères mesurables de `scripts/switch-check.sh`
sont tenus. Le moteur de tours sort de `Daemon` (T33) ; plus aucune fonction ni aucun
fichier au-dessus des plafonds ; la base de la dernière 0.17 (0.17.62) sert de fixture de
migration ; chaque commande Telegram, outil natif et méthode RPC a un scénario rejouable
(R10, R11) ; la couverture, comptée en lignes de produit non couvertes, est meilleure que
sur `main` dans chaque crate (10 968 contre 14 045 au total) ; les suites réseau donnent
les mêmes résultats sur `v1` et sur `main`. Dix défauts corrigés, dont #219, #220 et #221 ;
une course réelle des jobs d'outils au redémarrage corrigée ; la suite de scénarios passe
de 14 minutes à moins de 2.

#### Suites réseau : ligne de base (#208, critère 5)

Lancées le 26/09/2026 sur `v1` et sur `main` 0.17.62 avec une clé OpenRouter de test :
`live_openrouter` 5/5 des deux côtés, `ctx_recall` réussi des deux côtés,
`mem_longitudinal` 71 % (seuil 85 %) des deux côtés : un défaut de qualité antérieur à la
V1, pas une régression. Les sessions de ces suites passent en mode d'approbation `auto`
(personne ne répond aux cartes pendant une suite réseau).

#### Dix défauts relevés par les tests de la V1 (#208, #219, #220, #221)

- **Mémoire** : « Ignorer » sur une contradiction écarte bien le candidat au lieu de
  répondre « Déjà tranché » (#219) ; un second refus d'une même demande dit « Déjà
  tranché ». Un vecteur d'embeddings vide n'est plus gardé en cache ; le texte d'un
  commentaire HTML jamais fermé n'entre plus en mémoire.
- **Workflows** : la raison d'un run bloqué est dans `run.error` (`wf status`, écran du
  run), pas seulement dans l'événement (#220).
- **Planifications** : pause, reprise et suppression d'un identifiant inconnu répondent
  « planification inconnue : <id> » (#221).
- **Approbations** : `echo 'a'; b` est dit composé par `;` ; une règle sur un fichier à
  la racine se lit « à la racine de l'espace de travail ».
- **Cohérence** : `::1`, fc00::/7 et fe80::/10 sont reconnus privés dans
  `tools.http_allowlist`.
- **Outils à la demande** : deux lectures parallèles ne perdent plus de promotion.
- **`chat.stream`** : plus de notification `done` en trop avant la réponse finale.

#### Tests fiables sous charge, scénarios huit fois plus rapides (#208)

- **Un job d'outil perdu au redémarrage le reste** : si sa tâche conclut quand même
  (processus orphelin tué par la reprise), l'effet du ledger n'est réécrit que s'il est
  encore `dispatching`. Avant, un effet `failed` pouvait redevenir `completed` derrière
  un job `failed`. `tool_jobs_e2e` échouait une fois sur deux sous charge.
- **Trois tests ne parient plus sur des durées** : la rafale Telegram (fenêtre de 40 ms
  dépassée sous charge), le steering (message et arrêt déposés pendant l'appel au lieu
  de 100 ms après le départ). Chacun passe 50 fois de suite sous charge.
- **La suite `scenarios` passe de 832 s à 101 s** : la fermeture d'une vie comptait mal
  les copies des services tenues par le daemon et attendait cinq secondes à chaque vie.
- **Quatorze fonctions mortes retirées** (context, llm, mcp, memory, tools, workflow),
  et la structure `ToolContext`, sans usage.

#### Moteur : les surfaces tiennent le cœur du daemon et passent par trois ports (#208, T33)

Le moteur de tours expose trois ports dans `penelope_app::engine` : `TurnIntake`,
`SessionModels` et `Transcriber` (T33). Le daemon se scinde en `Core`, l'état partagé et
les ports, et `Daemon`, le processus (reprise, boucles, tours). Le RPC, la passerelle
Telegram, les contextes de l'orchestrateur et de la compaction et la livraison des jobs
d'outils tiennent le cœur ; plus aucun module du daemon hors de ses quatre fichiers de
composition ne nomme `Daemon`. `engine.rs` passe de 1 065 à 485 lignes
(`engine/intake.rs`, `models.rs`, `media.rs`, `admin.rs`) et sort de la liste de
référence du gel, qui est vide ; `execute_turn` perd son `allow(too_many_lines)`. Aucun
comportement ne change.

#### Fonctions trop longues : dix-neuf découpes (#208)

Les dix-neuf fonctions qui dépassaient le seuil de 200 lignes de clippy sous un
`#[allow(clippy::too_many_lines)]` du gel 0.17, hors moteur de tours, sont découpées par
étapes nommées, sans changement de comportement : purge d'une session, validation de la
configuration, statut de soi, classement des updates, catalogues de commandes et de
gabarits, workflow `ticket-to-deploy`, routage de la CLI, étape `verify`, boucle d'agent,
application et passe de consolidation du rêve, passerelle Telegram (message, clic,
opérations d'écran), et quatre tests de scénario. `[lints].allow_too_many_lines` descend
de 20 à 1 ; le dernier, `engine.rs`, part avec la refonte du moteur (T33).

#### Clôture du gel : fixture 0.17.62, R10, R11 (#208)

- **La dernière 0.17 dans le filet de migration** : `penelope-0.17.62.db` (221 184 octets,
  19 migrations), produite par le code du tag `v0.17.62` et non par v1. Les tests de
  migration et de scellement rejouent la 0.17.59 et la 0.17.62 et exigent les deux ;
  `verify` sans divergence, chaîne vérifiée.
- **R10, chaque surface visible a un scénario** : archtest lit les commandes Telegram, les
  outils natifs et les méthodes RPC dans le code, et ce que les scénarios rejouables jouent
  vraiment. Une surface nouvelle sans scénario fait échouer
  `every_visible_surface_has_a_scenario` ; ce qui manque au départ est inscrit dans
  `budget.toml` `[scenarios].missing` (213 sur 219), liste qui ne fait que rétrécir.
- **R11, dans le même lot** : `scripts/check-budget.sh` refuse une plage qui touche un
  catalogue de surfaces sans toucher `crates/penelope-evals/scenarios/`, sauf trailer
  `Sans-scénario: <raison>`.

#### Les méthodes RPC rejouées par des scénarios (#208, critère 7)

- **Étape `rpc` des scénarios** : une méthode appelée comme la socket locale la sert
  (`chat.stream` et `tail` compris), les tours qu'elle met en file joués pendant
  qu'elle attend, la réponse normalisée dans le monde attendu ; `bind` et `$nom.chemin`
  enchaînent les appels, `pick`, `mask` et `lines` écartent ce qui dépend de la
  machine, `error = true` attend un refus. `[[observe]]` relève une table après le run,
  `[[mcp_servers]]` branche le vrai superviseur MCP sur un connecteur de test.
- **Douze scénarios par famille** (sessions, configuration et modèles, approbations,
  planifications, workflows, mémoire, vault et accueil, conversation, MCP et import
  Hermes, skills, exploitation, arrêt) : 104 méthodes sur 108 exercées et assertées sur
  le monde après. Restent `doctor`, `mcp.auth`, `skill.install` et `upgrade`, qui
  demandent la machine ou le réseau réels.
- La version du workspace est normalisée dans les attendus : un bump n'en réécrit
  aucun.

#### Scénarios des outils natifs (#208, critère 7)

- **Chaque outil natif a un scénario rejouable sans clé** : dix-sept scénarios, un par
  famille (fichiers et shell, mémoire, skills, soi, garde http, workflows et runs,
  historique et résumés, question, planification, canal, git, jobs, sous-agent, images).
  Chacun asserte l'effet dans le monde : fichier corrigé, carte demandée, préférence
  retenue puis oubliée, rappel créé puis supprimé, commit refusé par un crochet, job
  annulé, run annulé, image envoyée. `[scenarios].missing` ne liste plus aucun outil.
- **Le moteur de scénarios** branche l'orchestrateur à chaque vie, offre un canal simulé
  (`messenger = true`, envois relevés en lignes `sent`), laisse le script citer un
  identifiant créé pendant le run (`{{id:<préfixe>:<n>}}`, échec clair s'il manque), et
  normalise les durées de `shell_exec`, les ULID à préfixe court, le marqueur du juge des
  commandes et le fichier de notes de session.

#### Les commandes Telegram ont leurs scénarios rejouables (#208, critère 7)

- **Étape `telegram`** des scénarios : une commande, un message ou un clic du
  propriétaire passe par la vraie passerelle sur un transport simulé ; les écrans
  envoyés (texte, boutons), les réactions et les tours joués entrent dans les attendus.
  Les jetons de boutons deviennent `{{action}}`, et un scénario peut masquer un texte
  propre à l'hôte (`masks`).
- **Sept scénarios** couvrent les 46 commandes qui n'en avaient pas : système,
  sessions, réglages (épinglage vérifié sur l'appel suivant), approbations (carte, clic,
  reprise, règle), mémoire (retenir, retrouver, oublier), workflows, extensions.
  `[scenarios].missing` ne contient plus aucune commande.

#### Les dernières méthodes RPC rejouées par des scénarios (#208, critère 7)

- **Faux serveur HTTP local des scénarios** (`[[http]]`) : ce qu'une méthode va chercher
  sur le réseau lui est servi depuis 127.0.0.1, les requêtes reçues relevées dans le
  monde ; l'étape `open` joue le navigateur du propriétaire, `without` retire d'une
  réponse ce qui décrit l'hôte.
- `doctor`, `mcp.auth` (parcours OAuth complet : découverte, enregistrement, PKCE,
  échange du code), `upgrade` (« à jour » et « mise à jour disponible » contre une
  source locale, rien de remplacé) et `skill.install` (dépôt servi en local, skill
  posée) ont leur scénario : plus aucune surface RPC sans scénario.
- **`penelope upgrade --check` marche sous Linux** : la vérification dit la dernière
  version sans exiger l'archive de l'OS, qui n'est cherchée qu'à l'installation.
- **`skills.archive_base_url`** : l'origine des archives de `penelope skill install`
  (défaut `https://codeload.github.com`), HTTPS ou boucle locale seulement ; un miroir
  devient possible.

#### Scénario du diagnostic stable en CI (#208)

Le scénario `rpc-diagnostic` compare une liste explicite des contrôles de `doctor` propres
à Pénélope (nouveau filtre `only` de l'étape `rpc`) au lieu de retirer ce qui décrit
l'hôte : le contrôle `voice`, qui cherche `ffmpeg`, faisait échouer la CI de `v1` sur les
runners qui ne l'ont pas.

#### La couverture du socle au niveau de main, et ses plafonds (#208, critère 7, R9)

La couverture des crates socle de v1 semblait avoir baissé depuis le point de fourche
(86,6 % contre 88,3 % pour le workspace). C'était surtout un effet de mesure : R1 a sorti
les tests inline vers des fichiers `tests.rs`, que `cargo-llvm-cov` ne compte pas, et ces
lignes couvertes ont quitté le dénominateur. Le reste venait de code découpé ou descendu
sans ses tests. Des tests de comportement comblent l'écart crate par crate : fournisseurs
OpenAI-compatibles contre un faux serveur, recherche hybride MCP, chaque refus de la
validation de configuration et de workflow, écarts de `history verify`, index FTS5
irréparable. Le critère compte les lignes de produit non couvertes par crate, qui ne
dépendent pas de l'endroit où vivent les tests : `budget.toml` porte le relevé de main
(`[coverage.main]`) et un plafond par crate qui ne monte jamais (`[coverage.uncovered]`).
`scripts/coverage-check.sh` mesure et compare ; `switch-check.sh` l'appelle pour le
critère 7.

#### Couverture des crates sorties du daemon (#208, critère 7)

- Les crates extraites du daemon repassent au-dessus du niveau du daemon de `main`
  (86,3 %) : passerelle Telegram 87,9 %, ops 87,0 %, orchestrateur 87,4 %, hôte MCP
  89,1 %, rêve 87,8 % ; le workspace passe de 86,6 % à 89,2 % (88,3 % sur `main`).
- La baisse venait du dénominateur : les tests en ligne de `main` comptaient comme lignes
  couvertes, rangés dans `tests/` ils ne comptent plus. Les tests ajoutés vivent tous dans
  des fichiers de tests.
- Cent vingt-six tests, sans changement de comportement : écrans cliquables de Telegram,
  démarrage de la passerelle, contrôles de `doctor`, connexion Codex, sauvegardes,
  contrôle des runs, attentes, OAuth local, contradictions de la mémoire.
- Quatre défauts relevés et consignés dans `design/v1/notes/c-extraites.md`, dont
  « Ignorer » une contradiction depuis Telegram qui répond « Déjà tranché » sans écarter
  le candidat.

### 1.0.0-alpha.17

**Le journal est la seule source de la conversation** (décision 0017) : plus aucune
écriture de l'historique sans son événement, la clé `history.source` est retirée (une
ancienne configuration qui la porte se charge avec un avertissement), et une règle
d'architecture interdit d'écrire dans les tables de cache hors de `penelope-context`. Un
`/rewind` qui remonte dans l'historique scellé d'une ancienne session masque les lignes au
lieu de les effacer, et le journal reste cohérent. C'est la version candidate à la bascule
vers `main`.

#### Journal : la seule source de la conversation (#208, T16, T19)

- **Plus aucune écriture de la conversation sans son événement** : messages, contextes
  figés, résumés, fork et retour arrière entrent au journal d'abord, et les tables
  `messages`, `message_context`, `lcm_nodes`, `prompt_snapshots` n'en sont que les
  caches, écrits par le moteur de contexte seul (un test d'architecture l'interdit
  ailleurs). Un `/fork` et l'archive d'un `/rewind` sont refaits depuis le journal, lignes
  scellées comprises.
- **La clé `history.source` est retirée** : la conversation se relit toujours depuis le
  journal. Un fichier de configuration qui la porte encore se charge, avec un
  avertissement ; la ligne peut être effacée.
- Les clés de travail `turn.recorded.*` et `prompt.prefix.*` disparaissent : le message
  d'un tour déjà écrit et le préfixe retenu se lisent dans le journal. La rétention efface
  celles qui restent. Un projet fixé à la main entre au journal (`session.project`).
- Décision [0017](decisions/0017-journal-source-unique.md) : le journal d'événements est
  la source unique de la conversation.

#### Journal : un retour arrière dans l'historique d'avant la mise à jour (#208)

- **Un `/rewind` sur une ancienne session ne casse plus sa lecture** : revenir de
  quelques échanges juste après la mise à jour, avant tout message nouveau, retirait des
  messages que le scellement de l'historique compte ; la session se relisait alors dans
  ses caches, avec une erreur au journal, et `penelope history verify` la signalait. Les
  messages scellés défaits restent en base, masqués : la conversation vue par le modèle
  ne change pas, l'empreinte du scellement se vérifie de nouveau, et l'archive du retour
  arrière garde ce qu'elle gardait.

#### Corrections d'intégration (#208)

- Les lignes masquées par un rewind (`sealed = 2`) sont ignorées aussi par le titre de
  repli d'une session, la numérotation de `self_status` et l'audit du cache.
- Le Trousseau : `security` reçoit une entrée vide pour lire et effacer un item ; un test
  bloquait indéfiniment quand l'entrée standard restait ouverte.

### 1.0.0-alpha.16

**Le juge d'approbation (#203)** : la mesure préalable sur l'instance réelle (112 cartes sans
motif en 30 jours, 26 par semaine, 111 commandes distinctes, 96 % de « oui ») a donné go.
Par défaut (`approval.judge = "explain"`), un modèle auxiliaire traité comme hostile décrit
sur la carte ce que fait réellement une ligne composée et propose « Toujours pour ces
pouvoirs » ; il n'autorise rien seul. Et le premier test de la V1 sur une copie des données
réelles a trouvé un défaut du scellement, corrigé : `history verify` passe de 21 divergences
à 0 sur la copie (69 sessions, 8 793 nœuds).

#### Juge d'approbation (#203, #208, T22 et T23)

- Une ligne `shell_exec` sans motif possible (`;`, `||`, `$(…)`, redirection…) n'est
  plus une carte muette : un modèle auxiliaire (rôle `approval_judge`, alias `fast`)
  dit ce qu'elle fait réellement (« lecture sur `tmp` », « réseau vers
  `api.github.com` ») et donne un avis. Il est appelé seulement sous les planchers :
  politique `Ask`, classe non destructive, aucune règle du propriétaire qui refuse une
  famille de la ligne.
- `approval.judge = "explain"` (défaut) : la carte est enrichie et propose « ♾️ Toujours
  pour ces pouvoirs », une règle dérivée des pouvoirs reconnus et non de la forme de la
  ligne. `auto_read` laisse en plus passer sans carte une lecture pure dans le
  workspace. `off` : la carte d'avant.
- Le texte jugé est traité comme hostile (secrets masqués, commentaires retirés, bloc
  délimité, aucun outil) ; modèle absent, délai de 10 s, sortie hors schéma : la carte
  d'avant, sans message. `rm`, `sudo`, `curl … | sh` et un avis `dangereux` ne sont
  jamais automatisés.
- Événement `approval.judged` ; usage compté sous `approval_judge` ; `/policies` et
  `penelope policies` disent d'une règle qu'elle est née d'un jugement ; `penelope
  doctor` donne le mode et la part des cartes jugées sur sept jours. `config_set` sur
  `approval.*` demande deux confirmations.

#### Journal : les résumés scellés vérifient (#208)

- `penelope history verify` ne signale plus « jetons, ancres » sur chaque session scellée
  qui porte un résumé actif : la relecture du préfixe scellé rend `tokens_src` et les
  ancres du nœud. L'empreinte des `conv.import` existants est inchangée ; une base déjà
  scellée vérifie sans rien refaire.
- Une compaction qui prolonge un résumé scellé compte sa source héritée.
- Le fork d'une session scellée garde ses lignes scellées : `verify` les apparie et
  `reindex` accepte de refondre la fille.

### 1.0.0-alpha.15

Quatorzième vague de la V1, la clôture du code : les réexports de transition du daemon
disparaissent (chaque consommateur nomme la crate d'origine), et presque tous les fichiers
source passent sous 800 lignes, tests en fichiers frères (cible de sortie de la V1). Aucun
changement de comportement. Restent au-dessus de 800 : `engine.rs` (1 091) et
`supervisor.rs` (930) du daemon, dont le découpage demande de sortir le moteur de tours de
`impl Daemon` (T33, après V1).

#### Le daemon ne réexporte plus rien (#208, T30)

- Les réexports de transition posés pendant le découpage (T21 à T29) disparaissent :
  `penelope_daemon` n'exporte plus que ses modules propres, `Daemon` et `VERSION`. La
  passerelle Telegram, les évaluations, la CLI, les tests et l'exemple du daemon nomment
  la crate où vit le code (`penelope_app::services::Services`,
  `penelope_orchestrator::workflow::start_run`, `penelope_ops::session_ops`…).
- Les enveloppes `&Arc<Daemon>` de `workflow`, `scheduler` et `dream` sont retirées :
  un seul adaptateur, `workflow::context_of`, dérive du daemon le contexte de
  l'orchestrateur. Le module `scheduler` du daemon disparaît.
- `penelope-cli/src/commands.rs` passe de 2 128 à 225 lignes en six modules
  (`cli`, `route`, `offline`, `interactive`, `restore`, `upgrade`) ;
  `penelope-daemon/src/tool_jobs.rs` de 1 135 à 345, ses tests à côté. Les deux sortent
  de la liste de référence du gel.
- Aucun changement de comportement.

#### Plafonds : les crates socle sous 800 lignes par fichier (#208, T32)

- `penelope-kernel`, `penelope-llm`, `penelope-tools`, `penelope-hitl`, `penelope-store` :
  plus aucun fichier au-dessus de 800 lignes (charte V1 §3.4). Déplacements seuls, tests
  en fichiers frères, chemins publics réexportés ; aucun changement de comportement.
- Sept fichiers sortent de la liste de référence du gel (`config.rs`, `turn.rs`,
  `provider.rs`, `codex.rs`, `spec.rs`, `policy.rs`, `penelope-store/src/lib.rs`) ; le
  catalogue d'outils perd son `allow(clippy::too_many_lines)`.

#### Plafonds : les autres crates sous 800 lignes par fichier (#208, T32)

Vingt-cinq fichiers de `penelope-memory`, `penelope-mcp`, `penelope-context`,
`penelope-workflow`, `penelope-platform`, `penelope-telegram`, `penelope-dream`,
`penelope-executor`, `penelope-mcp-host`, `penelope-gateway-telegram` et `penelope-ops`
passent sous 800 lignes (charte §3.4) : tests en fichiers frères et, pour les plus gros,
une responsabilité sortie en module enfant (recherche de l'index mémoire, transport stdio,
recherche du registre MCP, recherche de l'historique). Déplacements seuls, aucun chemin
public ne change. Seize fichiers sortent de la liste de référence du gel.

#### Archtest sous 800 lignes (#208, T32)

Les tests de `penelope-archtest/src/lib.rs` sortent dans `tests.rs` : 912 → 578 lignes,
mêmes 69 tests. Le `.gitignore`, qui ignorait tout chemin nommé `spec`, suit désormais
`crates/penelope-tools/src/spec/`.

### 1.0.0-alpha.14

Treizième vague de la V1 : `penelope approvals stats` mesure, en lecture seule, si le juge
d'approbation (#203) vaudrait la peine d'être construit ; l'API de la boucle est nettoyée
et la couture du PTC posée (décision 0016) ; `docs/architecture.md` et les décisions 0013
et 0014 décrivent le code tel qu'il est.

#### Mesure avant le juge d'approbation (#208, #203, T21)

- `penelope approvals stats [--days 30] [--json]` compte, en lecture seule et sans daemon,
  les cartes `shell_exec` pour lesquelles « Toujours » n'écrit aucune règle, celles que le
  juge de #203 verrait, les commandes distinctes, les dix plus fréquentes (tronquées,
  secrets masqués, hachées) et la part de « oui », avec un verdict go/no-go pour T22.
- La base est ouverte en `SQLITE_OPEN_READ_ONLY` et `query_only` : les tests prouvent
  qu'elle ne change pas, daemon lancé ou arrêté.
- `docs/install-headless.md` : « Mesurer avant d'activer le juge », avec les seuils motivés.

#### Boucle : couture PTC, API réduite, cache audit sans port (#208, T24, T25, T27)

- **Couture PTC** (décision [0016](decisions/0016-ptc-hors-v1.md)) : `run_code` reste hors
  V1. Chaque appel porte son `CallContext { call_id, parent, root }` dans le pipeline ; un
  appel imbriqué dont la politique demanderait une approbation est refusé sans carte, car
  une approbation suspend le tour, pas un programme en vol.
- **API de la boucle** : `TurnRequest`, `AgentLoop::run` et l'alias
  `resume_after_approval` sont retirés ; un tour se lance par `TurnSpec` et une
  `Conversation`, une approbation se tranche par `decide_approval`.
- **Cache de prompt** : l'empreinte, le fournisseur collant et la cause d'un raté vivent
  dans `penelope_llm::cache` ; le dernier appel d'une session se lit dans le
  `BudgetLedger` (`previous_call`). Le port `CacheAudit` disparaît. Aucun changement
  visible : même requête, mêmes causes de raté.

#### Architecture documentée, décisions 0013 et 0014 (#208, T31)

- Nouveau guide `docs/architecture.md` : les crates et leurs couches, les ports de
  `penelope-app` et qui les implémente, la frontière canal, le journal comme source de
  lecture, les règles d'architecture et les valeurs du gel, ce qui reste avant la
  bascule. Pénélope le lit aussi, embarqué dans son binaire.
- Décision [0013](decisions/0013-decoupage-du-daemon.md) : le daemon découpé en crates, la
  passerelle Telegram au-dessus de lui.
- Décision [0014](decisions/0014-boucle-pipeline.md) : la boucle d'agent est un pipeline
  d'étapes typées.

### 1.0.0-alpha.13

Douzième vague de la V1 : **le cœur ne nomme plus le canal** (`penelope-app`, le daemon et
l'exécuteur ne dépendent plus de `penelope-telegram` ; les mentions du canal dans le cœur
passent de 166 à 74), la boucle écrit ses tentatives par un port et ne voit plus aucun type
du moteur de contexte, et les jobs d'outils tiennent tous les critères de la
spécification : un redémarrage pendant un job ne pose plus de carte d'effet incertain.
Aucun texte ne change sur Telegram ; hors Telegram, « Telegram non configuré » devient
« canal (non configuré) », et `self_status` rend `channel_commands` au lieu de
`telegram_commands`.

#### Frontière canal : le cœur ne nomme plus Telegram (#208, T36)

- Les gabarits de cartes et les jetons de boutons quittent `Services` pour la
  passerelle ; le cœur lit le texte d'un gabarit, le catalogue que valident les
  workflows, les liens profonds et la liste des commandes par un port `Cards`.
- La carte de rafale, le nom des conversations où livrent les planifications, le
  contrôle des conversations autorisées et le formulaire d'une élicitation MCP sont
  décidés par la passerelle, derrière `ChannelDelivery` et `OwnerChannel`.
- `penelope-app`, `penelope-executor` et `penelope-daemon` ne dépendent plus de
  `penelope-telegram` (règles d'architecture) ; les mentions du canal dans le cœur
  passent de 166 à 74.
- Aucun texte ne change sur Telegram. Sans canal, les messages disent « canal » au lieu
  de « Telegram ».

#### Tentatives par un port, boucle coupée du moteur de contexte (#208, T15, T26)

- **Une réponse vide est épinglée à sa requête** : sa tentative (`conv.attempt`, cause
  `empty_answer`) porte le `llm_request_id` de l'appel qui l'a rendue, comme les autres
  causes ; l'audit retrouve la requête exacte au lieu de la recalculer.
- La boucle remet ses tentatives au port `AttemptSink` ; le journal les écrit comme avant.
  La table `turn_attempts` prévue n'est pas créée : le journal la remplace.
- La boucle d'agent ne voit plus aucun type du moteur de contexte, même par les ports : le
  vocabulaire du journal qu'elle écrit (bornes de tour, provenance, tentatives, tuiles du
  préfixe) vit dans le noyau. Une règle d'architecture le vérifie.
- Les événements de la boucle sont nommés par un type, et `docs/runtime-events.md` décrit
  désormais `turn.merged`, `turn.empty_answer`, `turn.loop_aborted`, `tool.result`,
  `llm.retried`, `llm.fallback_used` et `approval.decided`.

#### Jobs d'outils : écarts de T17 à T20 comblés (#208)

- Un redémarrage pendant un job d'outil ne pose plus la carte « C'est fait / Relancer /
  Ignorer » : le job et son effet passent à `failed` avec la raison, et la conversation
  reçoit le résultat comme pour tout job fini. Aucune relance automatique, comme avant
  (décision 0012, révisée).
- Nouveaux tests de bout en bout : un sous-agent long lancé en job et interrompu par
  `/stop` (#57), le groupe de processus d'un job entièrement tué par `/stop`, les
  plafonds par défaut (3 par conversation, 10 en tout) refusés avec leur texte.

### 1.0.0-alpha.12

Onzième vague de la V1 : **un message qui arrive pendant un lot d'outils est pris en
compte proprement** (l'outil en cours finit, les autres ne sont pas lancés, le modèle est
rappelé une fois) et `/stop` pendant des outils laisse une note au tour suivant ; les
workflows et la planification sortent du daemon (`penelope-orchestrator`), ainsi que la
purge et les opérations de session (`penelope-ops`). Toutes les crates du découpage sont
désormais sorties : le daemon passe de 22 863 à 15 109 lignes (86 462 au plus haut).

#### Boucle d'agent : steering explicite (#208, T12 à T14)

- Un message arrivé pendant un tour est réclamé par la boucle à des points nommés
  (`Inbox`, avant chaque appel au modèle et entre deux appels d'outils) ; lire la
  conversation n'absorbe plus rien.
- Un message arrivé pendant un lot d'outils n'attend plus la fin du lot : l'appel en
  cours finit, les suivants reçoivent « Non exécuté : nouveau message du propriétaire. »,
  et le modèle repart avec le message.
- `/stop` pendant un lot donne « Non exécuté : arrêté par le propriétaire. » aux appels
  non démarrés ; le tour suivant sait que le précédent a été interrompu, sans toucher au
  préfixe du prompt.
- Nouveau scénario rejouable `message-pendant-un-lot`.

#### Orchestrateur : crate `penelope-orchestrator` (#208, T27 et T11)

- Le moteur de workflows et l'ordonnanceur quittent le daemon pour la crate
  `penelope-orchestrator`, au-dessus de la boucle d'agent, de l'exécuteur, de la
  conversation et du rêve ; une règle d'architecture lui interdit le daemon, la
  passerelle et le canal, qu'il n'atteint que par les ports de `penelope-app`.
- Ils reçoivent un contexte (services, providers, état des runs, services de la boucle)
  au lieu du daemon ; les étapes `agent` et les sous-agents appellent la boucle
  directement. Un test vérifie qu'un sous-agent qui demande une approbation échoue au
  lieu d'attendre.
- `penelope-daemon` passe de 22 863 à 17 076 lignes. Aucun comportement visible ne
  change.

#### `penelope-ops` complète : purge et sessions, ordre de `doctor` rétabli (#208, T28)

- `purge` (purge d'une session, rétention, caviardage de la file sortante) et
  `session_ops` (fork, retour arrière, export, reconstruction) quittent le daemon pour
  `penelope-ops` ; le daemon les réexporte sous leurs anciens chemins. Leurs tests
  n'ouvrent plus de daemon.
- `penelope doctor` retrouve l'ordre de la 1.0.0-alpha.7 : stabilité du prompt,
  historique et jobs d'outils juste après la rétention, et non plus en fin de liste.
  Un test compare les identifiants.
- La règle HTTPS des adresses (OAuth MCP, téléchargement des releases) n'a plus qu'une
  copie, dans `penelope_app::helpers::check_endpoint`.
- `penelope-daemon` passe de 22 863 à 20 831 lignes.

#### Doctor : le test d'ordre ne dépend plus de la machine (#208)

Le test qui fige l'ordre de `penelope doctor` compare les contrôles de référence sans
interdire qu'un contrôle propre à la machine (`machine.missing`, `machine.gh`) s'intercale :
il échouait sur les runners de la CI.

### 1.0.0-alpha.11

Dixième vague de la V1 : trois crates du cœur sortent du daemon (la conversation et la
compaction, l'exécuteur des outils natifs, la consolidation nocturne entière), et trois
critères d'acceptation prouvent, à chaque appel des scénarios, que le modèle voit
exactement ce que le journal contient. Le daemon passe de 38 177 à 22 863 lignes. Aucun
changement de comportement en production.

#### Conversation : crate `penelope-conversation` (#208, T23)

- La conversation d'une session, la compaction de fond et son état, les titres de
  session et l'alerte de budget quittent le daemon pour la crate
  `penelope-conversation`, au-dessus de `penelope-app` et de `penelope-vault` ; une
  règle d'architecture lui interdit le daemon, la boucle d'agent et le canal.
- La compaction ne reçoit plus le daemon mais son contexte (services, providers, bus
  des tours, état) ; l'alias épinglé d'une session se lit dans `penelope-app`.
- `penelope-daemon` passe de 38 177 à 35 241 lignes. Aucun comportement visible ne
  change.

#### Exécuteur des outils natifs : crate `penelope-executor` (#208, T24)

- Les outils natifs, `self_status`, la documentation embarquée, la vision, les images,
  la voix, les outils à la demande et le magasin des jobs d'outils quittent le daemon
  pour la crate `penelope-executor`, qui ne dépend ni de la boucle d'agent ni de
  l'orchestrateur ; une règle d'architecture le vérifie.
- La planification (`schedule_*`) passe par le port `Orchestrator`, et ce que
  `self_status` lit du processus (mémoire, Codex, contexte) par le port `Admin`.
- `penelope-daemon` passe de 38 177 à 31 486 lignes. Aucun comportement visible ne
  change.

#### Crate `penelope-dream` : le rêve nocturne hors du daemon (#208, T26)

La consolidation nocturne, le digest du matin et les crons qui les déclenchent quittent
le daemon pour la crate `penelope-dream`, qui ne dépend pas de lui : ils reçoivent un
contexte (services, providers, embeddings), et le digest obtient ce qu'il lit des
planifications et du compactage par un port. Aucun comportement ne change ; les anciens
chemins restent réexportés (épopée #208, lot J, T26).

#### Journal d'événements : critères d'acceptation (#208, T22)

- **Ce que le modèle lit est journalisé, vérifié à chaque appel** : à la fin de chaque
  scénario enregistré, chaque requête reçue par le modèle est comparée, octet pour
  octet, à la conversation repliée depuis le journal juste avant sa réponse (critère
  CA 4.5).
- **Rien ne se réécrit au milieu d'un tour** : entre deux appels d'un même tour, le
  journal n'admet que le niveau 1 d'un résultat pas encore envoyé et le résumé d'un
  dépassement prouvé (CA 5.5). La refonte des caches depuis le journal redonne tout à
  l'identique (CA 4.6).
- Nouveau scénario `outils-niveau-1-et-compaction` : un tour avec lecture d'un gros
  fichier, niveau 1 et compaction d'urgence. 78 critères d'acceptation.

### 1.0.0-alpha.10

Neuvième vague de la V1, courte : la crate `penelope-dream` naît avec l'accueil et
l'ingestion, et le digest du matin reçoit ses entrées en données (`DigestInputs`). La
consolidation nocturne (`dream/`) reste au daemon pour la vague suivante. Le daemon passe
à 38 177 lignes.

#### Crate `penelope-dream` : accueil et ingestion hors du daemon (#208, T26)

L'entretien d'accueil et l'ingestion de documents quittent le daemon pour la crate
`penelope-dream`, qui ne dépend pas de lui : l'ingestion reçoit un contexte (services,
providers, embeddings) au lieu du daemon entier. Le digest du matin reçoit en données ce
qu'il lisait des planifications et du compactage, première étape de la descente du rêve
nocturne. Aucun comportement ne change ; les anciens chemins restent réexportés (épopée
#208, lot J, T26).

### 1.0.0-alpha.9

Huitième vague de la V1 : `penelope purge` prévient avant d'agir quand des forks vont
perdre leur début (arbitrage 3 du propriétaire), et la boucle d'agent sort du daemon dans
la crate `penelope-agent`, qui ne dépend ni du contexte, ni de la mémoire, ni de Telegram.
Le daemon passe à 39 727 lignes.

#### Purge : les forks sont prévenus avant (#208, arbitrage 3)

`penelope session purge` et `/purge` disent, avant de demander confirmation, quelles
sessions nées d'un fork perdront leur début (« Cette session a deux forks, ils perdront
leur début : … »). Sans terminal pour répondre, la commande refuse sans `--yes` au lieu
de ne rien faire en silence. Nouvelle méthode RPC `session.purge_preview`, lecture seule.

#### Boucle d'agent : crate `penelope-agent` (#208, T10)

- La boucle d'agent et le pipeline d'outils quittent le daemon pour la crate
  `penelope-agent`, qui ne dépend ni du moteur de contexte, ni de la mémoire, ni du
  canal ; une règle d'architecture le vérifie.
- Les charges du journal qu'écrit la boucle passent par `penelope-app`, inchangées.
- Aucun comportement visible ne change.

### 1.0.0-alpha.8

Septième vague de la V1 : la lecture du journal devient incrémentale (une session longue
ne ralentit plus chaque requête), `audit show` et l'export lisent le journal, la purge
emporte le journal et nomme les forks qui perdent leur début, et deux blocs sortent encore
du daemon : les opérations (`penelope-ops`) et les dépendances de la boucle d'agent,
désormais derrière des ports. Le daemon passe à 46 009 lignes. Changement visible : dans
`penelope doctor`, les contrôles MCP, stabilité du prompt, jobs d'outils et historique
apparaissent en fin de liste.

#### Journal d'événements : lecture incrémentale, audit exact, purge (#208, T15, T17)

- **Lecture incrémentale** : une requête ne replie plus tout le journal de la session et
  de ses ancêtres, seulement les événements arrivés depuis la précédente (8 ms au lieu de
  115 ms pour une session de 2 000 messages en compilation de test). Une purge fait tout
  relire.
- **`penelope audit show` exact après une compaction** : la requête d'un tour passé est
  repliée depuis le journal jusqu'à l'appel (résumés de l'époque, messages résumés depuis
  en clair) au lieu d'être relue dans les lignes d'aujourd'hui.
- **Export** : le préfixe scellé est marqué (`sealed`) et la conversation telle que le
  modèle la voit suit en lignes `surface`.
- **Purge** : le rapport nomme les sessions nées d'un fork de la session purgée, qui
  perdent le préfixe hérité ; les prompts système journalisés par la session partent
  avec elle. **Rétention** : le texte partiel des tentatives d'appel (`conv.attempt`)
  est purgé après `retention.days`, la chaîne d'audit reste vérifiable.

#### Crate `penelope-ops` : l'exploitation hors du daemon (#208, T28)

- Nouvelle crate `penelope-ops`, entre `penelope-app` et `penelope-vault` d'un côté et
  le daemon de l'autre : diagnostic (`doctor`), mise à jour et retour arrière du binaire,
  sauvegarde, import d'une instance Hermes, connexion et quota de l'abonnement Codex,
  installation de skills tierces et de leurs dépendances.
- La crate ne connaît ni le daemon ni l'hôte MCP : `penelope-archtest` le vérifie. Les
  contrôles de `doctor` qui lisent le daemon (stabilité du prompt, journal, jobs
  d'outils) ou l'hôte MCP (serveurs, bac à sable) restent au daemon, qui les ajoute à la
  méthode `doctor` ; dans la sortie, ils arrivent après les autres contrôles.
- `upgrade`, `hermes` et `codex_auth` sont découpés sous 800 lignes et quittent la liste
  des fichiers trop longs ; les tests de la crate n'ouvrent pas de daemon.
- La CLI importe `doctor::render` et `upgrade` de la crate ; le daemon réexporte tout sous
  les anciens chemins. `penelope-daemon` passe de 53 836 à 45 232 lignes. `purge` et
  `session_ops` suivront.

#### Boucle d'agent : ports (#208, T09)

- La boucle ne reçoit plus tous les services du daemon mais `AgentServices` : les
  registres qu'elle touche et cinq ports (mode d'approbation d'une session, nature d'une
  session, instantanés du prompt, dernier appel pour le cache, jobs d'outils).
- Plus aucun chemin du daemon dans `agent/` : le répertoire est prêt à devenir la
  crate `penelope-agent` (T10). Les tests de la boucle tournent sur une base en
  mémoire, sans daemon.
- Le formatage des montants (`usd`) descend dans `penelope-kernel`.
- Aucun comportement visible ne change.

### 1.0.0-alpha.7

Sixième vague de la V1 : **la conversation se relit depuis le journal d'événements**
(`history.source = journal`, nouveau défaut ; `tables` reste disponible), avec des
requêtes identiques octet pour octet à celles d'avant, et trois crates sortent du daemon :
le vault, l'hôte MCP et la passerelle Telegram, qui passe au-dessus du daemon. Le daemon
passe de 82 637 à 53 836 lignes. Point connu : chaque requête replie tout le journal de la
session ; la lecture incrémentale est la prochaine tâche du journal.

#### Journal d'événements : la conversation se relit depuis le journal (#208, T14)

- **Nouvelle clé `history.source`** (`journal` par défaut, `tables` pour revenir à la
  lecture d'avant) : chaque requête relit la conversation en pliant le journal
  d'événements de la session (préfixe scellé, mère d'un fork compris) au lieu des
  tables `messages`. Une session que le journal ne sait pas redonner se lit dans les
  tables.
- **Aucune requête ne change** : les seize scénarios enregistrés envoient les mêmes
  requêtes, octet pour octet, sous les deux sources ; en compilation de test, le mode
  `tables` compare chaque lecture à celle du journal et échoue à la première différence.
- Le journal garde désormais l'ordre exact des arguments d'appel et des blocs de
  raisonnement tels que le fournisseur les a envoyés, et le drapeau `eager` d'une
  réponse ; une fille de fork hérite des messages de sa mère sans leur contexte figé,
  comme avant ; l'instantané du prompt système est refait depuis le journal par
  `penelope history reindex`.

#### Crate `penelope-vault` : la mémoire en fichiers hors du daemon (#208, T22)

- Nouvelle crate `penelope-vault`, entre `penelope-app` et le daemon : vault et
  réindexation, wiki de concepts, inventaire, historique git, notes de travail, secrets
  mis de côté, embeddings, retour d'usage, sujet des sessions, découpage et audit de la
  mémoire, revue des tours, épisodes, instantanés mémoire et tuiles du prompt.
- Quatre dépendances circulaires coupées au passage : l'indexation d'une fiche source,
  le commit du vault, la mesure du budget Cœur et la clé du préfixe stable descendent
  vers ce qui les utilise.
- Les tests de la crate n'ouvrent pas de daemon : une session et un provider factice
  suffisent. `penelope-archtest` interdit à la crate de dépendre du daemon ou du canal.
- Le daemon réexporte tout sous les anciens chemins ; `penelope-daemon` passe de
  82 637 à 76 508 lignes.

#### Crate `penelope-mcp-host` : superviseur MCP et OAuth hors du daemon (#208, T25)

- Nouvelle crate `penelope-mcp-host`, au-dessus de `penelope-app` et sous le daemon :
  le superviseur des serveurs de `mcp.d/`, son connecteur de processus et
  l'autorisation OAuth des serveurs HTTP. Elle ne dépend pas du daemon (règle
  d'archtest) ; `McpSupervisor` est `McpGateway` et `McpAdmin`.
- L'autorisation OAuth ne prend plus le daemon : ses services, et pour le serveur de
  retour local un contexte (canal du propriétaire, administration MCP, supervision).
- Le daemon réexporte l'hôte sous `mcp` et `mcp_auth` : CLI, évaluations et tests
  inchangés. `penelope-daemon` passe de 82 637 à 78 275 lignes.

#### Passerelle Telegram en crate `penelope-gateway-telegram` (#208, T29)

- La passerelle Telegram (29 modules, 91 tests, le filet `telegram_e2e` et
  `ticket_to_deploy_e2e`) quitte `penelope-daemon` pour une crate au-dessus de lui ; le
  daemon passe de 82 637 à 64 364 lignes et n'a plus de module `telegram`.
- Le daemon ne la connaît que par ses ports : nouveau port `Gateway`
  (`penelope-app`), `Daemon::run(gateway)` au lieu d'une construction dans le
  superviseur. `penelope-cli` la compose ; archtest refuse toute autre crate qui en
  dépendrait (`GATEWAY_DEPENDENTS`).
- L'ordre de démarrage de l'issue #12 est conservé (propriétaire annoncé avant les
  serveurs MCP, passerelle démarrée après eux) et désormais testé.
- Aucun comportement visible ne change : commandes, cartes, journaux identiques.

### 1.0.0-alpha.6

Cinquième vague de la V1 : la première crate sort du daemon (`penelope-app`, sur laquelle
les suivantes s'appuieront), et le journal sait se vérifier et refaire ses caches. Les
tables restent la source de lecture ; `penelope history verify` et
`penelope history reindex` sont les deux commandes nouvelles.

#### Journal d'événements : vérification et projecteur (#208, T12, T13)

- **`penelope history verify [--session <id>]`** dérive chaque conversation de son
  journal (événements `conv.*`, préfixe d'avant le journal scellé, mère d'un fork) et la
  compare à ses tables : nombre et ordre des messages, contenu de chacun, drapeau de
  compaction, contextes figés, résumés actifs, empreinte du préfixe scellé. Rapport JSON ;
  code de sortie non nul dès la première divergence, qui nomme la session, le nœud et la
  ligne. L'archive d'un `/rewind` est vérifiée contre ce que la coupe a retiré. Méthode
  RPC `history.verify` ; `penelope doctor` vérifie les sessions de la semaine.
- **`penelope history reindex [--session <id>]`** efface les lignes de cache non scellées
  (messages et plein texte, contextes figés, résumés) et les réécrit depuis le journal,
  aux mêmes numéros ; une session que le journal ne sait pas refaire est laissée intacte
  et nommée. Méthode RPC `history.reindex`.
- **Les caches se rattrapent seuls** : à l'ouverture de chaque tour, ce qu'une écriture
  interrompue a laissé derrière le journal est refait depuis le filigrane
  (`projections_session`) ; un rattrapage en échec ne fait pas échouer le tour, il
  apparaît dans `doctor`. Une nouvelle version du pliage refond chaque session à son
  prochain tour.
- Corrigé : dans une session scellée, un message écrit après le scellement recevait une
  adresse de journal fausse (offset lu au mauvais endroit), et après un `/rewind` le
  message suivant héritait du contexte figé du message retiré.
- Les tables restent la source de lecture : aucune requête envoyée au modèle ne change.

#### Crate `penelope-app` : Services, ports et bus sous le daemon (#208, T21)

- Nouvelle crate `penelope-app`, sous le daemon, qui ne dépend que des crates métier
  (règle d'archtest) : `Services` et son assemblage, le bus des tours (`Origin`,
  `TurnOutcome`, `TurnEvent`), l'élicitation MCP, les boucles supervisées, les ports
  (`ProviderSource`, `McpAdmin`, `Messenger`, `McpGateway`, `Orchestrator`,
  `Conversation`, `Compactor`, `ToolExecutor`), les helpers sur `&Services` et les
  doubles de test ; `codex_scope`, `machine` et `media` avec eux.
- La skill livrée `wiki-markdown` suit `reload_skills` dans la nouvelle crate.
- Le daemon réexporte tout sous les anciens chemins : CLI, évaluations et tests
  inchangés. `penelope-daemon` passe de 86 462 à 82 409 lignes.
- `penelope-app` dépend encore de `penelope-telegram` (gabarits et actions de
  `Services`, lien profond, formulaire d'élicitation) jusqu'à T36.

#### Outillage : `make bump` suit le nombre de crates (#208)

`scripts/bump.sh` attendait seize lignes de version dans `Cargo.toml` ; avec
`penelope-app` il y en a dix-sept. Il réécrit maintenant toutes les occurrences de la
version courante et vérifie qu'aucune ne manque. Le plafond du crate daemon descend à
82 637 lignes.

### 1.0.0-alpha.5

Quatrième vague de la V1 : le journal d'événements reçoit tout ce qui change la
conversation (compaction, niveau 1, fork, retour arrière, tentatives), l'historique
d'avant le journal est scellé au premier démarrage, et les modules du daemon ne
reçoivent plus `Daemon` mais des ports. Les tables restent la source de lecture ; deux
comportements changent : le message d'un flux coupé cite le début gardé, et la consigne
de relance après une réponse vide n'accompagne plus que la requête qui suit.
**La migration 0021 scelle la base et supprime deux tables : une base passée en
1.0.0-alpha.5 ne se relit plus en 0.17.**

#### Journal d'événements, scellement de l'historique (#208, T11)

- **L'historique d'avant le journal est scellé au démarrage** : chaque session dont les
  messages n'ont pas d'événement reçoit un seul `conv.import`, qui porte le nombre de
  messages, de contextes figés, les nœuds de résumé actifs et l'empreinte sha256 de ce
  préfixe ; ses lignes sont marquées `sealed`. Aucun message n'est recopié dans le
  journal. L'étape est idempotente : le second démarrage ne scelle rien.
- La dérivation d'une session scellée (`derive`) repart de ce préfixe et redonne la
  projection d'avant, résumé actif compris ; les messages suivants viennent après.
- Migration 0021 : index des lignes à sceller ; les tables `projections_workflow` et
  `projections_approval`, jamais utilisées, sont supprimées.
- Le test de migration depuis une vraie base 0.17 vérifie maintenant le scellement.

#### Journal d'événements : compaction, niveau 1, fork et retour arrière (#208, T7, T8, T10, T18)

- **La compaction entre au journal** : un résumé publié est un `conv.summary` qui
  remplace la plage qu'il couvre (texte du nœud, ancres, résumé prolongé, modèle,
  déclencheur). Le nœud LCM cite son événement et la plage est marquée dans la même
  transaction que lui ; republier le même travail n'écrit rien de plus, et un arrêt
  entre l'événement et le nœud se répare depuis l'événement.
- **Le niveau 1 aussi** : un gros résultat d'outil parti en artefact est un
  `conv.tool_result` qui remplace ce seul nœud, avec l'artefact et son empreinte ; le
  nœud garde sa place.
- **Fork et retour arrière** : `/fork` écrit `conv.fork` en tête de la session fille
  (héritage par référence de toute la mère), `/rewind` écrit `conv.rewind` avant de
  couper. Les adresses d'une fille suivent son héritage (contexte figé, préfixe
  système, lignes copiées).
- **Flux runtime** : un consommateur ne reçoit un `conv.*` que s'il le nomme ou n'a pas
  de filtre, rédigé et borné à 64 Kio ; le catalogue des `conv.*` est dans
  `docs/runtime-events.md`.
- Les tables restent la source de lecture : aucune requête envoyée au modèle ne change.

#### Tentatives hors surface et reprise après crash (#208, T9, T20, #206)

- **Un flux coupé en cours d'écriture n'est plus perdu** : le début reçu est gardé dans
  le journal (`conv.attempt`, cause `stream_cut`), hors de l'historique ; le message au
  propriétaire le cite au lieu de parler d'un début « affiché ». Le tour suivant ne le
  renvoie pas au modèle.
- **Chaque appel sans réponse est relisible** : erreur avant le flux (`before_stream`),
  passage au modèle de repli (`fallback`), réponse vide relancée (`empty_answer`, avec
  la consigne de relance, l'usage et le coût déjà comptés : aucune seconde ligne
  d'usage). Dix tentatives gardées par tour au plus ; toutes sont dans
  `penelope logs --turn` (« tentative sans réponse » : modèle, cause, début du texte).
- La consigne de relance après une réponse vide n'accompagne plus que la requête qui
  suit : elle n'était auparavant retirée qu'en fin de tour.
- **Reprise après crash** : au démarrage, un tour que l'arrêt du processus a laissé
  ouvert est fermé `turn.finished {reason: interrupted}` ; le tour rejoué ouvre sa
  propre borne avec la tentative suivante et reprend l'appel resté sans résultat.

#### Ports du daemon : providers, supervision, canal, MCP (#208, T07 à T10)

- Nouveau module `ports` : `ProviderSource`, `Handle` (ex `DaemonHandle`), `Supervision`,
  `Slot` (branchement posé après le démarrage) et `McpAdmin`.
- Dix-huit modules (vault, concepts, embeddings, épisodes, revue, titres, vision, images,
  voix, purge, sauvegarde, accueil, sessions…) ne prennent plus `&Daemon` : 67 fonctions
  passent à `&Services` et aux ports.
- Plus aucun module hors de la colle ne lit `d.hooks` : canal, livraison, MCP et
  orchestrateur sont reçus en paramètre, par un `Slot` pour les boucles de fond, ou par
  l'état de la compaction et des workflows.
- `McpSupervisor` n'est plus nommé hors de `mcp/` et du superviseur : ses consommateurs
  passent par `McpAdmin`.
- Doubles de test partagés dans `testing` : `RecordingMessenger` remplace sept copies,
  `MockProviders` sert un `MockProvider` comme `ProviderSource`.
- Tests de six modules sortis dans `<module>/tests.rs` ; `hermes::yaml`, les gabarits de
  l'ordonnanceur et `context_view` en sous-modules. Occurrences de `Daemon` 254 → 148.

#### Gel : la liste de référence n'a plus de taille minimale (#208)

`the_budget_file_is_readable` exigeait trente fichiers en dépassement, ce qui empêchait
le cliquet de descendre sous ce nombre ; il vérifie désormais que chaque entrée dépasse
le plafond. Le plafond du crate daemon passe à 86 462 lignes (nouveaux modules `ports`,
`testing`, `history`, tests des lots) ; il redescendra avec l'extraction des crates.

### 1.0.0-alpha.4

Troisième vague de la V1 : les six plus gros fichiers du daemon découpés en modules, et
le journal d'événements écrit en double à côté des tables. La fusion de `main` 0.17.62
apporte le correctif SQLite (transactions `IMMEDIATE`, plus de « database is locked »
entre deux écrivains). Le seul changement visible est la double écriture : le journal
reçoit plus d'événements, et aucune requête envoyée au modèle ne change.

#### Passerelle Telegram en modules (épopée #208, lot G)

- `telegram.rs` (7 925 lignes) et `telegram/screens.rs` (2 437) deviennent `telegram/` :
  vingt-neuf modules, le plus gros à 614 lignes. Les deux fichiers sortent de la liste de
  référence du gel ; tous les chemins `crate::telegram::*` sont inchangés.
- Les 50 commandes `/…` et les 32 écrans ne sont plus deux `match` géants : une fonction
  par commande (`telegram/commands/`) et par écran (`telegram/screens/`), derrière un
  aiguillage court. Deux `#[allow(clippy::too_many_lines)]` disparaissent.
- Aucun comportement visible ne change : textes, boutons, cartes et ordre des envois sont
  ceux de la 1.0.0-alpha.3.

#### Consolidation nocturne découpée en modules (lot G)

`dream.rs` (3 457 lignes) devient le répertoire `dream/` : dix modules de 127 à 633 lignes
(passe et phases, candidats, contradictions, instantané du vault, appel du modèle, lots,
application au vault, ledger, digest, crons). Déplacement pur : aucun comportement ni aucun
chemin public ne change, et le fichier sort de la liste de référence du gel.

#### workflow.rs et executor.rs découpés en modules (lot G)

Les deux fichiers sortent de la liste de référence du gel : `workflow/` (onze modules,
le plus gros à 438 lignes) et `executor/` (treize modules, le plus gros à 520 lignes).
La table de dispatch des outils natifs (1 160 lignes) devient un aiguillage court vers
une fonction par famille d'outils ; son `allow(clippy::too_many_lines)` disparaît.
Déplacement pur, aucune signature publique changée, aucun comportement modifié.

#### Découpage de rpc.rs, mcp.rs et doctor.rs (lot G)

- `rpc.rs` devient `rpc/` : serveur, flux et méthodes rangées par domaine ; la table de
  dispatch de 1 190 lignes devient onze fonctions de moins de 200 lignes et un aiguillage
  sur le préfixe de la méthode.
- `mcp.rs` devient `mcp/` : connecteur, cycle de vie, appels, administration, passerelle,
  rendus.
- `doctor.rs` devient `doctor/` : contrôles rangés par famille (modèles, secrets, machine,
  mémoire, cohérence, MCP).
- Aucun comportement ne change : mêmes méthodes RPC, mêmes contrôles, mêmes tests.

#### Journal d'événements, double écriture (#208, T4, T5, T6)

- **Chaque tour est fermé** : `turn.finished` est écrit sur toutes les sorties de la
  boucle avec `reason` (`answered`, `awaiting_approval`, `cancelled`, `failed`,
  `budget_exceeded`, `loop_aborted`, `calls_exhausted`), y compris un tour tombé avant
  d'appeler le modèle. `turn.started` et `turn.finished` portent `turn_id`,
  `origin_turn`, `kind` et `attempt` ; leur forme vit dans `penelope_context::journal`.
  Un `turn.started` sans fin désigne désormais un arrêt du processus, et rien d'autre.
- **Double écriture de l'historique** : chaque message écrit dans `messages` l'est aussi
  dans le journal (`conv.user`, `conv.assistant`, `conv.tool_result`), l'événement
  d'abord, la ligne ensuite avec son `event_id` (migration 0020). La réponse du modèle
  porte son modèle, son usage, son coût et les empreintes du prompt. Un message de la
  file rejoué après un crash n'est ni réécrit ni rejournalisé.
- **Le prompt système et le contexte figé entrent au journal** : `conv.system` porte le
  texte entier du préfixe, une fois par changement (`first`, `cold`, `compaction`) ;
  `conv.context` le bloc volatil figé avec son message.
- Les tables restent la source de lecture : aucune requête envoyée au modèle ne change.
- Pas encore portés par les événements : `llm_request_id` et `projection.steps` de la
  réponse du modèle, `turn` et `step` du résultat d'outil.
- Les scénarios masquent `tokens_est` (`{{tokens}}`) quand l'objet cite la racine
  temporaire : sa longueur change d'une machine à l'autre, et le résultat d'outil
  désormais journalisé la contient.

#### Gel : la règle R5 ne compte que les modules de premier niveau du daemon (#208)

La liste blanche des modules du daemon ne lisait pas que `lib.rs` : chaque découpage en
sous-modules la faisait grossir. Elle ne compte plus que les `mod x;` de `lib.rs`.
Le plafond du crate daemon passe à 84 819 lignes (en-têtes des nouveaux modules et double
écriture) ; il redescendra avec l'extraction des crates.

### 1.0.0-alpha.3

Deuxième vague de la V1 : quatre lots développés en parallèle, chacun dans son worktree, et
la fusion de `main` 0.17.61 (jobs d'outils durables, #204). Les filets de la vague
précédente ont vu exactement ce que #204 changeait et rien d'autre (trois clés de
configuration, la méthode RPC `jobs`, `tool_jobs_lost` dans la reprise, quatre outils
`job_*` à la demande) : leurs attendus sont régénérés. Aucun comportement de production ne
change dans les lots eux-mêmes.

#### La branche v1 outillée : cliquet du budget en CI, fusion de main scriptée, critères de bascule vérifiés (#208, #209, #213)

Le cliquet de `budget.toml` n'était tenu qu'en local, la fusion de `main` dans `v1`
conflictait à chaque bump sur les seize lignes de version, et rien ne disait quand `v1`
pourrait devenir `main`. Le job `tests` de la CI lit tout l'historique et lance
`scripts/check-budget.sh` contre le commit d'avant (push) ou le point de fourche (pull
request) : une borne qui remonte sans `Dérogation-budget: #N` rend la CI rouge.
`scripts/sync-main.sh` fusionne `origin/main` dans `v1`, résout `Cargo.toml` et
`Cargo.lock` en gardant la `1.0.0-alpha.N` de v1 et les autres changements de main, et
ne commite que si `penelope-archtest` est vert (sinon il dit comment inscrire l'apport
de main avec le trailer) ; `--dry-run` montre les conflits sans rien toucher.
`scripts/switch-check.sh` vérifie les critères mesurables de la bascule (CI de v1,
budget sans dette, critères d'acceptation, fixture de migration, scénarios) et liste
ce qui manque. Le plancher de `tests/ca_matrix.rs` est désormais la liste figée
`[ca].required`, et `make bump` sur une `1.0.0-alpha.N` ne promet plus de release.

#### Une seule famille kv, et les helpers partagés sortent de leurs modules (T05, T06)

- `Services::kv_get`, `kv_set`, `kv_delete` remplacent `Daemon::kv_*` et
  `workflow::kv_get` / `kv_set`, qui dupliquaient la même requête ; 249 appels migrés,
  aucune clé renommée.
- Nouveau module `helpers` du daemon : clés kv du canal, `deep_link`, `seen_chats`,
  `vault_dir`, `local_now`, `owner_origin_of`, `round_usd`, `set_config_path`,
  `running_binary`, `is_source_build`, `last_model_key`, `step_done_key`. Six cycles de
  modules tombent (dream, compaction, selfknow, doctor, scheduler, session_project ne
  citent plus telegram, engine ni rpc).
- `deep_link`, `set_config_path` et l'origine du propriétaire prennent `&Services` ;
  `Services::publish_config` porte la publication de configuration.
- Gel : `helpers` est le seul module ajouté (dérogation #208) ; occurrences de `Daemon`
  261 → 254 ; telegram.rs, rpc.rs, workflow.rs, engine.rs, scheduler.rs, upgrade.rs et
  conversation.rs abaissés dans la liste de référence.

#### Journal d'événements, briques pures (#208, T1, T2, T3, T21)

- **`EventLog::append_in` et `append_with`** : un événement dans la transaction de
  l'appelant, ou un événement commité puis une seconde transaction (`after`) sur le même
  thread écrivain, sous le verrou d'ordre (#162), avant la diffusion. Une erreur de
  `after` laisse l'événement dans le journal et remonte. Les trois chemins d'écriture
  partagent la même insertion : une lecture en erreur ne forge jamais de maillon (#47).
- **Vocabulaire `conv.*`** (`penelope_context::journal`) : dix kinds (`conv.system`,
  `user`, `context`, `assistant`, `tool_result`, `attempt`, `summary`, `rewind`, `fork`,
  `import`), payloads typés, `"v": 1`, opération de surface (`append`, `replace`, `cut`,
  `inherit`, `seal`). Relecture stricte : un `v` futur, un kind inconnu non marqué
  `ignorable`, une opération qui ne va pas avec son kind sont refusés.
- **Pliage pur** (`penelope_context::derive`) : `derive(préfixe, événements) -> Surface`,
  sans base ; adresses `offset + seq` avec des trous ; résumé, niveau 1 (l'adresse reste),
  nouveau système, coupe, fork par référence récursif, préfixe V0 scellé, tentative dont
  la consigne de relance entre dans la requête suivante, note de fusion. Conversion en
  entrées (`compacted` = masqué par un résumé) et en requête, textes identiques à la
  projection V0. Un journal incohérent est une erreur ; seule une purge rend le pliage
  indulgent.
- **Numérotation à trous** : `SummaryJob` porte le nombre d'entrées de son lot et la fin
  du résumé qu'il prolonge ; `messages()` et les bornes montrées au résumeur ne se
  déduisent plus de `to - from + 1`. `numbering::uncovered` et `node_page` travaillent sur
  les adresses existantes.
- Rien n'est branché dans le daemon : la double écriture vient avec T5.

#### Boucle d'agent en modules (épopée #208, lot F : T02 à T06)

- `agent.rs` (2 513 lignes) devient `agent/` : douze modules, le plus gros à 571 lignes,
  tous les chemins `crate::agent::*` inchangés. Le fichier sort de la liste de référence
  du gel.
- La politique de nouvelles tentatives d'un appel au modèle est une table pure,
  `RetryPlan`, testée cas par cas ; `call_model` repasse sous 200 lignes.
- Avant chaque appel au modèle, quatre gardes nommées dans un ordre fixe : arrêt demandé,
  budget, plafond d'appels, palier de coût.
- Avant la politique, quatre gardes d'appel nommées : liste blanche, décision antérieure,
  garde de boucle, arguments ; les textes de refus sont typés (`Refusal`) et inchangés.
- La politique d'un appel dit quelle couche a tranché (`VerdictLayer`) ; ses huit raisons
  sont fixées par un test doré.
- Aucun comportement visible ne change : textes, cartes, événements et ordre des
  contrôles sont ceux de la 1.0.0-alpha.2.

### 1.0.0-alpha.2

Fin du lot A (gel de la dette) et fin du premier jalon du lot B (filets) sur `v1`. Aucun
comportement de production ne change : des tests changent de fichier, des lints et des
filets s'ajoutent.

#### Gel de la dette : tests inline sortis, lints de workspace, dépendance morte (#215, #211, #214)

- Les 269 tests inline des sept fichiers de plus de 3 000 lignes de `penelope-daemon`
  (`telegram.rs`, `dream.rs`, `agent.rs`, `workflow.rs`, `executor.rs`, `mcp.rs`,
  `engine.rs`) sont dans des fichiers frères, `<module>/tests.rs` ou
  `<module>/tests/<thème>.rs` (plus `mcp/testing.rs` pour les faux serveurs MCP et
  `agent/clone_policy_tests.rs`), par déplacement pur : même nombre de tests (538 dans
  le daemon, 1 777 dans le dépôt), aucune ligne de code de production déplacée, aucune
  signature changée. `telegram.rs` passe de 13 716 à 7 950 lignes, `dream.rs` de 5 859
  à 3 455, `agent.rs` de 4 240 à 2 482, `workflow.rs` de 4 044 à 2 914, `executor.rs`
  de 3 712 à 2 479, `mcp.rs` de 3 291 à 1 958, `engine.rs` de 3 173 à 1 220. Aucun
  fichier de tests créé ne dépasse 1 231 lignes.
- `clippy::too_many_lines` à 200 lignes dans tout le workspace (`[workspace.lints]`,
  `[lints] workspace = true` dans les 17 crates, `clippy.toml`) : une fonction nouvelle
  de plus de 200 lignes fait échouer `cargo clippy -- -D warnings`, la sortie est de la
  découper. Les 27 fonctions existantes au-dessus (23 dans le code, 4 tests de bout en
  bout) portent `#[allow(clippy::too_many_lines)] // gel 0.17 : <raison>`, comptés par
  archtest (`budget.toml [lints].allow_too_many_lines = 27`).
- `penelope-workflow` ne dépend plus de `penelope-telegram`, déclaré et jamais utilisé.

Le budget d'archtest est resserré dans le même lot (`UPDATE_BUDGET=1`) : les sept fichiers
descendent dans la liste de référence ; les six fichiers de la liste qui reçoivent un
`#[allow]` gagnent une ligne, inscrite avec `Dérogation-budget: #209` ; les modules de tests
`clone_policy_tests` et `testing` entrent dans la liste blanche ; `EffectKind::Telegram`
d'`agent.rs`, déjà là, devient visible pour la frontière canal/cœur une fois les tests sortis.

#### Filets de bout en bout sur l'API publique (#208, lot B)

Les filets avant découpage (épopée #208, tâches T8 et T9 de `design/v1/gel-et-outillage.md`) :
trois tests de bout en bout sur l'API publique du daemon, qui survivent aux déplacements
internes de la refonte.

- **Telegram de bout en bout** (`tests/telegram_e2e.rs`, CA 14.2) : un message du
  propriétaire sur un transport simulé donne une réponse (`tg_outbox`), un effet `completed`
  dans le ledger, les événements du tour ; le daemon reconstruit sur le même répertoire
  retrouve tout et ne rejoue rien (ni l'outil, ni l'envoi, ni l'update).
- **Approbation de bout en bout** (`tests/approval_e2e.rs`, CA 9.4 à 9.6) : un outil à
  risque arrête le tour sur une demande ; approuver puis reprendre exécute l'outil une
  fois ; refuser transmet « Non exécuté » au modèle sans rien écrire ; « pour cette
  session » crée une règle bornée à la session, un second appel passe sans demande, une
  autre session redemande.
- **Contrat RPC doré** (`crates/penelope-evals/tests/rpc_golden.rs`) : 104 fichiers
  `golden/<méthode>.json`, un par méthode de `method::ALL`, clés et types comparés à chaque
  test ; `UPDATE_GOLDEN=1` régénère et liste les cas d'erreur figés (24, dont les onze
  `mcp.*` sans superviseur). Une clé retirée d'une réponse est rouge.
- Matrice des CA régénérée : 75 tests d'acceptation.

#### Scénarios : redémarrage sans course et harnais sous le plafond (#208, lot B)

La CI macOS de la `1.0.0-alpha.1` a vu le scénario « crash en deux vies » rouvrir la base
pendant que la vie précédente relâchait encore son verrou SQLite (« database is locked »).
Le harnais relâche désormais le daemon avant le crash, attend que plus rien ne tienne les
services et que le `-wal` retombe à zéro, et réessaie une base encore verrouillée ; un
scénario `redemarrages-en-serie` enchaîne dix redémarrages. Le harnais, passé à 1 086
lignes, est découpé en quatre fichiers par déplacement pur : le gel l'avait attrapé.

La charte (`design/v1/README.md` §9) cesse de réserver 0011 et 0012, pris sur `main` par
#205 et #204 ; la décision sur le journal source unique prendra 0017.

### 1.0.0-alpha.1

Premier lot de la branche `v1` : fusion de cinq branches développées en parallèle dans la
nuit du 23 au 24 septembre, chacune dans son worktree et son périmètre de fichiers. Le gel
de la dette (lot A de l'épopée #208 : #209, #210, #212, #213, #214, #216 ; #211 et #215
suivent) et deux filets du lot B. Point de départ : la `0.17.59` de `main`. Ce lot ne
change aucun comportement de production : il pose des règles, des gardes et des tests.

#### Le gel écrit là où les sessions le lisent (#216)

- **`CLAUDE.md`** : sections « Gel de la dette » (règles R1 à R8 et frontière canal/cœur
  en une phrase chacune, `UPDATE_BUDGET=1`, `scripts/check-budget.sh`, le trailer
  `Dérogation-budget: #N` et ses trois cas légitimes, « un nouveau module ou une
  fonctionnalité va dans `v1` », « aucun tag `v1*` avant la bascule ») et « Travailler sur
  v1 » (versions `1.0.0-alpha.N` jamais taguées, un seul `progress.md`, fusion `main` →
  `v1` après chaque release, règle des 24 h). `AGENTS.md` ne fait plus que renvoyer à
  `CLAUDE.md`.
- **Modèle de pull request** : trois cases de gel (budget inchangé ou abaissé, aucun
  nouveau module dans le daemon, scénario ajouté ou mis à jour si le visible change).
- **`.github/workflows/README.md`** : trois workflows, tests sur Linux et macOS, tag posé
  par la CI (#147) ; la section « Poser un tag » à la main disparaît.
- **Décision [0015](decisions/0015-gel-0.17-et-branche-v1.md)** : gel de la 0.17 et
  branche `v1`. La table des décisions passe de 0008 à 0015 (0012 à 0014 et 0016
  réservés).
- **Deux incohérences corrigées** : le noyau d'outils compte 16 entrées (19 définitions
  avec les méta-outils), pas 17, depuis que `workflow_start` est passé à la demande
  (0.17.56) ; `telegram.max_fragments` n'est plus « sans effet », elle borne les avis
  internes (digest, veille) depuis la 0.17.27.

#### Gardes de version pour deux branches (#212)

La V1 vit sur une branche `v1` versionnée `1.0.0-alpha.N`, jamais taguée, pendant que la
0.17 continue de livrer sur `main`. Trois mécanismes ne le supportaient pas :
`parse_version` coupait le suffixe, donc un tag `v1.0.0-alpha.1` posé par erreur aurait
valu `1.0.0 > 0.17.59` et toutes les instances 0.17 l'auraient installé à leur prochaine
vérification ; le test `docs` n'acceptait que trois entiers ; la CI ne tournait que sur
`main`.

`penelope upgrade` ne juge plus jamais une version à suffixe « plus récente » : elle sort
de la liste des candidates et ne s'installe que par `--tag` (c'est ainsi que la
`1.0.0-rc.1` s'installera à la bascule) ; une instance dont le binaire est lui-même une
pré-release n'est pas rétrogradée vers une 0.17. Le test `docs` lit `x.y.z-<pré>` dans
l'ordre semver (`1.0.0-alpha.2 < 1.0.0-alpha.10 < 1.0.0-rc.1 < 1.0.0`) et refuse un bloc
`1.0.0-alpha.N` quand le workspace est en 0.17 (« section V1 sur main »). `ci.yml` tourne
sur `main` et `v1`, vérifie que chaque branche porte sa ligne de version (`0.` sur `main`,
`1.0.0-` sur `v1`) et réserve toujours `livraison` à `main` ; `release.yml` refuse tout
tag `v1*` tant que la variable de dépôt `V1_RELEASES` ne vaut pas `1`, `workflow_dispatch`
compris. Le `workflow_dispatch` réel avec `tag=v1.0.0-alpha.0` reste à rejouer par le
propriétaire.

#### Le gel de la dette est mécanique : budget.toml, huit règles, un cliquet (#209, #210, #213, #214)

Rien n'arrêtait la croissance : 42 fichiers au-dessus de 1 000 lignes portent 56 % du
workspace, `penelope-daemon` en fait 48 % à lui seul, 41 de ses fichiers nomment le type
`Daemon` et le cœur nomme Telegram dans 32 fichiers hors passerelle. `penelope-archtest`
vérifiait les dépendances, les motifs propres à un OS et `unsafe`, jamais une taille, un
module ou un couplage, et ne lisait que `src/`.

`crates/penelope-archtest/budget.toml` fige tout cela sur la mesure : plafond de 1 000
lignes par fichier source (tests inline compris) et 1 500 par fichier de tests, liste de
référence des 42 fichiers en dépassement avec leur borne, `penelope-daemon/src` à 81 168
lignes, liste blanche de ses 62 modules, budget d'occurrences de `Daemon` par fichier et
`impl Daemon` dans quatre fichiers, allows de `clippy::too_many_lines` comptés, les 70
critères `ca_*` figés (renommer interdit, déplacer permis), et la frontière canal / cœur
avec sa liste par fichier. Chaque règle a son test sur le workspace et son test de
détecteur ; `archtest` parcourt désormais `src/`, `tests/` et `examples/`. Les nombres ne
montent jamais : `UPDATE_BUDGET=1 cargo test -p penelope-archtest` resserre le fichier
vers le bas seulement, et `scripts/check-budget.sh`, à brancher en CI au prochain lot,
refuse toute remontée par rapport à la base git, sauf un commit portant
`Dérogation-budget: #<issue>`. Un seul relevé manuel dans ce lot : `upgrade.rs` passe de
1 926 à 2 034 lignes dans la liste, parce que #212 a ajouté ses tests avant le gel.

#### Filets de migration et de configuration (#208, lot B)

- **Une vraie base 0.17 dans le dépôt** : `crates/penelope-store/tests/fixtures/penelope-0.17.59.db`
  (216 064 octets, pages de 1 Kio), produite par la 0.17.59 : session `chat` liée à
  Telegram, douze messages dont deux résultats d'outil, index plein texte, tour terminé,
  nœud LCM actif, contexte figé, sept événements chaînés par `EventLog`, un effet
  `completed` par `EffectLedger`, usage et requête, souvenir avec provenance,
  planification, outbox envoyée, approbation décidée, règle, clés `kv`, génération de
  configuration. Le test `a_real_0_17_database_migrates_and_reads_back` ouvre une copie par
  `Store::open` et vérifie les migrations, le schéma (identique à une base neuve, table
  par table et index par index), les 45 tables, chaque donnée semée, la chaîne
  d'événements avant et après un événement de plus, l'intégrité. Jusque-là
  `upgrade_from_each_previous_version` ne rejouait que `0001`, sans base réelle.
- **Régénération** : `UPDATE_FIXTURE=1 cargo test -p penelope-store --test migration_from_0_17 -- --ignored`,
  une fois, quand la 0.17 finale est connue (`tests/fixtures/README.md`).
  `penelope-kernel` en dev-dependency de `penelope-store` pour semer et vérifier la
  chaîne par les vraies primitives ; le graphe livré ne change pas.
- **Configuration 0.17 complète relue** : `crates/penelope-kernel/tests/fixtures/config-0.17.toml`
  porte les 222 clés de la référence générée d'`install-headless.md` ; `config_0_17.rs`
  la charge sans clé inconnue, valide, sans contradiction, et refuse que le fichier prenne
  du retard sur la référence (la clé manquante est nommée).

#### Scénarios de session rejouables sans clé (#208, lot B)

- **Le format** (règle R11) : un répertoire `crates/penelope-evals/scenarios/<nom>/` par
  scénario, avec `scenario.toml` (messages, commandes `/compact` `/fork` `/rewind`
  `/purge`, avance de l'horloge, redémarrage, crash, approbation, configuration patchée,
  fichiers semés, serveur MCP simulé), `model.jsonl` (une réponse scriptée par appel de
  modèle) et deux attendus régénérés par `UPDATE_SCENARIOS=1` : `expected.jsonl`, le monde
  après le run (sessions, messages, résumés, événements, tours, effets, requêtes LLM,
  approbations, artefacts, usage, fichiers, audit), et `surface.jsonl`, chaque requête vue
  par le modèle. Identifiants, horodatages, chemins et hachages deviennent des jetons
  (`{{session:1}}`, `{{turn:1}}`, `{{ts+600s}}`, `{{home}}`, `{{hash}}`) : deux rejeux
  sont identiques octet pour octet, un test le vérifie.
- **Quinze scénarios** verts sans clé dans `cargo test --workspace` (suite `scenarios`) :
  tour simple, appel d'outil de lecture, lectures parallèles, niveau 1 et admission de
  groupe, compaction manuelle puis prolongation, session froide, dépassement prouvé, flux
  coupé, réponse vide relancée, messages fusionnés, fork, rewind, purge, crash en deux
  vies, approbation après redémarrage. Un diff nomme le scénario, le groupe de lignes ou
  l'appel qui divergent et dit comment régénérer.
- **`RECORD_SCENARIO=<nom>`** enveloppe le vrai fournisseur et réécrit `model.jsonl` :
  implémenté, pas encore exercé (aucune clé cette nuit).
- `penelope-evals` dépend de `toml`, `tempfile` et `async-trait`, déjà dans le workspace.

## Série 0.17

Les notes des versions 0.17.x, le résumé et les étapes du PRD sont archivés dans
[progress-0.17.md](progress-0.17.md).
