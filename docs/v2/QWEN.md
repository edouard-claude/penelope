# Qwen local sur le MacBook Pro

Dans ~/.local/penelope-v2, lancer `./service.py model` pour comparer le modèle servi par MLX au choix enregistré. La sélection est commune à tous les fils de la V2 du Mac, Telegram compris.

| Commande | Poids locaux |
| --- | --- |
| `./service.py model standard` | mlx-community/Qwen3.5-9B-4bit |
| `./service.py model heretic` | djtheron/Qwen3.5-9B-heretic-v2-mlx-4Bit |
| `./service.py model small` | mlx-community/Qwen3-1.7B-4bit |

Le choix est conservé dans models/.text-model. Un changement recharge uniquement le service MLX. Éviter de démarrer une conversation pendant le chargement. Le sélecteur vérifie la file des tours avant la bascule. Si l'identité du modèle ou le test de génération échoue, il tente de recharger le précédent. Pour revenir manuellement, utiliser la commande correspondant au modèle précédent.

Les variantes doivent déjà être installées dans models sous leur nom exact. La commande ne télécharge rien. Le réseau de MLX, les outils, le routage cloud et les autres connecteurs conservent leurs restrictions. Le serveur garde un seul modèle de texte actif. La voix a son propre service.

## Budget de contexte

La V2 du MBP utilise 40 960 pour `providers.local.context_window`, commun aux trois modèles. Le 1,7B déclare 40 960 positions et les deux 9B en déclarent 262 144. La V2 borne prudemment l’entrée par la taille en octets du JSON complet, puis ajoute la sortie réservée et une marge. L’estimation de 33 759 affichée par Dose inclut ces réserves. Le contrôle intervient avant l’appel à MLX. Il ne mesure ni les jetons effectivement traités ni la charge processeur. L’augmentation de la limite ne rejoue aucun tour.
