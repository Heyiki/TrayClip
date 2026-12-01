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
  <img alt="Rust" src="https://img.shields.io/badge/Rust-1.75-9978c6.svg?logo=rust" />
  <img alt="Tauri" src="https://img.shields.io/badge/Tauri-2.0-3018c6.svg?logo=tauri" />
</div>

---

## 特性

- 纯本地存储，数据保留在用户本机，不依赖云端服务
- 剪贴板历史记录，支持纯文本、富文本、图片和文件路径
- 分组管理、置顶、按历史条数自动清理
- 主窗口：支持快捷键呼出、搜索和快速复制
- 亮色 / 暗色主题切换，支持界面语言切换
- 托盘常驻，窗口关闭时可隐藏到托盘或直接退出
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

打开主窗口的全局快捷键可以在设置页中重新录入，其余为固定的窗口内快捷键。唤起后聚焦列表而非搜索框，按方向键选中第一条结果；数字快捷键对应当前筛选列表前九条，搜索框聚焦时也可使用。焦点规则和例外详见[帮助文档](HELP_ZH.md#键盘操作)。

## 帮助文档

- [HELP.md](HELP.md)
- [HELP_ZH.md](HELP_ZH.md)

## 开发环境

- Node.js 22+
- Rust 1.75+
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

## 目录

- `src/` 前端界面（React + TypeScript）
- `src-tauri/` 桌面端后端（Rust + Tauri v2）

## 开源协议

[MIT](LICENSE)
