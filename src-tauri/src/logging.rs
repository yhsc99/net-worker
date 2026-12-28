//! 日志初始化：tracing 输出到按大小滚动的日志文件。
//!
//! 日志统一写入 `data/logs/net-worker.log`，超过阈值后滚动为
//! `net-worker.<毫秒时间戳>.log`，并只保留最近若干个归档文件。

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::EnvFilter;

/// 日志文件名。
pub const LOG_FILE_NAME: &str = "net-worker.log";
/// 默认日志过滤级别。
pub const DEFAULT_FILTER: &str = "info,nw_core=debug,net_worker_lib=debug";
/// 单个日志文件的滚动阈值（字节）。
const MAX_LOG_BYTES: u64 = 8 * 1024 * 1024;
/// 保留的归档日志数量。
const MAX_LOG_FILES: usize = 5;

/// 初始化全局 tracing 订阅者。
///
/// `log_dir` 不存在时会被创建。重复调用返回错误而不覆盖已有订阅者。
pub fn init(log_dir: &Path) -> io::Result<()> {
    let writer = RollingFileWriter::new(log_dir)?;
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(DEFAULT_FILTER));

    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(writer)
        .with_ansi(false)
        .try_init()
        .map_err(|error| io::Error::other(error.to_string()))
}

/// 滚动日志写入器，可在线程间共享。
#[derive(Clone)]
pub struct RollingFileWriter {
    state: Arc<Mutex<WriterState>>,
}

impl RollingFileWriter {
    /// 在 `log_dir` 下打开（或创建）日志文件。
    pub fn new(log_dir: &Path) -> io::Result<Self> {
        Self::with_limits(log_dir, MAX_LOG_BYTES, MAX_LOG_FILES)
    }

    /// 指定阈值与归档数量的构造入口，便于测试。
    fn with_limits(log_dir: &Path, max_bytes: u64, max_files: usize) -> io::Result<Self> {
        fs::create_dir_all(log_dir)?;
        let path = log_dir.join(LOG_FILE_NAME);
        let file = open_append(&path)?;
        let written = file.metadata()?.len();
        Ok(Self {
            state: Arc::new(Mutex::new(WriterState {
                dir: log_dir.to_path_buf(),
                file,
                written,
                max_bytes,
                max_files,
            })),
        })
    }
}

impl Write for RollingFileWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.write_all(buf)?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.file.flush()
    }
}

impl MakeWriter<'_> for RollingFileWriter {
    type Writer = Self;

    fn make_writer(&self) -> Self::Writer {
        self.clone()
    }
}

/// 写入器内部状态。
struct WriterState {
    dir: PathBuf,
    file: File,
    written: u64,
    max_bytes: u64,
    max_files: usize,
}

impl WriterState {
    /// 写入一段日志，必要时先滚动。
    fn write_all(&mut self, buf: &[u8]) -> io::Result<()> {
        if self.written > 0 && self.written + buf.len() as u64 > self.max_bytes {
            self.rotate()?;
        }
        self.file.write_all(buf)?;
        self.written += buf.len() as u64;
        Ok(())
    }

    /// 将当前日志文件改名为时间戳归档并重新打开新文件。
    fn rotate(&mut self) -> io::Result<()> {
        self.file.flush()?;
        let current = self.dir.join(LOG_FILE_NAME);
        let archive = self
            .dir
            .join(format!("{FILE_STEM}.{}.log", timestamp_millis()));
        fs::rename(&current, &archive)?;
        self.file = open_append(&current)?;
        self.written = 0;
        prune_archives(&self.dir, self.max_files)
    }
}

/// 日志文件主干名。
const FILE_STEM: &str = "net-worker";

/// 以追加模式打开文件。
fn open_append(path: &Path) -> io::Result<File> {
    OpenOptions::new().create(true).append(true).open(path)
}

/// 当前毫秒时间戳，用于归档文件名。
fn timestamp_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or_default()
}

/// 删除多余的归档日志，只保留最近 `keep` 个。
fn prune_archives(dir: &Path, keep: usize) -> io::Result<()> {
    let prefix = format!("{FILE_STEM}.");
    let mut archives: Vec<PathBuf> = fs::read_dir(dir)?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .map(|name| name.starts_with(&prefix) && name != LOG_FILE_NAME)
                .unwrap_or(false)
        })
        .collect();
    archives.sort();

    let excess = archives.len().saturating_sub(keep);
    for path in archives.into_iter().take(excess) {
        fs::remove_file(path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::read_to_string;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    /// 在系统临时目录下创建互不冲突的测试目录。
    fn temp_dir(tag: &str) -> PathBuf {
        let serial = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("nw-logging-{}-{tag}-{serial}", std::process::id()));
        fs::create_dir_all(&dir).expect("创建测试临时目录");
        dir
    }

    /// 列出归档日志文件。
    fn archives(dir: &Path) -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = fs::read_dir(dir)
            .expect("读取测试目录")
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .map(|name| name.starts_with("net-worker.") && name != LOG_FILE_NAME)
                    .unwrap_or(false)
            })
            .collect();
        files.sort();
        files
    }

    #[test]
    fn appends_to_existing_log_file() {
        let dir = temp_dir("append");
        let path = dir.join(LOG_FILE_NAME);
        fs::write(&path, "旧日志\n").expect("预置日志");

        let mut writer = RollingFileWriter::new(&dir).expect("打开写入器");
        writer.write_all("新日志\n".as_bytes()).expect("写入日志");
        writer.flush().expect("刷新日志");

        let content = read_to_string(&path).expect("读取日志");
        assert!(content.starts_with("旧日志"));
        assert!(content.ends_with("新日志\n"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rotates_when_size_limit_exceeded() {
        let dir = temp_dir("rotate");
        let mut writer =
            RollingFileWriter::with_limits(&dir, 16, MAX_LOG_FILES).expect("打开写入器");

        writer.write_all(b"0123456789").expect("写入第一段");
        writer.write_all(b"0123456789").expect("写入第二段");
        writer.flush().expect("刷新日志");

        assert_eq!(archives(&dir).len(), 1, "超过阈值后应产生一个归档");
        let current = read_to_string(dir.join(LOG_FILE_NAME)).expect("读取当前日志");
        assert_eq!(current, "0123456789");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn prunes_old_archives() {
        let dir = temp_dir("prune");
        let mut writer = RollingFileWriter::with_limits(&dir, 8, 2).expect("打开写入器");

        for round in 0..5 {
            writer
                .write_all(format!("round-{round};").as_bytes())
                .expect("写入日志");
        }
        writer.flush().expect("刷新日志");

        assert!(archives(&dir).len() <= 3, "归档数量应受上限约束");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn make_writer_shares_single_file() {
        let dir = temp_dir("share");
        let writer = RollingFileWriter::new(&dir).expect("打开写入器");

        let mut first = writer.make_writer();
        let mut second = writer.make_writer();
        first.write_all("第一行\n".as_bytes()).expect("写入第一行");
        second.write_all("第二行\n".as_bytes()).expect("写入第二行");
        first.flush().expect("刷新日志");

        let content = read_to_string(dir.join(LOG_FILE_NAME)).expect("读取日志");
        assert!(content.contains("第一行"));
        assert!(content.contains("第二行"));

        let _ = fs::remove_dir_all(&dir);
    }
}
