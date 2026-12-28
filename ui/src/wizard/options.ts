/**
 * 界面选项常量表。
 *
 * 所有下拉的取值、中文名与说明集中在这里，组件只负责渲染。
 * 阶段 D 的算法注册表可通过 registerChecksumAlgorithms 覆盖算法列表，
 * 新增算法不需要改组件结构。
 */
import type {
  AlgorithmParamDeclaration,
  AlgorithmSource,
  ConditionOperator,
  Direction,
  Endian,
  FieldKind,
  ReplyTarget,
  SendMode,
  VariableKind,
  VariableScope,
} from "../types";
import type { TemplateSource } from "./model";
import type { WizardConditionKind } from "./rules";

/** 缩放字段取值说明：模板、手工发送都按显示值填写。 */
export const SCALE_DISPLAY_HINT =
  "显示值 = 原始值 × 系数 + 偏移；模板和手工发送都填显示值（如系数 0.1 时 220V 填 220 或 220.0）";

/** 模板字段固定值输入下方的缩放提示。 */
export const TEMPLATE_SCALE_HINT =
  "此字段带缩放：请填显示值（按 原始值 × 系数 + 偏移 显示）";

/** 通用下拉项：值、中文名与一句人话说明。 */
export interface SelectOption<T extends string = string> {
  value: T;
  label: string;
  hint?: string;
}

/** 字段类型分组。 */
export interface FieldKindGroup {
  label: string;
  kinds: FieldKind[];
}

/** 字段类型分组，供下拉框与大类展示使用。 */
export const FIELD_KIND_GROUPS: FieldKindGroup[] = [
  {
    label: "整数",
    kinds: [
      "U8",
      "U16BE",
      "U16LE",
      "U32BE",
      "U32LE",
      "U64BE",
      "U64LE",
      "I8",
      "I16BE",
      "I16LE",
      "I32BE",
      "I32LE",
      "I64BE",
      "I64LE",
    ],
  },
  { label: "HEX", kinds: ["HEX"] },
  { label: "文本", kinds: ["ASCII", "UTF8"] },
  { label: "BCD", kinds: ["BCD"] },
  { label: "时间", kinds: ["TIME_BCD8", "TIME_UNIX"] },
];

/** 全部字段类型，按分组顺序展开。 */
export const FIELD_KINDS: FieldKind[] = FIELD_KIND_GROUPS.flatMap(
  (group) => group.kinds,
);

/** 字段类型的中文说明。 */
export const FIELD_KIND_LABELS: Record<FieldKind, string> = {
  U8: "U8 · 无符号 1 字节",
  U16BE: "U16BE · 无符号 2 字节，大端",
  U16LE: "U16LE · 无符号 2 字节，小端",
  U32BE: "U32BE · 无符号 4 字节，大端",
  U32LE: "U32LE · 无符号 4 字节，小端",
  U64BE: "U64BE · 无符号 8 字节，大端",
  U64LE: "U64LE · 无符号 8 字节，小端",
  I8: "I8 · 有符号 1 字节",
  I16BE: "I16BE · 有符号 2 字节，大端",
  I16LE: "I16LE · 有符号 2 字节，小端",
  I32BE: "I32BE · 有符号 4 字节，大端",
  I32LE: "I32LE · 有符号 4 字节，小端",
  I64BE: "I64BE · 有符号 8 字节，大端",
  I64LE: "I64LE · 有符号 8 字节，小端",
  HEX: "HEX · 原始字节",
  ASCII: "ASCII · 单字节文本",
  UTF8: "UTF8 · 多字节文本",
  BCD: "BCD · 十进制数字编码",
  TIME_BCD8: "TIME_BCD8 · 8 字节 BCD 时间",
  TIME_UNIX: "TIME_UNIX · 4 字节 Unix 时间",
  BITFIELD: "BITFIELD · 位域（高级模式）",
  REPEAT: "REPEAT · 重复组（高级模式）",
};

