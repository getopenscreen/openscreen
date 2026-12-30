<p align="center">
  <img src="public/openscreen.png" alt="OpenScreen Logo" width="64" />
</p>

# <p align="center">OpenScreen</p>

<p align="center">
  <a href="./README.md">English</a> | <strong>简体中文</strong>
</p>

<p align="center"><strong>在你的 AI 代理中用一句话制作演示视频：</strong></p>

```text
Install the OpenScreen demo skill with `npx skills add getopenscreen/openscreen --skill openscreen-demo -y`, then follow it to make a demo video of this feature.
```

<p align="center"><strong>一款免费、开源的桌面应用，用于录制你的屏幕，并将录制结果制作成精致的产品演示与操作指南。</strong></p>

<p align="center">
  <img src="docs/assets/demo.gif" alt="在 OpenScreen 中编辑录制内容：一键重新设定整段视频风格、在转录文本中删除句子即可从视频中剪除、内置编辑代理在每次点击处自动添加缩放" width="100%" />
</p>

<p align="center">
  <a href="https://github.com/getopenscreen/openscreen/blob/main/LICENSE"><img src="https://img.shields.io/github/license/getopenscreen/openscreen?style=for-the-badge&label=License" alt="License" /></a>
  <a href="https://github.com/getopenscreen/openscreen/releases/latest"><img src="https://img.shields.io/github/v/release/getopenscreen/openscreen?style=for-the-badge&label=Release" alt="Latest Release" /></a>
  <a href="https://github.com/getopenscreen/openscreen/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/getopenscreen/openscreen/ci.yml?style=for-the-badge&label=CI" alt="CI Status" /></a>
  <a href="https://getopenscreen.com/discord"><img src="https://img.shields.io/badge/Discord-Join%20us-5865F2?style=for-the-badge&logo=discord&logoColor=white" alt="Discord" /></a>
  <a href="https://github.com/sponsors/EtienneLescot"><img src="https://img.shields.io/badge/Sponsor-EA4AAA?style=for-the-badge&logo=githubsponsors&logoColor=white" alt="Sponsor" /></a>
  <img src="https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-lightgrey?style=for-the-badge" alt="Platform" />
  <a href="https://www.producthunt.com/products/openscreen-2"><img src="https://img.shields.io/badge/Product%20Hunt-%235%20Product%20of%20the%20Day-DA552F?style=for-the-badge&logo=producthunt&logoColor=white" alt="#5 Product of the Day on Product Hunt" /></a>
</p>

<p align="center">
  <a href="https://trendshift.io/repositories/57147?utm_source=repository-badge&amp;utm_medium=badge&amp;utm_campaign=badge-repository-57147" target="_blank" rel="noopener noreferrer"><img src="https://trendshift.io/api/badge/repositories/57147" alt="getopenscreen/openscreen | Trendshift" width="250" height="55" /></a></p>

