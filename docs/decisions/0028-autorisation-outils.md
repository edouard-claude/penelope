# 0028. Un mode d’exécution ne donne aucun droit sur un outil

Décision du 29 décembre 2026 pour les issues #545 et #546. Elle précise le §9
et remplace la préautorisation globale de #346. Les portées de la décision
[0026](0026-toujours-vaut-toujours.md) restent applicables.

## Décision

La conversation et l’étape `tool` utilisent `CallScope::authorize`. La politique
voit le nom et les arguments internes de `tool_call`, le workspace, les règles
du propriétaire, la déclaration MCP, le mode de session et le risque réel.
Après modification par un hook, l’exécuteur normalise, valide et décrit de
nouveau l’appel. Le plus strict des deux verdicts prévaut. La carte et l’effet
portent sur les arguments finaux. Le ledger conserve son rôle à la reprise.

Un accord ne vaut que pour la même session, le même run éventuel, la même
demande, le même outil, le même risque et les mêmes arguments avant masquage.
Le contrôle se répète après la décision, y compris si une nouvelle règle
interdit l’action. Sans empreinte, une ancienne carte ne dispense plus de ce
contrôle. Les réglages sensibles gardent la double confirmation à chaque appel.
La conversation conserve ses gardes de boucle, sa liste d’outils et son juge
de commandes. Ce dernier ne peut lever une demande imposée par un hook.
Le workflow conserve ses transitions et son système d’attente.

## Commandes déclaratives

L’aperçu de la définition indique la commande, le répertoire, les substitutions
et la demande de réseau. Le run conserve son instantané. Le moteur vérifie le
répertoire rendu dans les workspaces autorisés, puis évalue la commande rendue
avec son accès réseau effectif. La préautorisation du plan couvre une demande
simple par défaut pour une commande fixe ou à substitutions citées. Un gabarit
brut dynamique ne reçoit pas cette dérogation. Si le réseau est ouvert par
`sandbox.shell_network` sans déclaration dans l’étape, l’aperçu ne vaut pas
accord pour cet accès. La commande doit alors être autorisée indépendamment. Une demande
non couverte par le plan attend l’accord du propriétaire sur une carte, comme pour
une étape `tool`. Un refus, un répertoire hors des workspaces ou une commande
réécrite par un hook bloque l’étape avant le ledger. Un effet déjà terminé est
rejoué depuis le ledger, sans nouvelle demande. Les restrictions du profil de
bac à sable restent applicables.

## Accès prévus

`Workflow::access` lit les accès écrits dans la définition, enfants, contrôles et
sous-workflows compris. L’orchestrateur met en face la décision que la politique
rendrait aujourd’hui, sans compter d’usage des règles. Cette liste informe le
propriétaire au lancement. Aucun chemin d’autorisation ne la lit, et elle n’est
pas enregistrée avec le run.

## Autonomie

Un run autonome, ses enfants et une mission peuvent poursuivre le travail déjà
autorisé. Aucune conversion automatique de demande simple ou double en accord.
Les règles explicites restent révocables.

Le passage à `autonomous` réévalue les cartes d’outils du run ciblé, de ses
descendants actifs et de leur mission. Une carte n’est levée que si la politique
rend `auto` par une règle du propriétaire, avec le même outil, le même risque et
la même empreinte d’arguments. Le mode de session, la déclaration MCP ou le
défaut ne suffisent pas. Double confirmation, réglage sensible, hook et arguments
masqués attendent le propriétaire. La levée est tracée `rule:<id>` et ne vaut pas
accord : à la reprise, l’appel repasse la politique, et une règle révoquée
entre-temps donne une nouvelle carte sans aucun effet. Le retour liste `released`
et `pending`. `supervised` ne lève rien. Un run terminé refuse le changement.
Le propriétaire peut examiner la carte et autoriser l’appel précis. Les effets
incertains conservent leur procédure de résolution séparée.

La portée dynamique demeure celle des règles applicables au moment de l’appel.
Le mode autonome ne crée pas de capacité persistante et ne délègue aucun droit.