/** 高级模式可编辑的全部字段类型（含向导不提供的位域 / 重复组）。 */
export const ADVANCED_FIELD_KINDS: FieldKind[] = [
  ...FIELD_KINDS,
  "BITFIELD",
  "REPEAT",
];

/** 字段类型的中文名。 */
export function fieldKindLabel(kind: FieldKind): string {
  return FIELD_KIND_LABELS[kind] ?? kind;
}

/** 字段长度方式。 */
/** 「每条连接填写」变量的适用端选项。 */
export const VARIABLE_SCOPE_OPTIONS: SelectOption<VariableScope>[] = [
  { value: "CLIENT", label: "客户端", hint: "只有主动连接的服务使用方填写，例如枪号。" },
  { value: "SERVER", label: "服务端", hint: "只有监听接入的服务端连接填写。" },
  { value: "BOTH", label: "两端", hint: "客户端和服务端连接都需要填写。" },
];

export const FIELD_LENGTH_MODE_OPTIONS: SelectOption<
  "fixed" | "from" | "rest"
>[] = [
  { value: "fixed", label: "定长", hint: "自己填写固定字节数；填错会导致拆帧错位。" },
  {
    value: "from",
    label: "由字段决定",
    hint: "长度取自前面某个整数字段；后面可以跟变长内容。",
  },
  {
    value: "rest",
    label: "剩余全部",
    hint: "吃掉本帧剩余字节，只能放在最后一个字段。",
  },
];

/** 命令方向。 */
export const DIRECTION_OPTIONS: SelectOption<Direction | "">[] = [
  { value: "", label: "不限", hint: "请求与应答都适用。" },
  { value: "TX", label: "请求（发送 TX）", hint: "只匹配本端发出的命令。" },
  {
    value: "RX",
    label: "应答 / 上报（接收 RX）",
    hint: "只匹配收到的帧；应答与上报都走接收方向。",
  },
  {
    value: "SYSTEM",
    label: "系统（SYSTEM）",
    hint: "框架内部使用的系统消息，普通协议一般不用。",
  },
];

/** 校验算法项；宽度、来源、参数与字节序信息供推导使用。 */
export interface ChecksumAlgorithmOption extends SelectOption {
  width: number;
  endianFree: boolean;
  source: AlgorithmSource;
  params: AlgorithmParamDeclaration[];
  available: boolean;
  description?: string;
}

/** 离线兜底算法列表；启动时由 `list_algorithms` 结果整体覆盖。 */
export const CHECKSUM_ALGORITHM_OPTIONS: ChecksumAlgorithmOption[] = [
  {
    value: "XOR",
    label: "XOR · 逐字节异或（1 字节）",
    hint: "结果为 1 字节，与字节序无关。",
    width: 1,
    endianFree: true,
    source: "BUILTIN",
    params: [],
    available: true,
  },
  {
    value: "SUM8",
    label: "SUM8 · 8 位累加和（1 字节）",
    hint: "结果为 1 字节，与字节序无关，最常见的简单校验。",
    width: 1,
    endianFree: true,
    source: "BUILTIN",
    params: [],
    available: true,
  },
  {
    value: "LRC",
    label: "LRC · 纵向冗余校验（1 字节）",
    hint: "结果为 1 字节，与字节序无关。",
    width: 1,
    endianFree: true,
    source: "BUILTIN",
    params: [],
    available: true,
  },
  {
    value: "CRC16_MODBUS",
    label: "CRC16_MODBUS（2 字节）",
    hint: "结果为 2 字节，通常按小端写入。",
    width: 2,
    endianFree: false,
    source: "BUILTIN",
    params: [],
    available: true,
  },
  {
    value: "CRC16_CCITT_FALSE",
    label: "CRC16_CCITT_FALSE（2 字节）",
    hint: "结果为 2 字节，通常按大端写入。",
    width: 2,
    endianFree: false,
    source: "BUILTIN",
    params: [],
    available: true,
  },
  {
    value: "CRC32",
    label: "CRC32（4 字节）",
    hint: "结果为 4 字节，通常按大端写入。",
    width: 4,
    endianFree: false,
    source: "BUILTIN",
    params: [],
    available: true,
  },
];

