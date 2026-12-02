//! 已解压内容块的缓存:按最近使用淘汰,以字节数为上限,多本词典共用。

use std::sync::{Arc, Mutex};

use lru::LruCache;

type Key = (u32, u32);

pub struct BlockCache {
    inner: Mutex<Inner>,
}

struct Inner {
    lru: LruCache<Key, Arc<[u8]>>,
    bytes: usize,
    limit: usize,
}

impl BlockCache {
    /// `limit_bytes`:所有词典合计可缓存的解压后字节数。
    pub fn new(limit_bytes: usize) -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(Inner {
                lru: LruCache::unbounded(),
                bytes: 0,
                limit: limit_bytes.max(1),
            }),
        })
    }

    pub(crate) fn get(&self, key: &Key) -> Option<Arc<[u8]>> {
        self.inner.lock().unwrap().lru.get(key).cloned()
    }

    pub(crate) fn put(&self, key: Key, data: Arc<[u8]>) {
        let mut g = self.inner.lock().unwrap();
        let size = data.len();
        if size > g.limit {
            return;
        }
        if let Some(old) = g.lru.put(key, data) {
            g.bytes -= old.len();
        }
        g.bytes += size;
        while g.bytes > g.limit {
            match g.lru.pop_lru() {
                Some((_, v)) => g.bytes -= v.len(),
                None => break,
            }
        }
    }

    /// 当前缓存的字节数。
    pub fn used_bytes(&self) -> usize {
        self.inner.lock().unwrap().bytes
    }

    /// 上限(字节)。
    pub fn limit_bytes(&self) -> usize {
        self.inner.lock().unwrap().limit
    }
}

