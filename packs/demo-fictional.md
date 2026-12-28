# 示例协议包（虚构）使用说明

本说明对应协议包 `demo-fictional.nwpkg.json`，说明文件固定为 `demo-fictional.md`。协议包标识 `demo-fictional`，版本 `1.0.0`，协议名 `DEMO`。所有帧头、命令码、状态位、序列号与校验值都是虚构内容，仅用于演示与自检，不可用于任何真实设备。

## 协议概述

- 协议包 ID：`demo-fictional`
- 显示名称：示例协议包（虚构）
- 协议标识：`DEMO`
- 格式版本：`schemaVersion = 1.0`，`kind = net-worker-protocol-pack`
- 用途：演示协议包结构、布局解析、模板发送、自增变量、校验和以及自动回复规则。

协议只定义了 1 个命令：命令码 `102`（十进制，2 字节大端无符号整数），中文名“心跳上报”，英文名 `Heartbeat`，方向 `RX`（接收）。协议只包含 1 个布局 `heartbeat`、1 个发送模板 `heartbeat.tx`、1 个变量 `seq`、1 个校验定义 `tailSum` 与 1 条自动回复规则 `heartbeat-reply`。协议元数据 `metadata.fictional = true`，并记录示例说明字符串，明确该协议为虚构示例。

## 连接

协议包声明的默认连接配置如下：

| 配置项 | 值 | 说明 |
|---|---|---|
| `connection.protocol` | `tcp_client` | 本程序作为 TCP 客户端主动连接对端 |
| `connection.params.host` | `127.0.0.1` | 默认目标主机，仅本机回环 |
| `connection.params.port` | `9000` | 默认目标端口，使用十进制整数 |
| `connection.defaultSendMode` | `HEX` | 默认以十六进制 HEX 方式发送 |

创建连接时应把 `protocol` 设为 `tcp_client`，`params` 传入 `{"host":"127.0.0.1","port":9000}`，并把 `protocolPackId` 设为 `demo-fictional`。要改连其他地址或端口，可在创建连接时直接写新的 `host` 与 `port`，或用 `update_connection` 修改 `params` 中的对应字段；未显式指定分帧配置时，连接沿用本协议包的 `LENGTH_PREFIX` 分帧。

目标主机上需要有一个监听 `127.0.0.1:9000` 的对端，否则启动连接会出现连接失败。该协议包只用于本机演示，地址与端口均可按需要调整。

## 模板与命令流程

### 分帧与命令码位置

分帧方式为 `LENGTH_PREFIX`（长度前缀），参数如下：

- `lengthOffset = 2`：长度字段从整帧偏移 2 字节处开始。
- `lengthBytes = 2`：长度字段占 2 字节。
- `lengthEndian = BE`：长度字段为大端。
- `lengthIncludesHeader = true`：长度值包含帧头。
- `lengthIncludesLengthField = true`：长度值包含长度字段本身。
- `lengthAdjust = 0`：长度值无需加减修正。
- `maxFrameBytes = 1048576`：单帧最大 1 MiB。

命令码提取器配置为 `offset = 4`、`length = 2`、`endian = BE`、`kind = U16`，即命令码位于整帧偏移 4 字节处，2 字节大端无符号整数。

### 布局 `heartbeat`（心跳）

布局 ID 为 `heartbeat`，名称“心跳”，匹配条件为 `direction = RX` 且 `commandCode = 102`。字段顺序与定义如下：

| 序号 | 字段名 | 中文名 | 类型 | 偏移 | 长度 | 说明 |
|---|---|---|---|---|---|---|
| 1 | `header` | 帧头 | `HEX` | 0 | 2 | 固定值高位在前，模板值为 `A55A` |
| 2 | `bodyLength` | 报文长度 | `U16BE` | 2 | 2 | 模板值为 10，表示整帧长度 |
| 3 | `commandCode` | 命令码 | `U16BE` | 4 | 2 | 模板值为 102 |
| 4 | `flags` | 状态位 | `BITFIELD` | 6 | 1 | 位域组合字段 |
| 5 | `seq` | 序列号 | `U16BE` | 7 | 2 | 模板引用变量 `${var:seq}` |
| 6 | `checksum` | 校验和 | `U8` | 9 | 1 | 模板引用校验 `${checksum:tailSum}` |