let checksumAlgorithmOverride: ChecksumAlgorithmOption[] | null = null;

/** 供外部注册表（阶段 D）覆盖算法下拉；传 null 恢复兜底列表。 */
export function registerChecksumAlgorithms(
  options: ChecksumAlgorithmOption[] | null,
): void {
  checksumAlgorithmOverride = options;
}

/** 当前生效的算法列表。 */
export function checksumAlgorithmOptions(): ChecksumAlgorithmOption[] {
  return checksumAlgorithmOverride ?? CHECKSUM_ALGORITHM_OPTIONS;
}

/** 按算法名查找选项；算法名大小写不敏感（旧协议包沿用大写写法）。 */
export function checksumAlgorithmOf(
  algorithm: string,
): ChecksumAlgorithmOption | null {
  const wanted = algorithm.toLowerCase();
  return (
    checksumAlgorithmOptions().find(
      (option) => option.value.toLowerCase() === wanted,
    ) ?? null
  );
}

/** 算法是否来自脚本注册表。 */
export function isScriptAlgorithm(algorithm: string): boolean {
  return checksumAlgorithmOf(algorithm)?.source === "SCRIPT";
}

/** 连接协议。 */
export const CONNECTION_PROTOCOL_OPTIONS: SelectOption[] = [
  { value: "", label: "不指定", hint: "新建连接时仍需选择协议。" },
  {
    value: "tcp_client",
    label: "TCP 客户端",
    hint: "本端主动连接设备；需要填主机与端口。",
  },
  {
    value: "tcp_server",
    label: "TCP 服务端",
    hint: "本端监听设备接入；需要填绑定地址与端口。",
  },
  {
    value: "udp_client",
    label: "UDP 客户端",
    hint: "本端主动向设备发 UDP；需要填主机与端口。",
  },
  {
    value: "udp_server",
    label: "UDP 服务端",
    hint: "本端监听 UDP；需要填绑定地址与端口。",
  },
];

/** 发送 / 回复内容编码。 */
export const SEND_MODE_OPTIONS: SelectOption<SendMode>[] = [
  { value: "TEXT", label: "文本（TEXT）", hint: "按 UTF-8 文本发送。" },
  {
    value: "HEX",
    label: "十六进制（HEX）",
    hint: "按十六进制字节发送，例如 01 0A。",
  },
  {
    value: "BASE64",
    label: "BASE64",
    hint: "按 Base64 解码后的字节发送。",
  },
];

/** 分帧方式。 */
export const FRAMING_KIND_OPTIONS: SelectOption[] = [
  { value: "", label: "不设置", hint: "不启用分帧，按底层数据块处理。" },
  {
    value: "RAW",
    label: "原始字节流（RAW）",
    hint: "每次读取的数据块直接作为一帧，不切分。",
  },
  {
    value: "LENGTH_PREFIX",
    label: "长度前缀（LENGTH_PREFIX）",
    hint: "帧头中带长度字段，按长度切帧。",
  },
  {
    value: "LINE",
    label: "行分隔（LINE）",
    hint: "按分隔符切帧，常见于文本协议。",
  },
];

/** 字节序（不含无关）。 */
export const ENDIAN_OPTIONS: SelectOption<Endian>[] = [
  { value: "BE", label: "大端（BE）" },
  { value: "LE", label: "小端（LE）" },
];

/** 字节序（可含无关）。 */
export const ENDIAN_OPTIONS_WITH_NONE: SelectOption<Endian>[] = [
  { value: "NONE", label: "无关（单字节）" },
  ...ENDIAN_OPTIONS,
];

