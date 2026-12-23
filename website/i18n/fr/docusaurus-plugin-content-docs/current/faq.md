---
id: faq
title: "FAQ OpenScreen : licence, confidentialité et liens"
sidebar_label: FAQ
description: "Licence d’OpenScreen, utilisation hors ligne, systèmes compatibles, services facultatifs et dépannage."
keywords:
  - FAQ OpenScreen
  - gratuit pour un usage commercial
  - licence MIT
  - sans filigrane
  - enregistreur d'écran hors ligne
  - projet OpenScreen d'origine
---

# FAQ OpenScreen

## OpenScreen est-il gratuit pour un usage commercial ? {#is-openscreen-free-for-commercial-use}

**Oui.** OpenScreen est publié sous [licence MIT](https://github.com/getopenscreen/openscreen/blob/main/LICENSE).

- Vous pouvez l'utiliser, le copier, le modifier, le distribuer et le vendre. La seule condition est de conserver l'avis de copyright et l'avis d'autorisation avec les copies du logiciel.
- Le texte de la licence couvre le logiciel. Il ne dit rien des vidéos que vous réalisez avec.
- Il n'y a ni compte, ni offre payante, ni fonctionnalité premium.

## OpenScreen ajoute-t-il un filigrane ? {#does-openscreen-add-a-watermark}

**Non.** Les exports MP4 et GIF ne portent aucun filigrane, et il n'existe aucune version payante qui en retirerait un. Consultez [Export](./export.md) pour les formats.

## OpenScreen fonctionne-t-il hors ligne ? {#does-openscreen-work-offline}

L’enregistrement, le montage et l’export fonctionnent en local, sans compte. Une fois son modèle téléchargé, Whisper transcrit vos prises sur votre ordinateur. Les services en ligne de discussion, de traduction, de voix et de synchronisation labiale sont facultatifs et peuvent être payants.

## Quelles données quittent mon ordinateur ? {#data-sharing}

La génération facultative de voix peut envoyer à fal votre texte et, pour le clonage, un échantillon de voix. La synchronisation labiale envoie le son et un extrait vidéo. Ces services peuvent être payants. Avec un agent, vérifiez les demandes via `reviewNarration` avant d’autoriser une génération payante via `generateNarration`. Consultez le [guide de démo avec un agent](./guides/agent-demo.md).

[Voix et avatar](./voice-and-avatar.md#review) · [Politique de confidentialité](/privacy/)

## Pourquoi ma transcription est-elle vide ? {#empty-transcript}

Si l’enregistrement a des pistes séparées, Whisper transcrit uniquement le micro. Le son système et la musique ajoutée au montage ne fournissent pas de texte. Pour une vidéo importée, vérifiez que la voix est audible dans le fichier source. Si vous déplacez une prise, gardez `-voice.wav` et `-system.wav` avec la vidéo.

[Transcrire](./captions.md#transcribing)

## Comment vérifier le coût avant de générer une voix ? {#check-generation-cost}

Ouvrez **Générer…** et repérez les passages qui nécessitent un appel au service et ceux qui réutilisent un résultat local. Consultez les tarifs du fournisseur avant de confirmer. Avec un agent, demandez d’abord le résultat de `reviewNarration`.

[Voix et avatar](./voice-and-avatar.md) · [Démo avec un agent](./guides/agent-demo.md)

## Sur quels systèmes OpenScreen fonctionne-t-il ? {#which-systems-does-openscreen-run-on}

- **Windows x64** · Installateur `.exe` ou archive portable `.zip`
- **macOS sur puce Apple** · `.dmg` ou application au format `.zip`
- **Linux x86-64** · AppImage, `.deb` ou `.tar.gz`

La page [Installation](./installation.md) donne les étapes pour chaque plateforme.

## S'agit-il du projet OpenScreen d'origine ? {#is-this-the-original-openscreen-project}

**C'en est la continuation.**

- Siddharth Vaddem a créé OpenScreen et archivé le [dépôt d'origine](https://github.com/siddharthvaddem/openscreen).
- Le développement a migré vers [getopenscreen/openscreen](https://github.com/getopenscreen/openscreen) avec son accord, sous le même nom et la même licence MIT.
- Le README archivé renvoie désormais vers ce dépôt. Etienne Lescot, l'un des principaux contributeurs du projet d'origine, le maintient.
- Le dépôt archivé ne reçoit plus de mises à jour. [Picking up OpenScreen (en anglais)](/blog/2026/06/15/picking-up-openscreen/) raconte la passation.

## OpenScreen a-t-il un lien avec openscreen.io ou openscreen.net ? {#is-openscreen-related-to-openscreenio-or-openscreennet}

- **openscreen.io :** non. C'est un autre produit, Open Screen, que son site présente comme un enregistreur d'écran pour macOS. OpenScreen n'y est pas affilié.
- **openscreen.net :** ce n'est pas un site officiel d'OpenScreen.

## Quels sont les liens officiels d'OpenScreen ? {#what-are-the-official-openscreen-links}

| Quoi | Lien |
|---|---|
| Site web | [getopenscreen.com](https://getopenscreen.com/) |
| Code source, versions et tickets | [github.com/getopenscreen/openscreen](https://github.com/getopenscreen/openscreen) |
| Discord | [getopenscreen.com/discord](https://getopenscreen.com/discord/) |
| Projet d'origine, archivé et en lecture seule | [github.com/siddharthvaddem/openscreen](https://github.com/siddharthvaddem/openscreen) |

Les signalements de bugs et les demandes de fonctionnalités vont dans les [tickets GitHub](https://github.com/getopenscreen/openscreen/issues).

## Que ne fait pas OpenScreen ? {#what-doesnt-openscreen-do}

- **Partage hébergé.** Pas de liens de partage, de stockage cloud, d'espaces d'équipe ni de commentaires. Vos fichiers restent sur votre disque. Voir [OpenScreen comme alternative à Loom](/alternatives/loom/).
- **Diffusion en direct.** Voir [OpenScreen vs OBS Studio](/compare/openscreen-vs-obs/).
- **Mobile.** Pas d'application mobile, ni de capture iOS ou Android.

## Comment commencer ? {#how-do-i-get-started}

1. Récupérez le programme d'installation pour votre système sur la [page de téléchargement](/download/).
2. Suivez [Installation](./installation.md) pour votre plateforme.
3. Enregistrez, coupez et exportez une première vidéo avec le [Démarrage rapide](./quick-start.md).
