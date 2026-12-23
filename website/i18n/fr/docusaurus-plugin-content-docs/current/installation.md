---
id: installation
title: Installer OpenScreen sous Windows, macOS et Linux
sidebar_label: Installation
sidebar_position: 2
description: "Installer OpenScreen sur Windows x64, sur un Mac avec puce Apple ou sur Linux x86-64 et vérifier les autorisations de capture."
---

# Installer OpenScreen sous Windows, macOS et Linux

[Téléchargez OpenScreen](/download/) pour votre système. Si vous mettez l’application à jour, sauvegardez d’abord vos projets et vos enregistrements.

## Configuration requise {#system-requirements}

- **Windows x64** · Installateur `.exe` ou archive portable `.zip`
- **macOS sur puce Apple** · `.dmg` ou application au format `.zip`
- **Linux x86-64** · AppImage, `.deb` ou `.tar.gz`

## macOS {#macos}

Sur un Mac avec puce Apple sous macOS 13 ou ultérieur, ouvrez le `.dmg` et glissez OpenScreen dans Applications. Autorisez l’accès au micro et à la caméra si vous comptez les utiliser.

- **macOS 15.2 et ultérieur :** vous choisissez l'écran ou la fenêtre dans le sélecteur du système d'Apple, et ce choix vaut consentement : aucune autorisation **Enregistrement de l'écran** n'est nécessaire. L'audio système demande sa propre autorisation, plus restreinte : **Enregistrement des sons du système uniquement**.
- **macOS 13 à 15.1 :** OpenScreen utilise son propre sélecteur de source et a besoin de l'autorisation **Enregistrement de l'écran**, qui couvre aussi l'audio système. Sous macOS 15.0 et 15.1, macOS demande aussi de temps en temps si OpenScreen peut accéder directement à l'écran, sans passer par le sélecteur du système : autorisez-le.

**Accessibilité** est nécessaire au curseur éditable, le mode par défaut, pour enregistrer la forme du curseur et les clics : dans ce mode, si vous lancez l'enregistrement sans cette autorisation, la fenêtre d'autorisations s'ouvre. Une fois l'autorisation accordée, relancez l'enregistrement pour qu'il démarre.

## Windows {#windows}

Lancez le programme d’installation `.exe` ou décompressez l’intégralité de l’archive portable `.zip` avant d’ouvrir OpenScreen. Choisissez une fenêtre ou un écran. Si le vumètre reste à zéro, vérifiez que Windows autorise les applications de bureau à utiliser le micro.

## Linux {#linux}

Ouvrez le `.deb` avec votre gestionnaire de paquets, rendez l’AppImage exécutable ou décompressez le `.tar.gz` et lancez le programme fourni. Sous Wayland, vérifiez que PipeWire et le portail de partage d’écran de votre bureau sont actifs.

### Clics de souris sous Wayland {#mouse-clicks-on-wayland}

Wayland n'expose aucun portail pour les événements d'entrée : OpenScreen lit donc les appuis sur le bouton gauche directement depuis l'interface evdev du noyau (`/dev/input/event*`). Par défaut, ces nœuds de périphérique sont réservés à `root:input`. Un enregistrement ne distingue donc un clic d'un simple mouvement du curseur que si votre utilisateur a le droit de les lire.

Rien ne casse sans cet accès : l'enregistrement fonctionne exactement comme avant, et chaque échantillon du curseur est simplement enregistré comme un déplacement.

La portée est volontairement limitée : la capture des clics n'utilise que les appuis sur le bouton gauche (`BTN_LEFT`) et ignore tous les autres événements, si bien que les frappes au clavier ne sont jamais enregistrées. Pour désactiver complètement ce lecteur, même là où l'autorisation existe, définissez `OPENSCREEN_DISABLE_CLICK_CAPTURE=1` dans l'environnement depuis lequel OpenScreen est lancé.

#### Recommandé : règle udev (moindre privilège) {#recommended-udev-rule-least-privilege}

Sur les systèmes où systemd-logind gère le poste (seat) du bureau local, le plus sûr est d'accorder l'accès de ce poste (`TAG+="uaccess"`) aux seuls périphériques de pointage (souris et pavés tactiles), en excluant explicitement les claviers. Cela suppose la prise en charge de `uaccess` par udev, et seul l'utilisateur connecté et actif sur le poste y a alors accès, sans exposer votre clavier :

1. Créez un fichier de règles udev `/etc/udev/rules.d/70-openscreen-mouse.rules` (le préfixe `70-` compte : il fait passer la règle avant les règles de poste de systemd) :

```bash
sudo tee /etc/udev/rules.d/70-openscreen-mouse.rules << 'EOF'
KERNEL=="event*", SUBSYSTEM=="input", ENV{ID_INPUT_MOUSE}=="1", ENV{ID_INPUT_KEYBOARD}!="1", TAG+="uaccess"
KERNEL=="event*", SUBSYSTEM=="input", ENV{ID_INPUT_TOUCHPAD}=="1", ENV{ID_INPUT_KEYBOARD}!="1", TAG+="uaccess"
EOF
```

2. Rechargez et appliquez les règles :

```bash
sudo udevadm control --reload-rules && sudo udevadm trigger --subsystem-match=input
```

Pour vérifier que votre utilisateur a accès aux nœuds evdev de la souris (par exemple `user:<votre-identifiant>:rw-`) :

```bash
getfacl /dev/input/event*
```

## Différences entre plateformes {#platform-differences}

OpenScreen utilise la capture native du système et le GPU pour l’aperçu et le rendu final. Le choix de l’encodeur dépend de votre matériel et de vos pilotes.

| | macOS | Windows | Linux |
|---|---|---|---|
| Chaîne de capture | ScreenCaptureKit | Windows Graphics Capture | PipeWire |
| Curseur personnalisé / effets de clic | ✅ : les clics et la forme du curseur exigent l'autorisation Accessibilité | ✅ | ✅ sous Wayland : la capture des clics exige l'accès aux périphériques evdev de la souris ([détails](#mouse-clicks-on-wayland)) |
| Audio système | Fonctionne sans configuration ; sa propre invite d'autorisation sur macOS 15.2+, couvert par l'autorisation Enregistrement de l'écran sur les versions antérieures | Fonctionne sans configuration | Exige PipeWire comme serveur son (par défaut sur Ubuntu 22.10+, Fedora 34+) |
| Export MP4 | ✅ | ✅ | ✅ : H.264 sur le GPU via VAAPI quand la pile graphique le permet (voir la note ci-dessous), en logiciel sinon |
| Export GIF | ✅ | ✅ | ✅ |

:::note Export MP4 sous Linux
Le moteur de composition GPU qui sert à l'aperçu en direct et à l'export MP4 a trois backends (Direct3D 11 sous Windows, Metal sous macOS, wgpu/WGSL sous Linux) et il est inclus dans les trois builds. Sous Linux, un export H.264 confie chaque image composée à `h264_vaapi` sans copie côté CPU quand le pilote GPU expose VAAPI *et* que le périphérique Vulkan peut transmettre l'image sous forme de dmabuf (`VK_KHR_external_memory_fd` et `VK_EXT_external_memory_dma_buf`). S'il manque l'un de ces éléments (pas de nœud de rendu, un pilote sans VAAPI, un périphérique Vulkan sans ces extensions), l'export se rabat sur un encodeur logiciel et prend simplement plus de temps ; rien d'autre ne change.
:::

Étape suivante : le [Démarrage rapide](./quick-start.md) vous guide dans votre premier enregistrement.
