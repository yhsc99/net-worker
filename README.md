# net-worker

`net-worker` 是一个面向二进制协议联调与排障的 Windows 桌面网络调试工具。它通过“协议包”描述命令、字段布局、组帧模板、变量、校验算法和自动回复规则，支持 TCP/UDP 报文收发、拆帧展示、定时发送、规则回复、离线解析与 MCP 自动化调用。

当前版本：`0.1.0`

## 主要功能

- **多种传输协议**：支持 `tcp_client`、`tcp_server`、`udp_client`、`udp_server`，服务端连接可同时管理多个接入设备（Peer）。
- **流式分帧**：内置 `RAW`、`LENGTH_PREFIX`、`LINE` 三种分帧方式，处理半包、粘包和超长帧。
- **报文收发**：支持 TEXT、HEX、BASE64 手工发送，以及基于协议包模板和变量组装发送。
- **协议解析**：按协议包布局提取字段、枚举值、位域、缩放值和校验结果，支持自动匹配布局。
- **规则与定时任务**：支持连接级自动回复规则、多条独立定时任务、指定 Peer/地址发送和定时任务启停。
- **协议包管理**：支持新建、导入、导出、复制、删除、校验、向导编辑、高级 JSON 编辑和样例反推草稿。
- **脚本校验算法**：校验算法以 Lua 5.4 脚本实现，每次协议包必须配套独立的使用说明文件。
- **脚本算法管理**：支持新建、删除、重载脚本、恢复默认算法以及 HEX 自测。
- **MCP 自动化**：通过本机 Streamable HTTP 或 `--mcp-stdio` 桥接提供连接、消息、协议包、规则和算法能力。

## 界面概览

应用顶部包含三个视图：

| 视图 | 用途 |
| --- | --- |
| 工作区 | 管理连接、查看消息流与拆解结果、管理 Peer 和连接参数、发送手工内容/模板、配置定时任务 |
| 协议包 | 管理协议包文件，使用向导或高级模式编辑命令、字段、校验、变量和规则 |
| 设置 | 配置 MCP、消息/事件缓冲、单帧上限，管理脚本算法和查看运行数据目录 |

首次启动可从快速开始入手，创建“连接设备”“监听端口”或“发送一帧”的示例；也可以一键创建一对使用随机空闲端口的本机 TCP 服务端与客户端。

## 环境要求

- Windows 10/11
- Rust 工具链（stable）与 Cargo
- Visual Studio Build Tools，包含 MSVC C++ 工具链和 Windows SDK
- Node.js `^20.19.0 || >=22.12.0` 与 npm
- Microsoft Edge WebView2 Runtime `>= 109.0.1518.78`

## 构建与运行

### 发布构建

也可以双击仓库根目录的 `package-release.bat`，脚本会依次安装前端依赖、构建前端、编译 Rust release，并把 `net-worker.exe` 与 `WebView2Loader.dll` 同步到 `release\`。

在仓库根目录打开 PowerShell：

```powershell
cd ui
npm ci
npm run build

cd ..
cargo build --release -p net-worker --features custom-protocol
```

构建完成后运行：

```powershell
.\target\release\net-worker.exe
```

分发时必须将以下两个文件放在同一目录：

- `net-worker.exe`
- `WebView2Loader.dll`

`package-release.bat` 只复制程序和 WebView2 加载库，不复制或迁移运行数据。`target\release\net-worker.exe` 与 `release\net-worker.exe` 会分别读取各自同级的 `data\` 目录；需要隔离验收发布包时，使用 `NW_DATA_DIR` 指定独立数据目录。

推送 `v<版本号>` 标签后，GitHub Actions 会执行同样的 Windows release 构建，生成仅含 `net-worker.exe` 与 `WebView2Loader.dll` 的便携 ZIP 及 SHA-256 校验文件，并创建 GitHub Release。当前项目版本统一为 `0.1.0`，首个发布标签为 `v0.1.0`。

### 本地开发

首次运行先安装前端依赖：

```powershell
npm --prefix ui ci
```

终端 1 启动 Vite 开发服务器（固定端口 `1420`）：

```powershell
npm --prefix ui run dev
```

终端 2 启动桌面应用：

```powershell
cargo run -p net-worker
```

页面业务调用依赖 Tauri 运行时，直接用浏览器打开 Vite 页面只能查看外壳，无法调用后端功能。

### 常用检查命令

```powershell
# 前端类型检查与构建
cd ui
npx vue-tsc --noEmit
npm run build

