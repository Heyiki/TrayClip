# TrayClip

<div align="center">
  <img src="public/logo.png" alt="TrayClip" width="128" />
</div>

<p align="center">
  TrayClip 是一款纯本地剪贴板工具，专注于历史记录、分组、置顶、快捷键和主窗口快速调用，不依赖任何线上接口。
</p>

---

<div align="center">

[English](README.md) | 简体中文

</div>

<div align="center">
  <img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-blue.svg" />
  <img alt="React 19" src="https://img.shields.io/badge/React-19-61dafb.svg?logo=react" />
  <img alt="TypeScript" src="https://img.shields.io/badge/TypeScript-5.6-3178c6.svg?logo=typescript" />
  <img alt="Rust stable" src="https://img.shields.io/badge/Rust-stable-9978c6.svg?logo=rust" />
  <img alt="Tauri" src="https://img.shields.io/badge/Tauri-2.0-3018c6.svg?logo=tauri" />
</div>

---

## 特性

- 纯本地存储，数据保留在用户本机，不依赖云端服务
- 剪贴板历史记录，支持纯文本、富文本、图片和文件路径
- 分组管理、置顶、按历史条数自动清理
- 主窗口：支持快捷键呼出、搜索和快速复制
- 文本多选：按列表顺序以换行符合并复制完整纯文本
- 亮色 / 暗色主题切换，支持界面语言切换
- 托盘常驻，窗口关闭时可隐藏到托盘或直接退出
- 仅主 WebView 常驻，链接提示窗按需创建，关闭后销毁
- 支持数据备份和恢复，便于迁移或重装
- 支持 Windows / macOS / Linux

## 设置项

- 历史记录保留条数：5 到 10000
- 暂停采集剪贴板
- 采集排除：添加或移除应用，也可从有来源标识的记录右键菜单排除应用
- 复制后行为：无 / 快捷粘贴 / 隐藏窗口
- 链接提示
- 开机自动启动
- 关闭窗口行为：隐藏到托盘 / 直接退出 / 每次询问
- 窗口呼出位置：屏幕中间 / 跟随鼠标
- AI 增强：API 地址、API Key、模型名称、AI 翻译
- 快捷键：可自定义主窗口快捷键

## 采集排除

在设置中添加 Windows/Linux 应用的完整可执行文件路径，或 macOS 的 Bundle ID。
Windows/Linux 也可通过文件选择器添加。名单保存后立即生效，不删除已有记录。
旧记录未保存应用标识时，不能通过右键添加规则，可在设置中手动添加。
Windows 按剪贴板所属进程路径匹配；macOS/Linux 按前台应用尽力识别，Wayland 通常无法识别。
来源不明时仍会采集，因此不能保证拦截所有敏感内容；敏感操作建议暂停采集。

## 快捷键

| 功能 | Windows / Linux | macOS |
| --- | --- | --- |
| 打开主窗口 | `Ctrl+Shift+V` | `⌃+P` |
| 复制第 1～9 条结果 | `Ctrl+1`～`Ctrl+9` | `Command+1`～`Command+9` |
| 聚焦搜索框 | `Ctrl+F` | `Command+F` |
| 选择 / 复制选中记录 | `↑` / `↓`，再按 `Enter` | `↑` / `↓`，再按 `Enter` |
| 范围选择文本 | `Shift+点击` 或 `Shift+↑/↓` | `Shift+点击` 或 `Shift+↑/↓` |
| 追加 / 取消单条文本 | `Ctrl+点击` | `Command+点击` |

打开主窗口的全局快捷键可以在设置页中重新录入，其余为固定的窗口内快捷键。唤起后聚焦列表而非搜索框，按方向键选中第一条结果；数字快捷键对应当前筛选列表前九条，搜索框聚焦时也可使用。焦点规则和例外详见[帮助文档](HELP_ZH.md#键盘操作)。

多选文本后，按 `Enter` 或悬浮多选工具栏的复制按钮，即可按当前列表顺序以换行符合并全文。富文本只取纯文本部分，不合并图片或文件。合并复制遵循「复制后行为」设置，自动粘贴仅支持 Windows。按 `Esc` 或工具栏取消按钮清空多选，详见[文本多选与合并](HELP_ZH.md#文本多选与合并)。

## 帮助文档

- [HELP.md](HELP.md)
- [HELP_ZH.md](HELP_ZH.md)

## 开发环境

- Node.js 22+
- Rust stable（与 CI 一致）
- npm 10+

## 启动

```bash
npm install
npm run tauri:dev
```

## 构建

```bash
npm run build
npm run tauri:build
```

Rust 测试会嵌入前端产物，需先执行 `npm run build`，再运行 `cargo test --locked --manifest-path src-tauri/Cargo.toml --future-incompat-report`。剪贴板监听使用 `clipboard-master` 4.1，`windows-sys` 仅作为 Windows 平台依赖。发布流程使用 `actions/setup-python@v6`，其内部 Node 运行时与项目构建使用的 Node 版本相互独立。

## 局域网互传（可选扩展）

两台电脑连接同一 IPv4 局域网，在「设置 → 数据 → 局域网互传」安装并开启扩展。打开标题栏「互传」，在两端分别核对对方窗口顶部的设备码并确认配对。仅信任允许自动向本机发送内容的设备。发现使用 UDP 43862 广播，传输使用加密 TCP 连接。关闭扩展后停止监听。

右键剪贴板记录选择「发送到设备」，或在互传页拖入、选择文件，再点击目标设备旁的「发送」。文本（富文本取纯文本）和剪贴板图片进入历史，不覆盖系统剪贴板。普通文件按顺序保存到接收目录，同名自动改名。一次最多 256 项，不支持文件夹、自动同步或断点续传。卸载会清除配对，保留已接收文件。

本地开发用 `npm run transfer:dev`，打包用 `npm run transfer:build`（需要 Python 3）。在设置中本地导入本次生成的 `src-tauri/target/transfer/trayclip-transfer-<target>.bin`。主程序仅接受构建时锁定的 SHA-256；普通构建不包含互传清单。发布工作流单独上传各平台引擎。运行 `python scripts/test-transfer.py` 可在回环地址测试两个独立进程。

## 目录

- `src/` 前端界面（React + TypeScript）
- `src-tauri/` 桌面端后端（Rust + Tauri v2）

## 开源协议

[MIT](LICENSE)
