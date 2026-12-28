/**
 * 与 DESIGN 第 6 节 DTO 对齐的前端类型。
 *
 * 所有属性名使用 camelCase，与 Rust `serde(rename_all = "camelCase")` 的
 * 序列化结果一致；枚举值使用 SCREAMING_SNAKE_CASE。
 */

/** 统一错误载荷。 */
export interface ErrorPayload {
  code: string;
  message: string;
  detail?: unknown;
}

/** 连接运行状态。 */
export type ConnectionState =
  | "IDLE"
  | "CONNECTING"
  | "CONNECTED"
  | "LISTENING"
  | "FAILED"
  | "CLOSING"
  | "CLOSED";

/** 连接断开原因。 */
export type DisconnectReason =
  | "LOCAL_CLOSE"
  | "REMOTE_CLOSE"
  | "SEND_FAILED"
  | "CONNECT_FAILED";

/** 报文方向。 */
export type Direction = "RX" | "TX" | "SYSTEM";

/** 消息来源。 */
export type MessageOrigin = "MANUAL" | "RULE" | "AI" | "SYSTEM";

/** 发送内容编码。 */
export type SendMode = "TEXT" | "HEX" | "BASE64";

/** 拆解整体状态。 */
export type ParseStatus = "OK" | "PARTIAL" | "FAILED" | "UNMATCHED";

/** 单字段拆解状态。 */
export type FieldStatus = "OK" | "FAILED";

/** 字节序。 */
export type Endian = "NONE" | "LE" | "BE";

/** 命令码整数类型。 */
export type IntKind = "U8" | "U16" | "U32" | "U64";

/** 分帧配置。 */
export interface FramingConfig {
  kind: string;
  params: Record<string, unknown>;
}

/** 定时发送的手工内容。 */
export interface PeriodicManual {
  /** 内容编码方式。 */
  mode: SendMode;
  /** 编码前内容。 */
  content: string;
}

/** 连接级定时发送。 */
export interface PeriodicSend {
  /** 要发送的协议包模板 ID；手工内容时为空字符串。 */
  templateId: string;
  /** 发送间隔（毫秒），最短 1000。 */
  intervalMs: number;
  /** 是否启用；关闭时保留设置但不发送。 */
  enabled: boolean;
  /** 模板字段显式取值；缺省沿用模板默认值。 */
  values?: Record<string, unknown> | null;
  /** 发送时输入类变量的显式取值；缺省使用变量默认值。 */
  vars?: Record<string, unknown> | null;
  /** 手工内容；给出时不再走模板。 */
  manual?: PeriodicManual | null;
}

/** 连接下的一条定时任务。 */
export interface PeriodicTask {
  id: string;
  enabled: boolean;
  intervalMs: number;
  templateId: string;
  values?: Record<string, unknown> | null;
  vars?: Record<string, unknown> | null;
  manual?: PeriodicManual | null;
  /** 目标 peer ID；缺省为默认目标（服务端为广播）。 */
  target?: string | null;
}

/** 全局定时任务视图：任务配置、所属连接与运行状态。 */
export interface PeriodicTaskView extends PeriodicTask {
  connectionId: string;
  connectionName: string;
  running: boolean;
  /** 运行中但当前没有可发送的 peer，正在等待接入。 */
  waitingForPeer?: boolean;
  lastSentAt: number | null;
  lastError: ErrorPayload | null;
}

/** 连接级规则覆盖。 */
export interface RuleOverride {
  enabled?: boolean | null;
}

/** 连接配置。 */
export interface ConnectionConfig {
  id: string;
  name: string;
  protocol: string;
  params: Record<string, unknown>;
  protocolPackId: string | null;
  framing: FramingConfig | null;
  autoReconnect: boolean;
  reconnectDelayMs: number;
  aiManaged: boolean;
  /** 连接填写的变量值：名称 → 文本值；只用于「每条连接填写」变量。 */
  vars?: Record<string, string>;
  /** 连接级定时发送；缺省表示不启用（旧字段镜像）。 */
  periodicSend?: PeriodicSend | null;
  /** 连接下的多条定时任务。 */
  periodicTasks?: PeriodicTask[];
  ruleOverrides: Record<string, RuleOverride>;
  createdAt: number;
}

