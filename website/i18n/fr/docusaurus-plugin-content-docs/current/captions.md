---
id: captions
title: Sous-titres et transcription
sidebar_position: 7
description: "Transcrivez en local avec Whisper, personnalisez les sous-titres et montez la vidéo depuis le texte. Découvrez la narration, la voix et la synchronisation labiale dans la préversion Windows d’OpenScreen 3."
keywords:
  - sous-titres automatiques
  - sous-titrage
  - transcription Whisper
  - transcription hors ligne
  - traduction de sous-titres
  - montage par la transcription
---

# Sous-titres et transcription

Whisper transcrit votre enregistrement **sur votre appareil**. Une fois le modèle téléchargé, la transcription fonctionne hors ligne. Le texte obtenu alimente les sous-titres et vous permet de monter la vidéo.

Les commandes de transcription et de sous-titrage ci-dessous décrivent OpenScreen 2.5.0. Si vous testez la préversion Windows d’OpenScreen 3, passez au [nouvel éditeur de transcription](#openscreen-3-on-windows). La traduction, la génération de voix et la synchronisation labiale sont facultatives et peuvent utiliser des services en ligne.

## Transcrire {#transcribing}

Chaque clip a sa propre transcription. Lancez-la de l'une ou l'autre façon :

- Depuis le mode **Médias** : sélectionnez la carte d'un média et cliquez sur **Régénérer**. C'est aussi là que vous forcez l'une des 100 langues de Whisper sous **Régénérer en**, au lieu de rester en détection **Auto**, et que s'affiche l'état de chaque média (Transcription en attente, Transcription en cours, Transcription prête, Échec de la transcription, et les autres listés dans [Médiathèque et clips](./media-library.md#media-mode)).
- Depuis l'onglet **Transcription** de l'inspecteur de l'éditeur : **Transcrire maintenant** lance le même traitement sur le média en cours.

Le moteur whisper.cpp est intégré à l'application ; le modèle ne l'est pas. La première transcription le télécharge depuis huggingface.co (~264 Mo, vérifié par SHA-256, écrit de façon atomique pour qu'un téléchargement interrompu ne puisse jamais être utilisé) : c'est le seul moment où la transcription a besoin du réseau. Ensuite, elle fonctionne entièrement hors ligne, sur un backend choisi à l'exécution : Metal sur Apple Silicon, Vulkan sous Windows et Linux avec repli sur le CPU, et le CPU sur les Mac Intel.

Le minutage des mots vient des horodatages de jetons DTW de Whisper lui-même, puis il est recalé sur l'audio : chaque limite est ramenée au moment le plus silencieux qui la précède. C'est ce qui fait tomber une coupe pilotée par la transcription là où le mot commence réellement, et non une syllabe trop tard.

## Sous-titres {#captions}

Les sous-titres sont une **vue en direct de la transcription**, et non un texte généré qu'il faudrait ensuite entretenir. Modifiez la transcription, changez les réglages des sous-titres ou déplacez des clips sur la timeline, et les sous-titres s'adaptent dès l'image suivante : aucune étape de régénération, aucune copie périmée à réconcilier.

Dans l'onglet **Transcription** de l'inspecteur, cliquez sur **Sous-titres** :

| Section | Réglages |
|---|---|
| **Afficher les sous-titres** | Activation générale, pour l'aperçu comme pour l'export. |
| **Langue** | *Original (transcription)*, ou toute couche de traduction que vous avez générée. |
| **Texte** | Police, taille, gras, couleur du texte. |
| **Fond** | Bandeau derrière le texte : **Aucune**, **Sombre** ou **Claire**, et son opacité. |
| **Position** | **Bas** ou **Haut**, avec la distance depuis ce bord (0–50 % du cadre) ; **Gauche**, **Centre** ou **Droite**, avec la distance depuis ce côté (0–25 %, aucune pour Centre). |
| **Longueur des lignes** | Nombre minimum et maximum de mots par ligne (1–12). Le texte est réparti en lignes dans cette plage. |

Tout ce qui se trouve dans **Position** se mesure par rapport au **cadre exporté**, et non à la vidéo qu'il contient. Les sous-titres restent là où vous les avez placés quand vous changez la marge, et ils peuvent se trouver dans la zone de marge : réglez la distance verticale sur 0 et le texte vient se coller au bord haut ou bas du cadre. Les sous-titres longs s'étendent à l'opposé du bord auquel ils sont ancrés : un sous-titre en bas s'étend vers le haut, un sous-titre en haut s'étend vers le bas.

La taille s'exprime en pixels pour un cadre de 1080 pixels de haut et suit la sortie réelle : les sous-titres ont donc le même aspect en 720p, en 1080p ou en source. L'aperçu et l'export partagent le même code de mise en page : ce que vous voyez est ce qui est incrusté. L'incrustation est d'ailleurs la seule forme qu'ils prennent dans l'éditeur et la CLI : ni l'un ni l'autre n'écrit de fichier `.srt` ou `.vtt` à côté de la vidéo, donc la personne qui la regarde ne peut pas les désactiver. Un agent peut en écrire un avec l'outil `exportCaptions`, calé sur la vidéo exportée ([Montage par IA](./ai-editing.md#letting-an-agent-make-the-whole-video)). Le [comparatif des sous-titres locaux](/features/captions/) cite des enregistreurs qui écrivent bien un fichier de sous-titres.

### Traduction {#translation}

Choisissez une langue cible et cliquez sur **Traduire**. La liste propose quinze langues cibles : anglais, français, espagnol, allemand, italien, portugais, néerlandais, polonais, turc, russe, arabe, hindi, japonais, coréen et chinois.

La traduction passe par le fournisseur de LLM que vous avez connecté (voir [Montage par IA](./ai-editing.md)) : c'est la seule fonction des sous-titres qui a besoin du réseau. Elle est stockée **à côté** de la transcription, jamais dedans : le texte d'origine et son minutage restent intacts, vous pouvez revenir à *Original* à tout moment, et supprimer une traduction laisse l'enregistrement exactement tel qu'il était. Relancer la traduction après avoir ajouté des séquences ne coûte que le nouveau contenu, et tout ce que le modèle ne renvoie pas est remplacé par les mots d'origine au lieu d'être inventé.

:::note
Les projets créés avec l'ancienne fonction « générer des sous-titres » contiennent le texte des sous-titres sous forme de vraies annotations, qui s'afficheraient par-dessus la couche en direct. Le volet Sous-titres les détecte et propose de les supprimer ; il demande d'abord, puisque cela efface des données.
:::

## Montage par la transcription {#transcript-editing}

### OpenScreen 3 sous Windows {#openscreen-3-on-windows}

Ouvrez **Édition → Transcription**. Le texte de tous les clips s’affiche à côté de la vidéo. Les chiffres dans la marge indiquent les changements de clip et le temps de lecture. Les points représentent les silences. Cliquez sur un mot ou dans un silence pour retrouver cet instant dans la vidéo. Si vous avez dupliqué un clip, vous pouvez modifier une copie sans toucher aux autres.

Vous avez oublié une phrase dans votre démo ? Si l’écran montre déjà la bonne étape pendant un silence, cliquez dans les points et choisissez **Refrappe**. La vidéo continue de défiler pendant la phrase. Pour laisser le temps de finir l’explication, choisissez **Insertion**. Un nouveau clip fige l’image à cet endroit et décale la suite de la démo.

Le menu près du curseur propose **Insertion** au milieu des mots et **Refrappe** dans un silence ou sur une sélection. Vous pouvez changer de mode avant de taper ou de vous enregistrer. Les mots déjà écrits restent en place. S’il manque du temps pour votre texte, cliquez sur **Prolonger** pour figer l’image le temps nécessaire.

| Votre objectif | Comment faire |
|---|---|
| Corriger une erreur de transcription | Sélectionnez le mot et tapez la correction. Laissez **Voix** désactivé pour garder le son. Les sous-titres suivent le texte. |
| Modifier ce qu’on entend | Sélectionnez le passage, modifiez le texte et activez **Voix**. Vous pouvez terminer vos autres modifications avant de lancer la génération. |
| Effacer la voix en gardant la vidéo | Sélectionnez les mots et appuyez sur `Backspace` (Retour arrière), ou choisissez **Effacer la voix** sur un mot. Le clip conserve sa durée, même sur une image figée. |
| Couper le son et l’image | Sélectionnez le passage et appuyez sur `Ctrl+Backspace` ou cliquez sur les ciseaux. Le montage raccourcit. |
| Raccourcir un silence | Sélectionnez uniquement des points et appuyez sur `Backspace`. Vous pouvez aussi appuyer sur cette touche à la fin du silence. |
| Rétablir un passage | Survolez un marqueur dans la marge des temps pour voir son effet. Cliquez pour annuler une coupe, retrouver les mots et le son enregistrés ou retirer une voix ou une caméra générée. |

#### S’enregistrer à l’emplacement du curseur {#record-in-place}

Choisissez un emplacement et cliquez sur le micro ou appuyez sur `Ctrl+M`. **Insertion** fige l’image et **Refrappe** lance la lecture pendant que vous parlez. Surveillez le niveau sonore et arrêtez l’enregistrement lorsque vous avez terminé. La transcription locale démarre alors. Le texte apparaît dans l’éditeur et vous pouvez écouter la prise avant de choisir **Garder la voix** ou **Texte seul**.

#### Ajouter une voix ou une caméra {#add-voice-or-camera}

Sélectionnez des mots et choisissez **Voix**, **Caméra** ou les deux. En bas du panneau, les commandes **Compléter** permettent de traiter les passages auxquels il manque un média. Le violet signale une voix demandée ou générée. Un soulignement bleu marque une demande de caméra. Si le son est exploitable, vous pouvez ajouter une caméra en gardant la voix.

Cliquez sur **Générer** pour vérifier les passages concernés, les médias réutilisables en cache et les nouvelles demandes. S’il manque un élément, suivez le lien vers **Paramètres IA → Voix et lip-sync**. Vous pouvez enregistrer une référence de dix secondes avec votre caméra et votre micro. La synchronisation labiale s’appuie sur une vidéo existante, ce qui peut entraîner des mouvements répétitifs sur un passage plus long.

Lisez le récapitulatif avant de cliquer sur **Confirmer et générer**. Les nouvelles demandes peuvent transmettre à fal.ai le texte, le son et la vidéo sélectionnés et consommer des crédits. Vous pouvez continuer à travailler ailleurs dans l’éditeur pendant la génération. Cliquez sur **Annuler** pour l’arrêter.

Pour retirer uniquement la caméra générée, cliquez sur son marqueur dans la marge. Vous retrouverez la webcam d’origine s’il y en avait une, ou l’écran seul dans le cas contraire. Si vous retirez une voix générée, le texte saisi reste en place et vous retrouvez le son ou le silence précédent.

### OpenScreen 2.5.0 {#openscreen-250}

L'onglet **Transcription** affiche la transcription agrégée de tous les clips de la timeline. C'est une vue texte en direct de votre enregistrement :

- Sélectionnez un mot ou une série de mots et appuyez sur `Backspace`/`Delete` pour marquer ce passage comme ignoré : il est retiré de la lecture et de l'export, exactement comme une région de coupe sur la timeline, mais piloté depuis le texte.
- Les passages ignorés apparaissent barrés en rouge. Survolez-en un pour le rétablir.
- Les silences sont signalés dans le texte et peuvent être coupés ou rétablis de la même façon.

Pas de mise en ligne, pas de cloud : tout cela s'appuie sur la transcription déjà présente dans votre projet.
