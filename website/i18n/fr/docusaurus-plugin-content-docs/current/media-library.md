---
id: media-library
title: Médiathèque et clips
sidebar_position: 5
description: "Gérer sources et clips dans OpenScreen : importer des vidéos, couper, recadrer et réordonner les clips sur une timeline, régler la taille de sortie."
keywords:
  - médiathèque
  - clips vidéo
  - couper une vidéo
  - recadrer une vidéo
  - timeline
---

# Médiathèque et clips

Ajoutez vos prises dans **Médias**, puis choisissez sur la timeline les passages à conserver.

## Mode Médias {#media-mode}

Importez une vidéo dans **Médias**. Si elle ne figure pas encore sur la timeline, faites-la glisser sur la rangée des clips. Utilisez `M` pour ajouter du son et les [annotations d’image](./editing-timeline.md#annotations) pour un logo.

[Transcrire](./captions.md#transcribing)

## Clips sur la timeline {#clips-on-the-timeline}

La rangée du bas de la timeline est la bande des clips. Chaque clip affiche sa propre forme d'onde.

**Lire les formes d’onde.** Quand les deux courbes sont présentes, celle du haut représente la voix enregistrée ou générée. Celle du bas représente le son système et les pistes ajoutées. Les pointillés indiquent un texte en attente de voix. Déplacez un clip inséré pour déplacer ensemble son texte, sa voix et son image.

- **Glissez pour réordonner.** Les régions posées au-dessus suivent leur clip : un zoom placé sur un clip reste sur ce clip quand celui-ci bouge.
- **Double-cliquez** (ou utilisez le crayon d'un clip) pour ouvrir **Modifier le clip** : points d'entrée et de sortie avec une plage que l'on peut parcourir, et un rectangle de recadrage avec des poignées déplaçables, des valeurs X/Y/L/H numériques et des préréglages de proportions. Le recadrage se règle clip par clip.
- **Supprimer le clip** le retire de la timeline ; la source reste dans la médiathèque.
- **Déposez une source vidéo sur la rangée de clips** pour l'ajouter à la fin de la timeline, puis faites-la glisser à sa place.

Les clips sont toujours contigus : ni trous, ni chevauchements. Si vous en supprimez ou en déplacez un, la suite de la timeline se resserre pour combler le vide.

## Taille de sortie {#output-size}

Le réglage **Format** de l'onglet **Composition** définit la forme du cadre ; **Original** liste les formes réelles des clips de votre projet. Chaque clip est ajusté dans ce cadre : vous pouvez donc mélanger un enregistrement d'écran 16:9 et une capture de téléphone 9:16 dans une même timeline. Voir [Export](./export.md#resolution) pour la résolution obtenue. **Auto** n'est proposé que si tous les clips partagent la même forme et la même disposition caméra : il ajuste alors le cadre autour d'eux, avec la marge.

## Démarrer un projet {#starting-a-project}

**Nouveau projet** demande un nom et un point de départ :

- **Enregistrement d'écran** : ouvre directement le [mode Enregistrement](./recording.md#recording-from-the-editor-rec-mode).
- **Importer un média** : ouvre le sélecteur de fichiers.

Gardez le fichier `.openscreen` avec tous ses médias sources. Le projet s’enregistre automatiquement. Exportez une copie à partager.

## Gérer les enregistrements {#managing-recordings}

Quand vous supprimez un projet, vous pouvez aussi mettre ses enregistrements à la corbeille. Seules les prises créées par OpenScreen et inutilisées dans les autres projets sont proposées. Les vidéos importées restent en place.

**Gérer les enregistrements**, dans le menu OpenScreen, liste toutes les prises de votre dossier d'enregistrements, de la plus récente à la plus ancienne, avec leur taille et les projets qui les utilisent. Cochez celles à retirer, ou utilisez **Sélectionner les inutilisés**, puis **Supprimer** : elles partent dans la Corbeille du système avec leurs fichiers de curseur et de caméra. Si un projet utilise encore une prise sélectionnée, la confirmation nomme ce projet, qui perdra ces médias. Si la Corbeille les refuse, OpenScreen demande avant de les supprimer définitivement. Les prises utilisées par le projet ouvert dans l'éditeur sont listées, mais ne peuvent pas être supprimées.