/** 连接状态。 */
export interface ConnectionStatus {
  state: ConnectionState;
  lastError: ErrorPayload | null;
  localAddress: string | null;
  remoteAddress: string | null;
  connectedAt: number | null;
  /** 最近一次断开时间（毫秒时间戳）。 */
  lastDisconnectedAt: number | null;
  /** 最近一次断开原因。 */
  disconnectReason: DisconnectReason | null;
}

/** 连接统计。 */
export interface ConnectionStats {
  rxBytes: number;
  txBytes: number;
  rxMessages: number;
  txMessages: number;
  uptimeMs: number;
}

/** 连接视图。 */
export interface ConnectionView {
  config: ConnectionConfig;
  status: ConnectionStatus;
  stats: ConnectionStats;
  packId: string | null;
  packName: string | null;
  /** 绑定协议包里「每条连接填写」的变量清单。 */
  connectionVariables: VariableDef[];
}

/** 服务端已接入的 peer。 */
export interface Peer {
  peerId: string;
  remoteAddress: string;
  connectedAt: number;
  rxBytes: number;
  txBytes: number;
  /** 运行期客户端参数：变量名 → 文本值；仅服务端连接维护。 */
  vars?: Record<string, string>;
}

/** 创建 / 更新连接的表单载荷。 */
export interface ConnectionFormInput {
  name: string;
  protocol: string;
  params: Record<string, unknown>;
  protocolPackId: string | null;
  framing: FramingConfig | null;
  autoReconnect: boolean;
  reconnectDelayMs: number;
  aiManaged: boolean;
  /** 连接填写的变量值：名称 → 文本值。 */
  vars?: Record<string, string>;
  /** 连接级定时发送；未设置时不传。 */
  periodicSend?: PeriodicSend | null;
}

/** 拆解字段。 */
export interface ParsedField {
  index: number;
  name: string;
  nameZh: string;
  offset: number;
  length: number;
  rawHex: string;
  display: string;
  enumLabel: string | null;
  unit: string | null;
  description: string | null;
  status: FieldStatus;
  error: string | null;
  children: ParsedField[];
}

/** 校验结果。 */
export interface ChecksumResult {
  name: string;
  algorithm: string;
  expectedHex: string;
  actualHex: string;
  passed: boolean;
  /** 是否实际完成校验；缺省视为完成。`false` 表示参数无法确定，标「未校验」。 */
  verified?: boolean;
  /** 未校验或失败的可读原因；正常通过时不输出。 */
  note?: string | null;
}

/** 整帧拆解结果。 */
export interface ParsedFrame {
  status: ParseStatus;
  size: number;
  layoutId: string | null;
  layoutName: string | null;
  commandCode: string | null;
  commandName: string | null;
  fields: ParsedField[];
  checksums: ChecksumResult[];
  trailingBytes: number;
  error: string | null;
}

/** 消息实体。 */
export interface Message {
  messageId: string;
  connectionId: string;
  peerId: string | null;
  direction: Direction;
  origin: MessageOrigin;
  timestamp: number;
  dataHex: string;
  text: string | null;
  size: number;
  source: string | null;
  destination: string | null;
  commandCode: string | null;
  commandName: string | null;
  layoutId: string | null;
  parse: ParsedFrame | null;
  truncated: boolean;
}

/** 消息查询条件。 */
export interface MessageQuery {
  limit?: number;
  beforeMessageId?: string | null;
  direction?: Direction | null;
  origin?: MessageOrigin | null;
  keyword?: string | null;
  fromTime?: number | null;
  toTime?: number | null;
  commandCode?: string | null;
}

/** 消息分页。 */
export interface MessagePage {
  items: Message[];
  total: number;
  hasMore: boolean;
  oldestMessageId: string | null;
}

/** 发送目标（与后端 parse_target 的简化写法对齐）。 */
export type SendTargetInput =
  | { type: "DEFAULT" }
  | { type: "PEER"; peerId: string }
  | { type: "ADDRESS"; address: string };

