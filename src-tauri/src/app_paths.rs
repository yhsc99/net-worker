//! 运行期数据目录的解析与创建。
//!
//! 默认使用可执行文件同级的 `data/`，可用环境变量 `NW_DATA_DIR` 覆盖；
//! 程序目录不可写时回退到 `%APPDATA%\net-worker`。

use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// 覆盖数据目录的环境变量名。
pub const DATA_DIR_ENV: &str = "NW_DATA_DIR";
/// 可执行文件同级数据目录的目录名。
pub const DATA_DIR_NAME: &str = "data";
/// 回退数据目录的应用目录名。
pub const FALLBACK_APP_DIR: &str = "net-worker";
/// `%APPDATA%` 环境变量名。
const APPDATA_ENV: &str = "APPDATA";
/// 写权限探测时创建的临时文件名。
const WRITE_PROBE_FILE: &str = ".write-probe";

/// 数据目录的来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataDirSource {
    /// 由 `NW_DATA_DIR` 指定。
    EnvironmentOverride,
    /// 可执行文件同级的数据目录。
    ExecutableDir,
    /// `%APPDATA%\net-worker` 回退目录。
    AppDataFallback,
}

impl DataDirSource {
    /// 返回用于日志与界面展示的来源标识。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::EnvironmentOverride => "environment-override",
            Self::ExecutableDir => "executable-dir",
            Self::AppDataFallback => "appdata-fallback",
        }
    }
}

/// 数据目录根路径及其固定子目录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    /// 数据目录根路径。
    pub root: PathBuf,
    /// 协议包目录。
    pub packs: PathBuf,
    /// 备份目录。
    pub backups: PathBuf,
    /// 损坏文件隔离目录。
    pub quarantine: PathBuf,
    /// 日志目录。
    pub logs: PathBuf,
}

impl AppPaths {
    /// 由根路径推导出全部子目录路径，不创建目录。
    pub fn new(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        Self {
            packs: root.join("packs"),
            backups: root.join("backups"),
            quarantine: root.join("quarantine"),
            logs: root.join("logs"),
            root,
        }
    }

    /// 创建根目录与全部子目录。
    pub fn create_all(&self) -> io::Result<()> {
        for dir in [
            &self.root,
            &self.packs,
            &self.backups,
            &self.quarantine,
            &self.logs,
        ] {
            fs::create_dir_all(dir)?;
        }
        Ok(())
    }

    /// 返回日志文件路径 `data/logs/net-worker.log`。
    pub fn log_file(&self) -> PathBuf {
        self.logs.join("net-worker.log")
    }
}

/// 按当前进程环境解析数据目录并创建子目录。
///
/// 依次尝试 `NW_DATA_DIR`、可执行文件同级 `data/`、`%APPDATA%\net-worker`。
/// 指定的覆盖目录不可用时直接返回错误，不静默忽略用户设置。
pub fn resolve() -> io::Result<(AppPaths, DataDirSource)> {
    let exe = env::current_exe()?;
    let exe_dir = exe
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "无法获取可执行文件所在目录"))?;
    let override_dir = env::var_os(DATA_DIR_ENV)
        .map(PathBuf::from)
        .filter(|dir| !dir.as_os_str().is_empty());
    let appdata = env::var_os(APPDATA_ENV)
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "环境变量 APPDATA 未定义"))?;
    resolve_with(exe_dir, override_dir.as_deref(), &appdata)
}

/// 解析数据目录的可测实现。
///
/// `exe_dir` 为可执行文件所在目录，`override_dir` 为 `NW_DATA_DIR` 的值，
/// `appdata_dir` 为 `%APPDATA%` 的值。仅当传入 `override_dir` 不可写时返回错误。
pub fn resolve_with(
    exe_dir: &Path,
    override_dir: Option<&Path>,
    appdata_dir: &Path,
) -> io::Result<(AppPaths, DataDirSource)> {
    if let Some(dir) = override_dir {
        let paths = AppPaths::new(dir);
        prepare(&paths)?;
        return Ok((paths, DataDirSource::EnvironmentOverride));
    }

    let exe_paths = AppPaths::new(exe_dir.join(DATA_DIR_NAME));
    match prepare(&exe_paths) {
        Ok(()) => return Ok((exe_paths, DataDirSource::ExecutableDir)),
        Err(error) => tracing::warn!(
            %error,
            dir = %exe_paths.root.display(),
            "可执行文件同级数据目录不可用，回退到用户配置目录"
        ),
    }

    let fallback = AppPaths::new(appdata_dir.join(FALLBACK_APP_DIR));
    prepare(&fallback)?;
    Ok((fallback, DataDirSource::AppDataFallback))
}

