//! MCP 资源：工具契约与协议包。
//!
//! - `nw://contract`：工具使用说明、字段语义、错误码与典型流程；
//! - `nw://packs/{packId}`：协议包规范化 JSON；
//! - `nw://packs/{packId}/guide`：协议包独立使用说明原文。

use nw_core::error::{CoreError, ErrorCode};
use serde_json::Value;

use crate::McpBackend;

/// 契约资源 URI。
pub const CONTRACT_URI: &str = "nw://contract";
/// 协议包资源 URI 模板。
pub const PACK_TEMPLATE_URI: &str = "nw://packs/{packId}";
/// 协议包使用说明资源 URI 模板。
pub const GUIDE_TEMPLATE_URI: &str = "nw://packs/{packId}/guide";
/// 协议包资源前缀。
const PACK_PREFIX: &str = "nw://packs/";
/// 协议包使用说明资源后缀。
const GUIDE_SUFFIX: &str = "/guide";

/// 返回工具契约文本。
pub fn contract() -> String {
    r#"# net-worker MCP 契约

## 坐标
- 本机 Streamable HTTP：http://127.0.0.1:<mcpPort>/mcp（仅回环、无口令）
- 健康检查：GET http://127.0.0.1:<mcpPort>/health 返回 200 与 {"status":"ok"}
- stdio 桥接：net-worker.exe --mcp-stdio（无运行实例时以非 0 退出）
- 资源：nw://contract、nw://packs/{packId}、nw://packs/{packId}/guide

## 字段语义
- 所有 JSON 字段为 camelCase；枚举值为 SCREAMING_SNAKE_CASE。
- 原始字节一律使用小写 HEX 字符串（dataHex）。
- 时间均为毫秒时间戳。
- 错误结构固定为 { code, message, detail }；工具失败时该结构位于 JSON-RPC 错误 data。
- send_message 的 origin 固定为 AI；删除连接、清空消息、删除协议包为破坏性操作。
- import_pack 的 pack 与 filePath 二选一，strategy 为 COPY / REPLACE / MERGE：内联 pack 必须同时传
  guide 说明正文，filePath 读取本机协议包 JSON 文件并自动读取同目录 `<id>.md`；导入前校验（含说明必填），
  失败不落盘；COPY 时新 ID 的 guide 字段与说明文件名同步改为 `<newId>.md`。
- validate_pack 的 pack 与 filePath 二选一（filePath 读取本机 JSON 文件并读取同目录 `<id>.md`），返回
  { valid, errors, warnings }，不落盘；内联 pack 模式读取可选 guide 正文，说明缺失、为空或 guide 字段非法
  计为校验错误；同时给出或都缺失返回 INVALID_ARGUMENT，文件读取失败返回 STORAGE_FAILED（detail 含 filePath）；
  warnings 不阻断校验，会提示连接变量缺默认值、规则回复引用的 `${rx.field:名称}` 缺少接收布局字段等运行期隐患，
  以及 guide 中仍有 TODO、待补充、待填写等显式草稿占位标记。
- save_pack 必须同时传入 guide 说明正文（非空、不限长度），先校验再同时写入 `<id>.nwpkg.json` 与 `<id>.md`，
  失败不落盘；缺少 pack/guide 返回统一错误结构（INVALID_ARGUMENT / PACK_INVALID），不暴露参数反序列化原始字符串；
  delete_pack 同时删除说明文件，list_packs 摘要的 hasGuide 表示说明文件存在且非空；旧包缺少 guide 字段或值为空时，
  get_pack、validate_pack/import_pack 的 filePath 模式仅在内存中规范化为 `<id>.md`，不改写磁盘，
  补齐说明并通过 save_pack 保存后写回标准字段。

## 运行期语义
- 返回结构：create_connection / update_connection / start_connection / stop_connection 返回 ConnectionView
  （顶层 connectionId 与 config.id 同值）；list_connections 返回 ConnectionView[]；list_peers / list_rules 返回数组；
  list_messages 返回 { items, hasMore, total, oldestMessageId? }；get_message 返回 Message；
  send_and_wait 返回 { sent, reply, cursor }；build_frame 返回 { dataHex, size, parsed, warnings }。
- 时区语义：`${datetime}`、`${now:bcd8}`、`TIME_BCD8` 与 `TIME_UNIX` 展示按本机本地时区；
  `${timestamp}` / `${timestampSec}` 为 Unix 绝对时间戳，不受时区影响。
- 服务端设备参数提取：服务端连接收到可解析的上行帧后，会把该包客户端适用端 CONNECTION 变量同名的已解析字段
  写入该 peer 的运行参数；后续模板发送与规则回复按「peer 参数 > 连接 `vars` > 包默认值」取值，list_peers 的
  vars 在收到首帧后出现且可用 set_peer_vars 手动修改；若同名上行字段原值与下行模板要求的格式/类型不一致
  （如上行 U8 与下行 BCD 共用同一名字），发送时会报 BUILD_FAILED，应拆分变量名或保持上下行同名同格式。
- 更新连接需先停止：update_connection 对运行中的连接返回 INVALID_ARGUMENT，必须先 stop_connection 再修改；
  连接重启后自增变量按入口重置：手工/AI 模板发送与规则回复各自保留连接内计数（进程重启后从初始值开始），
  每条定时任务独立计数并在任务停止/重建或连接重启后从初始值重新开始，离线 build_frame / test_rule 每次调用
  从初始值开始。
- 命令码过滤：list_messages 的 query.commandCode 同时接受十进制文本与 `0x` 前缀十六进制，非法格式返回
  INVALID_ARGUMENT，统一按十进制匹配且不静默返回 0 条。
- 缩放语义：scale / scaleOffset 为「显示值 = 原始值 × scale + scaleOffset」；模板、values 与 send_message 一律填
  显示值（例如系数 0.1 时 220V 填 220 或 220.0），拆解输出的 display 也是显示值。
- 模板依赖：list_templates 返回 TemplateInfo（含 requiresRx）；requiresRx=true 的模板依赖 `${rx.*}` 接收帧，
  不能直接手动发送或配成定时任务，只能用于自动回复规则。
- COPY 说明提示：import_pack 的 COPY 保留说明正文并在开头追加原 ID → 新 ID 的提示行。

## 协议包使用说明（guide）
- 每个协议包必须附带独立的使用说明文件 `<packId>.md`，协议包 JSON 的 guide 字段固定为 `<packId>.md`；
  说明正文不放进 JSON，不设长度上限、不截断。
- AI 创建、反推或修改协议包时必须同时写好完整说明（save_pack 传入 guide 正文），不得留空或写占位符。
- 校验不会按固定标题强制判断章节完整性；仅当 guide 含 TODO、待补充、待填写等显式草稿标记时返回不阻断 warnings。
- 说明文档必须自包含、不依赖任何外部代码或文档，至少覆盖：协议用途与适用范围；连接方式与参数
  （协议/角色/地址/端口/分帧）；全部模板与命令用途及推荐发送顺序；变量含义与修改方式（含每条连接变量的
  填写时机）；定时任务配置方式（MCP periodicSend 与界面「定时任务」入口）；自动回复规则说明；已知限制与
  注意事项；一段典型的 MCP 工具调用示例。
- 使用协议包前先读 nw://packs/{packId}/guide（或 get_pack 后按 guide 字段读取对应说明），按其流程操作。
- list_messages 的 query 支持 direction、origin、commandCode、keyword、fromTime、toTime、limit、beforeMessageId；
  来源 origin 取值 MANUAL / RULE / AI / SYSTEM；commandCode 同时接受十进制与 0x 前缀十六进制，非法值返回 INVALID_ARGUMENT。
- list_templates 返回模板信息 id、名称、layoutId、values 与 requiresRx（true 表示依赖 `${rx.*}` 接收帧，仅适合规则回复，
  不能手动或定时发送）；字段定义请用 get_pack 读取 layouts。
- 规则条件求值或回复组装失败时发出 ERROR 事件，payload 为 { ruleId, ruleName, error }，error.code 固定为 RULE_FAILED。
- wait_events 默认 expand=false：消息事件只返回方向、命令码、大小与时间，细节用 get_message 单独读取；需要完整事件时传 expand=true。
- send_and_wait 发送协议包模板后等待命令码匹配的回复；超时返回 NOT_FOUND，detail 含 expectCmd、timeoutMs 与 sentMessageId，不静默返回空。

## 错误码
INVALID_ARGUMENT、NOT_FOUND、CONNECTION_FAILED、PORT_IN_USE、SEND_FAILED、INVALID_HEX、
PACK_INVALID、PACK_NOT_FOUND、LAYOUT_NOT_MATCHED、PARSE_FAILED、BUILD_FAILED、RULE_FAILED、
STORAGE_FAILED、MCP_DISABLED、INTERNAL、ALGORITHM_INVALID、ALGORITHM_TIMEOUT、
ALGORITHM_MEMORY_LIMIT、ALGORITHM_SCRIPT_ERROR、ALGORITHM_OUTPUT_TOO_LARGE、ALGORITHM_CONFLICT。

## 脚本算法
- 脚本算法放在运行实例数据目录的 `data/algorithms/<id>/`，由 `manifest.json` 与入口 .lua 组成；
  只在启动与界面「重载脚本」时扫描，MCP 不提供创建 / 删除 / 重载。
- `list_algorithms` 返回 id、宽度、参数声明（含 variable / system 来源）、说明与失败原因；
  六个默认算法也是脚本，首次启动时内嵌种子写入数据目录，之后不再自动播种。
- `test_algorithm` 接收 `algorithmId`、`dataHex` 与可选 `params`（参数名到取值），返回
  `outputHex`、`size`、`elapsedMs` 与 `width`；脚本错误、超时、内存超限、输出超限与清单
  无效分别返回 ALGORITHM_* 错误码。`secret` 参数值不回显到响应或日志。
- 协议包 `ChecksumDef.params` 只保存「算法参数名 → 协议包变量名」；组装方向用变量解析后的
  值，拆解与 CHECKSUM_MATCH 只用 CONSTANT 变量，其它类型标记「未校验」而不是失败。

## 典型流程
1. 接管联调：list_packs → get_pack → 先读 nw://packs/{packId}/guide 了解用法 →
   create_connection → start_connection → list_peers → send_message（origin=AI）→
   wait_events（MESSAGE，默认摘要）→ send_and_wait（发模板等回复）。
2. 实时监控：get_state 取 eventCursor → wait_events（cursor、connectionIds、kinds）循环续读 →
   get_message 读取拆解结果。
3. 历史分析：list_messages（分页、方向、来源、关键字、命令码、时间）→ get_message；
   离线验证用 parse_frame / test_rule。
4. 协议包维护：validate_pack（pack 或 filePath，并传 guide 正文或读取同目录 `<id>.md`）→
   import_pack（pack 或 filePath，COPY/REPLACE/MERGE；内联须带 guide，filePath 自动读同目录说明）→
   save_pack（必带 guide 正文）/ export_pack / delete_pack；nw://packs/{packId} 可直接读取完整 JSON，
   nw://packs/{packId}/guide 读取独立说明原文；修改、创建或反推协议包时必须同时写全自包含说明，
   不得留空或写占位符，篇幅不限。
5. 样例反推：suggest_pack_from_samples（samples + commands + hints）返回草稿、guideDraft、warnings 与
   unmatchedSamples；草稿不落盘，先 validate_pack，再把 guideDraft 补全为独立自包含的 guide 说明正文，
   由人审阅后 save_pack（必传 guide）。

## 事件类型
CONNECTION_STATE、PEER_LIST、MESSAGE、RULE_HIT、STATS、ERROR、PACK_CHANGED、SETTINGS_CHANGED。

## 工具清单
list_connections、create_connection、update_connection、delete_connection、start_connection、
stop_connection、list_peers、send_message、send_and_wait、list_messages、get_message、
clear_messages、parse_frame、build_frame、list_templates、list_packs、get_pack、validate_pack、
import_pack、export_pack、save_pack、delete_pack、suggest_pack_from_samples、list_rules、
set_rule_enabled、test_rule、get_state、wait_events、get_capabilities、list_algorithms、
test_algorithm。
"#
    .to_string()
}