/** 变量类型。 */
export const VARIABLE_KIND_OPTIONS: SelectOption<VariableKind>[] = [
  {
    value: "CONSTANT",
    label: "常量",
    hint: "每次发送都用同一个值，适合固定标识。",
  },
  {
    value: "AUTO_SEQ",
    label: "自增序号",
    hint: "每发送一次加一，可设置起始值与回绕上限。",
  },
  {
    value: "INPUT",
    label: "发送时输入",
    hint: "发送前弹框让人填写，可设置输入提示。",
  },
  {
    value: "CONNECTION",
    label: "每条连接填写",
    hint: "同一个协议包服务多台设备时，每条连接各填一份，例如枪号；连接里只填值。",
  },
];

/** 变量种类的中文名。 */
export function variableKindLabel(kind: VariableKind): string {
  return (
    VARIABLE_KIND_OPTIONS.find((option) => option.value === kind)?.label ?? kind
  );
}

/** 规则条件类型。 */
export const RULE_CONDITION_OPTIONS: SelectOption<WizardConditionKind>[] = [
  {
    value: "fieldCompare",
    label: "按字段比较（整数）",
    hint: "选择字段与比较方式，向导自动换算字节位置；日常最常用。",
  },
  {
    value: "fieldRange",
    label: "按字段范围（整数）",
    hint: "字段值落在下限与上限之间时命中。",
  },
  {
    value: "fieldContains",
    label: "字段包含内容（HEX / 文本 / BCD）",
    hint: "字段内容包含指定文本或十六进制片段时命中。",
  },
  {
    value: "lengthRange",
    label: "帧长范围",
    hint: "整帧字节数落在范围内时命中，适合区分长短帧。",
  },
  {
    value: "checksumMatch",
    label: "校验通过",
    hint: "只有指定校验计算通过时才命中，可过滤坏帧。",
  },
  {
    value: "prefixHex",
    label: "帧首前缀（HEX）",
    hint: "帧开头是指定十六进制内容时命中。",
  },
  {
    value: "exactHex",
    label: "整帧完全匹配（HEX）",
    hint: "整帧内容与填写的十六进制完全一致时命中。",
  },
  {
    value: "offsetInt",
    label: "按字节位置比较（进阶）",
    hint: "帧里没有对应字段时，直接按从帧首数第几个字节比较；位置填错会匹配到错误的帧。",
  },
];

/** 默认收进「更多选项」分组的规则条件类型。 */
export const RULE_CONDITION_ADVANCED_KINDS: WizardConditionKind[] = [
  "offsetInt",
];

/** 规则条件按「常用 / 更多选项」分组的展示顺序。 */
export function ruleConditionGroups(): Array<{
  label: string;
  options: SelectOption<WizardConditionKind>[];
}> {
  return [
    {
      label: "常用",
      options: RULE_CONDITION_OPTIONS.filter(
        (option) => !RULE_CONDITION_ADVANCED_KINDS.includes(option.value),
      ),
    },
    {
      label: "更多选项",
      options: RULE_CONDITION_OPTIONS.filter((option) =>
        RULE_CONDITION_ADVANCED_KINDS.includes(option.value),
      ),
    },
  ];
}

/** 有字段来源的规则条件类型。 */
export const FIELD_CONDITION_KINDS: WizardConditionKind[] = [
  "fieldCompare",
  "fieldRange",
  "fieldContains",
];

/** 规则比较方式。 */
export const RULE_OPERATOR_OPTIONS: SelectOption<ConditionOperator>[] = [
  { value: "EQ", label: "等于" },
  { value: "NE", label: "不等于" },
  { value: "GT", label: "大于" },
  { value: "GTE", label: "大于等于" },
  { value: "LT", label: "小于" },
  { value: "LTE", label: "小于等于" },
];

/** 规则条件组合方式。 */
export const RULE_LOGIC_OPTIONS: SelectOption<"all" | "any">[] = [
  { value: "all", label: "全部满足", hint: "所有条件都成立才执行回复。" },
  { value: "any", label: "任一满足", hint: "任意一个条件成立就执行回复。" },
];

