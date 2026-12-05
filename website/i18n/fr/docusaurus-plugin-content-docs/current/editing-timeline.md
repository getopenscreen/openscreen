---
id: editing-timeline
title: Montage et timeline
sidebar_position: 6
description: "Monter dans la timeline d'OpenScreen : régions de zoom, coupe et vitesse, segments Caméra plein écran, annotations, style du curseur, inspecteur flottant."
keywords:
  - éditeur vidéo avec timeline
  - zoom sur une vidéo
  - accélérer une vidéo
  - annotations vidéo
  - lissage du curseur
  - montage multipiste
---

# Montage et timeline

L'éditeur a trois modes, que l'on change avec le sélecteur segmenté de la barre supérieure :

| Mode | À quoi il sert |
|---|---|
| **Médias** | Les clips de votre projet : importer, rechercher, consulter les transcriptions, glisser sur la timeline. Voir [Médiathèque et clips](./media-library.md). |
| **Édition** | L'aperçu, l'inspecteur flottant et la timeline complète. C'est là que le projet se monte réellement. |
| **Enregistrement** | La préparation d'un nouvel enregistrement : micro, caméra, audio système, curseur. Voir [Enregistrement](./recording.md#recording-from-the-editor-rec-mode). |

Tout ce qui suit décrit le mode **Édition** : un aperçu redimensionnable en haut, une timeline en dessous. Faites glisser la poignée qui les sépare pour rééquilibrer le partage.

## Inspecteur flottant {#floating-inspector}

Une barre d'icônes flottante se superpose à l'aperçu. Elle donne accès à cinq onglets :

