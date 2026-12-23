---
id: editing-timeline
title: Montage et timeline
sidebar_position: 6
description: "Organiser les clips, lire les formes d’onde et ajuster les zooms, les coupes, la disposition de la caméra, la vitesse et les annotations dans OpenScreen."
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

Ouvrez la [transcription](./captions.md#transcript-editing) pour corriger un nom, couper une phrase ou insérer un arrêt sur image le temps d’une explication.

![OpenScreen sous Windows avec les fonds à droite de l’aperçu et les pistes de zoom et de caméra en dessous](/img/guides/studio-fr.webp)

## Inspecteur flottant {#floating-inspector}

| Onglet | Ce qu'il contrôle |
|---|---|
| **Composition** | Choisissez un cadre horizontal pour un site web ou vertical pour un fil mobile. Un fond fixe permet de mieux suivre le curseur. |
| **Disposition caméra** | Vérifiez que le clip sélectionné contient une piste caméra ou [ajoutez un avatar](./voice-and-avatar.md) avant de choisir une disposition avec caméra. |
| **Audio** | Le niveau de sortie, appliqué de la même façon dans l'aperçu et à l'export. |
| **Curseur** | Utile uniquement pour les enregistrements faits en mode curseur éditable, sous Windows, macOS ou Linux. Afficher/masquer et le masquage automatique, le style du curseur avec son interrupteur **Curseur 3D**, les types de curseur (chaque type que montre la vidéo, dessiné tel qu'enregistré ou comme la flèche), des glissières pour la taille (jusqu'à huit fois le curseur système), le lissage et le flou de mouvement, le rebond au clic (Aucun, Léger, Marqué), et **Impact du clic**, qui repousse l'écran à chaque clic, avec toutes les caméras. |
| **Transcription** | La transcription agrégée de tous les clips, modifiable : voir [Montage par la transcription](./captions.md#transcript-editing). Son bouton **Sous-titres** active les sous-titres, les met en forme et les traduit : voir [Sous-titres et transcription](./captions.md#captions). |

Sélectionner une région sur la timeline (un bloc de zoom, de coupe, d'annotation, de vitesse ou Caméra plein écran) remplace le contenu de l'onglet par un inspecteur propre à cette région, décrit plus bas avec chaque type de région.

## Barre d'outils de la timeline {#timeline-toolbar}

- **Amélioration auto** (icône baguette) : un menu qui propose deux traitements à lancer ponctuellement :
  - **Zooms automatiques** : lit les clics enregistrés et zoome dessus. Pas de réseau, pas de modèle. [Zoom automatique](/features/auto-zoom/) explique comment les zooms sont placés.
  - **Coupes intelligentes** (avec la mention *Avec l'IA*) : confie plutôt la tâche à l'agent IA, qui a besoin d'un [fournisseur connecté](./ai-editing.md).
- **Vitesse** (`S`) : ajoute une région de changement de vitesse à la tête de lecture.
- **Commentaire** (`A`) : ajoute une annotation à la tête de lecture.
- Placez la tête de lecture au début du silence, appuyez sur `T` et faites glisser les bords de la coupe pour couvrir le passage. Réécoutez le raccord.
- **Ajouter un zoom** (`Z`) : place une région de zoom animée à la tête de lecture.
- **Mise au point automatique** (viseur) : un interrupteur ; activé, chaque région de zoom suit le curseur et le réglage de mise au point propre à chaque zoom se verrouille.
- **Changer la disposition** (`C`)

Faites glisser les bords d'une région pour la redimensionner, ou le bloc lui-même pour la déplacer. Les régions s'aimantent à la tête de lecture, aux bords des autres régions, ainsi qu'au début et à la fin de la timeline. `Ctrl/Cmd + C` / `Ctrl/Cmd + V` copie les attributs d'une région sélectionnée sur une autre région du même type.

**Lire les formes d’onde.** Quand les deux courbes sont présentes, celle du haut représente la voix enregistrée ou générée. Celle du bas représente le son système et les pistes ajoutées. Les pointillés indiquent un texte en attente de voix. Déplacez un clip inséré pour déplacer ensemble son texte, sa voix et son image.

### Régions de zoom {#zoom-regions}

Cliquez sur un bloc de zoom pour ouvrir son inspecteur :
- **Niveau de zoom** : quatre préréglages (1.5× / 1.8× / 2.2× / 3.5×) et un champ pour tout niveau de 1× à 5×.
- **Caméra 3D** : Désactivée, Écran tourné à gauche, Écran tourné à droite ou Orbite 3D (une caméra qui se déplace avec le zoom et suit son mode de focus).
- **Mode focus** : Manuel (faites glisser le repère de focus dans l'aperçu) ou Auto (suit le curseur enregistré). Verrouillé sur Auto quand l'interrupteur Mise au point automatique de la barre d'outils est activé.
- **Réinitialiser le point de focus** : en mode manuel, ramène le focus au centre.

Les régions de zoom placées par **Amélioration auto → Zooms automatiques** ouvrent le même inspecteur. Le fonctionnement de ce traitement, et sa comparaison avec les zooms automatiques d'autres enregistreurs, sont décrits dans [Zoom automatique](/features/auto-zoom/).

### Régions de coupe {#trim-regions}

Placez la tête de lecture au début du silence, appuyez sur `T` et faites glisser les bords de la coupe pour couvrir le passage. Réécoutez le raccord.

[Montage par la transcription](./captions.md#transcript-editing)

### Régions de vitesse {#speed-regions}

Sélectionnez une zone de vitesse et réglez la vitesse de lecture. Essayez 2× pour raccourcir une attente ou 0,5× pour détailler un geste rapide. Vérifiez le raccord de chaque côté.

### Changer la disposition {#layout-regions}

Placez la tête de lecture au bon endroit, appuyez sur `C` et choisissez une disposition pour ce passage. Vous pouvez afficher l’écran et la caméra côte à côte, incruster le visage sur la vidéo ou afficher seulement la caméra ou l’écran. Faites glisser les bords du segment pour ajuster sa durée.

Vérifiez que le clip sélectionné contient une piste caméra ou [ajoutez un avatar](./voice-and-avatar.md) avant de choisir une disposition avec caméra.

### Régions d'effet {#effect-regions}

Sélectionnez l’effet sur la timeline. Déplacez le bloc pour changer son point de départ ou faites glisser ses bords pour régler sa durée.

[Effets personnalisés](./effects.md)

### Annotations {#annotations}

Quatre types, à choisir dans la rangée **Type** de l'inspecteur. Changer de type conserve la plage de la région et sa place à l'image.

Textes, images et flèches se posent sur le cadre : faites-les glisser où vous voulez, marge comprise. Ni la marge ni la taille de l'enregistrement ne les déplacent, et un changement de format garde leur forme. Un flou reste sur l'enregistrement, sur ce qu'il cache.

- **Texte** : contenu, taille (24, 32, 48 ou 72, ou toute taille saisie à côté), arrière-plan (Aucune / Sombre / Claire), couleur du texte et animation d'apparition (Aucune / Fondu / Monter / Apparition / Glisser à gauche / Machine à écrire / Pulsation). Le cadre de sélection est le texte lui-même : tirez un coin pour le redimensionner.
- **Image** : importez un JPG, PNG, GIF ou WebP.
- **Flèche** : huit directions, épaisseur du trait (1–20) et couleur.
- **Flou** : un masque de confidentialité. Gaussien ou Mosaïque, rectangle ou ovale. Faites-le glisser et redimensionnez-le sur l'enregistrement comme toute autre annotation.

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
| Changer la disposition | `C` |
| Ajouter un audio | `M` |
| Montage par la transcription | `V` |
| Dupliquer la sélection | `Ctrl/Cmd + D` |
| Lecture / Pause | `Space` |
| Annuler | `Ctrl/Cmd + Z` |
| Rétablir | `Ctrl/Cmd + Shift + Z` (ou `+ Y`) |
| Supprimer la sélection (alt) | `Del` / `⌫` |
| Image précédente / suivante | `←` / `→` |

## Enregistrer votre travail {#saving-your-work}

Gardez le fichier `.openscreen` avec tous ses médias sources. Le projet s’enregistre automatiquement. Exportez une copie à partager.

Conservez une copie du projet et de ses fichiers sources avant un montage important.

Quand vous êtes prêt, passez à [Export](./export.md).
