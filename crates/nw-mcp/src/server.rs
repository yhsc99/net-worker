//! MCP 服务器与工具路由。
//!
//! 工具名与参数严格按 DESIGN 第 11 节；实际数据操作通过 [`McpBackend`]
//! 转交应用壳。破坏性工具在描述中显式标注。

use std::sync::Arc;

use nw_core::error::{CoreError, ErrorCode};
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{
    CallToolResult, Implementation, ListResourceTemplatesResult, ListResourcesResult,
    PaginatedRequestParams, ReadResourceRequestParams, ReadResourceResponse, ReadResourceResult,
    Resource, ResourceContents, ResourceTemplate, ServerCapabilities, ServerConfig,
};
use rmcp::service::RequestContext;
use rmcp::{tool, tool_handler, tool_router, ErrorData as McpError, RoleServer, ServerHandler};

use crate::tools;
use crate::McpBackend;

/// net-worker MCP 服务器。
#[derive(Clone)]
pub struct NwMcpServer {
    backend: Arc<dyn McpBackend>,
    tool_router: ToolRouter<NwMcpServer>,
}

#[tool_router]
impl NwMcpServer {
    /// 创建服务器实例。
    pub fn new(backend: Arc<dyn McpBackend>) -> Self {
        Self {
            backend,
            tool_router: Self::tool_router(),
        }
    }

    /// 返回工具路由器，供单测断言工具清单。
    pub fn router(&self) -> &ToolRouter<Self> {
        &self.tool_router
    }

    /// 列举全部连接及状态统计。
    #[tool(description = "列举全部连接及状态统计（config/status/stats）。")]
    async fn list_connections(&self) -> Result<CallToolResult, McpError> {
        crate::error::value_result(tools::connection::list(self.backend.as_ref()).await)
    }

    /// 创建连接（不自动启动）。
    #[tool(description = "创建连接（不自动启动）。参数与 Tauri create_connection 一致。")]
    async fn create_connection(
        &self,
        Parameters(args): Parameters<tools::connection::CreateConnectionArgs>,
    ) -> Result<CallToolResult, McpError> {
        crate::error::value_result(tools::connection::create(self.backend.as_ref(), args).await)
    }

