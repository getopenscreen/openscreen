---
id: export
title: Exporter un enregistrement d'écran en MP4 ou en GIF
sidebar_position: 9
sidebar_label: Export
description: "Exporter depuis OpenScreen en MP4 (720p, 1080p ou source, H.264) ou en GIF animé, et comprendre le rendu et l'encodage GPU sur chaque système."
keywords:
  - exporter en MP4
  - H.264
  - GIF animé
  - export vidéo
  - 1080p
---

# Exporter un enregistrement d'écran en MP4 ou en GIF

Cliquez sur **Exporter** dans la barre supérieure pour ouvrir la fenêtre d'export.

## Formats {#formats}

- **MP4** : qualité **720p**, **1080p** ou **Source** ; fréquence d'images 24 / 30 / 60 fps ; codec **H.264**.
- **GIF** : fréquence d'images 15 / 20 / 25 / 30 fps, taille Small / Medium / Large / Original, et un interrupteur **Boucle**.

## Résolution {#resolution}

Pour une démo produit, commencez en 1080p. Vérifiez les dimensions de sortie après un recadrage ou un changement de disposition. Choisissez **Source** pour calculer la résolution à partir de vos clips.

## Exporter {#exporting}

1. Réglez le format et la qualité, puis cliquez sur **Exporter**.
2. Choisissez un emplacement dans la boîte de dialogue de fichiers du système.
3. La fenêtre affiche la progression réelle de l'encodeur : images rendues sur le total, plus un temps restant estimé, puis une phase d'écriture.
4. En cas de réussite, **Afficher dans le dossier** ouvre directement l'emplacement du fichier.

Relisez le fichier exporté. Vérifiez le cadrage, le dernier sous-titre et les raccords entre voix enregistrée et voix générée. Pour automatiser l’export, utilisez la [ligne de commande](./cli.md#native-cli).

## Fichiers de sous-titres séparés {#subtitle-files}

Pour que le public puisse activer ou masquer les sous-titres, choisissez **Exporter SRT** ou **Exporter VTT** dans les réglages des sous-titres. Désactivez leur affichage avant d’exporter la vidéo pour éviter de les voir en double. Un agent peut produire les mêmes fichiers avec `exportCaptions`.

[Sous-titres](./captions.md#captions)

## Comment le MP4 est rendu {#how-mp4-is-rendered}

OpenScreen utilise la capture native du système et le GPU pour l’aperçu et le rendu final. Le choix de l’encodeur dépend de votre matériel et de vos pilotes.

Les exports MP4 et GIF fonctionnent tous deux sous Windows, macOS et Linux. Ce qui diffère, c'est la vitesse sous Linux : H.264 n'y utilise le GPU que si VAAPI et le périphérique Vulkan le permettent, et se rabat sinon sur un encodeur logiciel. La note [Export MP4 sous Linux](./installation.md#platform-differences) liste ce dont la voie GPU a besoin.

## Fichier exporté ou fichier de projet {#exported-file-vs-project-file}

Gardez le fichier `.openscreen` avec tous ses médias sources. Le projet s’enregistre automatiquement. Exportez une copie à partager.

[Enregistrer votre travail](./editing-timeline.md#saving-your-work)