/** 发送消息入参。 */
export interface SendMessageInput {
  connectionId: string;
  mode?: SendMode;
  content?: string;
  target?: SendTargetInput;
  origin?: MessageOrigin;
  templateId?: string;
  values?: Record<string, unknown>;
  vars?: Record<string, unknown>;
}

/** 命令字典项。 */
export interface CommandDef {
  code: string;
  nameZh: string;
  nameEn: string | null;
  direction: Direction | null;
}

/** 从帧中提取命令码。 */
export interface CommandExtractor {
  offset: number;
  length: number;
  endian: Endian;
  kind: IntKind;
}

/** 发送模板。 */
export interface Template {
  id: string;
  name: string;
  layoutId: string;
  values: Record<string, unknown>;
}

/** 模板列表项：附带是否依赖接收帧字段。 */
export interface TemplateInfo extends Template {
  /** 模板值中引用了 `${rx.*}` 字段，只能用于自动回复规则。 */
  requiresRx: boolean;
}

/** 协议包变量类型（取值方式）。 */
export type VariableKind = "AUTO_SEQ" | "CONSTANT" | "INPUT" | "CONNECTION";

/** 「每条连接填写」变量的适用端。 */
export type VariableScope = "CLIENT" | "SERVER" | "BOTH";

/** 协议包变量。 */
export interface VariableDef {
  name: string;
  /** 中文名；界面展示用，缺省回退英文名。 */
  nameZh?: string | null;
  kind: VariableKind;
  value?: unknown;
  initial?: number | null;
  wrap?: number | null;
  prompt?: string | null;
  /** 填写说明；「每条连接填写」时显示在连接对话框。 */
  description?: string | null;
  /** 适用端；仅「每条连接填写」有效，缺省按客户端处理。 */
  scope?: VariableScope | null;
}

/** 校验定义。 */
export interface ChecksumDef {
  name: string;
  algorithm: string;
  rangeFrom: number;
  rangeTo: number;
  writeOffset: number;
  writeBytes: number;
  endian: Endian;
  /** 脚本算法参数：算法参数名 → 协议包变量名；内置算法不携带。 */
  params?: Record<string, string> | null;
}

/** 脚本算法参数声明（来自 manifest）。 */
export interface AlgorithmParamDeclaration {
  name: string;
  kind: string;
  /** 取值来源：variable 绑协议包变量；system 由宿主提供。 */
  source?: "variable" | "system";
  required: boolean;
  secret: boolean;
}

/** 算法来源。 */
export type AlgorithmSource = "BUILTIN" | "SCRIPT";

/** 算法列表中的一项（内置与脚本）。 */
export interface AlgorithmInfo {
  id: string;
  name: string;
  source: AlgorithmSource;
  width: number;
  description?: string;
  params: AlgorithmParamDeclaration[];
  available: boolean;
  error?: string;
  scriptPath?: string;
}

/** 被跳过的脚本算法。 */
export interface AlgorithmSkip {
  id: string;
  path: string;
  reason: string;
}

/** 重新加载算法后的结果。 */
export interface AlgorithmLoadReport {
  loaded: string[];
  /** 本次自动更新了脚本指纹的算法 id。 */
  updated: string[];
  skipped: AlgorithmSkip[];
}

/** 恢复默认算法后的结果。 */
export interface AlgorithmRestoreReport {
  /** 本次补回的缺失算法 id。 */
  restored: string[];
  /** 恢复后加载成功的算法 id。 */
  loaded: string[];
  skipped: AlgorithmSkip[];
}

/** 算法自测结果。 */
export interface AlgorithmTestReport {
  algorithmId: string;
  outputHex: string;
  size: number;
  elapsedMs: number;
  width: number;
}

/** 字段类型（v1）。 */
export type FieldKind =
  | "U8"
  | "U16BE"
  | "U16LE"
  | "U32BE"
  | "U32LE"
  | "U64BE"
  | "U64LE"
  | "I8"
  | "I16BE"
  | "I16LE"
  | "I32BE"
  | "I32LE"
  | "I64BE"
  | "I64LE"
  | "ASCII"
  | "UTF8"
  | "BCD"
  | "TIME_BCD8"
  | "TIME_UNIX"
  | "HEX"
  | "BITFIELD"
  | "REPEAT";

