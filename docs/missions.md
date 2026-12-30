# Missions

Une mission poursuit un objectif dans une conversation. Le moteur réserve le prochain tour dans la même transaction que le bilan du tour précédent. Une attente du propriétaire, un coût illisible ou une vérification interrompue suspend la progression.

## Identité de mission

Le compagnon interroge `mission.status` pour le fil sélectionné. L’identifiant public `m_` suivi de 64 caractères hexadécimaux dépend de la session et de la génération. Il reste stable après reconnexion ou redémarrage. Un nouvel objectif reçoit une autre identité, même si le texte est identique. Un arrêt ciblé doit présenter l’identité courante. Celle-ci ne vaut jamais autorisation.

Depuis le terminal, utiliser `penelope mission status` et `penelope mission stop` dans la conversation concernée. Voir [le lancement avec vérification](install-headless.md).

## Résultat et reprise

Le budget et l’échéance bornent les relances. Une réponse du modèle ne suffit pas à prouver la réussite. Sans vérification, le résultat reste `reported`. Avec `--check`, lire la commande et sa sortie pour connaître la portée exacte du résultat. À la racine d’un dépôt Git local, le moteur relève HEAD avant et après le contrôle. Si les révisions diffèrent, il écarte le résultat. En cas de succès, la note indique le commit observé. Cette indication ne certifie pas les changements non commités. Un effet externe incertain reste soumis à confirmation.

## Limites actuelles

Le suivi porte sur la mission du fil. Une commande réussie ne prouve ni une publication ni un déploiement. Les anciens graphes ne sont plus exécutés. Les sessions V1 restent consultables en lecture seule dans les limites de rétention. Les anciens déclencheurs de graphe restent inertes.