`flags` 状态位占 1 字节，包含 3 个位域：`online`（在线状态）从位偏移 0 开始占 1 位，枚举映射 `0 = 离线`、`1 = 在线`；`mode`（工作模式）从位偏移 1 开始占 3 位，枚举映射 `0 = 空闲`、`1 = 采集`、`2 = 告警`；`reserved`（保留位）从位偏移 4 开始占 4 位，无枚举映射。模板中 `flags` 取值为 `{"online":1,"mode":1,"reserved":0}`，即在线且处于采集模式。

### 发送模板

| 模板 ID | 名称 | 关联布局 | 用途与预置值 |
|---|---|---|---|
| `heartbeat.tx` | 心跳上报 | `heartbeat` | 发送一帧 10 字节心跳帧。`header = "A55A"`，`bodyLength = 10`，`commandCode = 102`，`flags = {online:1, mode:1, reserved:0}`，`seq = "${var:seq}"`，`checksum = "${checksum:tailSum}"` |

模板字段值中的 `${var:seq}` 在组装帧时解析为变量当前值，`${checksum:tailSum}` 在组装时按校验定义计算并写入最后一字节。

### 推荐操作流程

1. 确认本机或测试环境在 `127.0.0.1:9000` 有可接收数据的 TCP 服务端（也可以用本程序另建一个连接或外部测试工具）。
2. 使用协议包 `demo-fictional` 创建 `tcp_client` 连接并启动。
3. 查看模板列表，确认存在 `heartbeat.tx`。
4. 使用 `send_message` 以模板方式发送 `heartbeat.tx`，不传 `values` 时使用模板预置值与变量、校验计算。
5. 观察发送消息记录；若对端回送以 `A55A` 开头且命令码为 `102` 的帧，本程序按 `heartbeat` 布局解析，并可被 `heartbeat-reply` 规则命中。
6. 如需改序列号起始值、状态位或报文长度，先修改模板或协议包，校验通过后再保存。

## 变量

协议包 `variables` 中只有 1 个变量：

| 变量名 | 中文名 | 类型 | 初始值 | 回绕上限 | 适用范围与填写方式 |
|---|---|---|---|---|---|
| `seq` | 未单独设置中文名，按名称 `seq` 显示（序列号） | `AUTO_SEQ`（自增序号） | `initial = 1` | `wrap = 65535` | 不是“每条连接填写”变量，无需在连接中填写；每次发送引用该变量的模板时自动递增取值，达到上限后回绕 |

填写与修改方式：

- `seq` 是协议包变量而非每条连接变量，因此连接配置中的 `vars` 不需要填写它；整个协议包没有 `CONNECTION` 类型变量，也没有每条连接必填项。
- 要修改起始值或回绕上限，编辑协议包 `variables` 中 `seq` 的 `initial` 或 `wrap`，用 `validate_pack` 校验后通过 `save_pack` 保存，保存时同时提交说明正文。
- 单次发送若要固定某个序列号，可在 `send_message` 的 `values` 中显式给出字段值，例如把模板字段 `seq` 覆盖为具体数字；不覆盖时继续使用 `${var:seq}` 自增解析。
- 变量名通过 `${var:变量名}` 在模板字段中引用；本包只有 `seq` 一个变量，引用写法为 `${var:seq}`。

## 定时任务

协议包 JSON 本身不包含定时任务定义，定时发送配置属于“连接”而不是协议包。可在创建或更新连接时通过 `periodicSend` 配置：

```json
{
  "connectionId": "conn_1",
  "periodicSend": {
    "templateId": "heartbeat.tx",
    "intervalMs": 1000,
    "enabled": true
  }
}
```

