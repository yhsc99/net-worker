//! Lua 沙箱执行引擎。
//!
//! 按前置验证（`D:\tools\spike\mlua-probe`）的三层收口实现：
//! 只加载 `string` / `table` / `math` / `utf8`，删除危险 base 函数与库成员，
//! 再为每次脚本执行建立空环境表（只放安全子集与库表浅拷贝）。
//!
//! 每个工作线程持有自己的 `Lua` 状态，不跨线程共享；超时用常驻指令钩子
//! 加原子 deadline，内存用 `set_memory_limit`，输出用清单上限。任何失败都会
//! 丢弃该状态，下次调用重建。

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use mlua::{Function, HookTriggers, Lua, LuaOptions, LuaString, StdLib, Table, Value, VmState};

use crate::error::{CoreError, ErrorCode};

use super::manifest::{Manifest, ScriptAlgorithm};
use super::params::{AlgorithmParams, ParamValue};

/// 指令钩子间隔。
pub const HOOK_INSTRUCTION_INTERVAL: u32 = 10_000;
/// 超时中断标记。
const TIMEOUT_MESSAGE: &str = "nw-script-timeout";
/// 安全 base 子集。
const SAFE_BASE: &[&str] = &[
    "assert",
    "error",
    "ipairs",
    "pairs",
    "next",
    "pcall",
    "xpcall",
    "select",
    "tonumber",
    "tostring",
    "type",
    "rawget",
    "rawset",
    "rawequal",
    "rawlen",
    "_VERSION",
];

thread_local! {
    /// 当前线程的 Lua 状态；键为算法 id。
    static ENGINES: RefCell<HashMap<String, WorkerEngine>> = RefCell::new(HashMap::new());
}

/// 进程内单调时钟原点。
fn epoch() -> &'static Instant {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    EPOCH.get_or_init(Instant::now)
}

/// 当前单调纳秒数。
fn now_nanos() -> u64 {
    epoch().elapsed().as_nanos() as u64
}

/// 清单超时对应的纳秒数。
fn timeout_nanos(manifest: &Manifest) -> u64 {
    Duration::from_millis(manifest.timeout_ms).as_nanos() as u64
}

/// 单个线程持有的 Lua 状态。
struct WorkerEngine {
    sha256: String,
    manifest: Manifest,
    lua: Lua,
    entry: Function,
    deadline: Arc<AtomicU64>,
    timed_out: Arc<AtomicBool>,
}

impl WorkerEngine {
    /// 按清单创建沙箱并加载入口函数。
    fn create(script: &ScriptAlgorithm) -> Result<Self, CoreError> {
        let manifest = &script.manifest;
        let (lua, env) = new_sandbox(manifest)?;
        lua.set_memory_limit(manifest.memory_limit_bytes)
            .map_err(|error| memory_error(manifest, &error))?;

        let deadline = Arc::new(AtomicU64::new(0));
        let timed_out = Arc::new(AtomicBool::new(false));
        let hook_deadline = Arc::clone(&deadline);
        let hook_timed_out = Arc::clone(&timed_out);
        lua.set_hook(
            HookTriggers::new().every_nth_instruction(HOOK_INSTRUCTION_INTERVAL),
            move |_lua, _debug| {
                let limit = hook_deadline.load(Ordering::Relaxed);
                if limit != 0 && now_nanos() >= limit {
                    hook_timed_out.store(true, Ordering::SeqCst);
                    Err(mlua::Error::RuntimeError(TIMEOUT_MESSAGE.to_string()))
                } else {
                    Ok(VmState::Continue)
                }
            },
        )
        .map_err(|error| script_error(script, &error))?;

        // 入口脚本在加载期同样受超时保护，避免顶层死循环拖住启动。
        timed_out.store(false, Ordering::SeqCst);
        deadline.store(
            now_nanos().saturating_add(timeout_nanos(manifest)),
            Ordering::SeqCst,
        );
        let loaded = load_entry(&lua, &env, script);
        deadline.store(0, Ordering::SeqCst);
        let function = loaded
            .map_err(|error| translate(script, &AlgorithmParams::new(), &error, &timed_out))?;

        Ok(Self {
            sha256: script.sha256.clone(),
            manifest: manifest.clone(),
            lua,
            entry: function,
            deadline,
            timed_out,
        })
    }

