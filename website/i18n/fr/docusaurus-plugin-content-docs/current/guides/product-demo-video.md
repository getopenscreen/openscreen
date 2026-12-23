---
id: product-demo-video
title: Comment faire une vidéo de démo produit
sidebar_label: Vidéo de démo produit
description: "Enregistrer une démo produit, guider le regard avec les zooms et les changements de disposition, monter la narration, sous-titrer et exporter."
keywords:
  - vidéo de démo produit
  - enregistrer une démo de logiciel
  - vidéo de démo avec zoom et sous-titres
  - tutoriel enregistrement d'écran
  - prompteur
---

# Comment faire une vidéo de démo produit

Prenons une application photo. Montrez comment importer une image, choisir une couleur et partager la palette. Adaptez ces trois gestes à votre produit.

[Démo avec un agent](../guides/agent-demo.md)

## Avant de commencer {#before-you-start}

- Installez OpenScreen depuis la [page de téléchargement](/download/). La page [Installation](../installation.md) couvre chaque plateforme.
- Décidez où la vidéo sera regardée. C'est ce qui détermine le format : 16:9 pour un site web ou une page de documentation, 9:16 pour un fil vertical, 1:1 pour un emplacement carré.
- Préparez le produit : un compte de démo, des données d'exemple, les notifications désactivées.

## 1. Écrire le script dans la fenêtre Notes {#1-write-the-script-in-the-notes-window}

Ouvrez **Notes** dans la barre d’enregistrement et écrivez une action par ligne. Après chaque clic, laissez au spectateur le temps de voir ce qui a changé.

## 2. Enregistrer l'écran ou une fenêtre {#2-record-the-screen-or-a-window}

Choisissez une fenêtre pour montrer une application ou un écran pour passer de l’une à l’autre. Sur Mac, utilisez le sélecteur système quand il s’ouvre. Sous Wayland, cliquez sur Enregistrer puis choisissez ce que vous souhaitez partager dans la boîte de dialogue du bureau.

Activez le micro et vérifiez son vumètre. Activez l'audio système si le produit émet du son, et la webcam si vous voulez apparaître à l'écran.

Les deux premières secondes et demie restent en plan large. Laissez passer ce délai avant le premier clic, puis marquez une pause pour montrer le résultat.

Cliquez sur **Enregistrer**. Si le compte à rebours de trois secondes est activé, attendez que le chronomètre démarre avant de parler.

Faites une courte prise d’essai. Écoutez votre voix, vérifiez le cadrage de la webcam et assurez-vous qu’aucune note ni notification privée n’apparaît à l’écran.

[Enregistrement](../recording.md)

## 3. Choisir la disposition de la webcam et l'arrière-plan {#3-choose-the-webcam-layout-and-background}

Vérifiez que le clip sélectionné contient une piste caméra ou [ajoutez un avatar](../voice-and-avatar.md) avant de choisir une disposition avec caméra.

Placez la tête de lecture au bon endroit, appuyez sur `C` et choisissez une disposition pour ce passage. Vous pouvez afficher l’écran et la caméra côte à côte, incruster le visage sur la vidéo ou afficher seulement la caméra ou l’écran. Faites glisser les bords du segment pour ajuster sa durée.

Choisissez un cadre horizontal pour un site web ou vertical pour un fil mobile. Un fond fixe permet de mieux suivre le curseur.

## 4. Ajouter des zooms automatiques {#4-add-automatic-zooms}

Activez le zoom automatique sur les clics avant la prise. Si un clic manque, appuyez sur `Z` au bon moment et placez vous-même le point de focalisation.