/** 回复目标。 */
export const REPLY_TARGET_OPTIONS: SelectOption<ReplyTarget>[] = [
  {
    value: "SOURCE",
    label: "回复给来源设备",
    hint: "只回给触发这条规则的那台设备。",
  },
  {
    value: "ALL",
    label: "回复给全部在线设备",
    hint: "向所有已连接设备广播回复，慎用。",
  },
  {
    value: "DEFAULT",
    label: "按连接默认目标",
    hint: "使用新建连接时配置的默认发送目标。",
  },
];

/** 校验覆盖范围。 */
export const CHECKSUM_COVERAGE_OPTIONS: SelectOption<
  "all" | "header" | "headTail" | "fields" | "preserved"
>[] = [
  {
    value: "all",
    label: "除校验自身外的全部字节",
    hint: "最常用：从帧首算到校验值之前。",
  },
  {
    value: "header",
    label: "去掉帧头（首 N 字节）",
    hint: "跳过开头的固定帧头，再算到校验值之前。",
  },
  {
    value: "headTail",
    label: "去掉首尾（首 N、尾 M 字节）",
    hint: "跳过开头 N 字节与结尾 M 字节；M 不能小于校验宽度。",
  },
  {
    value: "fields",
    label: "指定起止字段",
    hint: "按字段名选范围；起始字段前有变长字段时不能选。",
  },
  {
    value: "preserved",
    label: "高级模式保留",
    hint: "当前范围无法用表单表达，保存时原样保留。",
  },
];

/** 校验写入位置。 */
export const CHECKSUM_POSITION_OPTIONS: SelectOption<
  "tail" | "field" | "preserved"
>[] = [
  { value: "tail", label: "帧尾（最后 N 字节）", hint: "校验值放在整帧最后。" },
  {
    value: "field",
    label: "指定字段",
    hint: "把校验值写进某个定长字段；字段长度必须等于校验宽度。",
  },
  {
    value: "preserved",
    label: "高级模式保留",
    hint: "当前位置无法用表单表达，保存时原样保留。",
  },
];

/** 模板取值来源。 */
export const TEMPLATE_SOURCE_OPTIONS: SelectOption<TemplateSource>[] = [
  {
    value: "fixed",
    label: "固定值",
    hint: "每次发送都用这里填的内容。",
  },
  {
    value: "rxField",
    label: "收帧字段",
    hint: "把上一帧同名字段的值带进来，适合应答回填序号。",
  },
  {
    value: "rxFieldOffset",
    label: "收帧字段 ± 常量",
    hint: "取上一帧字段的整数值，加上或减去一个常量后再填入；字段显示不是整数时组装失败。",
  },
  {
    value: "var",
    label: "协议包变量",
    hint: "引用变量面板里定义的变量；「每条连接填写」的变量会取当前连接的值，连接没填时用包默认值，仍没有就发送失败。",
  },
  {
    value: "seq",
    label: "自增序号",
    hint: "每次发送自动加一的序号。",
  },
  {
    value: "datetime",
    label: "当前时间（本机本地时间）",
    hint: "按本机本地时区生成当前日期时间文本。",
  },
  {
    value: "nowBcd8",
    label: "当前时间（BCD8）",
    hint: "按本机本地时区生成 8 字节 BCD 时间，发送时取当前时间；适合按 BCD 存放时间的字段。",
  },
  {
    value: "timestampSec",
    label: "时间戳（秒）",
    hint: "生成当前 Unix 时间戳（秒），不受时区影响。",
  },
  {
    value: "random",
    label: "随机数",
    hint: "填写「最小:最大」，发送时在区间内随机。",
  },
  {
    value: "checksum",
    label: "校验值",
    hint: "由引擎按校验设置计算后写入该字段。",
  },
  {
    value: "advanced",
    label: "高级文本",
    hint: "直接输入含 ${...} 的模板文本，写错会导致组装失败。",
  },
];