    /// 调用一次入口函数。
    fn invoke(
        &self,
        script: &ScriptAlgorithm,
        frame: &[u8],
        params: &AlgorithmParams,
    ) -> Result<Vec<u8>, CoreError> {
        let manifest = &script.manifest;
        let frame_string = self
            .lua
            .create_string(frame)
            .map_err(|error| script_error(script, &error))?;
        let params_table = build_params_table(&self.lua, params)
            .map_err(|error| script_error(script, &error))?;

        self.timed_out.store(false, Ordering::SeqCst);
        let deadline = now_nanos().saturating_add(timeout_nanos(manifest));
        self.deadline.store(deadline, Ordering::SeqCst);
        let result: mlua::Result<LuaString> = self.entry.call((frame_string, params_table));
        self.deadline.store(0, Ordering::SeqCst);

        let output = match result {
            Ok(output) => output,
            Err(error) => return Err(translate(script, params, &error, &self.timed_out)),
        };
        let bytes = output.as_bytes();
        if bytes.len() > manifest.max_output_bytes {
            return Err(CoreError::with_detail(
                ErrorCode::AlgorithmOutputTooLarge,
                format!(
                    "脚本算法 {} 输出 {} 字节，超过上限 {} 字节",
                    manifest.id,
                    bytes.len(),
                    manifest.max_output_bytes
                ),
                serde_json::json!({
                    "algorithmId": manifest.id,
                    "limit": manifest.max_output_bytes,
                }),
            ));
        }
        Ok(bytes.to_vec())
    }
}

/// 创建三层收口的沙箱。
fn new_sandbox(manifest: &Manifest) -> Result<(Lua, Table), CoreError> {
    let mut flags = StdLib::NONE;
    for lib in &manifest.allowed_libs {
        flags |= match lib.as_str() {
            "string" => StdLib::STRING,
            "table" => StdLib::TABLE,
            "math" => StdLib::MATH,
            "utf8" => StdLib::UTF8,
            other => {
                return Err(super::manifest::invalid(
                    &manifest.id,
                    format!("allowedLibs 含未允许的库：{other}"),
                ))
            }
        };
    }
    let lua = Lua::new_with(flags, LuaOptions::default()).map_err(|error| {
        CoreError::new(
            ErrorCode::AlgorithmScriptError,
            format!("脚本算法 {} 无法初始化沙箱：{error}", manifest.id),
        )
    })?;

    let globals = lua.globals();
    for name in ["load", "loadfile", "dofile", "collectgarbage", "print", "warn"] {
        set_nil(&globals, name)?;
    }
    if let Ok(string_lib) = globals.get::<Table>("string") {
        set_nil(&string_lib, "dump")?;
    }
    if let Ok(math_lib) = globals.get::<Table>("math") {
        set_nil(&math_lib, "random")?;
        set_nil(&math_lib, "randomseed")?;
    }

    let env = lua.create_table().map_err(map_create)?;
    for name in SAFE_BASE {
        let value: Value = globals.get(*name).map_err(map_create)?;
        if value != Value::Nil {
            env.set(*name, value).map_err(map_create)?;
        }
    }
    for lib in &manifest.allowed_libs {
        if let Ok(source) = globals.get::<Table>(lib.as_str()) {
            let copy = lua.create_table().map_err(map_create)?;
            for pair in source.pairs::<Value, Value>() {
                let (key, value) = pair.map_err(map_create)?;
                copy.set(key, value).map_err(map_create)?;
            }
            env.set(lib.as_str(), copy).map_err(map_create)?;
        }
    }
    Ok((lua, env))
}

/// 把全局或库表中的入口置空。
fn set_nil(table: &Table, name: &str) -> Result<(), CoreError> {
    table.set(name, Value::Nil).map_err(map_create)
}

/// 加载入口脚本并取出函数。
fn load_entry(lua: &Lua, env: &Table, script: &ScriptAlgorithm) -> mlua::Result<Function> {
    let value: Value = lua
        .load(&script.source)
        .set_environment(env.clone())
        .eval()?;
    match value {
        Value::Function(function) => Ok(function),
        _ => env.get::<Function>(script.manifest.function.as_str()),
    }
}

