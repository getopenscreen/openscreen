---
id: installation
title: Instalar o OpenScreen no Windows, macOS e Linux
sidebar_label: Instalação
sidebar_position: 2
description: "Instale o OpenScreen no Windows x64, em um Mac com chip Apple ou no Linux x86-64 e confira as permissões de captura."
---

# Instalar o OpenScreen no Windows, macOS e Linux

[Baixe o OpenScreen](/download/) para o seu sistema. Antes de atualizar, faça uma cópia de segurança dos projetos e das gravações.

## Requisitos de sistema {#system-requirements}

- **Windows x64** · Instalador `.exe` ou arquivo portátil `.zip`
- **macOS com chip da Apple** · `.dmg` ou aplicativo em `.zip`
- **Linux x86-64** · AppImage, `.deb` ou `.tar.gz`

## macOS {#macos}

Em um Mac com chip Apple e macOS 13 ou posterior, abra o `.dmg` e arraste o OpenScreen para Aplicativos. Autorize o microfone e a câmera se for usá-los.

- **macOS 15.2 e posterior:** você escolhe a tela ou a janela no seletor do sistema da Apple, e essa escolha é o seu consentimento, então a permissão de **Gravação de Tela** não é necessária. O áudio do sistema pede a sua própria permissão, mais restrita: **Apenas Gravação do Áudio do Sistema**.
- **macOS 13 a 15.1:** o OpenScreen usa o próprio seletor de fonte e precisa da **Gravação de Tela**, que também cobre o áudio do sistema. Nas versões 15.0 e 15.1, o macOS também pergunta de tempos em tempos se o OpenScreen pode acessar a tela diretamente, sem o seletor do sistema: permita.

A **Acessibilidade** é necessária para que o cursor editável padrão grave o formato do cursor e os cliques: nesse modo, apertar gravar sem ela abre a janela de permissões, e a gravação começa quando você concede a permissão e aperta gravar de novo.

## Windows {#windows}

Execute o instalador `.exe` ou extraia todo o `.zip` portátil antes de abrir o OpenScreen. Escolha uma janela ou tela. Se o medidor ficar parado, confira se o Windows permite que aplicativos da área de trabalho usem o microfone.

## Linux {#linux}

Abra o `.deb` no gerenciador de pacotes, torne o AppImage executável ou extraia o `.tar.gz` e execute o programa incluído. No Wayland, confira se o PipeWire e o portal de compartilhamento de tela estão ativos.

### Cliques do mouse no Wayland {#mouse-clicks-on-wayland}

O Wayland não oferece nenhum portal para eventos de entrada, então o OpenScreen lê os pressionamentos do botão esquerdo direto da interface evdev do kernel (`/dev/input/event*`). Por padrão, esses nós de dispositivo são restritos a `root:input`, então uma gravação só distingue um clique de um movimento comum do cursor quando seu usuário tem acesso de leitura a eles.

Nada quebra sem esse acesso — a gravação funciona exatamente como antes, e cada amostra do cursor é simplesmente registrada como movimento.

O escopo é restrito de propósito: a captura de cliques usa só os pressionamentos do botão esquerdo (`BTN_LEFT`) e ignora todos os outros eventos, então as teclas digitadas nunca são registradas. Para desativar o leitor por completo, mesmo onde a permissão existe, defina `OPENSCREEN_DISABLE_CLICK_CAPTURE=1` no ambiente a partir do qual o OpenScreen é iniciado.

#### Recomendado: regra do udev (privilégio mínimo) {#recommended-udev-rule-least-privilege}

Em sistemas em que o systemd-logind gerencia o posto (seat) da área de trabalho local, o caminho mais seguro é dar acesso a esse posto (`TAG+="uaccess"`) somente aos dispositivos apontadores (mouses e touchpads), excluindo explicitamente os teclados. Isso exige suporte do udev a `uaccess`, e assim só o usuário com a sessão ativa no posto tem acesso, sem expor o seu teclado:

1. Crie um arquivo de regras do udev em `/etc/udev/rules.d/70-openscreen-mouse.rules` (o prefixo `70-` é importante para que ele rode antes das regras de posto do systemd):

```bash
sudo tee /etc/udev/rules.d/70-openscreen-mouse.rules << 'EOF'
KERNEL=="event*", SUBSYSTEM=="input", ENV{ID_INPUT_MOUSE}=="1", ENV{ID_INPUT_KEYBOARD}!="1", TAG+="uaccess"
KERNEL=="event*", SUBSYSTEM=="input", ENV{ID_INPUT_TOUCHPAD}=="1", ENV{ID_INPUT_KEYBOARD}!="1", TAG+="uaccess"
EOF
```

2. Recarregue e aplique as regras:

```bash
sudo udevadm control --reload-rules && sudo udevadm trigger --subsystem-match=input
```

Você pode verificar se seu usuário tem acesso aos nós evdev do mouse (por exemplo, `user:<seu-usuario>:rw-`) com:

```bash
getfacl /dev/input/event*
```

## Diferenças entre plataformas {#platform-differences}

O OpenScreen usa a captura nativa do sistema e a GPU para a prévia e a renderização final. O codificador depende do hardware e dos drivers.

| | macOS | Windows | Linux |
|---|---|---|---|
| Pipeline de captura | ScreenCaptureKit | Windows Graphics Capture | PipeWire |
| Cursor personalizado / efeitos de clique | ✅ — cliques e formato do cursor exigem a permissão de Acessibilidade | ✅ | ✅ no Wayland — a captura de cliques exige acesso aos dispositivos evdev do mouse ([detalhes](#mouse-clicks-on-wayland)) |
| Áudio do sistema | Funciona sem configuração; pedido de permissão próprio no macOS 15.2+, coberto pela Gravação de Tela nas versões anteriores | Funciona sem configuração | Exige o PipeWire como servidor de som (padrão no Ubuntu 22.10+ e no Fedora 34+) |
| Exportação MP4 | ✅ | ✅ | ✅ — H.264 na GPU via VAAPI quando a pilha da GPU permite (veja a nota abaixo), por software nos demais casos |
| Exportação GIF | ✅ | ✅ | ✅ |

:::note Exportação MP4 no Linux
O compositor de GPU por trás da pré-visualização ao vivo e da exportação MP4 tem três backends — Direct3D 11 no Windows, Metal no macOS, wgpu/WGSL no Linux — e vem nos três builds. No Linux, uma exportação H.264 entrega cada quadro composto ao `h264_vaapi` sem cópia pela CPU quando o driver da GPU expõe VAAPI *e* o dispositivo Vulkan consegue repassar o quadro como dmabuf (`VK_KHR_external_memory_fd` e `VK_EXT_external_memory_dma_buf`). Quando falta qualquer um desses itens — nenhum render node, um driver sem VAAPI, um dispositivo Vulkan sem essas extensões —, a exportação recorre a um codificador por software e simplesmente demora mais; nada mais muda.
:::

A seguir: o [Início rápido](./quick-start.md) mostra, passo a passo, sua primeira gravação.
