//! 读取字节计数：让压缩进度能够按「已读源字节」上报，而不是按文件个数。
//!
//! ZIP 与 7Z 的压缩都由库内部消费 `Read`，把它们包一层即可在不解压/不改库的前提下
//! 拿到细粒度进度。计数用 `AtomicU64` 共享，多个条目累加到同一个数值上。

use std::io::{self, Read};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::ByteProgress;

pub(crate) struct CountingReader<R> {
    inner: R,
    counter: Arc<AtomicU64>,
    on_progress: Option<ByteProgress>,
}

impl<R: Read> CountingReader<R> {
    pub(crate) fn new(
        inner: R,
        counter: Arc<AtomicU64>,
        on_progress: Option<ByteProgress>,
    ) -> Self {
        Self { inner, counter, on_progress }
    }
}

impl<R: Read> Read for CountingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        if n > 0 {
            let total = self.counter.fetch_add(n as u64, Ordering::Relaxed) + n as u64;
            if let Some(cb) = &self.on_progress {
                cb(total);
            }
        }
        Ok(n)
    }
}

/// 新建一个空的共享计数器。
pub(crate) fn new_counter() -> Arc<AtomicU64> {
    Arc::new(AtomicU64::new(0))
}
