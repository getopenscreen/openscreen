---
id: faq
title: "Preguntas frecuentes: licencia, privacidad y enlaces"
sidebar_label: Preguntas frecuentes
description: "Licencia de OpenScreen, uso sin conexión, sistemas compatibles, servicios opcionales y resolución de problemas."
keywords:
  - preguntas frecuentes de OpenScreen
  - gratis para uso comercial
  - licencia MIT
  - sin marca de agua
  - grabador de pantalla sin conexión
  - proyecto original de OpenScreen
---

# Preguntas frecuentes sobre OpenScreen

## ¿OpenScreen es gratis para uso comercial? {#is-openscreen-free-for-commercial-use}

**Sí.** OpenScreen se publica bajo la [licencia MIT](https://github.com/getopenscreen/openscreen/blob/main/LICENSE).

- Puedes usarlo, copiarlo, modificarlo, distribuirlo y venderlo. La única condición es conservar el aviso de copyright y de permiso en las copias del software.
- El texto de la licencia cubre el software. No dice nada sobre los videos que hagas con él.
- No hay cuenta, ni plan de pago, ni funciones premium.

## ¿OpenScreen agrega una marca de agua? {#does-openscreen-add-a-watermark}

**No.** Las exportaciones MP4 y GIF no llevan marca de agua, y no existe ninguna versión de pago que la quite. Consulta [Exportación](./export.md) para ver los formatos.

## ¿OpenScreen funciona sin conexión? {#does-openscreen-work-offline}

Graba, edita y exporta en local sin cuenta. Whisper transcribe en tu equipo después de descargar el modelo. Los servicios opcionales de chat, traducción, voz y sincronización labial pueden tener coste.

## ¿Qué datos salen de mi equipo? {#data-sharing}

La generación opcional de voz puede enviar el guion a fal y, para clonar una voz, una muestra de audio. La sincronización labial envía el audio y un fragmento de vídeo. Estos servicios pueden tener coste. Si usas un agente, revisa las solicitudes con `reviewNarration` antes de autorizar una generación de pago con `generateNarration`. Consulta la [guía de demos con un agente](./guides/agent-demo.md).

[Voz y avatar](./voice-and-avatar.md#review) · [Política de privacidad](/privacy/)

## ¿Por qué está vacía la transcripción? {#empty-transcript}

Si hay pistas separadas, Whisper solo transcribe el micrófono. El audio del sistema y la música añadida no generan texto. Si importas un vídeo, escucha el archivo original. Conserva `-voice.wav` y `-system.wav` junto a la grabación si la mueves.

[Transcribir](./captions.md#transcribing)

## ¿Cómo compruebo el coste antes de generar voz? {#check-generation-cost}

Abre **Generar…** y comprueba qué tramos necesitan una solicitud y cuáles pueden reutilizar resultados locales. Consulta las tarifas del proveedor antes de confirmar. Si usas un agente, pídele primero el resultado de `reviewNarration`.

[Voz y avatar](./voice-and-avatar.md) · [Demo con un agente](./guides/agent-demo.md)

## ¿En qué sistemas funciona OpenScreen? {#which-systems-does-openscreen-run-on}

- **Windows x64** · Instalador `.exe` o `.zip` portátil
- **macOS con chip de Apple** · `.dmg` o aplicación en `.zip`
- **Linux x86-64** · AppImage, `.deb` o `.tar.gz`

En [Instalación](./installation.md) están los pasos para cada plataforma.

## ¿Es este el proyecto OpenScreen original? {#is-this-the-original-openscreen-project}

**Es su continuación.**

- Siddharth Vaddem creó OpenScreen y archivó el [repositorio original](https://github.com/siddharthvaddem/openscreen).
- El desarrollo pasó a [getopenscreen/openscreen](https://github.com/getopenscreen/openscreen) con su aprobación, con el mismo nombre y la misma licencia MIT.
- El README archivado ahora remite a este repositorio. Lo mantiene Etienne Lescot, uno de los colaboradores principales del proyecto original.
- El repositorio archivado no recibe actualizaciones. La entrada del blog [Picking up OpenScreen (en inglés)](/blog/2026/06/15/picking-up-openscreen/) explica el traspaso.

## ¿OpenScreen tiene relación con openscreen.io u openscreen.net? {#is-openscreen-related-to-openscreenio-or-openscreennet}

- **openscreen.io:** no. Es otro producto, Open Screen, que su sitio presenta como un grabador de pantalla para macOS. OpenScreen no está afiliado a él.
- **openscreen.net:** no es un sitio oficial de OpenScreen.

## ¿Cuáles son los enlaces oficiales de OpenScreen? {#what-are-the-official-openscreen-links}

| Qué | Enlace |
|---|---|
| Sitio web | [getopenscreen.com](https://getopenscreen.com/) |
| Código fuente, versiones e incidencias | [github.com/getopenscreen/openscreen](https://github.com/getopenscreen/openscreen) |
| Discord | [getopenscreen.com/discord](https://getopenscreen.com/discord/) |
| Proyecto original, archivado y de solo lectura | [github.com/siddharthvaddem/openscreen](https://github.com/siddharthvaddem/openscreen) |

Los errores y las solicitudes de funciones se reportan en [GitHub Issues](https://github.com/getopenscreen/openscreen/issues).

## ¿Qué no hace OpenScreen? {#what-doesnt-openscreen-do}

- **Compartir desde un servicio alojado.** No hay enlaces para compartir, almacenamiento en la nube, espacios de trabajo en equipo ni comentarios. Tus archivos se quedan en tu disco. Consulta [OpenScreen como alternativa a Loom](/alternatives/loom/).
- **Transmisión en vivo.** Consulta [OpenScreen vs. OBS Studio](/compare/openscreen-vs-obs/).
- **Dispositivos móviles.** No hay app móvil, ni captura en iOS o Android.

## ¿Cómo empiezo? {#how-do-i-get-started}

1. Descarga el instalador para tu sistema desde la [página de descarga](/download/).
2. Sigue [Instalación](./installation.md) para tu plataforma.
3. Graba, recorta y exporta un primer video con el [Inicio rápido](./quick-start.md).