- 在 `createConnection` 中可直接给出 `periodicSend`；对已有连接用 `updateConnection` 更新 `periodicSend`。
- `templateId` 必须是本协议包存在的模板 ID，这里唯一可填的是 `heartbeat.tx`。
- `intervalMs` 是发送间隔毫秒数，示例 1000 表示每 1 秒发送一次；`enabled = false` 可暂停该配置，传 `null` 可清除。
- 界面的发送区与定时任务页也可以为同一连接建立多条定时任务，设置模板、间隔与启用状态；通过 MCP 使用时以连接参数 `periodicSend` 为准。
- 定时发送 `heartbeat.tx` 时，每次发送都会重新解析 `${var:seq}`（序列号递增）并按 `tailSum` 重新计算校验和，所以每一帧的序列号与校验值都是最新的。
- 停用定时发送后，连接保持运行但不再周期发送；需要彻底移除时清除 `periodicSend`。

## 自动回复规则

协议包定义了 1 条自动回复规则：

| 规则 ID | 名称 | 启用 | 优先级 | 命中后停止后续规则 | 条件 | 回复动作 |
|---|---|---|---|---|---|---|
| `heartbeat-reply` | 心跳自动应答（虚构） | 是 | 10 | 否 | `PREFIX_HEX` 值为 `a55a`（帧首 2 字节为 `A5 5A`） | 模式 `HEX`，模板 `heartbeat.tx`，目标 `SOURCE`（回复给发送方），延迟 `0` 毫秒 |

规则含义：任何接收帧只要前 2 字节为 `A5 5A`，就触发自动回复，回复内容使用模板 `heartbeat.tx` 组装并发回原发送方。由于模板内包含 `${var:seq}` 与 `${checksum:tailSum}`，每次自动回复都会推进序列号并重算校验和。规则 `stopOnMatch = false`，命中后仍会继续评估后续规则。

管理与调试：

- 用 `list_rules` 查看规则及命中统计；用 `set_rule_enabled` 传入 `connectionId`、`ruleId = "heartbeat-reply"`、对应 `enabled` 值可在连接级启用或停用。
- 用 `test_rule` 传入 `packId = "demo-fictional"` 与小写 HEX 数据可离线试跑规则；例如输入一帧以 `a55a` 开头的数据可验证条件是否命中。
- 规则条件 `PREFIX_HEX` 只比较前缀长度，不校验命令码或校验和，因此任何以 `A5 5A` 开头的接收数据都会命中该规则，这是本虚构示例的简化设计。

## 注意事项

1. **仅演示，禁止用于真实设备**：帧头 `A55A`、命令码 102、状态位、序列号、校验和均为虚构，不对应任何真实协议；不会对真实设备产生任何保证。
2. **只读字段与解析字段**：解析接收帧时，布局字段只用于识别与展示解析结果，解析结果不会自动回写到模板或协议包。修改模板 `values` 才会改变发送内容；`length`、`header`、`commandCode` 等字段均需显式填写。
3. **校验定义**：`tailSum` 使用算法 `SUM8`，计算范围 `rangeFrom = 0`、`rangeTo = -2`（从帧首到倒数第 2 字节，即排除末尾 1 字节），写入位置 `writeOffset = -1`（最后一字节），写入 `writeBytes = 1` 字节，`endian = NONE`。校验值由模板中的 `${checksum:tailSum}` 自动计算，不需要手工在 `values` 中写具体校验数字。
4. **长度字段**：分帧长度字段在偏移 2 字节、2 字节大端，长度包含帧头与长度字段本身，整帧为 10 字节时 `bodyLength` 填 10。修改帧内容长度时需同步调整 `bodyLength`，否则分帧结果可能不符合预期。
5. **字段类型**：`header` 为 HEX 文本（如 `"A55A"`）；整数类字段可写十进制数字（如 10、102、1）；位域字段使用对象写法 `{online:1, mode:1, reserved:0}`。模板中 `seq` 为字符串占位符 `${var:seq}`，`checksum` 为字符串占位符 `${checksum:tailSum}`，不要改成普通数字。
6. **校验与说明要求**：协议包字段 `guide` 必须等于 `demo-fictional.md`，且同目录必须存在同名的 `demo-fictional.md` 说明文件，说明正文去除首尾空白后不能为空；不设长度上限、不会截断。保存或导入时 JSON 与说明文件成对写入；复制协议包时新 ID 的 `guide` 字段与说明文件名会同步为 `<新ID>.md`。缺失或不一致的旧协议包会被校验拒绝并返回 `PACK_INVALID`。
7. **错误与排障**：`validate_pack` 只校验不落盘，返回 `{valid, errors, warnings}`；模板引用的字段名必须与布局字段名一致，字段长度、取值的格式不正确或校验失败会返回 `BUILD_FAILED`/`PACK_INVALID` 等错误。连接失败、端口占用分别返回 `CONNECTION_FAILED`、`PORT_IN_USE`。
8. **方向约定**：命令字典中 102 的方向为 `RX`，布局 `heartbeat` 的匹配方向也为 `RX`；模板 `heartbeat.tx` 用于发送，但其字段布局沿用 `heartbeat` 的定义。

