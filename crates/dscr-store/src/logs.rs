use dscr_core::{DscrError, DscrResult, LogStream};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct LogStore {
    logs_dir: PathBuf,
}

#[derive(Debug, Clone)]
pub struct LogChunk {
    pub data: Vec<u8>,
    pub offset: u64,
    pub next_offset: u64,
    pub total_bytes: u64,
}

impl LogStore {
    pub fn new(logs_dir: PathBuf) -> DscrResult<Self> {
        fs::create_dir_all(&logs_dir)
            .map_err(|e| DscrError::Storage(format!("failed to create logs dir: {e}")))?;
        Ok(Self { logs_dir })
    }

    pub fn path_for(&self, exec_id: &str, stream: LogStream) -> PathBuf {
        self.logs_dir.join(format!("{exec_id}.{}", stream.as_str()))
    }

    pub fn append(&self, exec_id: &str, stream: LogStream, bytes: &[u8]) -> DscrResult<u64> {
        if bytes.is_empty() {
            return self.len(exec_id, stream);
        }
        let path = self.path_for(exec_id, stream);
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|e| DscrError::Storage(format!("open log {}: {e}", path.display())))?;
        file.write_all(bytes)
            .map_err(|e| DscrError::Storage(format!("write log {}: {e}", path.display())))?;
        let meta = file
            .metadata()
            .map_err(|e| DscrError::Storage(format!("stat log {}: {e}", path.display())))?;
        Ok(meta.len())
    }

    pub fn len(&self, exec_id: &str, stream: LogStream) -> DscrResult<u64> {
        let path = self.path_for(exec_id, stream);
        match fs::metadata(&path) {
            Ok(m) => Ok(m.len()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(0),
            Err(e) => Err(DscrError::Storage(format!("stat log: {e}"))),
        }
    }

    pub fn read_range(
        &self,
        exec_id: &str,
        stream: LogStream,
        offset: u64,
        limit: usize,
    ) -> DscrResult<LogChunk> {
        let path = self.path_for(exec_id, stream);
        let mut file = match File::open(&path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(LogChunk {
                    data: Vec::new(),
                    offset,
                    next_offset: offset,
                    total_bytes: 0,
                });
            }
            Err(e) => {
                return Err(DscrError::Storage(format!(
                    "open log {}: {e}",
                    path.display()
                )));
            }
        };
        let total_bytes = file
            .metadata()
            .map_err(|e| DscrError::Storage(format!("stat log: {e}")))?
            .len();
        if offset >= total_bytes {
            return Ok(LogChunk {
                data: Vec::new(),
                offset,
                next_offset: total_bytes,
                total_bytes,
            });
        }
        file.seek(SeekFrom::Start(offset))
            .map_err(|e| DscrError::Storage(format!("seek log: {e}")))?;
        let capped = limit.min(4 * 1024 * 1024);
        let mut buf = vec![0u8; capped];
        let n = file
            .read(&mut buf)
            .map_err(|e| DscrError::Storage(format!("read log: {e}")))?;
        buf.truncate(n);
        Ok(LogChunk {
            data: buf,
            offset,
            next_offset: offset + n as u64,
            total_bytes,
        })
    }

    pub fn read_tail(
        &self,
        exec_id: &str,
        stream: LogStream,
        max_bytes: usize,
    ) -> DscrResult<LogChunk> {
        let total = self.len(exec_id, stream)?;
        let start = total.saturating_sub(max_bytes as u64);
        self.read_range(exec_id, stream, start, max_bytes)
    }

    pub fn logs_dir(&self) -> &Path {
        &self.logs_dir
    }
}