Vérifiez-les ensuite. Cliquez sur un zoom pour régler son niveau (un préréglage de 1.5× à 3.5×, ou tout niveau jusqu'à 5× saisi à la main), son mode de focus (Auto suit le curseur, Manuel garde un point fixe) et une éventuelle caméra 3D. Appuyez sur `Z` pour ajouter un zoom à la main, et sur `Ctrl/Cmd+D` pour supprimer un zoom dont vous ne voulez pas.

## 5. Couper depuis la transcription et accélérer les temps morts {#5-cut-from-the-transcript-and-speed-up-dead-time}

Ouvrez **Transcription** avec le clip sur la timeline. Si le texte manque, lancez la transcription et laissez Whisper télécharger un modèle si nécessaire. Une fois le modèle installé, vous pouvez transcrire hors ligne.

- **Corriger un sous-titre.** Remplacez le mot mal orthographié. Sur un clip filmé, la saisie et la touche `Retour arrière` modifient le texte et conservent la prise. Pour changer ce qu’on entend, [préparez une nouvelle voix](../voice-and-avatar.md).
- **Retirer une phrase de la vidéo.** Sélectionnez-la et choisissez **Couper la vidéo**. La lecture saute le passage barré. Pour le rétablir, utilisez la commande de restauration de cette coupe.
- **Ajouter une phrase sans écraser la suivante.** Faites un clic droit à l’endroit voulu, choisissez **Insérer un clip** et saisissez votre texte. L’image se fige le temps de la phrase. Les clips suivants se décalent pour lui faire de la place.

[Montage par la transcription](../captions.md#transcript-editing)

Sélectionnez une zone de vitesse et réglez la vitesse de lecture. Essayez 2× pour raccourcir une attente ou 0,5× pour détailler un geste rapide. Vérifiez le raccord de chaque côté.

**Assemblez plusieurs prises.** Passez en mode **Médias**, utilisez **Importer un média** si une prise n'est pas encore listée, puis faites glisser sa carte sur la rangée de clips. Elle se place à la fin de la timeline, et vous la faites glisser à sa place. Voir [Médiathèque et clips](../media-library.md).

## 6. Flouter les données privées, annoter, ajouter du son {#6-blur-private-data-annotate-add-sound}

Appuyez sur `A` pour ajouter une annotation, puis choisissez son **Type** :

- **Flou** : Gaussien ou Mosaïque, rectangle ou ovale. Placez-le sur les adresses e-mail, les clés API ou les noms de clients, étirez sa région sur toutes les images qui les montrent, puis parcourez la vidéo pour vérifier.
- **Texte** : avec une animation facultative (Fondu, Monter, Apparition, Glisser à gauche, Machine à écrire ou Pulsation).
- **Flèche** : huit directions, épaisseur du trait et couleur réglables.
- **Image** : un JPG, PNG, GIF ou WebP, par exemple un logo.

Appuyez sur `M` pour ouvrir le menu audio et ajouter une piste. Réglez la musique en écoutant la narration pour que chaque mot reste audible.

L'onglet **Curseur** permet de changer le style du pointeur enregistré à l'étape 2. Tous les outils sont décrits dans [Montage et timeline](../editing-timeline.md).

## 7. Incruster les sous-titres {#7-burn-in-captions}

Dans l'onglet **Transcription**, cliquez sur **Sous-titres** et activez **Afficher les sous-titres**. Ils sont dessinés en direct à partir de la transcription : les coupes de l'étape 5 s'y reportent donc sans étape supplémentaire. Réglez la police, la taille, le gras, la couleur, le bandeau de fond, la position, et de 1 à 12 mots par ligne. Vérifiez le placement dans l'aperçu après tout changement de format.

Pour que le public puisse activer ou masquer les sous-titres, choisissez **Exporter SRT** ou **Exporter VTT** dans les réglages des sous-titres. Désactivez leur affichage avant d’exporter la vidéo pour éviter de les voir en double. Un agent peut produire les mêmes fichiers avec `exportCaptions`.

## 8. Exporter {#8-export}

Pour une démo produit, commencez en 1080p. Vérifiez les dimensions de sortie après un recadrage ou un changement de disposition. Choisissez **Source** pour calculer la résolution à partir de vos clips.

**Exportez.** Cliquez sur **Exporter** dans la barre supérieure :

- **MP4** : qualité **720p**, **1080p** ou **Source** ; fréquence d'images 24 / 30 / 60 fps ; codec **H.264**.
- **GIF** : fréquence d'images 15 / 20 / 25 / 30 fps, taille Small / Medium / Large / Original, et un interrupteur **Boucle**.

Il n'y a pas de filigrane. Pour obtenir un autre format, changez de format et exportez de nouveau.

Relisez le fichier exporté. Vérifiez le cadrage, le dernier sous-titre et les raccords entre voix enregistrée et voix générée. Pour automatiser l’export, utilisez la [ligne de commande](../cli.md#native-cli).

Gardez le fichier `.openscreen` avec tous ses médias sources. Le projet s’enregistre automatiquement. Exportez une copie à partager.

## Publier le fichier {#publish-the-file}

OpenScreen n'héberge pas votre vidéo, ne crée pas de liens de partage et ne compte pas les vues. Mettez le fichier exporté en ligne là où votre public le regarde.