/// 建立传给脚本的参数表。
fn build_params_table(lua: &Lua, params: &AlgorithmParams) -> mlua::Result<Table> {
    let table = lua.create_table()?;
    for (name, value) in params.iter() {
        match value {
            ParamValue::Integer(number) => table.set(name.as_str(), *number)?,
            ParamValue::Text(text) => table.set(name.as_str(), text.as_str())?,
            ParamValue::Bytes(bytes) => {
                let bytes = lua.create_string(bytes)?;
                table.set(name.as_str(), bytes)?;
            }
            ParamValue::Boolean(flag) => table.set(name.as_str(), *flag)?,
        }
    }
    Ok(table)
}

/// 把可能导致进程崩溃或泄漏的 mlua 错误映射为稳定错误码。
fn translate(
    script: &ScriptAlgorithm,
    params: &AlgorithmParams,
    error: &mlua::Error,
    timed_out: &AtomicBool,
) -> CoreError {
    let manifest = &script.manifest;
    if timed_out.load(Ordering::SeqCst) {
        return CoreError::with_detail(
            ErrorCode::AlgorithmTimeout,
            format!(
                "脚本算法 {} 超过 {} ms 时限被中断（钩子无法抢占长时间 C 函数）",
                manifest.id, manifest.timeout_ms
            ),
            serde_json::json!({
                "algorithmId": manifest.id,
                "timeoutMs": manifest.timeout_ms,
            }),
        );
    }
    match error {
        mlua::Error::MemoryError(_) => memory_error(manifest, error),
        mlua::Error::RuntimeError(message) if message == TIMEOUT_MESSAGE => {
            CoreError::with_detail(
                ErrorCode::AlgorithmTimeout,
                format!("脚本算法 {} 超过 {} ms 时限", manifest.id, manifest.timeout_ms),
                serde_json::json!({ "algorithmId": manifest.id, "timeoutMs": manifest.timeout_ms }),
            )
        }
        _ => {
            let message = redact(&error.to_string(), script, params);
            CoreError::with_detail(
                ErrorCode::AlgorithmScriptError,
                format!("脚本算法 {} 运行失败：{message}", manifest.id),
                serde_json::json!({ "algorithmId": manifest.id }),
            )
        }
    }
}

/// 从错误文本中抹掉密钥类参数值。
fn redact(message: &str, script: &ScriptAlgorithm, params: &AlgorithmParams) -> String {
    let mut redacted = message.to_string();
    for decl in &script.manifest.params {
        if !decl.secret {
            continue;
        }
        let Some(value) = params.get(&decl.name) else {
            continue;
        };
        let text = match value {
            ParamValue::Integer(number) => number.to_string(),
            ParamValue::Text(text) => text.clone(),
            ParamValue::Bytes(bytes) => bytes
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>(),
            ParamValue::Boolean(flag) => flag.to_string(),
        };
        if text.is_empty() {
            continue;
        }
        redacted = redacted.replace(&text, "***");
        if let ParamValue::Bytes(bytes) = value {
            let upper = bytes
                .iter()
                .map(|byte| format!("{byte:02X}"))
                .collect::<String>();
            if !upper.is_empty() {
                redacted = redacted.replace(&upper, "***");
            }
        }
    }
    redacted
}

/// 构造内存超限错误。
fn memory_error(manifest: &Manifest, error: &mlua::Error) -> CoreError {
    CoreError::with_detail(
        ErrorCode::AlgorithmMemoryLimit,
        format!(
            "脚本算法 {} 超过 {} 字节内存上限：{}",
            manifest.id, manifest.memory_limit_bytes, error
        ),
        serde_json::json!({
            "algorithmId": manifest.id,
            "limit": manifest.memory_limit_bytes,
        }),
    )
}

/// 构造脚本错误。
fn script_error(script: &ScriptAlgorithm, error: &mlua::Error) -> CoreError {
    CoreError::with_detail(
        ErrorCode::AlgorithmScriptError,
        format!("脚本算法 {} 执行失败：{error}", script.manifest.id),
        serde_json::json!({ "algorithmId": script.manifest.id }),
    )
}

/// 构造内部错误。
fn map_create(error: mlua::Error) -> CoreError {
    CoreError::new(
        ErrorCode::Internal,
        format!("Lua 沙箱初始化失败：{error}"),
    )
}