/** 位域定义。 */
export interface BitfieldSpec {
  name: string;
  nameZh: string;
  bitOffset: number;
  bitLength: number;
  enumMap: Record<string, string> | null;
}

/** 长度字段自动计算口径。 */
export interface AutoLength {
  includeSelf: boolean;
  adjust: number;
}

/** 字段定义。 */
export interface FieldSpec {
  name: string;
  nameZh: string;
  kind: FieldKind;
  offset: number | null;
  length: number | null;
  lengthFrom: string | null;
  rest: boolean | null;
  enumMap: Record<string, string> | null;
  scale: number | null;
  /** 显示值 = 原始值 × scale + scaleOffset；缺省按 0 处理。 */
  scaleOffset?: number | null;
  unit: string | null;
  description: string | null;
  bitfields: BitfieldSpec[] | null;
  countFrom: string | null;
  fields: FieldSpec[] | null;
  autoLength?: AutoLength | null;
}

/** 偏移整数匹配条件。 */
export interface OffsetIntMatch {
  offset: number;
  bytes: number;
  endian: Endian;
  equals: number;
}

/** 布局匹配条件。 */
export interface LayoutMatcher {
  direction: Direction | null;
  commandCode: string | null;
  prefixHex: string | null;
  offsetInt: OffsetIntMatch | null;
  /** 闭区间帧长下限；缺省不限制。 */
  lengthMin?: number | null;
  /** 闭区间帧长上限；缺省不限制。 */
  lengthMax?: number | null;
}

/** 布局。 */
export interface Layout {
  id: string;
  name: string;
  matcher: LayoutMatcher;
  fields: FieldSpec[];
  checksums: ChecksumDef[] | null;
}

/** 条件类型。 */
export type ConditionType =
  | "PREFIX_HEX"
  | "SUFFIX_HEX"
  | "CONTAINS_HEX"
  | "EXACT_HEX"
  | "OFFSET_INT"
  | "MASK_EQ"
  | "LENGTH_RANGE"
  | "REGEX"
  | "SOURCE_CIDR"
  | "CHECKSUM_MATCH";

/** 条件运算符。 */
export type ConditionOperator =
  | "EQ"
  | "NE"
  | "GT"
  | "GTE"
  | "LT"
  | "LTE"
  | "CONTAINS"
  | "EXISTS";

/** 叶子条件。 */
export interface Condition {
  type: ConditionType;
  operator?: ConditionOperator | null;
  value?: unknown;
  offset?: number | null;
  bytes?: number | null;
  endian?: Endian | null;
  mask?: number | null;
  min?: number | null;
  max?: number | null;
  pattern?: string | null;
  checksum?: string | null;
  [key: string]: unknown;
}

/** 条件树节点（Rust externally tagged enum）。 */
export type ConditionNode =
  | { all: ConditionNode[] }
  | { any: ConditionNode[] }
  | { not: ConditionNode }
  | { leaf: Condition };

/** 回复目标。 */
export type ReplyTarget = "SOURCE" | "ALL" | "DEFAULT";

/** 回复动作。 */
export interface ReplyAction {
  mode: SendMode;
  content: string | null;
  templateId: string | null;
  values: Record<string, unknown> | null;
  target: ReplyTarget;
  delayMs: number;
}

/** 规则。 */
export interface Rule {
  id: string;
  name: string;
  enabled: boolean;
  priority: number;
  stopOnMatch: boolean;
  matcher: ConditionNode;
  reply: ReplyAction;
}

/** 规则运行视图：`Rule` 字段平铺 + 命中统计。 */
export interface RuleStatus extends Rule {
  hits: number;
  lastHitAt: number | null;
  suppressedByAiManaged: boolean;
}

/** 协议包连接默认值。 */
export interface PackConnectionDefaults {
  protocol: string | null;
  params: Record<string, unknown>;
  defaultSendMode: SendMode | null;
}