| Onglet | Ce qu'il contrôle |
|---|---|
| **Composition** | Une section d'arrière-plan (image, couleur unie ou dégradé derrière votre enregistrement ; importez votre propre image ou choisissez parmi les préréglages), avec une ligne **Animation** (Aucun, Dérive, Aurore, Vagues) qui anime aussi bien les dégradés que les images, et un flou d'arrière-plan de 0 à 100 %. Puis le cadre : l'ombre (Aucune, Légère, Moyenne, Forte), la marge, l'arrondi des coins et le flou de mouvement. Sa ligne **Format** définit la forme de sortie pour l'aperçu et l'export : **Auto** (par défaut pour les nouveaux projets), qui ajuste le cadre autour de votre enregistrement et de la disposition caméra avec une marge égale sur chaque bord, les formes propres à vos clips sous **Original**, plus 16:9, 9:16, 1:1, 4:3, 4:5, 16:10 et 10:16. |
| **Disposition caméra** | La composition de la webcam : incrustation d'image, empilement vertical, double cadre ou sans webcam. Effet miroir et « réduire au zoom ». En incrustation : forme de la caméra (carrée, ou originale : les proportions de la caméra elle-même, une caméra en portrait reste en portrait), arrondi (tout à fait ronde, une caméra carrée devient un cercle), taille et position : l'un des huit emplacements le long du bord, toujours à la même distance de celui-ci. Faites glisser la webcam sur le canevas : elle se cale sur l'emplacement le plus proche. |
| **Audio** | Le niveau de sortie, appliqué de la même façon dans l'aperçu et à l'export. |
| **Curseur** | Utile uniquement pour les enregistrements faits en mode curseur éditable, sous Windows, macOS ou Linux. Afficher/masquer et le masquage automatique, le style du curseur avec son interrupteur **Curseur 3D**, les types de curseur (chaque type que montre la vidéo, dessiné tel qu'enregistré ou comme la flèche), des glissières pour la taille (jusqu'à huit fois le curseur système), le lissage et le flou de mouvement, le rebond au clic (Aucun, Léger, Marqué), et **Impact du clic**, qui repousse l'écran à chaque clic, avec toutes les caméras. |
| **Transcription** | La transcription agrégée de tous les clips, modifiable : voir [Montage par la transcription](./captions.md#transcript-editing). Son bouton **Sous-titres** active les sous-titres, les met en forme et les traduit : voir [Sous-titres et transcription](./captions.md#captions). |

Le bouton **crayon** de la même barre ouvre la fenêtre **Modifier le clip** pour le clip sélectionné : un rectangle de recadrage déplaçable avec des champs numériques X/Y/L/H et des préréglages de proportions, plus les points d'entrée et de sortie du clip. Le recadrage se règle clip par clip, pas pour tout le projet.

Sélectionner une région sur la timeline (un bloc de zoom, de coupe, d'annotation, de vitesse ou Caméra plein écran) remplace le contenu de l'onglet par un inspecteur propre à cette région, décrit plus bas avec chaque type de région.

## Barre d'outils de la timeline {#timeline-toolbar}

- **Amélioration auto** (icône baguette) : un menu qui propose trois traitements à lancer ponctuellement :
  - **Zooms automatiques** : lit les clics enregistrés et zoome dessus. Pas de réseau, pas de modèle. [Zoom automatique](/features/auto-zoom/) explique comment les zooms sont placés.
  - **Couper les silences** : lit l'audio enregistré et coupe les pauses d'au moins une demi-seconde sous la forme de [régions de coupe](#trim-regions), sauf là où les coupes que vous avez déjà ou le bord d'un clip laissent moins d'un cinquième de seconde d'une pause à couper. Une pause se juge par rapport au bruit de fond propre à cet enregistrement, et un court instant de son reste de chaque côté d'une coupe qui touche du son. Les coupes que vous avez déjà sont conservées : un second passage n'ajoute donc rien, et aucun clip n'est jamais coupé en entier. Pas de réseau, pas de modèle. L'entrée n'apparaît pas quand aucun clip ne lit de son enregistré, ni quand la timeline contient une voix off, car les pauses se jugent sur le son propre de l'enregistrement et non sur la narration. Un enregistrement sans piste audio n'est considéré comme sans son qu'une fois que sa transcription l'a constaté : jusque-là, l'entrée apparaît encore, et l'exécuter indique qu'il n'y a pas de son enregistré dont couper les silences.
  - **Coupes intelligentes** (avec la mention *Avec l'IA*) : confie plutôt la tâche à l'agent IA, qui a besoin d'un [fournisseur connecté](./ai-editing.md).
- **Vitesse** (`S`) : ajoute une région de changement de vitesse à la tête de lecture.
- **Commentaire** (`A`) : ajoute une annotation à la tête de lecture.
- **Couper** (`T`) : place une coupe de deux secondes (une « région de coupe ») à la tête de lecture. Faites glisser ses bords pour la redimensionner, comme toute autre région.
- **Ajouter un zoom** (`Z`) : place une région de zoom animée à la tête de lecture.
- **Mise au point automatique** (viseur) : un interrupteur ; activé, chaque région de zoom suit le curseur et le réglage de mise au point propre à chaque zoom se verrouille.
- **Caméra plein écran** (`C`) : ajoute un segment où la webcam occupe tout le cadre.

Faites glisser les bords d'une région pour la redimensionner, ou le bloc lui-même pour la déplacer. Les régions s'aimantent à la tête de lecture, aux bords des autres régions, ainsi qu'au début et à la fin de la timeline. `Ctrl/Cmd + C` / `Ctrl/Cmd + V` copie les attributs d'une région sélectionnée sur une autre région du même type.

`Shift` + molette fait défiler la timeline ; `Ctrl` + molette zoome et dézoome. Ces deux gestes sont rappelés à côté des commandes de lecture.

### Régions de zoom {#zoom-regions}

Cliquez sur un bloc de zoom pour ouvrir son inspecteur :
- **Niveau de zoom** : quatre préréglages (1.5× / 1.8× / 2.2× / 3.5×) et un champ pour tout niveau de 1× à 5×.
- **Caméra 3D** : Désactivée, Écran tourné à gauche, Écran tourné à droite ou Orbite 3D (une caméra qui se déplace avec le zoom et suit son mode de focus).
- **Mode focus** : Manuel (faites glisser le repère de focus dans l'aperçu) ou Auto (suit le curseur enregistré). Verrouillé sur Auto quand l'interrupteur Mise au point automatique de la barre d'outils est activé.
- **Réinitialiser le point de focus** : en mode manuel, ramène le focus au centre.

Les régions de zoom placées par **Amélioration auto → Zooms automatiques** ouvrent le même inspecteur. Le fonctionnement de ce traitement, et sa comparaison avec les zooms automatiques d'autres enregistreurs, sont décrits dans [Zoom automatique](/features/auto-zoom/).

### Régions de coupe {#trim-regions}

Un passage coupé est retiré de la lecture et de l'export. L'inspecteur indique la durée de source que masque la coupe et propose une seule action, **Restaurer (supprimer le découpage)**, qui la supprime ; vous pouvez aussi appuyer sur `Del`. Les mêmes coupes peuvent aussi se faire depuis le texte, dans la [transcription](./captions.md#transcript-editing). **Amélioration auto → Couper les silences** écrit aussi des régions de coupe : redimensionnez-les ou supprimez-les une à une, et une seule annulation retire tout le lot.

### Régions de vitesse {#speed-regions}

Une rangée de boutons de préréglage (0.5×, 1×, 1.5×, 2×, 4×) et un champ numérique libre pour toute autre vitesse de 0.25× à 16×. Dans les deux cas, l'export restitue la vitesse réelle.

### Régions Caméra plein écran {#full-camera-regions}

Un passage où la webcam remplit le cadre au lieu de rester dans l'emplacement que lui donne sa disposition : utile pour une introduction face caméra au milieu d'un enregistrement d'écran. N'a de sens que si l'enregistrement contient une piste webcam.

### Régions d'effet {#effect-regions}

Un effet visuel qu'un agent IA a écrit pour le projet. Sa rangée apparaît sous les passages Caméra plein écran dès que le projet en contient un : voir [Effets personnalisés](./effects.md#in-the-editor).

### Annotations {#annotations}

Quatre types, à choisir dans la rangée **Type** de l'inspecteur. Changer de type conserve la plage de la région et sa place à l'image.

Textes, images et flèches se posent sur le cadre : faites-les glisser où vous voulez, marge comprise. Ni la marge ni la taille de l'enregistrement ne les déplacent, et un changement de format garde leur forme. Un flou reste sur l'enregistrement, sur ce qu'il cache.

- **Texte** : contenu, taille (24, 32, 48 ou 72, ou toute taille saisie à côté), arrière-plan (Aucune / Sombre / Claire), couleur du texte et animation d'apparition (Aucune / Fondu / Monter / Apparition / Glisser à gauche / Machine à écrire / Pulsation). Le cadre de sélection est le texte lui-même : tirez un coin pour le redimensionner.
- **Image** : importez un JPG, PNG, GIF ou WebP.
- **Flèche** : huit directions, épaisseur du trait (1–20) et couleur.
- **Flou** : un masque de confidentialité. Gaussien ou Mosaïque, rectangle ou ovale. Faites-le glisser et redimensionnez-le sur l'enregistrement comme toute autre annotation.

:::note
Il n'est plus possible de dessiner des formes de flou à main levée. Celles qui existent s'affichent encore, mais sous la forme de leur boîte englobante : elles couvrent volontairement trop, plutôt que de laisser visible dans l'export quelque chose que vous aviez marqué comme privé. L'inspecteur le signale quand il en rencontre une.
:::

## Style du curseur {#cursor-styling}

Si votre enregistrement contient des données de curseur éditables (capture native en mode curseur éditable, sous Windows, macOS ou Linux ; [Mode du curseur](./recording.md#cursor-mode) détaille ce que chaque plateforme enregistre), l'onglet Curseur vous permet de régler son style, sa taille, son lissage, son flou de mouvement, son rebond au clic et son impact du clic indépendamment de la capture brute. Le tracé sous-jacent du curseur est lissé de façon déterministe : ce que vous voyez dans l'aperçu correspond à l'export final.

## Raccourcis clavier {#keyboard-shortcuts}

L'icône d'engrenage de la barre supérieure ouvre la fenêtre des raccourcis, où ceux qui sont configurables peuvent être réaffectés.

| Action | Par défaut |
|---|---|
| Ajouter un zoom | `Z` |
| Ajouter une coupe | `T` |
| Ajouter une vitesse | `S` |
| Ajouter une annotation | `A` |
| Ajouter une caméra en plein écran | `C` |
| Ajouter un audio | `M` |
| Enregistrer une voix off | `V` |
| Supprimer la sélection | `Ctrl/Cmd + D` |
| Lecture / Pause | `Space` |
| Copier les attributs de la région | `Ctrl/Cmd + C` |
| Coller les attributs de la région | `Ctrl/Cmd + V` |
| Ouvrir l'application (fonctionne depuis n'importe quelle application) | `Ctrl/Cmd + Shift + O` |

Fixes (non réaffectables) :

| Action | Raccourci |
|---|---|
| Annuler | `Ctrl/Cmd + Z` |
| Rétablir | `Ctrl/Cmd + Shift + Z` (ou `+ Y`) |
| Supprimer la sélection (alt) | `Del` / `⌫` |
| Parcourir les annotations en avant / en arrière | `Tab` / `Shift + Tab` |
| Image précédente / suivante | `←` / `→` |
| Panoramique de la timeline | `Shift + Scroll` |
| Zoom de la timeline | `Ctrl + Scroll` |

## Enregistrer votre travail {#saving-your-work}

Les modifications sont stockées dans un fichier de projet `.openscreen`, distinct de toute vidéo exportée et entièrement modifiable :

- **Enregistrer le projet** (`Ctrl/Cmd + S`) : enregistre dans le fichier existant, ou demande un emplacement la première fois.
- **Charger un projet** (`Ctrl/Cmd + O`) : ouvre un fichier `.openscreen` existant.
- **Nouveau projet** (`Ctrl/Cmd + N`) : vide le projet en cours.

La barre supérieure affiche un indicateur **Enregistré** / **Non enregistré**, et fermer avec des modifications non enregistrées vous propose d'enregistrer, d'ignorer les modifications ou d'annuler.

Quand vous êtes prêt, passez à [Export](./export.md).