/// 预编译校验脚本；加载期语法错误直接跳过该算法。
pub fn validate_script(script: &ScriptAlgorithm) -> Result<(), CoreError> {
    let engine = WorkerEngine::create(script)?;
    drop(engine);
    Ok(())
}

/// 调用脚本算法。
///
/// 每个线程复用自己最近一次成功创建的 `Lua` 状态；脚本哈希变化或调用失败
/// 时丢弃旧状态并重建。
pub fn call(
    script: &ScriptAlgorithm,
    frame: &[u8],
    params: &AlgorithmParams,
) -> Result<Vec<u8>, CoreError> {
    ENGINES.with(|cell| {
        let mut engines = cell.borrow_mut();
        let key = script.manifest.id.clone();
        let rebuild = engines.get(&key).map_or(true, |engine| {
            engine.sha256 != script.sha256 || engine.manifest != script.manifest
        });
        if rebuild {
            engines.remove(&key);
            engines.insert(key.clone(), WorkerEngine::create(script)?);
        }
        let engine = engines
            .get(&key)
            .ok_or_else(|| CoreError::new(ErrorCode::Internal, "脚本引擎未就绪"))?;
        let result = engine.invoke(script, frame, params);
        if result.is_err() {
            engines.remove(&key);
        }
        result
    })
}