/// 创建目录并写入探测文件以确认可写。
fn prepare(paths: &AppPaths) -> io::Result<()> {
    paths.create_all()?;
    let probe = paths.root.join(WRITE_PROBE_FILE);
    fs::write(&probe, b"net-worker")?;
    fs::remove_file(&probe)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    /// 在系统临时目录下创建互不冲突的测试目录。
    fn temp_dir(tag: &str) -> PathBuf {
        let serial = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "nw-app-paths-{}-{tag}-{serial}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("创建测试临时目录");
        dir
    }

    /// 断言根目录与四个子目录均存在。
    fn assert_created(paths: &AppPaths) {
        for dir in [
            &paths.root,
            &paths.packs,
            &paths.backups,
            &paths.quarantine,
            &paths.logs,
        ] {
            assert!(dir.is_dir(), "目录未创建：{}", dir.display());
        }
        assert_eq!(paths.log_file(), paths.logs.join("net-worker.log"));
    }

    #[test]
    fn override_env_dir_wins_and_is_created() {
        let base = temp_dir("override");
        let exe_dir = base.join("exe");
        let appdata = base.join("appdata");
        let override_dir = base.join("custom-data");
        fs::create_dir_all(&exe_dir).expect("创建 exe 目录");

        let (paths, source) =
            resolve_with(&exe_dir, Some(&override_dir), &appdata).expect("解析覆盖目录");

        assert_eq!(source, DataDirSource::EnvironmentOverride);
        assert_eq!(paths.root, override_dir);
        assert_created(&paths);
        assert!(!exe_dir.join(DATA_DIR_NAME).exists());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn exe_dir_data_is_default_source() {
        let base = temp_dir("exe");
        let exe_dir = base.join("exe");
        let appdata = base.join("appdata");
        fs::create_dir_all(&exe_dir).expect("创建 exe 目录");

        let (paths, source) = resolve_with(&exe_dir, None, &appdata).expect("解析默认目录");

        assert_eq!(source, DataDirSource::ExecutableDir);
        assert_eq!(paths.root, exe_dir.join(DATA_DIR_NAME));
        assert_created(&paths);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn falls_back_to_appdata_when_exe_dir_not_writable() {
        let base = temp_dir("fallback");
        let exe_dir = base.join("exe");
        let appdata = base.join("appdata");
        fs::create_dir_all(&exe_dir).expect("创建 exe 目录");
        // 用同名文件占位，使 exe 同级 data 目录无法创建。
        fs::write(exe_dir.join(DATA_DIR_NAME), b"blocked").expect("创建占位文件");

        let (paths, source) = resolve_with(&exe_dir, None, &appdata).expect("解析回退目录");

        assert_eq!(source, DataDirSource::AppDataFallback);
        assert_eq!(paths.root, appdata.join(FALLBACK_APP_DIR));
        assert_created(&paths);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn override_dir_failure_is_reported() {
        let base = temp_dir("override-fail");
        let exe_dir = base.join("exe");
        let appdata = base.join("appdata");
        fs::create_dir_all(&exe_dir).expect("创建 exe 目录");
        let blocked = base.join("blocked-file");
        fs::write(&blocked, b"blocked").expect("创建占位文件");

        let result = resolve_with(&exe_dir, Some(&blocked), &appdata);

        assert!(result.is_err(), "覆盖目录不可写时应返回错误");

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn data_dir_source_labels_are_stable() {
        assert_eq!(
            DataDirSource::EnvironmentOverride.as_str(),
            "environment-override"
        );
        assert_eq!(DataDirSource::ExecutableDir.as_str(), "executable-dir");
        assert_eq!(DataDirSource::AppDataFallback.as_str(), "appdata-fallback");
    }
}
