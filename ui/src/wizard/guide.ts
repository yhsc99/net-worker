/**
 * 协议包使用说明骨架生成。
 *
 * 按固定 8 个二级标题，从当前协议包的连接、模板、布局、变量与规则生成
 * 可继续编辑的 Markdown 草稿；缺失内容明确写「待补充」。
 */
import type {
  ProtocolPack,
  Rule,
  VariableDef,
} from "../types";

const PENDING = "待补充";

function jsonText(value: unknown): string {
  if (value === undefined || value === null) {
    return "无";
  }
  try {
    return JSON.stringify(value);
  } catch {
    return String(value);
  }
}

function connectionSection(pack: ProtocolPack): string[] {
  const lines: string[] = ["## 连接", ""];
  if (pack.connection) {
    lines.push(`- 默认连接协议：${pack.connection.protocol ?? PENDING}`);
    lines.push(`- 默认连接参数：${jsonText(pack.connection.params ?? {})}`);
    lines.push(`- 默认发送方式：${pack.connection.defaultSendMode ?? PENDING}`);
  } else {
    lines.push(`- 默认连接协议与参数：${PENDING}（当前协议包未声明连接默认值）`);
  }
  lines.push(`- 连接地址、端口与适用角色（客户端 / 服务端）：${PENDING}`);
  if (pack.framing) {
    lines.push(`- 分帧方式：${pack.framing.kind}`);
    lines.push(`- 分帧参数：${jsonText(pack.framing.params ?? {})}`);
  } else {
    lines.push(`- 分帧方式：${PENDING}（当前协议包未声明分帧配置）`);
  }
  if (pack.command) {
    lines.push(
      `- 命令码位置：偏移 ${pack.command.offset} 字节，长度 ${pack.command.length} 字节，字节序 ${pack.command.endian}，整数类型 ${pack.command.kind}`,
    );
  } else {
    lines.push(`- 命令码位置：${PENDING}（当前协议包未声明命令码提取器）`);
  }
  lines.push("");
  return lines;
}

function templatesSection(pack: ProtocolPack): string[] {
  const lines: string[] = ["## 模板与命令流程", ""];
  lines.push("### 发送模板");
  if (pack.templates.length === 0) {
    lines.push(`- 当前协议包还没有模板，${PENDING}。`);
  } else {
    for (const template of pack.templates) {
      lines.push(
        `- \`${template.id}\`（${template.name || "未命名"}）：使用布局 \`${template.layoutId}\`；默认取值 ${jsonText(template.values ?? {})}`,
      );
    }
  }
  lines.push("");
  lines.push("### 布局清单");
  if (pack.layouts.length === 0) {
    lines.push(`- 当前协议包还没有布局，${PENDING}。`);
  } else {
    for (const layout of pack.layouts) {
      const commandCode = layout.matcher.commandCode;
      const direction = layout.matcher.direction;
      const matcher: string[] = [];
      if (direction) {
        matcher.push(`方向 ${direction}`);
      }
      if (commandCode) {
        matcher.push(`命令码 ${commandCode}`);
      }
      lines.push(
        `- \`${layout.id}\`（${layout.name || "未命名"}）：${matcher.length > 0 ? matcher.join("，") : "匹配条件待补充"}；字段 ${layout.fields.length} 个`,
      );
    }
  }
  lines.push("");
  lines.push(`### 推荐命令流程与发送顺序`);
  lines.push(`- ${PENDING}`);
  lines.push("");
  return lines;
}

function variableLine(variable: VariableDef): string {
  const parts: string[] = [];
  const label = variable.nameZh ? `${variable.nameZh}（\`${variable.name}\`）` : `\`${variable.name}\``;
  parts.push(`- ${label}：取值方式 ${variable.kind}`);
  if (variable.kind === "AUTO_SEQ") {
    const range: string[] = [];
    if (variable.initial !== null && variable.initial !== undefined) {
      range.push(`起始 ${variable.initial}`);
    }
    if (variable.wrap !== null && variable.wrap !== undefined) {
      range.push(`回绕上限 ${variable.wrap}`);
    }
    parts.push(range.length > 0 ? `（${range.join("，")}）` : "");
  } else if (variable.kind === "CONNECTION") {
    const scope = variable.scope ?? "CLIENT";
    parts.push(`（适用端 ${scope}，在创建或编辑连接时填写）`);
  } else if (variable.value !== undefined) {
    parts.push(`（默认值 ${jsonText(variable.value)}）`);
  }
  if (variable.prompt) {
    parts.push(`；输入提示：${variable.prompt}`);
  }
  if (variable.description) {
    parts.push(`；说明：${variable.description}`);
  }
  return parts.join("");
}

function variablesSection(pack: ProtocolPack): string[] {
  const lines: string[] = ["## 变量", ""];
  if (pack.variables.length === 0) {
    lines.push(`- 当前协议包没有变量，${PENDING}。`);
  } else {
    for (const variable of pack.variables) {
      lines.push(variableLine(variable));
    }
  }
  lines.push("");
  lines.push("- 变量修改方式（界面 / 连接填写 / MCP 传参）：待补充。");
  lines.push("");
  return lines;
}