/// 从 `nw://packs/{packId}` 提取协议包 ID。
///
/// 非协议包资源返回 `NOT_FOUND`。
pub fn pack_id_from_uri(uri: &str) -> Result<&str, CoreError> {
    uri.strip_prefix(PACK_PREFIX)
        .filter(|pack_id| !pack_id.is_empty() && !pack_id.contains('/'))
        .ok_or_else(|| CoreError::new(ErrorCode::NotFound, format!("资源不存在：{uri}")))
}

/// 从 `nw://packs/{packId}/guide` 提取协议包 ID。
///
/// 非使用说明资源返回 `NOT_FOUND`。
pub fn guide_pack_id_from_uri(uri: &str) -> Result<&str, CoreError> {
    uri.strip_prefix(PACK_PREFIX)
        .and_then(|rest| rest.strip_suffix(GUIDE_SUFFIX))
        .filter(|pack_id| !pack_id.is_empty() && !pack_id.contains('/'))
        .ok_or_else(|| CoreError::new(ErrorCode::NotFound, format!("资源不存在：{uri}")))
}

/// 读取协议包资源；实际数据由后端提供。
pub async fn read_pack(backend: &dyn McpBackend, pack_id: &str) -> Result<Value, CoreError> {
    backend
        .call("get_pack", serde_json::json!({ "packId": pack_id }))
        .await
}