    /// 更新连接配置。
    #[tool(
        description = "更新连接配置；只应用给出的字段。运行中的连接需先调用 stop_connection 停止后再修改（否则返回 INVALID_ARGUMENT）；连接重启后自增变量按入口重置。"
    )]
    async fn update_connection(
        &self,
        Parameters(args): Parameters<tools::connection::UpdateConnectionArgs>,
    ) -> Result<CallToolResult, McpError> {
        crate::error::value_result(tools::connection::update(self.backend.as_ref(), args).await)
    }

    /// 删除连接（破坏性）。
    #[tool(description = "【破坏性】删除连接；运行中的连接会先停止。")]
    async fn delete_connection(
        &self,
        Parameters(args): Parameters<tools::connection::ConnectionIdArgs>,
    ) -> Result<CallToolResult, McpError> {
        crate::error::value_result(tools::connection::delete(self.backend.as_ref(), args).await)
    }

    /// 启动连接。
    #[tool(description = "启动连接。")]
    async fn start_connection(
        &self,
        Parameters(args): Parameters<tools::connection::ConnectionIdArgs>,
    ) -> Result<CallToolResult, McpError> {
        crate::error::value_result(tools::connection::start(self.backend.as_ref(), args).await)
    }

    /// 停止连接。
    #[tool(description = "停止连接。")]
    async fn stop_connection(
        &self,
        Parameters(args): Parameters<tools::connection::ConnectionIdArgs>,
    ) -> Result<CallToolResult, McpError> {
        crate::error::value_result(tools::connection::stop(self.backend.as_ref(), args).await)
    }

    /// 列出服务端已接入的客户端。
    #[tool(description = "列出服务端已接入的客户端（Peer[]）。")]
    async fn list_peers(
        &self,
        Parameters(args): Parameters<tools::connection::ConnectionIdArgs>,
    ) -> Result<CallToolResult, McpError> {
        crate::error::value_result(tools::connection::peers(self.backend.as_ref(), args).await)
    }

    /// 发送消息；来源固定为 AI。
    #[tool(
        description = "发送消息（origin 固定为 AI）。mode+content 与 templateId+values 二选一。"
    )]
    async fn send_message(
        &self,
        Parameters(args): Parameters<tools::message::SendMessageArgs>,
    ) -> Result<CallToolResult, McpError> {
        crate::error::value_result(tools::message::send(self.backend.as_ref(), args).await)
    }

    /// 发送模板并等待匹配命令码的回复。
    #[tool(
        description = "发送协议包模板并等待命令码匹配的回复；参数 connectionId、templateId、expectCmd、timeoutMs，可选 values / vars / target。等待期间连接断开立即返回明确错误；超时返回明确错误并附带当前连接状态，不静默返回空。"
    )]
    async fn send_and_wait(
        &self,
        Parameters(args): Parameters<tools::message::SendAndWaitArgs>,
    ) -> Result<CallToolResult, McpError> {
        crate::error::value_result(tools::message::send_and_wait(self.backend.as_ref(), args).await)
    }

    /// 分页查询历史消息。
    #[tool(
        description = "分页查询历史消息（支持方向、来源、关键字、时间、命令码过滤）；query.commandCode 同时接受十进制与 0x 前缀十六进制文本，非法值返回 INVALID_ARGUMENT，统一按十进制匹配。"
    )]
    async fn list_messages(
        &self,
        Parameters(args): Parameters<tools::message::ListMessagesArgs>,
    ) -> Result<CallToolResult, McpError> {
        crate::error::value_result(tools::message::list(self.backend.as_ref(), args).await)
    }

    /// 获取单条消息（含拆解结果）。
    #[tool(description = "获取单条消息，包含 parse 拆解结果。")]
    async fn get_message(
        &self,
        Parameters(args): Parameters<tools::message::GetMessageArgs>,
    ) -> Result<CallToolResult, McpError> {
        crate::error::value_result(tools::message::get(self.backend.as_ref(), args).await)
    }

    /// 清空消息缓冲（破坏性）。
    #[tool(description = "【破坏性】清空连接消息缓冲；不影响协议包与连接配置。")]
    async fn clear_messages(
        &self,
        Parameters(args): Parameters<tools::message::ClearMessagesArgs>,
    ) -> Result<CallToolResult, McpError> {
        crate::error::value_result(tools::message::clear(self.backend.as_ref(), args).await)
    }

    /// 离线拆解报文。
    #[tool(description = "离线拆解报文；layoutId 省略时按协议包布局顺序自动匹配，结果含 size。")]
    async fn parse_frame(
        &self,
        Parameters(args): Parameters<tools::parse::ParseFrameArgs>,
    ) -> Result<CallToolResult, McpError> {
        crate::error::value_result(tools::parse::parse(self.backend.as_ref(), args).await)
    }

    /// 按布局或模板组装报文。
    #[tool(
        description = "按布局或模板组装报文，返回 dataHex、size、回读拆解与 warnings；values 可省略，模板与 values 一律填显示值（显示值 = 原始值 × scale + scaleOffset）。只给 layoutId 时未提供的定长 HEX 字段按目标长度补零并在 warnings 列出字段名；模板组装仍严格校验。"
    )]
    async fn build_frame(
        &self,
        Parameters(args): Parameters<tools::parse::BuildFrameArgs>,
    ) -> Result<CallToolResult, McpError> {
        crate::error::value_result(tools::parse::build(self.backend.as_ref(), args).await)
    }

    /// 列举协议包模板。
    #[tool(
        description = "列举协议包内的发送模板 TemplateInfo[]（id、name、layoutId、values、requiresRx）；requiresRx=true 表示模板值引用 ${rx.*} 接收帧字段，只能用于自动回复规则，不能手动或定时发送；字段定义请用 get_pack 读取 layouts。"
    )]
    async fn list_templates(
        &self,
        Parameters(args): Parameters<tools::pack::PackIdArgs>,
    ) -> Result<CallToolResult, McpError> {
        crate::error::value_result(tools::pack::templates(self.backend.as_ref(), args).await)
    }

    /// 列举全部协议包摘要。
    #[tool(description = "列举全部协议包摘要（PackSummary[]）。")]
    async fn list_packs(&self) -> Result<CallToolResult, McpError> {
        crate::error::value_result(tools::pack::list(self.backend.as_ref()).await)
    }

    /// 读取完整协议包。
    #[tool(description = "读取完整协议包 ProtocolPack；旧包缺少 guide 字段或值为空时在返回结果中规范化为 <id>.md，不改写磁盘。")]
    async fn get_pack(
        &self,
        Parameters(args): Parameters<tools::pack::PackIdArgs>,
    ) -> Result<CallToolResult, McpError> {
        crate::error::value_result(tools::pack::get(self.backend.as_ref(), args).await)
    }

    /// 校验协议包但不落盘。
    #[tool(
        description = "校验协议包，返回 { valid, errors, warnings }；pack 与 filePath 二选一（filePath 读取本机 JSON 文件并自动读取同目录 <id>.md），不落盘。guide 是独立成文的协议包使用说明正文 Markdown（必填、非空、不限长度、不截断，不得留空或写占位符），内联 pack 时须传入，filePath 模式读取同目录说明；说明应自包含、不依赖外部代码或文档，建议覆盖协议用途与适用范围、连接参数与分帧、全部模板与命令流程、变量含义与修改方式、定时任务配置、自动回复规则、已知限制与注意事项、一段典型 MCP 调用示例。说明缺失或为空计为校验错误；warnings 不影响通过，会提示连接变量缺默认值、规则回复引用的 ${rx.field:名称} 缺少接收布局字段，以及 guide 中仍有 TODO、待补充、待填写等显式草稿占位标记；参数或文件错误返回统一错误结构，不暴露参数反序列化原始字符串。"
    )]
    async fn validate_pack(
        &self,
        Parameters(args): Parameters<tools::pack::ValidatePackArgs>,
    ) -> Result<CallToolResult, McpError> {
        crate::error::value_result(tools::pack::validate(self.backend.as_ref(), args).await)
    }

    /// 按冲突策略导入协议包。
    #[tool(
        description = "导入协议包；strategy 取 COPY / REPLACE / MERGE。内联 pack 必须同时传入 guide 说明正文（必填、非空、不限长度，独立成文、自包含并覆盖协议用途、连接参数、模板流程、变量、定时任务、规则、限制与 MCP 示例，不得留空或写占位符），filePath 模式自动读取同目录 <id>.md；导入前校验，失败不落盘；COPY 时新 ID 的 guide 字段与说明文件名同步改为 <newId>.md。"
    )]
    async fn import_pack(
        &self,
        Parameters(args): Parameters<tools::pack::ImportPackArgs>,
    ) -> Result<CallToolResult, McpError> {
        crate::error::value_result(tools::pack::import(self.backend.as_ref(), args).await)
    }

    /// 导出规范化协议包。
    #[tool(
        description = "导出规范化协议包 JSON（guide 为说明文件名 <id>.md）；使用协议包前请先读 nw://packs/{packId}/guide。"
    )]
    async fn export_pack(
        &self,
        Parameters(args): Parameters<tools::pack::PackIdArgs>,
    ) -> Result<CallToolResult, McpError> {
        crate::error::value_result(tools::pack::export(self.backend.as_ref(), args).await)
    }

    /// 覆盖保存协议包。
    #[tool(
        description = "按 pack.id 覆盖保存协议包，同时写入 <id>.nwpkg.json 与 <id>.md。guide 是独立成文的使用说明正文 Markdown（必填、非空、不限长度、不截断，不得留空或写占位符），必须自包含、不依赖外部代码或文档，至少覆盖协议用途与适用范围、连接参数与分帧、全部模板与命令流程、变量含义与修改方式、定时任务配置、自动回复规则、已知限制与注意事项、一段典型 MCP 调用示例；先校验，失败不落盘；缺少 pack 或 guide 返回统一错误结构（INVALID_ARGUMENT / PACK_INVALID），不暴露参数反序列化原始字符串。"
    )]
    async fn save_pack(
        &self,
        Parameters(args): Parameters<tools::pack::SavePackArgs>,
    ) -> Result<CallToolResult, McpError> {
        crate::error::value_result(tools::pack::save(self.backend.as_ref(), args).await)
    }

    /// 删除协议包（破坏性）。
    #[tool(description = "【破坏性】删除协议包文件。")]
    async fn delete_pack(
        &self,
        Parameters(args): Parameters<tools::pack::PackIdArgs>,
    ) -> Result<CallToolResult, McpError> {
        crate::error::value_result(tools::pack::delete(self.backend.as_ref(), args).await)
    }

    /// 从样例帧反推协议包草稿。
    #[tool(
        description = "从样例帧反推协议包草稿，返回 draft、guideDraft、warnings、matchedCommands 与 unmatchedSamples；草稿不落盘，需人工审阅后保存。guideDraft 只是基础草稿，保存时必须同时用 save_pack 传入独立成文的 guide 说明正文（必填、非空、不限长度），补全为自包含说明并覆盖协议用途、连接参数、模板流程、变量、定时任务、规则、限制与 MCP 示例，不得留空或写占位符。无法定位命令码时返回 INVALID_ARGUMENT。"
    )]
    async fn suggest_pack_from_samples(
        &self,
        Parameters(args): Parameters<tools::pack::SuggestPackArgs>,
    ) -> Result<CallToolResult, McpError> {
        crate::error::value_result(tools::pack::suggest(self.backend.as_ref(), args).await)
    }

    /// 列出规则与命中统计。
    #[tool(description = "列出连接绑定协议包的规则，含连接覆盖后的启用状态与命中统计。")]
    async fn list_rules(
        &self,
        Parameters(args): Parameters<tools::rule::ListRulesArgs>,
    ) -> Result<CallToolResult, McpError> {
        crate::error::value_result(tools::rule::list(self.backend.as_ref(), args).await)
    }

    /// 启停规则（连接级覆盖）。
    #[tool(description = "设置连接级规则启用覆盖并持久化。")]
    async fn set_rule_enabled(
        &self,
        Parameters(args): Parameters<tools::rule::SetRuleEnabledArgs>,
    ) -> Result<CallToolResult, McpError> {
        crate::error::value_result(tools::rule::set_enabled(self.backend.as_ref(), args).await)
    }

    /// 规则试跑。
    #[tool(
        description = "按 HEX 帧试跑规则，返回 hits、misses 与 failures（失败单独列出含 stage 与明确错误，不混入 misses）；可选 connectionId 代入连接变量与连接名、vars 覆盖变量；不修改命中统计。"
    )]
    async fn test_rule(
        &self,
        Parameters(args): Parameters<tools::rule::TestRuleArgs>,
    ) -> Result<CallToolResult, McpError> {
        crate::error::value_result(tools::rule::test(self.backend.as_ref(), args).await)
    }

    /// 应用整体状态快照。
    #[tool(description = "返回连接、协议包、设置、事件游标与能力声明。")]
    async fn get_state(&self) -> Result<CallToolResult, McpError> {
        crate::error::value_result(tools::state::get_state(self.backend.as_ref()).await)
    }

    /// 阻塞等待事件。
    #[tool(
        description = "阻塞等待事件；支持游标续读、超时、多连接与事件类型过滤。默认只给消息摘要（方向、命令码、大小、时间），expand=true 返回完整事件；细节可用 get_message。超时返回空列表与最新游标。"
    )]
    async fn wait_events(
        &self,
        Parameters(args): Parameters<tools::state::WaitEventsArgs>,
    ) -> Result<CallToolResult, McpError> {
        crate::error::value_result(tools::state::wait_events(self.backend.as_ref(), args).await)
    }

    /// 能力声明。
    #[tool(description = "返回协议、分帧、字段类型、校验算法、变量类型与 MCP 端点。")]
    async fn get_capabilities(&self) -> Result<CallToolResult, McpError> {
        crate::error::value_result(tools::state::get_capabilities(self.backend.as_ref()).await)
    }

    /// 列举算法。
    #[tool(description = "列举算法：id、宽度、参数声明、说明与失败原因。")]
    async fn list_algorithms(&self) -> Result<CallToolResult, McpError> {
        crate::error::value_result(tools::algorithms::list(self.backend.as_ref()).await)
    }

    /// 自测脚本算法。
    #[tool(
        description = "用 HEX 输入与参数值跑一次脚本算法，返回结果字节与耗时；不落盘，密钥参数不回显。"
    )]
    async fn test_algorithm(
        &self,
        Parameters(args): Parameters<tools::algorithms::TestAlgorithmArgs>,
    ) -> Result<CallToolResult, McpError> {
        crate::error::value_result(tools::algorithms::test(self.backend.as_ref(), args).await)
    }
}

