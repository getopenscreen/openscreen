---
id: recording
title: Enregistrement d'écran
sidebar_position: 4
sidebar_label: Enregistrement
description: "Enregistrer une fenêtre ou tout l'écran avec le HUD d'OpenScreen : audio système, micro, webcam, modes du curseur, compte à rebours, capture native."
keywords:
  - enregistrer son écran
  - capture de fenêtre
  - enregistrer l'audio système
  - enregistrement webcam
  - ScreenCaptureKit
  - Windows Graphics Capture
  - PipeWire
---

# Enregistrement d'écran

Choisissez une fenêtre ou un écran. Activez le micro pour commenter la démo et le son système pour faire entendre l’application. La webcam est facultative. Enregistrez une courte prise, arrêtez la capture et écoutez le résultat dans l’éditeur.

## Choisir une source {#choosing-a-source}

Choisissez une fenêtre pour montrer une application ou un écran pour passer de l’une à l’autre. Sur Mac, utilisez le sélecteur système quand il s’ouvre. Sous Wayland, cliquez sur Enregistrer puis choisissez ce que vous souhaitez partager dans la boîte de dialogue du bureau.

Il n'y a pas de capture de zone : vous enregistrez un écran entier ou une fenêtre, puis vous recadrez l'image après coup, clip par clip, dans l'éditeur.

## Audio {#audio}

- **Audio système** : capture ce qui est lu sur la machine. Ne peut plus être modifié une fois l'enregistrement lancé.
- **Microphone** : enregistre votre voix. **Paramètres des périphériques** (l'engrenage) choisit le périphérique d'entrée et affiche un vumètre en direct, pour vérifier que c'est le bon micro avant de commencer.
- **Webcam** : vous enregistre sur sa propre piste, intégrée ensuite à la composition dans l'éditeur. **Paramètres des périphériques** choisit la caméra et sa qualité, avec un aperçu.

La prise en charge de l'audio système dépend de votre système d'exploitation : voir les [différences entre plateformes](./installation.md#platform-differences).

Si l’enregistrement a des pistes séparées, Whisper transcrit uniquement le micro. Le son système et la musique ajoutée au montage ne fournissent pas de texte. Pour une vidéo importée, vérifiez que la voix est audible dans le fichier source. Si vous déplacez une prise, gardez `-voice.wav` et `-system.wav` avec la vidéo.

[Sous-titres et transcription](./captions.md) · [Voix et avatar](./voice-and-avatar.md)

## Mode du curseur {#cursor-mode}

Sous Windows, macOS et Linux, un bouton de mode du curseur bascule entre :
- **Curseur éditable** (par défaut) : le curseur du système n'est pas incrusté dans l'image et son mouvement est enregistré sous forme de données, ce qui permet à OpenScreen de dessiner un curseur dont vous choisissez le thème, la taille et l'animation dans l'éditeur.
- **Curseur système** : enregistre le curseur du système tel quel, sans modification.

Ce que capture le curseur éditable dépend de la plateforme :
- **Windows** : la vraie forme du curseur et les clics.
- **macOS** : la forme du curseur et les clics, qui exigent l'autorisation Accessibilité. Dans ce mode, sans cette autorisation, le bouton d'enregistrement ouvre la fenêtre d'autorisations au lieu de lancer l'enregistrement (voir l'[installation sous macOS](./installation.md#macos)).
- **Linux** : la position et la forme via le portail ScreenCast, ainsi que les clics gauches si votre utilisateur a accès en lecture à la souris, via une règle udev (recommandée) ou le groupe `input` (voir [Clics de souris sous Wayland](./installation.md#mouse-clicks-on-wayland)).

## Commandes d'enregistrement {#recording-controls}

- **Enregistrer / Arrêter** : son infobulle indique *Démarrer l'enregistrement* hors enregistrement (*Veuillez sélectionner une source à enregistrer* quand aucune source n'est choisie), et un chronomètre `mm:ss` en direct s'affiche pendant l'enregistrement (il devient ambre en pause).
- **Mettre en pause / Reprendre** : disponible en cours d'enregistrement.
- **Redémarrer** : abandonne la prise en cours et repart de zéro.
- **Annuler** : abandonne la prise en cours sans la sauvegarder.
- **Ouvrir le Studio** : bascule vers l'éditeur (masqué pendant l'enregistrement).

## Compte à rebours {#countdown}

Cliquez sur **Enregistrer**. Si le compte à rebours de trois secondes est activé, attendez que le chronomètre démarre avant de parler.

Activez le zoom automatique sur les clics avant la prise. Si un clic manque, appuyez sur `Z` au bon moment et placez vous-même le point de focalisation.

## Autres commandes du HUD {#other-hud-controls}

- **Paramètres des périphériques** (l'engrenage) : le micro et la caméra sélectionnés, sans quitter le HUD.
- **Notes** : ouvre une petite fenêtre de texte enrichi qui sert de bloc-notes, pratique pour un script ou un aide-mémoire pendant l'enregistrement. Son contenu est conservé localement d'une session à l'autre. Sur le bureau, la fenêtre reste au premier plan lorsque le système le permet. Sous Wayland natif, les notes peuvent passer derrière d’autres fenêtres, car le protocole standard ne permet pas à une fenêtre ordinaire de demander à rester au-dessus des autres. Certains bureaux proposent leur propre réglage, comme « Conserver au-dessus des autres » dans KDE. Sur macOS, les notes ne s’affichent pas par-dessus l’espace plein écran d’une autre application.
- Des commandes de fenêtre pour masquer le HUD ou quitter l'application.

## Enregistrer depuis l'éditeur (mode Enregistrement) {#recording-from-the-editor-rec-mode}

Vous n'êtes pas obligé de partir du HUD. Dans l'éditeur, choisissez **Enregistrement** dans la barre supérieure pour obtenir une page de préparation en pleine taille au lieu d'une pastille :

- **Audio système**, **Microphone**, **Caméra** : chacun sur une ligne avec un interrupteur ; le micro et la caméra se déplient en liste de périphériques, et la caméra montre un aperçu en direct pour vous cadrer avant de commencer.
- **Curseur éditable** : activé, c'est le curseur éditable ; désactivé, le simple curseur du système.

Faites une courte prise d’essai. Écoutez votre voix, vérifiez le cadrage de la webcam et assurez-vous qu’aucune note ni notification privée n’apparaît à l’écran.

Une fois l'enregistrement arrêté, passez à [Montage et timeline](./editing-timeline.md) pour le monter, ou à [Médiathèque et clips](./media-library.md) si vous assemblez plusieurs prises.