/// 调用一次并返回耗时，用于自测。
pub fn call_timed(
    script: &ScriptAlgorithm,
    frame: &[u8],
    params: &AlgorithmParams,
) -> Result<(Vec<u8>, Duration), CoreError> {
    let started = Instant::now();
    let output = call(script, frame, params)?;
    Ok((output, started.elapsed()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::algo::manifest::{Manifest, ParamDecl, ParamType};

    fn manifest(id: &str, width: usize, params: Vec<ParamDecl>) -> Manifest {
        Manifest {
            schema_version: 1,
            id: id.to_string(),
            name: None,
            description: None,
            version: "1.0.0".to_string(),
            api_version: 1,
            entry: "main.lua".to_string(),
            function: "process".to_string(),
            kind: "checksum".to_string(),
            width,
            timeout_ms: 50,
            memory_limit_bytes: 4 * 1024 * 1024,
            max_output_bytes: 64,
            allowed_libs: vec![
                "string".to_string(),
                "table".to_string(),
                "math".to_string(),
                "utf8".to_string(),
            ],
            params,
            script_sha256: "0".repeat(64),
            deterministic: true,
            author: None,
            test_vectors: None,
        }
    }

    fn script(id: &str, source: &str, width: usize) -> ScriptAlgorithm {
        let manifest = manifest(id, width, Vec::new());
        ScriptAlgorithm {
            manifest,
            source: source.to_string(),
            sha256: super::super::hash::hex_digest(source.as_bytes()),
        }
    }

    fn sandbox_probe() -> ScriptAlgorithm {
        let source = r#"
return function(frame, params)
    local banned = {
        os, io, require, dofile, load, loadfile, collectgarbage, print, warn,
        _G, getmetatable, setmetatable, coroutine,
        math.random, math.randomseed, string.dump,
    }
    for _, value in ipairs(banned) do
        if value ~= nil then
            error("dangerous entry available")
        end
    end
    if type(string.byte) ~= "function" or type(table.concat) ~= "function" then
        error("safe library missing")
    end
    if math.random ~= nil or string.dump ~= nil then
        error("dangerous member available")
    end
    return string.char(65)
end
"#;
        script("sandbox-probe", source, 1)
    }

    #[test]
    fn sandbox_hides_dangerous_entries() {
        let probe = sandbox_probe();
        validate_script(&probe).expect("沙箱脚本可加载");
        let output = call(&probe, b"", &AlgorithmParams::new()).expect("沙箱执行");
        assert_eq!(output, vec![b'A']);
    }

    #[test]
    fn timeout_interrupts_and_state_is_rebuilt() {
        let bomb = script(
            "timeout-probe",
            "return function(frame, params) while true do end end",
            1,
        );
        let error = call(&bomb, b"", &AlgorithmParams::new()).expect_err("死循环应超时");
        assert_eq!(error.code, ErrorCode::AlgorithmTimeout);

        let normal = script(
            "timeout-probe",
            "return function(frame, params) return string.char(7) end",
            1,
        );
        let output = call(&normal, b"", &AlgorithmParams::new()).expect("重建后可执行");
        assert_eq!(output, vec![7]);
    }

    #[test]
    fn load_time_loop_is_interrupted() {
        let mut manifest = manifest("load-loop", 1, Vec::new());
        manifest.timeout_ms = 10;
        let source = "while true do end";
        let script = ScriptAlgorithm {
            manifest,
            source: source.to_string(),
            sha256: super::super::hash::hex_digest(source.as_bytes()),
        };
        let error = validate_script(&script).expect_err("加载期死循环应超时");
        assert_eq!(error.code, ErrorCode::AlgorithmTimeout);
    }

    #[test]
    fn memory_limit_is_enforced_and_rebuildable() {
        let hog = script(
            "memory-probe",
            "return function(frame, params) return string.rep('x', 8 * 1024 * 1024) end",
            1,
        );
        let error = call(&hog, b"", &AlgorithmParams::new()).expect_err("大分配应被拒绝");
        assert_eq!(error.code, ErrorCode::AlgorithmMemoryLimit);

        let normal = script(
            "memory-probe",
            "return function(frame, params) return string.char(9) end",
            1,
        );
        let output = call(&normal, b"", &AlgorithmParams::new()).expect("重建后可执行");
        assert_eq!(output, vec![9]);
    }

    #[test]
    fn output_limit_is_enforced() {
        let verbose = script(
            "output-probe",
            "return function(frame, params) return string.rep('y', 65) end",
            1,
        );
        let error = call(&verbose, b"", &AlgorithmParams::new()).expect_err("超长输出应被拒绝");
        assert_eq!(error.code, ErrorCode::AlgorithmOutputTooLarge);
    }

    #[test]
    fn same_input_produces_same_output() {
        let add = script(
            "stable-probe",
            r#"
return function(frame, params)
    local sum = 0
    for index = 1, #frame do
        sum = sum + string.byte(frame, index)
    end
    return string.char(sum % 256)
end
"#,
            1,
        );
        let first = call(&add, b"\x01\x02\x03", &AlgorithmParams::new()).expect("第一次");
        let second = call(&add, b"\x01\x02\x03", &AlgorithmParams::new()).expect("第二次");
        assert_eq!(first, second);
        assert_eq!(first, vec![6]);
    }

    #[test]
    fn typed_params_reach_script() {
        let params_decl = vec![
            ParamDecl {
                name: "poly".to_string(),
                kind: ParamType::Integer,
                source: crate::algo::ParamSource::Variable,
                required: true,
                secret: false,
            },
            ParamDecl {
                name: "tag".to_string(),
                kind: ParamType::Bytes,
                source: crate::algo::ParamSource::Variable,
                required: true,
                secret: false,
            },
        ];
        let manifest = manifest("param-probe", 1, params_decl);
        let source = r#"
return function(frame, params)
    return string.char((params.poly + #params.tag) % 256)
end
"#;
        let script = ScriptAlgorithm {
            manifest,
            source: source.to_string(),
            sha256: super::super::hash::hex_digest(source.as_bytes()),
        };
        let mut params = AlgorithmParams::new();
        params.insert("poly", ParamValue::Integer(0x30));
        params.insert("tag", ParamValue::Bytes(vec![1, 2, 3]));
        let output = call(&script, b"", &params).expect("脚本执行");
        assert_eq!(output, vec![0x33]);
    }

    #[test]
    fn secret_values_are_redacted_from_errors() {
        let params_decl = vec![ParamDecl {
            name: "key".to_string(),
            kind: ParamType::String,
            source: crate::algo::ParamSource::Variable,
            required: true,
            secret: true,
        }];
        let manifest = manifest("secret-probe", 1, params_decl);
        let source = r#"
return function(frame, params)
    error("boom " .. params.key)
end
"#;
        let script = ScriptAlgorithm {
            manifest,
            source: source.to_string(),
            sha256: super::super::hash::hex_digest(source.as_bytes()),
        };
        let mut params = AlgorithmParams::new();
        params.insert("key", ParamValue::Text("SECRET-VALUE".to_string()));
        let error = call(&script, b"", &params).expect_err("脚本错误");
        assert_eq!(error.code, ErrorCode::AlgorithmScriptError);
        assert!(!error.message.contains("SECRET-VALUE"));
    }
}
