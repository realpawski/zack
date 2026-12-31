<p align="center"><img src="assets/logo.png" width="112" alt=""></p>
<h1 align="center">Zack</h1>
<p align="center">Trouve n’importe quel fichier avant la fin de votre frappe et offre à Windows une barre des tâches plus calme.<br>Un seul programme de 1,1 Mo, sans droits d’administrateur ni service en arrière-plan.</p>
<p align="center"><a href="README.md">English</a> · <a href="README.de.md">Deutsch</a> · <a href="README.es.md">Español</a> · Français</p>

<p align="center"><img src="assets/bar.png" width="900" alt="La barre des tâches de Zack : trois îlots de verre avec applis, musique et horloge à points"></p>

## Ce qu’il fait

**Recherche** (`Alt` + `Espace`) : fichiers, dossiers et applis sur tous les disques. Tapez des morceaux du nom dans n’importe quel ordre ; les dossiers comptent aussi, `room mood` trouve donc `Images\Room\moodboard.jpg`. `Entrée` ouvre, `Ctrl` + `Entrée` montre le dossier, `Ctrl` + `C` copie le chemin, `Tab` change de filtre.

<p align="center"><img src="assets/search.png" width="560" alt="Fenêtre de recherche avec les résultats pour le mot mood"></p>

**Réglages rapides** (`Alt` + `Maj` + `Espace`) : volume, sortie audio, micro, luminosité, Wi-Fi, Bluetooth, mode sombre, rester actif, lecteur, verrouiller et arrêter.

**Sa propre barre des tâches** (facultatif) : remplace celle de Windows sur tous les écrans.

- En bas ou en haut.
- Avec un espace réservé, au-dessus des fenêtres, ou cachée jusqu’à ce que la souris touche le bord de l’écran.
- Reprend vos applis épinglées. Un clic bascule ou réduit, le clic du milieu ouvre une nouvelle fenêtre, le clic droit en montre plus.
- La vôtre revient dès que vous la désactivez ou quittez Zack, même si Zack s’arrête brutalement.

**La touche Windows** (facultatif) ouvre Zack au lieu du menu Démarrer. `Win` + `E` et les autres raccourcis marchent toujours.

**Le hub** : la musique avec pochette et position, et un minuteur. Il s’ouvre depuis la barre ou en touchant le milieu du bord supérieur. De là, ou en tapant leur nom dans la recherche, vous accédez à :

<p align="center"><img src="assets/music.png" width="420" alt=""> <img src="assets/timer.png" width="420" alt=""></p>

| | |
|---|---|
| **Semaine** | Des cartes pour chaque jour. Déplacez-les, déposez une image dessus, cochez l’avancement en quatre étapes. |
| **Téléchargeur** | Collez un lien, choisissez la qualité ou seulement le son. *Pour le montage* préfère les formats que tout logiciel de montage ouvre. |
| **Tableau** | Dessinez, écrivez des notes, ajoutez des images. |

<p align="center"><img src="assets/planner.png" width="420" alt=""> <img src="assets/downloader.png" width="300" alt=""></p>
<p align="center"><img src="assets/board.png" width="640" alt=""></p>

## Installer

1. Téléchargez `ZackSetup.exe` depuis la [dernière version](../../releases/latest).
2. Lancez-le et choisissez la langue, les raccourcis et si Zack doit remplacer la barre des tâches. Tout est modifiable plus tard.

Le programme n’est pas encore signé, Windows SmartScreen peut donc avertir : *Informations complémentaires*, puis *Exécuter quand même*. Des sommes de contrôle accompagnent chaque version.

**Mises à jour.** Quand une nouvelle version sort, une petite fenêtre la propose. Un clic sur *Mettre à jour* la télécharge, vérifie sa somme de contrôle et redémarre Zack avec vos réglages. Cela se désactive dans les paramètres.

**Désinstaller.** Utilisez le bouton dans les paramètres de Zack ou supprimez-le comme toute autre appli dans les paramètres de Windows ; votre semaine et votre tableau restent dans `%APPDATA%\Zack`.

Sans installation ? `zack-portable.exe` fonctionne depuis n’importe quel dossier. Windows 10 ou 11, 64 bits. Langues : anglais, allemand, espagnol, français.

<p align="center"><img src="assets/settings.png" width="400" alt="Paramètres avec langue, raccourcis et barre des tâches"> <img src="assets/panel.png" width="300" alt="Réglages rapides avec horloge, boutons, curseurs et lecteur"></p>

## Bon à savoir

- **Vie privée.** Aucune télémétrie. Zack ne va en ligne que si vous cherchez sur le Web, utilisez le téléchargeur ou le laissez chercher des mises à jour : une fois par jour, il demande à GitHub le numéro de la dernière version, sans rien envoyer sur vous ni votre PC. L’option de la touche Windows vérifie une seule chose : a-t-elle été pressée seule. Rien n’est enregistré ; voir [`winkey.rs`](src/sys/winkey.rs).
- **La touche Windows** ouvre toujours le menu Démarrer tant qu’un programme lancé en administrateur est au premier plan.
- **Les icônes des autres programmes** (près de l’horloge de Windows) restent dans la barre de Windows. La petite flèche de Zack l’affiche un instant.
- **Le téléchargeur** a besoin de [yt-dlp](https://github.com/yt-dlp/yt-dlp), non inclus ; un bouton l’installe avec winget. Ne téléchargez que ce que vous avez le droit de télécharger.
- La recherche porte sur les noms, pas sur le contenu. Les lecteurs réseau et USB ne sont pas indexés.
- Les fenêtres ne fonctionnent pas encore avec les lecteurs d’écran. Toute aide est bienvenue.

Mesures, technique et compilation : dans la [version anglaise](README.md). Licence : [MIT](LICENSE)