/** 协议包。 */
export interface ProtocolPack {
  schemaVersion: string;
  kind: string;
  id: string;
  name: string;
  version: string;
  protocol: string;
  description: string | null;
  /** 使用说明文件名，固定为 `<id>.md`。 */
  guide: string;
  connection: PackConnectionDefaults | null;
  framing: FramingConfig | null;
  command: CommandExtractor | null;
  commands: CommandDef[];
  layouts: Layout[];
  templates: Template[];
  variables: VariableDef[];
  checksums: ChecksumDef[];
  rules: Rule[];
  metadata: Record<string, unknown>;
}

/** 协议包摘要。 */
export interface PackSummary {
  id: string;
  name: string;
  version: string;
  protocol: string;
  description: string | null;
  /** 是否存在非空的同目录说明文件。 */
  hasGuide: boolean;
  layoutCount: number;
  templateCount: number;
  variableCount: number;
  ruleCount: number;
  metadata: Record<string, unknown>;
}

/** 系统文件选择器选中的协议包及其同目录说明。 */
export interface PickPackFileResult {
  pack: ProtocolPack;
  /** 同目录说明正文；说明文件缺失时为 null。 */
  guide: string | null;
  path: string;
}

/** 协议包校验结果。 */
export interface PackValidation {
  valid: boolean;
  errors: ErrorPayload[];
  /** 不影响校验通过的提示，例如模板引用了连接变量。 */
  warnings?: string[];
}

/** 组装结果。 */
export interface BuildFrameResult {
  dataHex: string;
  size: number;
  parsed: ParsedFrame;
  warnings: string[];
}

/** 组装报文入参。 */
export interface BuildFrameInput {
  packId: string;
  layoutId?: string;
  templateId?: string;
  values: Record<string, unknown>;
  vars?: Record<string, unknown>;
  /** 给出时按该连接的实际值组装；服务端连接可按目标 peer 取值。 */
  connectionId?: string;
  /** 服务端连接的预览目标 peer。 */
  peerId?: string;
}

/** 规则试跑命中项。 */
export interface TestRunHit {
  ruleId: string;
  name: string;
  replyMode: SendMode;
  replyDataHex: string;
}

/** 规则试跑失败阶段：MATCH=条件求值失败，REPLY=命中但组装回复失败。 */
export type TestRunStage = "MATCH" | "REPLY";

/** 规则试跑中的单条失败。 */
export interface TestRunFailure {
  ruleId: string;
  name: string;
  stage: TestRunStage;
  error: { code: string; message: string; detail?: unknown };
}

/** 规则试跑结果。 */
export interface TestRunResult {
  hits: TestRunHit[];
  misses: string[];
  failures: TestRunFailure[];
}

/** 应用设置。 */
export interface Settings {
  messageBufferSize: number;
  maxFrameBytes: number;
  eventBufferSize: number;
  mcpEnabled: boolean;
  mcpPort: number;
  dataDir: string | null;
  theme: string;
}

/** 事件类型。 */
export type EventKind =
  | "CONNECTION_STATE"
  | "PEER_LIST"
  | "MESSAGE"
  | "RULE_HIT"
  | "STATS"
  | "ERROR"
  | "PACK_CHANGED"
  | "SETTINGS_CHANGED";

/** 事件实体。 */
export interface NwEvent {
  eventId: number;
  eventTime: number;
  kind: EventKind;
  connectionId: string | null;
  payload: Record<string, unknown>;
}

/** 协议能力。 */
export interface ProtocolCapability {
  id: string;
  displayName: string;
  supportsListen: boolean;
  supportsMultiPeer: boolean;
  supportsAddressTarget: boolean;
  supportsTopic: boolean;
  paramSchema: string;
}

/** MCP 能力。 */
export interface McpCapability {
  enabled: boolean;
  port: number;
  endpoint: string;
}

/** 能力声明。 */
export interface Capabilities {
  protocols: ProtocolCapability[];
  framings: string[];
  mcp: McpCapability;
}

/** 整体状态快照。 */
export interface StateSnapshot {
  connections: ConnectionView[];
  packs: unknown[];
  settings: Settings;
  eventCursor: number;
  capabilities: Capabilities;
}

/** 窗口引导信息。 */
export interface BootstrapInfo {
  dataDir: string;
  dataDirSource: string;
  mcpPort: number;
  appVersion: string;
}