# Rust 单元测试与集成测试
cd ..
cargo test -p nw-core -p nw-mcp -p net-worker
```

## 使用流程

1. **准备协议包**：进入“协议包”，导入 `.nwpkg.json` 及同目录 `<packId>.md` 说明文件，或新建协议包。
2. **创建连接**：在“工作区”新建 TCP/UDP 客户端或服务端连接，填写地址、端口、分帧方式和协议包；可拖动连接卡片左侧把手，或使用卡片右下角的上移 / 下移按钮调整列表顺序，重启后保留。
3. **启动联调**：启动连接，服务端连接可在右侧查看已接入 Peer；发送 TEXT/HEX/BASE64 或选择模板发送。
4. **查看解析结果**：消息流展示原始字节、方向、时间和协议拆解结果，可按方向、来源、命令码、关键字和时间筛选。
5. **配置自动化**：在协议包中定义自动回复规则，在发送区设置定时任务；规则引用 `${rx.field:...}` 的模板只能用于规则回复。

## 协议包

协议包由两个配对文件组成：

- `<packId>.nwpkg.json`：协议命令、布局、模板、变量、校验定义和规则。
- `<packId>.md`：独立、非空的协议使用说明，用于说明连接参数、命令流程、变量、规则、限制和调用示例。

协议包 JSON 中的 `guide` 必须为 `<packId>.md`，导入、校验、保存、复制和删除都会成对处理 JSON 与说明文件。

旧版协议包缺少 `guide` 字段或值为空时仍可读取和查看，返回内容会在内存中规范化为 `<packId>.md`，补写说明并保存后才写回磁盘；`validate_pack`/`import_pack` 的文件模式也会按同目录 `<packId>.md` 兼容旧包。未修改的旧版内置 `demo-fictional` 会在启动时自动补回说明文件；用户修改过的同 ID 协议包不会被覆盖。校验遇到 `TODO`、`待补充`、`待填写` 等显式草稿标记时只返回非阻断提示，不按固定章节强制拦截。

仓库 [`packs/`](packs/) 仅保留一个虚构示例协议包：

| 协议包 | 内容摘要 |
| --- | --- |
| `demo-fictional` | 虚构心跳示例：1 个命令、1 个布局、1 个模板、1 个变量、1 条规则；首次启动自动释放到数据目录 |

公司真实协议包、客户协议包、证据帧与运行数据不得提交到 Git；请保存在已被忽略的本地 `data/` 目录。仓库预提交钩子与 GitHub Actions 会拒绝白名单外的协议包、运行数据及过程文档。

默认校验算法包括：

- `crc16_ccitt_false`
- `crc16_modbus`
- `crc32`
- `lrc`
- `sum8`
- `xor`

默认算法以 Lua 脚本形式在首次启动时写入数据目录，之后不会覆盖用户修改。

## MCP 服务

应用默认启用本机 MCP 服务：

- Streamable HTTP 端点：`http://127.0.0.1:17890/mcp`
- 健康检查：`GET http://127.0.0.1:17890/health`
- 默认绑定地址：`127.0.0.1`，无认证口令
- 端口可在“设置”中修改，也可通过环境变量 `NW_MCP_PORT` 覆盖

stdio 桥接模式：

```powershell
.\net-worker.exe --mcp-stdio
```

该模式要求已有运行中的 `net-worker` 主实例，并把 MCP 报文转发到主实例的本机 HTTP 服务。

MCP 提供的主要资源：

- `nw://contract`：工具契约、字段语义、错误码和典型流程
- `nw://packs/{packId}`：协议包规范化 JSON
- `nw://packs/{packId}/guide`：协议包使用说明原文

工具覆盖连接管理、收发与事件等待、消息查询、离线拆组帧、协议包维护、规则试跑、算法调用和状态查询。使用协议包前应先读取 `nw://packs/{packId}/guide`。

> MCP 服务没有认证，只应保持监听在本机回环地址，不要暴露到不可信网络。

## 数据目录

运行数据目录按以下顺序解析：

1. 环境变量 `NW_DATA_DIR`
2. 可执行文件同级的 `data/`
3. `%APPDATA%\net-worker`

目录结构：

| 路径 | 说明 |
| --- | --- |
| `settings.json` | 应用设置 |
| `connections.json` | 连接配置 |
| `packs/` | 协议包 JSON 与配套说明文件 |
| `algorithms/<id>/` | Lua 校验算法及其 `manifest.json` |
| `backups/` | 配置写入前生成的备份 |
| `quarantine/` | 读取失败或损坏文件的隔离区 |
| `logs/net-worker.log` | 运行日志，按 8 MiB 滚动并保留最近 5 个归档 |

消息记录与事件记录保存在进程内环形缓冲区，默认容量各为 `10000`；单条报文默认上限为 `1048576` 字节。消息历史在程序重启后不会保留。

## 仓库结构

```text
.
├─ crates/
│  ├─ nw-core/       # 传输、连接、消息、分帧、协议包、规则、变量、脚本算法与存储
│  └─ nw-mcp/        # MCP 工具、资源、HTTP 服务与 stdio 桥接
├─ src-tauri/        # Tauri 应用外壳、命令桥接、数据目录、日志、单实例与 MCP 生命周期
├─ ui/               # Vue 3 + TypeScript + Element Plus 前端
├─ packs/            # 示例协议包及配套使用说明
├─ Cargo.toml        # Rust workspace 配置
├─ Cargo.lock
└─ .gitignore
```

## 当前限制

- 仅面向 Windows 桌面环境，依赖 WebView2。
- 消息与事件只保存在内存中，不提供历史落盘。
- 引用接收帧字段 `${rx.field:...}` 的模板只能由自动回复规则触发，不能手工或定时发送。
- 算法管理界面不内置 Lua 编辑器，脚本修改需在外部编辑 `algorithms/<id>/` 下文件后在界面点「重载脚本」生效。
- MCP 服务仅限本机回环使用，不提供认证或远程访问保护。
