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

Le profil de coexistence utilise 40 960 pour `providers.local.context_window`. Après la reprise des outils, le profil actif utilise 98 304 pour les modèles 9B. Réduire cette valeur à 40 960 avant de revenir au modèle 1,7B. Le 1,7B déclare 40 960 positions et les deux 9B en déclarent 262 144. La V2 borne prudemment l’entrée par la taille en octets du JSON complet, puis ajoute la sortie réservée et une marge. L’estimation de 33 759 affichée par Dose inclut ces réserves. Le contrôle intervient avant l’appel à MLX. Il ne mesure ni les jetons effectivement traités ni la charge processeur. L’augmentation de la limite ne rejoue aucun tour.

## Suivi local facultatif

Depuis la racine du dépôt, lancer `/opt/homebrew/bin/python3.14 -IB scripts/v2/install_monitor.py` sous le compte macOS qui héberge la V2. Le collecteur autonome refuse de remplacer une installation différente. Il consulte la base en lecture seule et ne lance aucune inférence.

Le LaunchAgent `local.penelope.v2.monitor` vérifie l’activité toutes les dix minutes. Entre 6 h 20 et 8 h 30, heure de La Réunion, ainsi que pendant les périodes actives, il agrège les journaux par tranches de dix minutes et relève les compteurs matériels toutes les trente secondes. Un Mac endormi peut manquer des points. La base de mesures est conservée quatorze jours dans `~/.local/penelope-v2-monitor`. Les tâches ont un pseudonyme stable. Le rapport exclut les échanges et les lignes brutes des journaux.

Consulter `rapport.md` dans ce dossier ou lancer `/opt/homebrew/bin/python3.14 -IB ~/.local/penelope-v2-monitor/monitor.py report 24`. Les valeurs CPU, GPU et swap concernent le Mac entier. Vérifier les arrêts de boucle même quand la file indique que le tour est clos. Le cumul des appels concurrents peut dépasser la durée écoulée.

Pour suspendre les relevés, lancer `launchctl bootout gui/$(id -u)/local.penelope.v2.monitor`. Pour maintenir la suspension après reconnexion, déplacer aussi `~/Library/LaunchAgents/local.penelope.v2.monitor.plist` hors du répertoire des agents.
