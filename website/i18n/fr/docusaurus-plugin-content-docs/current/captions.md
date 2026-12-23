---
id: captions
title: Sous-titres et transcription
sidebar_position: 7
description: "Transcrivez en local avec Whisper, corrigez les sous-titres, coupez une séquence ou insérez une phrase dans OpenScreen."
keywords:
  - sous-titres automatiques
  - sous-titrage
  - transcription Whisper
  - transcription hors ligne
  - traduction de sous-titres
  - montage par la transcription
---

import DemoLoop from "@site/src/components/DemoLoop";

# Sous-titres et transcription

Ouvrez **Transcription** avec le clip sur la timeline. Si le texte manque, lancez la transcription et laissez Whisper télécharger un modèle si nécessaire. Une fois le modèle installé, vous pouvez transcrire hors ligne.

## Transcrire {#transcribing}

Si l’enregistrement a des pistes séparées, Whisper transcrit uniquement le micro. Le son système et la musique ajoutée au montage ne fournissent pas de texte. Pour une vidéo importée, vérifiez que la voix est audible dans le fichier source. Si vous déplacez une prise, gardez `-voice.wav` et `-system.wav` avec la vidéo.

## Montage par la transcription {#transcript-editing}

Ouvrez la **Transcription** avec des clips sur la timeline. Vous pouvez modifier le texte de tous les clips d’un seul tenant sur Windows, macOS et Linux. Cliquez sur un mot pour retrouver l’image correspondante.

- **Corriger un sous-titre.** Remplacez le mot mal orthographié. Sur un clip filmé, la saisie et la touche `Retour arrière` modifient le texte et conservent la prise. Pour changer ce qu’on entend, [préparez une nouvelle voix](./voice-and-avatar.md).
- **Retirer une phrase de la vidéo.** Sélectionnez-la et choisissez **Couper la vidéo**. La lecture saute le passage barré. Pour le rétablir, utilisez la commande de restauration de cette coupe.
- **Ajouter une phrase sans écraser la suivante.** Faites un clic droit à l’endroit voulu, choisissez **Insérer un clip** et saisissez votre texte. L’image se fige le temps de la phrase. Les clips suivants se décalent pour lui faire de la place.

Pour annuler une seule modification, utilisez `Ctrl+Z` ou `⌘Z`. **Restaurer les originaux…** réinitialise à la fois le texte, les coupes, les insertions et les prises générées, même après réouverture du projet. Lisez le récapitulatif avant de confirmer.

<DemoLoop name="edit-by-transcript" />

## Sous-titres {#captions}

Les sous-titres sont une **vue en direct de la transcription**, et non un texte généré qu'il faudrait ensuite entretenir. Modifiez la transcription, changez les réglages des sous-titres ou déplacez des clips sur la timeline, et les sous-titres s'adaptent dès l'image suivante : aucune étape de régénération, aucune copie périmée à réconcilier.

Dans l'onglet **Transcription** de l'inspecteur, cliquez sur **Sous-titres** :

| Section | Réglages |
|---|---|
| **Afficher les sous-titres** | Activation générale, pour l'aperçu comme pour l'export. |
| **Langue** | *Original (transcription)*, ou toute couche de traduction que vous avez générée. |
| **Texte** | Police, taille, gras, couleur du texte. |
| **Fond** | Bandeau derrière le texte : **Aucune**, **Sombre** ou **Claire**, et son opacité. |

### Traduction {#translation}

Sélectionnez la langue cible et cliquez sur **Traduire**. OpenScreen envoie le texte au [fournisseur d’IA configuré](./ai-editing.md). Choisissez la langue d’origine pour retrouver la transcription.

## Fichiers de sous-titres séparés {#subtitle-files}

Pour que le public puisse activer ou masquer les sous-titres, choisissez **Exporter SRT** ou **Exporter VTT** dans les réglages des sous-titres. Désactivez leur affichage avant d’exporter la vidéo pour éviter de les voir en double. Un agent peut produire les mêmes fichiers avec `exportCaptions`.

[Voix et avatar](./voice-and-avatar.md) · [Export](./export.md)
