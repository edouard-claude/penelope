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
accord pour cet accès. La commande doit alors être autorisée indépendamment. Un refus, un changement de
commande par un hook ou une demande explicite non couverte bloque l’étape
avant le ledger. Les restrictions du profil de bac à sable restent applicables.

## Autonomie

Un run autonome, ses enfants et une mission peuvent poursuivre le travail déjà
autorisé. Aucune conversion automatique de demande simple ou double en accord.
Les règles explicites restent révocables. Un changement de mode ne tranche
aucune carte, y compris sur les anciens runs. Le retour RPC liste les demandes
d’outils du run ciblé et de ses descendants actifs dans `pending`. Les arguments
masqués d’une demande ne permettent pas d’en déduire une nouvelle autorisation.
Le propriétaire peut examiner la carte et autoriser l’appel précis. Les effets
incertains conservent leur procédure de résolution séparée.

La portée dynamique demeure celle des règles applicables au moment de l’appel.
Le mode autonome ne crée pas de capacité persistante et ne délègue aucun droit.
