---
id: effects
title: Effets personnalisés
description: "Demandez à un agent IA un effet visuel que les réglages n'offrent pas. Il écrit un shader GPU qu'OpenScreen dessine dans l'aperçu et dans chaque export."
keywords:
  - effets vidéo personnalisés
  - effets shader
  - WGSL
  - effets vidéo IA
  - effets GPU
---

# Effets personnalisés

Quand les réglages n'ont pas le rendu que vous cherchez, demandez-le à un agent : une onde à chaque clic, un vignettage qui respire, un fondu au noir sur les dernières secondes. L'agent écrit l'effet sous la forme d'un petit shader GPU, et OpenScreen le dessine dans l'aperçu et dans chaque export, MP4 comme GIF, sous Windows, macOS et Linux.

Les effets viennent d'un agent : le chat intégré, ou un client MCP comme Claude Code ou Codex (voir [Montage par IA](./ai-editing.md)). Une fois l'effet dans le projet, vous le réglez vous-même dans l'éditeur.

## Demander un effet {#asking-for-an-effect}

Décrivez le résultat attendu. Par exemple, « Termine par un fondu au noir de deux secondes, sous-titres compris. » Vérifiez les dernières images dans l’aperçu.

Un effet sait où est le curseur et où chaque clic a eu lieu, où se trouvent l'enregistrement et la webcam dans la vidéo après les zooms et la disposition, et quel est le moment. Un halo peut donc suivre la souris, et une onde partir de chaque clic, où que le zoom l'ait déplacé.

## Dans l'éditeur {#in-the-editor}

Sélectionnez l’effet sur la timeline. Déplacez le bloc pour changer son point de départ ou faites glisser ses bords pour régler sa durée.

Cliquez sur un bloc pour ouvrir son inspecteur :

- **Un contrôle pour chaque réglage** que l'agent a donné à l'effet : un curseur, un interrupteur, une couleur ou un point.
- **S'applique à**, là où l'effet est dessiné :
  - **Image**, par défaut : l'enregistrement, la webcam, le curseur et le fond, sous vos annotations et vos sous-titres, qui restent lisibles.
  - **Textes** : les annotations et les sous-titres seulement.
  - **Les deux** : l'image entière, textes compris, pour un fondu au noir qui couvre aussi les sous-titres.

## Coût {#cost}

Le coût est estimé à partir du code, en comptant combien de fois l'effet lit l'image pour chaque pixel. Le même code reçoit le même palier sur tous les ordinateurs. Rien n'est refusé pour son coût : plus l'effet est lourd, plus le passage qui lui convient est court.

| Palier | Effets typiques | Convient à |
|---|---|---|
| **Léger** | vignettage, étalonnage, onde au clic | toute la vidéo |
| **Moyen** | aberration chromatique, petit flou, glitch | quelques dizaines de secondes |
| **Lourd** | gros flou, bokeh | une transition, un temps fort |
| **Très lourd** | raymarching, simulations | quelques secondes : l'export reste exact mais plus lent, et l'aperçu peut ralentir sur un petit GPU |

## Si un effet ne compile pas {#if-an-effect-doesnt-compile}

Le code d'un agent est compilé avant que l'effet soit accepté. Un code qui échoue est refusé avec l'erreur du compilateur, et le projet ne change pas.

## Pour les auteurs d'agents {#for-agent-authors}

Vérifiez le shader WGSL et estimez son coût de calcul avec `checkShaderEffect` sans modifier le projet. Ajoutez-le avec `addEffect`, consultez-le avec `getEffect`, modifiez-le avec `setEffect` ou `setEffectDefinition` et retirez-le avec `removeModifier`.

[Connecter OpenScreen](./guides/agent-demo.md#connect-openscreen)