## MCP 调用示例

以下步骤按顺序在 MCP 客户端中调用即可复现本协议包的连接、发送与观察流程。首次使用本协议包前先读取说明资源 `nw://packs/demo-fictional/guide`；创建或修改协议包时必须同时提交完整、自包含的 `guide` 正文。

1. 读取协议包与说明：

```json
// 资源读取 resources/read
{ "uri": "nw://packs/demo-fictional/guide" }
```

```json
// 工具调用 validate_pack，filePath 模式会自动读取同目录 demo-fictional.md
{ "name": "validate_pack", "arguments": { "filePath": "packs/demo-fictional.nwpkg.json" } }
```

2. 查看协议包与模板：

```json
{ "name": "get_pack", "arguments": { "packId": "demo-fictional" } }
```

```json
{ "name": "list_templates", "arguments": { "packId": "demo-fictional" } }
```

预期 `list_templates` 返回 1 个模板，ID 为 `heartbeat.tx`。

3. 创建并启动 TCP 客户端连接：

```json
{
  "name": "create_connection",
  "arguments": {
    "name": "demo-heartbeat",
    "protocol": "tcp_client",
    "params": { "host": "127.0.0.1", "port": 9000 },
    "protocolPackId": "demo-fictional",
    "autoReconnect": true,
    "reconnectDelayMs": 2000
  }
}
```

记录返回的连接 ID（下面以 `conn_1` 为例）：

```json
{ "name": "start_connection", "arguments": { "connectionId": "conn_1" } }
```

4. 以模板发送心跳帧：

```json
{
  "name": "send_message",
  "arguments": {
    "connectionId": "conn_1",
    "templateId": "heartbeat.tx"
  }
}
```

该调用会用 `seq` 变量当前值填充序列号，按 `tailSum` 计算校验和并发出 10 字节帧。若要让本次发送使用指定序列号，可追加 `"values": { "seq": 12 }`。

5. 等待并读取返回帧：

```json
{
  "name": "get_state",
  "arguments": {}
}
```

记下返回的 `eventCursor`，然后调用：

```json
{
  "name": "wait_events",
  "arguments": { "cursor": 1, "connectionIds": ["conn_1"], "kinds": ["MESSAGE"], "timeoutMs": 5000 }
}
```

收到消息事件后用 `get_message` 读取解析结果：

```json
{
  "name": "get_message",
  "arguments": { "connectionId": "conn_1", "messageId": "msg_1" }
}
```

若对端回送以 `A55A` 开头的帧，预期解析出 `heartbeat` 布局字段，同时触发规则 `heartbeat-reply` 并向原发送方自动回复 `heartbeat.tx`。用 `list_rules` 可查看规则命中统计：

```json
{ "name": "list_rules", "arguments": { "connectionId": "conn_1" } }
```

6. 修改模板后保存（修改协议包必须携带 `guide` 正文）：

```json
{
  "name": "save_pack",
  "arguments": {
    "pack": { "id": "demo-fictional", "guide": "demo-fictional.md", "description": "修改后的虚构示例包" },
    "guide": "# 示例协议包（虚构）使用说明\n\n这里必须是完整、自包含的 Markdown 说明正文。"
  }
}
```

实际使用时 `pack` 必须是完整协议包 JSON（可先由 `get_pack` 取回再修改），`guide` 是完整说明正文而不是摘要或占位符，内容须与修改后的协议包事实保持一致，长度不限。
