# Gloss

Gloss 是一个轻量、安静的桌面英文阅读与写作助手。选中文本，按下快捷键，即可在当前页面上以液态玻璃浮层完成理解、翻译或地道改写——不用切窗口，也不用反复选模式。

<p align="center">
  <img src="docs/screenshots/hero-read.png" width="760" alt="Gloss 0.2 Read 模式：Windows 11 原生液态玻璃浮层，即时翻译与语气解读">
</p>

## 零决策，不打断当前页面

- **智能双模式（Read / Write）**：按下快捷键即刻流式输出，不再先弹菜单让你选择。阅读英文自动进入 **Read**（自然译文与语境说明）；在输入框中或选中中文草稿自动进入 **Write**（直接输出地道英文表达）。
- **按需展开（Breakdown / Ask）**：默认只给最干净的答案；需要深挖句式与地道用法时一键点 **Breakdown**，或直接点 **Ask** 继续追问、划词解释。
- **原生液态玻璃界面**：在 Windows 11 上基于 DWM Transient Acrylic + 高光边框实现无原生标题栏残影的通透浮层，流式输出丝滑无跳动。
- **动态 GPT-6 模型目录**：登录 ChatGPT 账号即可自动同步实时可用 Codex 模型（默认 `gpt-6.2-sol`，可在 Settings 随时切换 `gpt-6-luna`、`gpt-6.3-astra` 等），自动匹配最低延迟推理档位。
- **学习画像**：在阅读与追问中静默记录 CEFR 估计与观察，随时在 Settings 中查看。

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/write.png" alt="Gloss Write 模式：中文草稿一键润色为地道英文并复制"></td>
    <td width="50%"><img src="docs/screenshots/settings.png" alt="Gloss Settings：液态玻璃设置面板与实时 GPT-6 模型选择器"></td>
  </tr>
  <tr>
    <td align="center"><strong>Write</strong> — 中文草稿即刻转地道英文</td>
    <td align="center"><strong>Settings</strong> — 实时同步 ChatGPT 模型目录</td>
  </tr>
</table>

## 安装

### Windows（推荐）

支持 Windows 10/11（Windows 11 享有完整原生液态玻璃效果）。前往 [Releases](../../releases) 下载最新的 `Gloss_*_x64-setup.exe` 安装程序，安装后使用可访问 Codex 的 ChatGPT 账号登录即可。

### macOS

Apple Silicon Mac 可前往 [Releases](../../releases) 下载最新的 `Gloss_*_aarch64.dmg`，将 `Gloss.app` 拖入“应用程序”后启动，并在系统设置的“隐私与安全性 → 辅助功能”中允许 Gloss 读取选中文字。更新后若开关已打开却仍提示无权限，请从列表中移除再重新添加固定位置中的 `Gloss.app`。具体验证范围见[验证记录](docs/development.md#macos-验证记录)。

## 使用

1. 在任意应用中选中英文或中文文本。
2. 按 `Ctrl + Alt + Shift + T`（macOS 为 `Control + Option + Shift + T`）唤出 Gloss——无需二次点击，直接流式给出结果。
3. 需要切换视角时按 `Tab` 在 **Read** 与 **Write** 之间瞬切；点 **Copy** 一键复制（可开启复制后自动关闭），或点 **Breakdown** / **Ask** 深入理解。

模型选择、快捷键、主题、代理和开机启动均可在右上角 **Settings** 中随时调整。

## 开发

[开发文档](docs/development.md) · [第三方组件](THIRD_PARTY_NOTICES.md)