/// 读取协议包使用说明原文；实际数据由后端 `get_pack_guide` 提供。
pub async fn read_pack_guide(
    backend: &dyn McpBackend,
    pack_id: &str,
) -> Result<String, CoreError> {
    let value = backend
        .call("get_pack_guide", serde_json::json!({ "packId": pack_id }))
        .await?;
    value.as_str().map(str::to_string).ok_or_else(|| {
        CoreError::new(
            ErrorCode::Internal,
            format!("协议包使用说明资源不是文本：{pack_id}"),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::Future;
    use std::pin::Pin;

    struct GuideBackend;

    impl McpBackend for GuideBackend {
        fn call<'a>(
            &'a self,
            operation: &'a str,
            params: Value,
        ) -> Pin<Box<dyn Future<Output = Result<Value, CoreError>> + Send + 'a>> {
            Box::pin(async move {
                assert_eq!(operation, "get_pack_guide");
                assert_eq!(params["packId"], "demo-fictional");
                Ok(Value::String("# 使用说明\n正文".to_string()))
            })
        }

        fn endpoint(&self) -> String {
            "http://127.0.0.1:17890/mcp".to_string()
        }
    }

    #[test]
    fn contract_mentions_all_tool_names() {
        let text = contract();
        for name in crate::TOOL_NAMES {
            assert!(text.contains(name), "契约缺少工具 {name}");
        }
        assert!(text.contains("MCP_DISABLED"));
        assert!(text.contains("nw://packs/{packId}"));
    }

    #[test]
    fn contract_states_runtime_semantics() {
        let text = contract();
        for phrase in [
            "返回结构",
            "ConnectionView",
            "顶层 connectionId 与 config.id 同值",
            "items, hasMore, total, oldestMessageId?",
            "时区语义",
            "本机本地时区",
            "${timestampSec}",
            "Unix 绝对时间戳",
            "服务端设备参数提取",
            "peer 参数 > 连接 `vars` > 包默认值",
            "set_peer_vars",
            "BUILD_FAILED",
            "更新连接需先停止",
            "update_connection 对运行中的连接返回 INVALID_ARGUMENT",
            "stop_connection",
            "自增变量",
            "命令码过滤",
            "0x",
            "非法格式返回",
            "缩放语义",
            "显示值 = 原始值 × scale + scaleOffset",
            "模板依赖",
            "requiresRx=true",
            "${rx.*}",
            "COPY 说明提示",
            "原 ID → 新 ID",
        ] {
            assert!(text.contains(phrase), "契约缺少运行期语义短语：{phrase}");
        }
    }

    #[test]
    fn contract_states_guide_rules_and_resource() {
        let text = contract();
        assert!(text.contains("nw://packs/{packId}/guide"));
        assert!(text.contains("guide"));
        assert!(text.contains("save_pack"));
        assert!(text.contains("每个协议包必须附带独立的使用说明文件"));
        assert!(text.contains("不得留空或写占位符"));
        assert!(text.contains("自包含"));
        assert!(text.contains("使用协议包前先读 nw://packs/{packId}/guide"));
        assert!(text.contains("不限"));
    }

    #[test]
    fn pack_uri_extracts_id_and_rejects_unknown() {
        assert_eq!(
            pack_id_from_uri("nw://packs/demo-fictional").expect("协议包 ID"),
            "demo-fictional"
        );
        assert!(pack_id_from_uri("nw://contract").is_err());
        assert!(pack_id_from_uri("nw://packs/").is_err());
        assert!(pack_id_from_uri("nw://packs/demo-fictional/guide").is_err());
    }

    #[test]
    fn guide_uri_extracts_id_and_rejects_pack_or_empty() {
        assert_eq!(
            guide_pack_id_from_uri("nw://packs/demo-fictional/guide").expect("协议包 ID"),
            "demo-fictional"
        );
        assert_eq!(GUIDE_TEMPLATE_URI, "nw://packs/{packId}/guide");
        assert!(guide_pack_id_from_uri("nw://packs/demo-fictional").is_err());
        assert!(guide_pack_id_from_uri("nw://contract").is_err());
        assert!(guide_pack_id_from_uri("nw://packs//guide").is_err());
    }

    #[tokio::test]
    async fn read_pack_guide_calls_backend_and_returns_text() {
        let text = read_pack_guide(&GuideBackend, "demo-fictional")
            .await
            .expect("读取说明");
        assert_eq!(text, "# 使用说明\n正文");
    }
}
