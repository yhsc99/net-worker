//! 协议注册表。
//!
//! 工厂以 `&'static` 形式保存，进程生命周期内不卸载；重复 id 返回
//! `INVALID_ARGUMENT`，未注册 id 返回 `None`。

use std::sync::{Once, OnceLock, RwLock, RwLockReadGuard, RwLockWriteGuard};

use crate::error::CoreError;

use super::types::{ProtocolSpec, TransportFactory};

/// 注册表存储。
static FACTORIES: OnceLock<RwLock<Vec<&'static dyn TransportFactory>>> = OnceLock::new();
/// 内置 socket 工厂只注册一次。
static BUILTIN_REGISTRATION: Once = Once::new();

/// 返回注册表存储，首次访问时初始化。
fn factories() -> &'static RwLock<Vec<&'static dyn TransportFactory>> {
    FACTORIES.get_or_init(|| RwLock::new(Vec::new()))
}

/// 获取读锁；锁中毒时恢复内部数据，避免注册表不可用。
fn read_lock() -> RwLockReadGuard<'static, Vec<&'static dyn TransportFactory>> {
    factories()
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// 获取写锁；锁中毒时恢复内部数据。
fn write_lock() -> RwLockWriteGuard<'static, Vec<&'static dyn TransportFactory>> {
    factories()
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// 注册内置 socket 协议；重复调用无副作用。
pub fn ensure_builtin_registered() {
    BUILTIN_REGISTRATION.call_once(|| {
        let mut guard = write_lock();
        for factory in super::socket::builtin_factories() {
            let id = factory.spec().id;
            if guard.iter().any(|existing| existing.spec().id == id) {
                continue;
            }
            let leaked: &'static dyn TransportFactory = Box::leak(factory);
            guard.push(leaked);
        }
    });
}

/// 注册传输工厂。
///
/// 成功返回 `Ok(())`；id 重复返回 `INVALID_ARGUMENT`。
pub fn register(factory: Box<dyn TransportFactory>) -> Result<(), CoreError> {
    ensure_builtin_registered();
    let id = factory.spec().id;
    let mut guard = write_lock();
    if guard.iter().any(|existing| existing.spec().id == id) {
        return Err(CoreError::invalid_argument(format!("协议 id 已注册：{id}")));
    }
    let leaked: &'static dyn TransportFactory = Box::leak(factory);
    guard.push(leaked);
    Ok(())
}

/// 按 id 获取工厂。
///
/// 未注册时返回 `None`。
pub fn get(id: &str) -> Option<&'static dyn TransportFactory> {
    ensure_builtin_registered();
    read_lock()
        .iter()
        .copied()
        .find(|factory| factory.spec().id == id)
}

/// 返回已注册协议的能力描述列表。
pub fn specs() -> Vec<&'static ProtocolSpec> {
    ensure_builtin_registered();
    read_lock().iter().map(|factory| factory.spec()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorCode;
    use crate::transport::types::{Transport, TransportFactory};
    use serde_json::Value;
    use std::sync::Arc;

    /// 测试用空传输。
    struct NoopTransport;

    #[async_trait::async_trait]
    impl Transport for NoopTransport {
        async fn start(
            &self,
            _sink: Arc<dyn crate::transport::TransportSink>,
        ) -> Result<(), CoreError> {
            Ok(())
        }

        async fn stop(&self) -> Result<(), CoreError> {
            Ok(())
        }

        async fn send(
            &self,
            _target: &crate::transport::SendTarget,
            _data: &[u8],
        ) -> Result<(), CoreError> {
            Ok(())
        }

        fn peers(&self) -> Vec<crate::transport::Peer> {
            Vec::new()
        }
    }

    /// 测试用工厂。
    struct TestFactory {
        spec: &'static ProtocolSpec,
    }

    impl TransportFactory for TestFactory {
        fn spec(&self) -> &'static ProtocolSpec {
            self.spec
        }

        fn create(
            &self,
            _params: &serde_json::Map<String, Value>,
        ) -> Result<Box<dyn Transport>, CoreError> {
            Ok(Box::new(NoopTransport))
        }
    }

    static TEST_SPEC: ProtocolSpec = ProtocolSpec {
        id: "test_protocol_duplicate",
        display_name: "测试协议（重复注册）",
        supports_listen: false,
        supports_multi_peer: false,
        supports_address_target: false,
        supports_topic: false,
        param_schema: "{}",
    };

    static VISIBLE_SPEC: ProtocolSpec = ProtocolSpec {
        id: "test_protocol_visible",
        display_name: "测试协议（可见性）",
        supports_listen: false,
        supports_multi_peer: false,
        supports_address_target: false,
        supports_topic: false,
        param_schema: "{}",
    };

    #[test]
    fn duplicate_registration_returns_invalid_argument() {
        register(Box::new(TestFactory { spec: &TEST_SPEC })).expect("首次注册");
        let error =
            register(Box::new(TestFactory { spec: &TEST_SPEC })).expect_err("重复注册应失败");

        assert_eq!(error.code, ErrorCode::InvalidArgument);
    }

    #[test]
    fn unknown_id_returns_none() {
        assert!(get("not_registered_protocol").is_none());
    }

    #[test]
    fn registered_factory_is_visible_in_specs() {
        register(Box::new(TestFactory {
            spec: &VISIBLE_SPEC,
        }))
        .expect("注册测试协议");
        let found = get(VISIBLE_SPEC.id).expect("按 id 获取工厂");
        assert_eq!(found.spec().id, VISIBLE_SPEC.id);
        assert!(specs().iter().any(|spec| spec.id == VISIBLE_SPEC.id));
    }
}