#[tool_handler]
impl ServerHandler for NwMcpServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_resources()
                .build(),
        )
        .with_server_info(Implementation::new("net-worker", env!("CARGO_PKG_VERSION")))
        .with_instructions(
            "net-worker 网络调试工具。工具覆盖连接、消息、协议包、拆解、规则与事件等待；\
             资源 nw://contract 提供契约，nw://packs/{packId} 提供协议包 JSON，\
             nw://packs/{packId}/guide 提供协议包独立使用说明原文。\
             每个协议包必须附带独立自包含的 <packId>.md 使用说明（guide 必填、非空、不限长度），\
             AI 创建、反推或修改协议包时必须同时写好完整说明（save_pack 传入 guide 正文），\
             不得留空或写占位符；使用协议包前先读 nw://packs/{packId}/guide，按其流程操作。\
             运行期约定：时间变量按本机本地时区；update_connection 前需先 stop_connection；\
             list_messages.commandCode 接受十进制或 0x 前缀十六进制；\
             模板与 values 填显示值；list_templates.requiresRx=true 的模板仅用于规则回复；\
             工具返回结构、服务端设备参数提取与 COPY 说明提示详见 nw://contract。"
                .to_string(),
        )
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, McpError> {
        Ok(ListResourcesResult {
            resources: vec![
                Resource::new(crate::resources::CONTRACT_URI, "net-worker MCP 契约")
                    .with_mime_type("text/markdown"),
            ],
            ..Default::default()
        })
    }

    async fn list_resource_templates(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourceTemplatesResult, McpError> {
        Ok(ListResourceTemplatesResult {
            resource_templates: vec![
                ResourceTemplate::new(crate::resources::PACK_TEMPLATE_URI, "协议包 JSON")
                    .with_mime_type("application/json"),
                ResourceTemplate::new(crate::resources::GUIDE_TEMPLATE_URI, "协议包使用说明")
                    .with_mime_type("text/markdown"),
            ],
            ..Default::default()
        })
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, McpError> {
        let uri = request.uri;
        if uri == crate::resources::CONTRACT_URI {
            return Ok(ReadResourceResult::new(vec![ResourceContents::text(
                crate::resources::contract(),
                uri,
            )])
            .into());
        }
        if let Ok(pack_id) = crate::resources::guide_pack_id_from_uri(&uri) {
            let text = crate::resources::read_pack_guide(self.backend.as_ref(), pack_id)
                .await
                .map_err(crate::error::to_mcp_error)?;
            let contents = ResourceContents::text(text, uri).with_mime_type("text/markdown");
            return Ok(ReadResourceResult::new(vec![contents]).into());
        }
        let pack_id =
            crate::resources::pack_id_from_uri(&uri).map_err(crate::error::to_mcp_error)?;
        let value = crate::resources::read_pack(self.backend.as_ref(), pack_id)
            .await
            .map_err(crate::error::to_mcp_error)?;
        let text = serde_json::to_string_pretty(&value).map_err(|error| {
            crate::error::to_mcp_error(CoreError::new(
                ErrorCode::Internal,
                format!("序列化协议包资源失败：{error}"),
            ))
        })?;
        Ok(ReadResourceResult::new(vec![ResourceContents::text(text, uri)]).into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::future::Future;
    use std::pin::Pin;

    /// 只返回空对象的后端，用于工具清单测试。
    struct StubBackend;

    impl McpBackend for StubBackend {
        fn call<'a>(
            &'a self,
            _operation: &'a str,
            _params: Value,
        ) -> Pin<Box<dyn Future<Output = Result<Value, CoreError>> + Send + 'a>> {
            Box::pin(async { Ok(Value::Null) })
        }

        fn endpoint(&self) -> String {
            "http://127.0.0.1:17890/mcp".to_string()
        }
    }

    #[test]
    fn tool_router_contains_all_contract_tool_names() {
        let server = NwMcpServer::new(Arc::new(StubBackend));
        let names: Vec<String> = server
            .router()
            .list_all()
            .into_iter()
            .map(|tool| tool.name.to_string())
            .collect();

        for expected in crate::TOOL_NAMES {
            assert!(
                names.iter().any(|name| name == expected),
                "工具列表缺少 {expected}，实际：{names:?}"
            );
        }
        assert_eq!(names.len(), crate::TOOL_NAMES.len());
    }

    #[test]
    fn pack_tools_describe_guide_requirement() {
        let server = NwMcpServer::new(Arc::new(StubBackend));
        let tools = server.router().list_all();
        for name in ["validate_pack", "import_pack", "save_pack", "suggest_pack_from_samples"] {
            let tool = tools
                .iter()
                .find(|tool| tool.name == *name)
                .unwrap_or_else(|| panic!("缺少工具 {name}"));
            let description = tool.description.as_deref().unwrap_or_default();
            assert!(description.contains("guide"), "工具 {name} 描述缺少 guide");
            assert!(
                description.contains("必填"),
                "工具 {name} 描述未写明 guide 必填：{description}"
            );
            assert!(
                description.contains("自包含") || description.contains("独立成文"),
                "工具 {name} 描述未写明说明要求：{description}"
            );
            assert!(
                description.contains("不限长度"),
                "工具 {name} 描述未写明不限长度：{description}"
            );
        }
    }

    #[test]
    fn list_templates_description_states_requires_rx_and_runtime_hints() {
        let server = NwMcpServer::new(Arc::new(StubBackend));
        let tools = server.router().list_all();
        let description_of = |name: &str| {
            tools
                .iter()
                .find(|tool| tool.name == *name)
                .unwrap_or_else(|| panic!("缺少工具 {name}"))
                .description
                .as_deref()
                .unwrap_or_default()
                .to_string()
        };
        assert!(description_of("list_templates").contains("requiresRx"));
        assert!(description_of("list_templates").contains("仅用于")
            || description_of("list_templates").contains("只能用于"));
        assert!(description_of("update_connection").contains("stop_connection"));
        assert!(description_of("list_messages").contains("0x"));
        assert!(description_of("build_frame").contains("补零"));
        assert!(description_of("save_pack").contains("统一错误结构"));
        assert!(description_of("validate_pack").contains("warnings"));
        let info = ServerHandler::get_info(&server);
        let instructions = info.instructions.unwrap_or_default();
        for phrase in ["本机本地时区", "stop_connection", "0x", "显示值", "requiresRx"] {
            assert!(
                instructions.contains(phrase),
                "初始化说明缺少运行期提示：{phrase}"
            );
        }
    }

    #[test]
    fn resource_template_constants_include_guide() {
        assert_eq!(
            crate::resources::GUIDE_TEMPLATE_URI,
            "nw://packs/{packId}/guide"
        );
        assert!(crate::resources::GUIDE_TEMPLATE_URI.contains("/guide"));
    }

    #[test]
    fn destructive_tools_are_marked_in_descriptions() {
        let server = NwMcpServer::new(Arc::new(StubBackend));
        let tools = server.router().list_all();
        for name in crate::DESTRUCTIVE_TOOLS {
            let tool = tools
                .iter()
                .find(|tool| tool.name == *name)
                .unwrap_or_else(|| panic!("缺少破坏性工具 {name}"));
            let description = tool.description.as_deref().unwrap_or_default();
            assert!(
                description.contains("破坏性"),
                "工具 {name} 的描述未标注破坏性：{description}"
            );
        }
    }
}
