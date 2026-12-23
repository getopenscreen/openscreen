---
id: quick-start
title: Comment enregistrer son écran avec OpenScreen
sidebar_label: Démarrage rapide
sidebar_position: 3
description: "Enregistrez, coupez et exportez votre premier enregistrement d'écran avec OpenScreen en six étapes, de l'ouverture du HUD à l'export d'un MP4 ou d'un GIF."
keywords:
  - tutoriel enregistrement d'écran
  - démarrage rapide
  - enregistrer son écran
  - couper une vidéo
  - exporter en MP4
---

# Comment enregistrer son écran avec OpenScreen

Ce démarrage rapide vous guide pour enregistrer, couper et exporter votre première vidéo. Consultez d'abord [Installation](./installation.md) si OpenScreen n'est pas encore installé.

## 1. Ouvrir le HUD d'enregistrement {#1-open-the-recording-hud}

Au lancement, OpenScreen affiche une petite pastille flottante (le HUD) ancrée en bas de votre écran. Elle reste au-dessus de tout et n'intercepte pas les clics tant que vous n'interagissez pas avec elle.

![Barre d’enregistrement d’OpenScreen sous Linux avec le micro, la webcam et le son système désactivés](/img/guides/recording-bar.webp)

## 2. Choisir ce qu'il faut enregistrer {#2-pick-what-to-record}

Choisissez une fenêtre pour montrer une application ou un écran pour passer de l’une à l’autre. Sur Mac, utilisez le sélecteur système quand il s’ouvre. Sous Wayland, cliquez sur Enregistrer puis choisissez ce que vous souhaitez partager dans la boîte de dialogue du bureau.

## 3. Activer l'audio et la webcam (facultatif) {#3-turn-on-audio-and-webcam-optional}

- **Audio système** : capture ce qui est lu sur votre machine.
- **Microphone** : enregistre votre voix ; l'engrenage (*Paramètres des périphériques*) choisit le micro et affiche son niveau.
- **Webcam** : enregistrée sur une piste séparée, que vous placerez ensuite dans l'éditeur ; le même engrenage choisit la caméra.

## 4. Enregistrer {#4-record}

Cliquez sur **Enregistrer**. Si le compte à rebours de trois secondes est activé, attendez que le chronomètre démarre avant de parler.

- **Mettre en pause / Reprendre**
- **Redémarrer** : abandonner la prise en cours et recommencer
- **Annuler** : abandonner sans sauvegarder

Cliquez sur **Arrêter** quand vous avez terminé.

## 5. Ouvrir le Studio {#5-open-the-studio}

Cliquez sur **Ouvrir le Studio** (ou attendez qu'il s'ouvre automatiquement après l'arrêt) pour charger votre enregistrement dans l'éditeur.

Faites une courte prise d’essai. Écoutez votre voix, vérifiez le cadrage de la webcam et assurez-vous qu’aucune note ni notification privée n’apparaît à l’écran.

## 6. Couper et exporter {#6-trim-and-export}

Placez la tête de lecture au début du silence, appuyez sur `T` et faites glisser les bords de la coupe pour couvrir le passage. Réécoutez le raccord.

- Cliquez sur **Exporter** dans la barre supérieure, vérifiez le format et la qualité, puis cliquez sur **Exporter**.
- Une fois l'export terminé, cliquez sur **Afficher dans le dossier** pour retrouver votre fichier.

Gardez le fichier `.openscreen` avec tous ses médias sources. Le projet s’enregistre automatiquement. Exportez une copie à partager.

[Montage et timeline](./editing-timeline.md) · [Montage par la transcription](./captions.md#transcript-editing) · [Voix et avatar](./voice-and-avatar.md) · [Export](./export.md)