/** 默认收进「更多选项」分组的模板取值来源。 */
export const TEMPLATE_SOURCE_ADVANCED_VALUES: TemplateSource[] = ["advanced"];

/** 模板取值来源按「常用 / 更多选项」分组的展示顺序。 */
export function templateSourceGroups(): Array<{
  label: string;
  options: SelectOption<TemplateSource>[];
}> {
  return [
    {
      label: "常用",
      options: TEMPLATE_SOURCE_OPTIONS.filter(
        (option) => !TEMPLATE_SOURCE_ADVANCED_VALUES.includes(option.value),
      ),
    },
    {
      label: "更多选项",
      options: TEMPLATE_SOURCE_OPTIONS.filter((option) =>
        TEMPLATE_SOURCE_ADVANCED_VALUES.includes(option.value),
      ),
    },
  ];
}

/** 「收帧字段 ± 常量」的运算符。 */
export const RX_FIELD_OFFSET_OPERATOR_OPTIONS: SelectOption<"+" | "-">[] = [
  { value: "+", label: "加（+）", hint: "在收帧字段值上加常量，例如应答序号 +1。" },
  { value: "-", label: "减（−）", hint: "在收帧字段值上减常量。" },
];

/** 模板取值来源的中文名。 */
export function templateSourceLabel(source: TemplateSource): string {
  return (
    TEMPLATE_SOURCE_OPTIONS.find((option) => option.value === source)?.label ??
    source
  );
}

/** 命令码整数类型（高级模式用）。 */
export const INT_KIND_OPTIONS: SelectOption[] = [
  { value: "U8", label: "U8（1 字节）" },
  { value: "U16", label: "U16（2 字节）" },
  { value: "U32", label: "U32（4 字节）" },
  { value: "U64", label: "U64（8 字节）" },
];

/** 高级模式条件类型。 */
export const CONDITION_TYPE_OPTIONS: SelectOption[] = [
  { value: "PREFIX_HEX", label: "帧首前缀（PREFIX_HEX）" },
  { value: "SUFFIX_HEX", label: "帧尾后缀（SUFFIX_HEX）" },
  { value: "CONTAINS_HEX", label: "包含内容（CONTAINS_HEX）" },
  { value: "EXACT_HEX", label: "整帧完全匹配（EXACT_HEX）" },
  { value: "OFFSET_INT", label: "按字节位置比较整数（OFFSET_INT）" },
  { value: "MASK_EQ", label: "掩码匹配（MASK_EQ）" },
  { value: "LENGTH_RANGE", label: "帧长范围（LENGTH_RANGE）" },
  { value: "REGEX", label: "正则匹配（REGEX）" },
  { value: "SOURCE_CIDR", label: "来源网段（SOURCE_CIDR）" },
  { value: "CHECKSUM_MATCH", label: "校验通过（CHECKSUM_MATCH）" },
];

/** 高级模式比较方式。 */
export const CONDITION_OPERATOR_OPTIONS: SelectOption[] = [
  { value: "EQ", label: "等于（EQ）" },
  { value: "NE", label: "不等于（NE）" },
  { value: "GT", label: "大于（GT）" },
  { value: "GTE", label: "大于等于（GTE）" },
  { value: "LT", label: "小于（LT）" },
  { value: "LTE", label: "小于等于（LTE）" },
  { value: "CONTAINS", label: "包含（CONTAINS）" },
  { value: "EXISTS", label: "存在（EXISTS）" },
];

/** 高级模式条件组合方式。 */
export const MATCHER_MODE_OPTIONS: SelectOption[] = [
  { value: "ALL", label: "全部满足（ALL）" },
  { value: "ANY", label: "任一满足（ANY）" },
  { value: "LEAF", label: "单条条件（LEAF）" },
  { value: "NOT", label: "取反（NOT）" },
];