> [!NOTE]
> **这是 OpenScreen 的延续开发版本。**[Siddharth Vaddem](https://github.com/siddharthvaddem) 创建了该项目，并在 v1.5.0 之后[归档了原始仓库](https://github.com/siddharthvaddem/openscreen)。经他同意，开发在这里继续进行，沿用相同的名称和相同的 MIT 许可证。

放入一段原始录屏，即可输出可直接发布的作品——无论用于 X、Reddit、YouTube、文档页面还是产品落地页。这是由 Screen Studio 定义的品类，而 OpenScreen 是该品类的开源之作，而非克隆品。

个人与商业用途均 **100% 免费**，没有任何付费墙限制。

**项目状态。** OpenScreen 仍处于积极开发中——可能会遇到不够完善之处，偶尔也会出现破坏性变更，包括 `.openscreen` 项目格式和 CLI。欢迎提交问题反馈：[提交 Issue](https://github.com/getopenscreen/openscreen/issues)。

## 核心功能

- 录制指定窗口，或整个屏幕。
- 录制麦克风和系统音频。
- 摄像头画中画叠加，支持八个吸附位置、可调圆角、镜像和形状选项。
- 自动或手动缩放，支持可调缩放倍率、时长、缓动和像素级精确定位；自动缩放会在你操作时跟随光标移动。
- 自定义光标大小、平滑移动和点击效果，并支持录制后路径平滑处理。
- 为旁白自动生成字幕，完全在本机离线转录、无需上传（支持离线使用），提供可直接用于剪辑视频的可编辑转录文本，并可选配字幕翻译。
- AI 编辑助手：在聊天中描述你想要的编辑，它会直接应用到时间轴——剪辑、缩放、变速、标注、镜头构图。自带 API 密钥（Claude、OpenAI、Gemini、Mistral、OpenRouter、MiniMax 或任何 OpenAI 兼容端点）；默认不启用任何提供方。
- 壁纸、纯色、渐变色或你自己的背景图片。
- 动态模糊。
- 在时间轴上进行裁剪、剪辑和分区间变速控制。
- 文本、箭头和图片标注，附带文字动画预设。
- 时间轴吸附参考线和音频波形，让剪辑更轻松。
- 可自定义键盘快捷键。
- 导出为多种画面比例和分辨率的 MP4 或 GIF，在 GPU 上完成渲染与编码（macOS 上为 Metal，Windows 上为 D3D11，Linux 上为 Vulkan），并支持自动回退到 CPU。
- 支持的语言：阿拉伯语、捷克语、英语、西班牙语、法语、德语、意大利语、日语、韩语、荷兰语、波斯语、波兰语、葡萄牙语（巴西）、俄语、土耳其语、越南语、简体中文和繁体中文。

## 命令行界面（无界面）

OpenScreen 内置面向脚本、CI 和 AI 编程代理的 CLI：无界面录制屏幕、以编程方式编辑 `.openscreen` 项目 JSON（缩放、标注、删减），并使用完整的导出管线渲染 MP4/GIF——不显示可见窗口，加上 `--json` 即输出 NDJSON。

```bash
openscreen record --duration 20 --project demo.openscreen --json
openscreen export demo.openscreen -o demo.mp4 --json
```

请参阅 [CLI 参考文档](https://getopenscreen.com/docs/cli/)。

### 让你的 AI 代理连同视频一起交付功能

将下面这段话粘贴到你的 AI 代理（Claude Code、Codex、Cursor……）中：

```text
Install the OpenScreen demo skill with `npx skills add getopenscreen/openscreen --skill openscreen-demo -y`, then follow it to add a video of this change to the PR.
```

该技能会自动完成一切配置：如果缺少 OpenScreen，它会在你同意后安装，连接其 MCP 服务器，然后请你打开一个新会话并说出 *"continue the OpenScreen demo"*——这是唯一需要由你完成、代理无法自行处理的步骤。
如果在 Claude Code 中手动配置，只需执行以下两条命令，其中 `<executable>` 是 OpenScreen 在你系统上的可执行文件路径（[查看查找方式](https://getopenscreen.com/docs/cli/#running-the-cli)）：

```bash
claude mcp add openscreen -- "<executable>" mcp
npx skills add getopenscreen/openscreen --skill openscreen-demo
```

配置完成后，只需说：*"Add a video of this change to the PR."*（为这次改动在 PR 中添加一段演示视频）。AI 代理会规划分镜、录制应用、用 OpenScreen 自身的编辑工具剪辑素材、导出 MP4、逐帧检查成片并附到 Pull Request 中，审阅者即可就地观看。如果你想制作发布演示视频，它还会为你起草一条 X 推文，并且只有在你明确同意后才会发布。Codex 及其他客户端的配置方法见 [AI 编辑文档](https://getopenscreen.com/docs/ai-editing/#letting-an-agent-make-the-whole-video)。

## 安装

每个平台下方都提供了推荐的安装方式。在 Windows 上推荐使用 Microsoft Store；其他平台则使用 [GitHub Releases](https://github.com/getopenscreen/openscreen/releases) 页面的安装程序。

### 系统要求

- **Windows**：最低要求 Windows 10 版本 1903（内部版本 18362）搭配 Intel 第 8 代 / AMD Ryzen 2000 系列或更新处理器；推荐 Windows 11 搭配 Intel 第 12 代 / AMD Ryzen 4000 系列或更新处理器
- **macOS**：macOS 13（Ventura）或更高版本——ScreenCaptureKit 采集所需
- **Linux**：原生 X11 采集不需要 ScreenCast 门户；Wayland 采集需要 `xdg-desktop-portal` 和 PipeWire，系统音频也需要 PipeWire；缺少这些组件时仍可通过浏览器采集回退方案进行录制，但功能会有所减少（参见[平台差异](#平台差异)）
- **内存**：最低 8 GB，推荐 16 GB

完整配置表以及关于旧款集成显卡的说明，见[系统要求](https://getopenscreen.com/docs/installation#system-requirements)。

### macOS

通过 [Homebrew](https://formulae.brew.sh/cask/openscreen) 安装：

```bash
brew install --cask openscreen
```

或者直接从 [Releases 页面](https://github.com/getopenscreen/openscreen/releases)下载 `.dmg` 安装程序，并将 OpenScreen 拖入“应用程序”文件夹。从 1.9.0 起的版本均使用 Developer ID 证书签名并经过 Apple 公证，因此 Gatekeeper 不会拦截，也无需在终端中执行任何额外步骤。

首次启动时，请打开 **系统设置 > 隐私与安全性** 并授予 OpenScreen 所需的两项权限：**屏幕录制**和**辅助功能**。在两项权限都授予之前，无法开始录制。

> [!NOTE]
> **macOS 15 及更高版本会定期重新询问屏幕录制权限。** 该提示来自 macOS 系统本身，适用于所有第三方录屏软件——这并不表示你的安装有问题或某次更新破坏了应用。系统询问时再次允许即可。

> [!NOTE]
> **从 1.9.0 之前的版本升级？** 早期版本没有使用 Developer ID 证书签名，而 macOS 会将“屏幕录制”和“辅助功能”授权与应用签名绑定在一起——因此系统无法识别新版本与旧版本是同一个应用，之前授予旧版本的权限也不会延续。如果授予权限后新版本仍然无法录制，请在 **系统设置 > 隐私与安全性** 中将 OpenScreen 的旧条目从“屏幕录制”和“辅助功能”列表中移除，再重新启动应用并在提示时重新授权。

> [!NOTE]
> **选择录制内容或倒计时开始时 OpenScreen 立即退出？** 这通常是由“关闭最后一个窗口时自动退出应用”类工具引起的，例如 [Vorssaint](https://github.com/vorssaint/vorssaint-utils) 的 **Quit on close** 选项。这类工具不会把悬浮在其他窗口之上的 OpenScreen 录制栏算作常规窗口，因此一旦录制栏隐藏或来源选择窗口关闭，就会退出 OpenScreen。请将 OpenScreen 加入该工具的例外列表，或关闭该选项。[常见问题](https://getopenscreen.com/docs/faq#why-does-openscreen-quit-on-macos-when-i-choose-what-to-record)中介绍了如何排查是哪个应用要求 OpenScreen 退出的。

### Windows

**推荐方式——Microsoft Store**

[从 Microsoft Store 获取 OpenScreen](https://apps.microsoft.com/detail/9MXQ1HQJL5G5)，或在终端中运行：

```powershell
winget install --source msstore OpenScreen
```

Microsoft 会在认证过程中为 Store 安装包签名，因此安装时不会出现安全警告，且会自动更新。

**替代方案——独立安装程序**

从 [Releases 页面](https://github.com/getopenscreen/openscreen/releases)下载 `.exe`。页面同时提供 x64（`Openscreen.Setup.<version>-x64.exe`）和 ARM64（`Openscreen.Setup.<version>-arm64.exe`）安装程序——在 ARM64 设备上，x64 版本会通过转译运行，录制表现较差，请选择 ARM64 版本。如果你无法访问 Microsoft Store（如 Windows LTSC、受管控的工作电脑、离线安装或需要特定旧版本），请使用此方式。

> [!NOTE]
> `.exe` 没有代码签名，因此 Windows SmartScreen 会显示 **“Windows 已保护你的电脑”** 并提示发布者未知。选择 **更多信息** → **仍要运行** 即可继续。
>
> 这并不表示下载文件有问题：未签名的安装程序是按单个文件累积 SmartScreen 信任度的，因此无论此前有多少人安装过旧版本，全新构建的文件一开始都会被标记为不受信任。此处也没有可验证的签名。如果你需要经过校验的渠道，请使用上方的 Store 版本。如果使用 `.exe`，请仅从此处链接的 Releases 页面下载。

> [!NOTE]
> **在 Windows 10 上使用 OpenScreen 2.0.0 时录制栏无法点击？** 请运行 `setx OPENSCREEN_DISABLE_CONTENT_PROTECTION 1`，从系统托盘图标退出 OpenScreen，再重新启动。之后录制栏可能会出现在录制画面中。[常见问题](https://getopenscreen.com/docs/faq#why-cant-i-click-the-recording-bar-on-windows-10)中说明了修复发布后如何撤销该设置。

### Linux

每个版本都会在 [Releases 页面](https://github.com/getopenscreen/openscreen/releases)发布四种安装包，请选择与你发行版匹配的一种：

**Debian / Ubuntu / Pop!_OS（`.deb`）**
```bash
sudo apt install ./Openscreen-Linux-*.deb
```

**Fedora / RHEL / CentOS（`.rpm`）**
```bash
sudo dnf install ./Openscreen-Linux-*.rpm
```

**Arch / Manjaro（`.pacman`）**
```bash
sudo pacman -U Openscreen-Linux-*.pacman
```

**任意发行版（`.AppImage`）**
```bash
chmod +x Openscreen-Linux-*.AppImage
./Openscreen-Linux-*.AppImage
```

**NixOS / Nix（flake）**

免安装试用：
```bash
nix run github:getopenscreen/openscreen
```

安装到你的用户配置：
```bash
nix profile install github:getopenscreen/openscreen
```

用于 NixOS 系统配置（flake）：
```nix
{
  inputs.openscreen.url = "github:getopenscreen/openscreen";

  outputs = { nixpkgs, openscreen, ... }: {
    nixosConfigurations.<host> = nixpkgs.lib.nixosSystem {
      modules = [
        openscreen.nixosModules.default
        { programs.openscreen.enable = true; }
      ];
    };
  };
}
```

Home Manager 用户可使用 `openscreen.homeManagerModules.default`，并配置相同的 `programs.openscreen.enable = true;`。

根据你的桌面环境，你可能需要授予屏幕录制权限。

**沙盒错误：** 如果 AppImage 因 “sandbox” 错误无法启动，请加上 `--no-sandbox` 参数运行：
```bash
./Openscreen-Linux-*.AppImage --no-sandbox
```

### 平台差异

编辑器与导出中的所有功能在 macOS、Windows 和 Linux 上完全一致：缩放、背景、动态模糊、裁剪/剪辑/变速、模糊遮挡区域、标注、自动字幕、AI 编辑、项目管理、导出以及全部语言支持。三个平台现在都通过原生采集管线录制，剩余差异比以往更小：

- **原生录制**：macOS（ScreenCaptureKit）、Windows（Windows Graphics Capture）以及 Linux（通过 ScreenCast 门户的 PipeWire，或在没有门户的 X11 桌面上的原生 X11 采集）均采用原生管线，以获得更高画质与干净的窗口级采集。在 Linux 上，若原生辅助程序不可用，浏览器采集管线仍会作为自动回退方案。
- **自定义光标**：在 macOS 和 Windows 上会采集真实光标的形状、类型和点击。在 X11 上，辅助程序通过 XFixes 采集光标形状、通过 XInput2 采集鼠标按键，无需访问 `/dev/input`。在 Wayland 上，Linux 通过门户采集光标位置和形状，因此可编辑光标叠加层同样可用。Wayland 上也支持点击效果，但并非经由门户实现——Wayland 没有提供鼠标按键门户，因此采集辅助程序会从 evdev 读取左键事件，这需要读取鼠标设备的权限：可通过针对指针设备的 udev 规则（推荐）或加入 `input` 用户组来配置，详见[Wayland 上的鼠标点击](https://getopenscreen.com/docs/installation#mouse-clicks-on-wayland)。没有该权限不会影响正常录制，只是每次光标采样都会被记录为普通移动。
- **摄像头**：三个平台都会将摄像头画面作为独立文件保存在屏幕录制文件旁边。Windows 由原生录制辅助程序直接采集摄像头；macOS 和 Linux 则在应用内录制。三个平台均支持以画中画形式叠加。
- **系统音频**支持因操作系统而异：
  - **macOS**：所有受支持的版本均可正常使用。在 macOS 14.2 及更高版本上会提示授予音频采集权限。
  - **Windows**：开箱即用。
  - **Linux**：需要 PipeWire（Ubuntu 22.04+、Fedora 34+ 默认搭载）。较旧的纯 PulseAudio 环境可能无法采集系统音频（麦克风仍应可用）。

## 官方链接

本仓库是由社区维护的 OpenScreen 延续版本。

官方 / 可信链接：

* 社区延续仓库：[https://github.com/getopenscreen/openscreen](https://github.com/getopenscreen/openscreen)
* 官方网站：[https://getopenscreen.com](https://getopenscreen.com)
* Microsoft Store：[https://apps.microsoft.com/detail/9MXQ1HQJL5G5](https://apps.microsoft.com/detail/9MXQ1HQJL5G5)
* Homebrew：`brew install --cask openscreen`
* 原始已归档仓库：[https://github.com/siddharthvaddem/openscreen](https://github.com/siddharthvaddem/openscreen)（止步于 v1.5.0，其 `siddharthvaddem/openscreen` Homebrew tap 亦然）

为确保安全，请仅从本仓库关联的官方 GitHub Releases、上方 Microsoft Store 页面或官方 Homebrew cask 安装 OpenScreen。GitHub 上的其他 Fork 以及使用 OpenScreen 名称的第三方网站，除非在此明确列出，否则均与本延续项目无关。不存在名为 `getopenscreen/tap` 的 Homebrew tap。

## 社区

OpenScreen 由社区驱动。如果你需要帮助、希望反馈问题，或想与其他用户和贡献者交流：

- 💬 **Discord** — [加入 OpenScreen Discord](https://getopenscreen.com/discord) 获取实时帮助、作品展示与交流讨论
- 🐞 **[GitHub Issues](https://github.com/getopenscreen/openscreen/issues)** — 提交缺陷报告与功能建议
- 🗺️ **[路线图](./ROADMAP.md)** — 查看我们接下来的开发计划
- ❤️ **赞助支持项目** — [GitHub Sponsors](https://github.com/sponsors/EtienneLescot) 或 [Ko-fi](https://ko-fi.com/etiennelescot)

## 贡献者

感谢每一位为 OpenScreen 做出贡献的伙伴！

[![Contributors](https://contrib.rocks/image?repo=getopenscreen/openscreen)](https://github.com/getopenscreen/openscreen/graphs/contributors)

贡献者头像墙由 [contrib.rocks](https://contrib.rocks) 生成。

---

## 许可证

本项目采用 [MIT 许可证](./LICENSE) 开源。使用本软件即表示你同意作者不对因使用本软件而产生的任何问题、损害或索赔承担责任。
