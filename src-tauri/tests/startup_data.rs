//! 启动数据目录准备的集成回归：算法先播种、加载，内置示例包后释放。

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use net_worker_lib::prepare_data;
use nw_core::algo;
use nw_core::error::ErrorCode;
use nw_core::pack::{self, ConflictPolicy, PackStore, DEMO_PACK_ID};

/// 注册表是进程级全局状态，用例串行执行。
static TEST_LOCK: Mutex<()> = Mutex::new(());

/// 独立临时数据目录，测试结束时删除。
struct TempRoot(PathBuf);

impl std::ops::Deref for TempRoot {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// 在临时目录下创建独立数据根。
fn temp_root(label: &str) -> TempRoot {
    let root = std::env::temp_dir().join(format!("nw-d3c-startup-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("创建临时目录");
    TempRoot(root)
}

#[test]
fn clean_data_dir_releases_builtin_pack_after_algorithms() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let root = temp_root("clean");

    let report = prepare_data(&root);

    assert!(report.seed_error.is_none(), "播种不应失败");
    assert_eq!(report.seeded_algorithms.len(), 6, "首次应播种六个算法");
    assert!(report.algorithm_load_error.is_none(), "算法扫描不应失败");
    let load = report.algorithm_load.expect("应有算法加载报告");
    assert_eq!(load.loaded.len(), 6, "六个默认算法都应加载");
    assert!(load.skipped.is_empty(), "默认算法不应被跳过");

    assert!(report.pack_error.is_none(), "示例包应释放成功");
    let released = report.released_pack.expect("首次应释放示例包");
    assert_eq!(released.id, DEMO_PACK_ID);
    assert!(report.packs_error.is_none(), "协议包校验不应失败");
    assert_eq!(report.packs.len(), 1, "应加载一个内置示例包");
    assert_eq!(report.packs[0].id, DEMO_PACK_ID);

    let store = PackStore::new(&*root);
    let path = store.file_path(DEMO_PACK_ID);
    assert!(path.exists(), "示例包文件应落盘");
    let guide_path = root.join("packs").join("demo-fictional.md");
    assert!(guide_path.exists(), "示例包说明文件应同时落盘");
    assert!(released.has_guide, "释放摘要应标记 hasGuide");
    assert_eq!(
        store.load_guide(DEMO_PACK_ID).expect("示例包说明应能读取"),
        pack::demo_pack_guide()
    );
    let saved = store.load(DEMO_PACK_ID).expect("示例包应能读取并校验");
    pack::validate_with_guide(&saved, &store.load_guide(DEMO_PACK_ID).expect("说明"))
        .expect("示例包应通过校验");
}

#[test]
fn missing_algorithm_release_fails_with_readable_reason() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let root = temp_root("missing");
    algo::ensure_seed(&root).expect("写入默认算法种子");
    std::fs::remove_dir_all(root.join("algorithms").join("sum8")).expect("删除 sum8 算法");

    let report = prepare_data(&root);

    assert!(report.seed_error.is_none());
    assert!(
        report.seeded_algorithms.is_empty(),
        "目录非空时不得重新播种"
    );
    assert!(report.algorithm_load_error.is_none());
    let load = report.algorithm_load.expect("应有算法加载报告");
    assert!(
        !load.loaded.iter().any(|id| id == "sum8"),
        "被删除的 sum8 不应复活"
    );

    let error = report.pack_error.expect("缺少 SUM8 时释放示例包应失败");
    assert_eq!(error.code, ErrorCode::PackInvalid);
    assert!(
        error.message.contains(DEMO_PACK_ID),
        "错误应写明包 id，实际：{}",
        error.message
    );
    assert!(
        error.message.contains("SUM8"),
        "错误应写明不可用的算法，实际：{}",
        error.message
    );
    assert!(report.packs.is_empty(), "释放失败时不应有示例包");
    assert!(
        !PackStore::new(&*root).file_path(DEMO_PACK_ID).exists(),
        "释放失败不得留下半成品或空包"
    );
}

#[test]
fn existing_data_dir_does_not_reseed_or_overwrite_user_changes() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let root = temp_root("existing");
    let first = prepare_data(&root);
    assert!(first.pack_error.is_none());
    assert_eq!(first.packs.len(), 1);

    let store = PackStore::new(&*root);
    let mut edited = store.load(DEMO_PACK_ID).expect("读取示例包");
    edited.name = "用户修改后的示例包".to_string();
    store
        .save(&edited, "# 用户修改后的说明\n", ConflictPolicy::Replace)
        .expect("保存用户修改");
    std::fs::remove_dir_all(root.join("algorithms").join("lrc")).expect("删除 lrc 算法");

    let second = prepare_data(&root);

    assert!(
        second.seeded_algorithms.is_empty(),
        "已有算法目录时不得重新播种"
    );
    assert!(second.released_pack.is_none(), "示例包已存在时不得重复释放");
    assert!(second.pack_error.is_none());
    assert_eq!(second.packs.len(), 1);
    assert_eq!(
        store.load(DEMO_PACK_ID).expect("读取用户修改").name,
        "用户修改后的示例包",
        "不得覆盖用户对示例包的修改"
    );
    assert!(
        !root.join("algorithms").join("lrc").exists(),
        "删除的算法不得因重启复活"
    );
    let load = second.algorithm_load.expect("应有算法加载报告");
    assert!(!load.loaded.iter().any(|id| id == "lrc"));
}
