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

## 插件管理

在「设置 → 插件」查看安装状态、所需下载量和占用空间。安装「离线 OCR 识别」并补齐模型后，右键单张支持的图片即可选择「识别文字」。可直接下载或导入匹配的引擎 ZIP，缺失的模型仍需联网下载。识别在本机完成。卸载会移除引擎和模型，保留原图并立即隐藏菜单入口。

### MCP 服务（仅 stdio）

在 **设置 → 插件 → MCP 服务** 获取可用版本并安装。首次安装后自动生成随机 Token。请在离开当前页面前点击「复制客户端配置」，将 `mcpServers.trayclip` 合并到支持 stdio 的客户端配置中。选择权限模式，开启服务后再连接客户端。隐藏到托盘不影响访问。默认退出后清除授权。勾选“记住授权”后可选择“启动时开启”；卸载或还原备份会清除 MCP 授权。

配置中的 `env.TRAYCLIP_MCP_TOKEN` 是访问凭据，请妥善保管。TrayClip 只保存摘要，重启和更新保留原 Token。配置丢失或泄露时点击「刷新 Token」，旧 Token 立即失效。重新复制配置，更新所有客户端并重新连接。卸载插件会移除凭据。

权限默认关闭，所有持有有效 Token 的本地客户端共享当前授权。客户端可能将内容发往云端。更新或卸载前请关闭服务并断开客户端。

- 历史读取：`list_groups`、`list_clips`、`search_clips`、`get_clip`、`get_clips` 按工具权限访问全部分组和未分组中的文本，无需逐个授权分组，新建分组立即可用。列表和搜索支持 `group_id`、`pinned` 筛选，默认 20 条，单页最多 50 条，预览 240 字符。全文单次总计最多 1 MiB，批量最多 20 条，任一条不可访问则整批失败。
- 历史写入：`create_clip`、`move_clip`、`pin_clip` 分别授权。新增不覆盖同文记录，历史已满时拒绝新增。新增与移动的目标必须是已有分组。
- 系统剪贴板：`get_clipboard` 和 `set_clipboard` 分别授权，不受分组限制。读取可能涉及敏感文本，写入会替换当前内容，不模拟粘贴。写入和新增每次最多 32,768 个字符。

TrayClip v0.6.0 兼容 MCP v0.1.x 的原有 10 个工具。升级至 MCP v0.2.0 可使用全部 19 个工具。客户端查询工具列表时只看到当前授权的工具；若列表被缓存，请重新连接。提供只读（10 个工具）、读写（17 个工具）、完全访问（19 个工具）和自定义模式，也可以一键撤销全部授权。只读包括系统剪贴板、图片读取和 OCR；读写增加创建、编辑、移动及置顶；完全访问增加两种删除操作。自定义模式可逐项调整。升级前按分组保存的旧授权会清除，需要重新选择权限，避免意外扩大访问范围。

- 列表与搜索新增 `from`、`to`（含边界的 RFC 3339 时间）、`source_app`、`content_type`（plain_text、rich_text、image）筛选。结果包含 `items`、`total`、`has_more`。`get_stats` 返回授权范围内的总数、置顶数和图片数。
- `get_clip_image` 读取历史图片，`get_clipboard_image` 读取系统剪贴板图片，返回 PNG（上限 5 MiB）。`ocr_image` 调用已安装的离线 OCR 识别历史图片。三者分别授权，客户端可能将收到的图片和文本发往云端。
- `update_clip` 编辑纯文本；`create_group` 创建分组，新分组可立即用于后续已授权的操作；`rename_group` 重命名分组。
- `delete_clip` 和 `delete_group` 需分别授权，每次在本机确认，30 秒未确认则拒绝。删除分组会保留记录并移至未分组。没有批量删除或清空历史工具。

“设置 → 插件”可统一检查已安装插件的更新。局域网互传会自动迁移设备名称和接收目录，重装后保留这两项，配对须重新建立。还原备份时无效目录回退到默认目录。

### 局域网互传

两台电脑连接同一 IPv4 局域网，在「设置 → 插件 → 局域网互传」安装并开启插件。点击标题栏的双向箭头，在附近设备中选择「配对」。核对两台电脑显示的配对码，确认一致后在另一台电脑上点击「接受」。请求 60 秒内有效，也可以拒绝。配对一次即可双向发送，接收时无需再次确认。发现使用 UDP 43862 广播，传输使用加密 TCP 连接。关闭插件后停止监听，并隐藏标题栏和右键菜单中的互传入口。

点击「解除」会立即移除本机配对，并通知另一台电脑同步解除。若对方离线，双方再次开启互传并在同一局域网发现彼此时会重试。双方都需要支持同步解除的插件版本。解除后要再次发送，需重新配对。

互传页可分别清空本次会话的发送记录和接收记录，仅影响本机列表，不会删除已接收的文件或剪贴板历史。

右键剪贴板记录，在「发送到设备」子菜单中点击已配对的在线设备即可直接发送。离线设备不可选。点击顶部双向箭头可管理已配对设备、发现附近设备，或拖入、选择文件后点击目标设备旁的「发送」。文本（富文本取纯文本）和剪贴板图片进入历史，不覆盖系统剪贴板。普通文件按顺序保存到接收目录，同名自动改名。一次最多 256 项，不支持文件夹、自动同步或断点续传。卸载会清除配对，保留已接收文件。

本地调试用 `npm run transfer:dev`，生成本地测试包用 `npm run transfer:build`（需要 Python 3.11+）。在「设置 → 插件」导入配套的 `src-tauri/target/transfer/trayclip-transfer-<target>.bin`。普通本地构建不包含互传清单。运行 `python scripts/test-transfer.py` 可在回环地址测试两个独立进程。

互传引擎从 `0.1.0` 独立发版。首次直接运行 GitHub Actions 的 **Release Transfer Engine**；后续引擎有改动时先递增 `src-tauri/transfer-engine/Cargo.toml` 的版本并同步 `Cargo.lock`。审核四个平台的文件后，将 `transfer-v<版本>` 草稿保持为预发布并发布，用附件 `transfer-engine.json` 替换 `config/transfer-engine.json` 并提交，再打主程序标签。

主程序发布只下载并核对固定引擎的大小和 SHA-256，不重新编译或上传插件。首次清单未填、文件缺失或校验失败都会阻止发布。旧文件按校验值识别，需更新时直接更新插件即可保留配对和开关。

## 目录

- `src/` 前端界面（React + TypeScript）
- `src-tauri/` 桌面端后端（Rust + Tauri v2）

## 开源协议

[MIT](LICENSE)