function periodicSection(pack: ProtocolPack): string[] {
  const lines: string[] = ["## 定时任务", ""];
  const templateHint =
    pack.templates.length > 0
      ? pack.templates.map((template) => `\`${template.id}\``).join("、")
      : "待补充模板";
  lines.push(
    `- 配置方式：在连接详情的「定时任务」入口新增任务；MCP 通过定时发送参数（\`periodicSend\` 或定时任务）配置模板、间隔与目标。`,
  );
  lines.push(`- 推荐定时发送模板：${templateHint}。`);
  lines.push(`- 推荐间隔、目标与启用条件：${PENDING}。`);
  lines.push("");
  return lines;
}

function replySummary(rule: Rule): string {
  const reply = rule.reply;
  const parts: string[] = [];
  if (reply.mode === "HEX" || reply.mode === "TEXT" || reply.mode === "BASE64") {
    parts.push(`模式 ${reply.mode}`);
  }
  if (reply.templateId) {
    parts.push(`回复模板 \`${reply.templateId}\``);
  } else if (reply.content !== null && reply.content !== undefined) {
    parts.push(`回复内容 ${reply.content}`);
  } else {
    parts.push("回复内容待补充");
  }
  parts.push(`目标 ${reply.target}`);
  if (reply.delayMs > 0) {
    parts.push(`延迟 ${reply.delayMs} 毫秒`);
  }
  return parts.join("，");
}

function rulesSection(pack: ProtocolPack): string[] {
  const lines: string[] = ["## 自动回复规则", ""];
  if (pack.rules.length === 0) {
    lines.push(`- 当前协议包没有自动回复规则；${PENDING}。`);
  } else {
    for (const rule of pack.rules) {
      lines.push(
        `- \`${rule.id}\`（${rule.name || "未命名"}）：${rule.enabled ? "启用" : "停用"}，优先级 ${rule.priority}${rule.stopOnMatch ? "，命中后停止" : ""}；${replySummary(rule)}`,
      );
    }
  }
  lines.push("");
  return lines;
}

function notesSection(): string[] {
  return [
    "## 注意事项",
    "",
    `- 已知限制与只读 / 未校验字段：${PENDING}。`,
    `- 连接前置条件、字段取值限制与常见错误处理：${PENDING}。`,
    "- 本说明是协议包的必需组成部分，打包、导入、导出、备份与删除都会与协议包 JSON 成对处理；修改协议包后请同步更新本说明。",
    "- 使用协议包前请先阅读本说明；本说明不设长度上限，应保持自包含，不依赖外部代码或文档。",
    "",
  ];
}

function mcpSection(pack: ProtocolPack): string[] {
  const templateId = pack.templates[0]?.id ?? "<模板ID待补充>";
  const variableNames = pack.variables.map((variable) => variable.name);
  const varsExample =
    variableNames.length > 0
      ? JSON.stringify(
          Object.fromEntries(variableNames.map((name) => [name, "<值待补充>"])),
        )
      : "{}";
  return [
    "## MCP 调用示例",
    "",
    `1. 先读取使用说明资源：\`nw://packs/${pack.id}/guide\`。`,
    `2. 读取协议包定义：\`nw://packs/${pack.id}\`。`,
    `3. 创建并启动连接，连接参数按「连接」一节填写；连接变量按需传入 \`vars\`，例如 ${varsExample}。`,
    `4. 发送模板消息（示例模板 \`${templateId}\`，具体字段取值与目标${PENDING}）：`,
    "",
    "```json",
    JSON.stringify(
      {
        tool: "send_message",
        arguments: {
          connectionId: "<连接ID>",
          templateId,
          values: {},
          vars: Object.fromEntries(
            variableNames.map((name) => [name, "<值待补充>"]),
          ),
        },
      },
      null,
      2,
    ),
    "```",
    "",
    "> 以上示例中的占位内容需按实际连接与协议要求补充。",
    "",
  ];
}

/** 根据当前协议包生成 8 节使用说明骨架。 */
export function buildGuideSkeleton(pack: ProtocolPack): string {
  const lines: string[] = [
    `# ${pack.name || pack.id || "协议包"} 使用说明`,
    "",
    "## 协议概述",
    "",
    `- 协议包 ID：\`${pack.id || PENDING}\``,
    `- 名称：${pack.name || PENDING}`,
    `- 版本：${pack.version || PENDING}`,
    `- 协议标识：${pack.protocol || PENDING}`,
    `- 说明：${pack.description || PENDING}`,
    `- 协议用途与适用范围：${PENDING}`,
    "",
    ...connectionSection(pack),
    ...templatesSection(pack),
    ...variablesSection(pack),
    ...periodicSection(pack),
    ...rulesSection(pack),
    ...notesSection(),
    ...mcpSection(pack),
  ];
  return lines.join("\n");
}
