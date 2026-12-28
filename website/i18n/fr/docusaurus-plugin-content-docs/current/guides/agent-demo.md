---
id: agent-demo
title: Créer une démo produit avec son agent
sidebar_label: Démo avec un agent
description: "Préparez le scénario, la voix et l’avatar avec votre agent dans OpenScreen, puis exportez la démo en MP4."
---

import DemoPrompt from "@site/src/components/DemoPrompt";

# Créer une démo produit avec son agent

Choisissez une action que le public pourra reproduire. Dans le film d’accueil, on crée une palette à partir d’une photo, puis on la partage. Vous pouvez aussi [filmer la démo vous-même](./product-demo-video.md) et passer directement au montage.

Collez le prompt dans la conversation où vous avez créé votre application. Votre agent doit pouvoir lancer des commandes sur votre ordinateur et piloter l’application. Avec votre accord, il peut installer OpenScreen, filmer une fenêtre et enregistrer le MP4 sur votre ordinateur.

<DemoPrompt source="guide" />

## Donner une consigne à l’agent {#give-your-agent-a-brief}

> Ouvre Nuance dans l’espace de démo. Montre comment déposer une photo, ajuster une couleur et copier le lien de partage. Écris un scénario en trois plans, puis enregistre les étapes. Ajoute ma voix et mon avatar. Zoome sur chaque action au moment où je l’explique. Avant toute génération payante, montre-moi ce que tu vas envoyer et attends mon accord. Enregistre le MP4 en 1080p sur mon ordinateur.

## Connecter OpenScreen {#connect-openscreen}

Si votre agent a besoin d’une configuration manuelle, ouvrez OpenScreen et ajoutez le programme fourni `openscreen-mcp` comme serveur local en mode stdio. Indiquez son chemin complet si nécessaire (`openscreen-mcp.exe` sous Windows). Réservez l’accès en écriture à un agent de confiance.

```sh
openscreen-mcp --allow-edits
```

Votre agent pilote l’application. OpenScreen filme la fenêtre. Repérez une fenêtre unique avec `listSources` avant de lancer `startRecording`. Laissez la caméra, le micro et le son système désactivés sauf demande explicite.

Pour les demandes payantes, le serveur stdio autonome lit `FAL_KEY` ou `FAL_API_KEY` dans son environnement de lancement. L’application peut utiliser la clé enregistrée dans ses réglages. Ne placez aucune clé dans le prompt ou les paramètres des outils. Après une reconnexion, créez un nouveau point de reprise avant de modifier le projet.

## De la prise au MP4 {#from-recording-to-mp4}

1. **Préparer le montage.** Reprenez le `projectId` renvoyé par `stopRecording`. Pour une prise existante, passez son chemin absolu dans le champ `videoPath` de `createProject`. Avant le montage, enregistrez un point de reprise avec `createCheckpoint`. Pour la voix, `transcribeClip` utilise un modèle Whisper local.

2. **Ajuster le texte.** Récupérez le champ `revision` de `getNarration` et transmettez-le à `editNarration` dans `expectedRevision`. L’opération `write` en mode `overtype` utilise le temps disponible. Utilisez `insert` pour figer l’image. Simulez l’ajout de la première phrase avec l’identifiant et la révision du projet en cours.

    ```json
    {
      "projectId": "demo",
      "expectedRevision": "<revision>",
      "preview": true,
      "edit": {
        "op": "write",
        "mode": "insert",
        "target": {
          "start": 0,
          "end": 0
        },
        "text": "Let's turn a photo into a palette."
      }
    }
    ```

    Retirez `preview` pour enregistrer. Relisez les positions à jour, puis utilisez `setMedia` pour demander la voix et la caméra sur ce passage. Pour garder la voix existante, indiquez `voice: false` et `camera: true`.

3. **Choisir l’avatar.** Filmez-vous de face en plan fixe. Indiquez le chemin absolu du MP4 dans `avatarReference.videoSamplePath` pour cette demande. Vous pouvez joindre un WAV pour cloner la voix. Assurez-vous d’avoir l’accord de toute personne dont vous reproduisez l’image ou la voix.

4. **Vérifier les envois.** Lancez `reviewNarration` en local. Vérifiez les réglages manquants, les résultats en cache, la valeur de `paid` et les échantillons retenus. Transmettez à `generateNarration` la même référence et le dernier `reviewId`. N’ajoutez `allowPaid: true` qu’après accord explicite. Si le texte ou un fichier change, refaites la vérification. [Données envoyées à fal](../voice-and-avatar.md#review).

    Si `ready` vaut `false`, suivez les indications de `setup` et relancez la vérification. Avec `avatarReference`, les champs `videoUsed` et `voiceSampleUsed` indiquent si vos échantillons ont été retenus.

5. **Regarder la démo.** Lancez `validateDocument`, puis `exportVideo`. Écoutez les pauses et regardez le visage au début des zooms. Si seule la caméra est à reprendre, gardez la piste voix. Donnez à `outputPath` un chemin absolu vers un nouveau fichier `.mp4`. L’export utilise uniquement les médias déjà présents dans le projet.

:::note
Indiquez les chemins absolus d’un MP4 local (128 Mio maximum) et, si nécessaire, d’un WAV dans `avatarReference.voiceSamplePath` (16 Mio maximum). Chaque fichier doit durer de 1 à 60 secondes. Une prise webcam exploitable est prioritaire. La synchronisation des lèvres utilise jusqu’à huit secondes de vidéo par passage. Les gestes peuvent donc se répéter sur les phrases longues.
:::
