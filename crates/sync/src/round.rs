//! 一轮同步(架构文档 12.9 ~ 12.12):列变化 → 首次合并或拉 → 推 → 设备文件 → 快照与压缩。
//!
//! 对 [`Remote`] 和 [`Host`] 都是泛型的,测试时用内存里的实现。

use std::collections::BTreeMap;

use rusqlite::Connection;

use crate::layout::{self, DeviceFile, FormatFile, Kind, SnapMeta};
use crate::op::{Entry, Parsed, parse_line};
use crate::remote::{FileMeta, Listing, Mode, Remote, RemoteError};
use crate::store::{self, Changed, Cloud, Link, MergeReport};

/// 同步引擎需要的本机能力(app 提供;测试时用内存里的实现)
pub trait Host: Send + Sync + 'static {
    /// 在数据库线程上执行(一个事务);数据库打不开时返回错误
    fn db<R, F>(&self, f: F) -> Result<R, String>
    where
        R: Send + 'static,
        F: FnOnce(&Connection) -> rusqlite::Result<R> + Send + 'static;
    /// 别人的操作改变了可见的数据:让界面重新读
    fn changed(&self, c: Changed);
    fn now_ms(&self) -> i64;
    fn random(&self) -> [u8; 32];
    fn secret_get(&self, name: &str) -> Option<String>;
    fn secret_set(&self, name: &str, value: &str) -> Result<(), String>;
    fn computer_name(&self) -> String;
    fn open_url(&self, url: &str);
    fn status(&self, s: crate::status::Status);
}

/// 可在测试里改小的参数
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tuning {
    /// 开着的块超过这么大就封口
    pub chunk_bytes: usize,
    /// 一次要传很多时直接写成的封口块的大小
    pub sealed_bytes: usize,
    /// 自上一个快照以来的操作达到这么多时生成快照
    pub snapshot_ops: u64,
    /// 设备文件多久更新一次
    pub device_every_ms: i64,
    pub app_version: String,
}

impl Default for Tuning {
    fn default() -> Self {
        Tuning {
            chunk_bytes: 64 * 1024,
            sealed_bytes: 1024 * 1024,
            snapshot_ops: 20_000,
            device_every_ms: 3_600_000,
            app_version: env!("CARGO_PKG_VERSION").into(),
        }
    }
}

/// 一轮的结果
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    pub uploaded: u64,
    pub applied: u64,
    pub skipped: u64,
    pub merged: Option<MergeReport>,
    pub notice: Option<&'static str>,
    pub devices: Vec<DeviceFile>,
    /// 给长轮询用
    pub cursor: String,
    /// 某台设备的日志里有新版本才有的操作
    pub newer_version: bool,
    pub snapshot: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoundError {
    Remote(RemoteError),
    Db(String),
    /// `format.json` 的版本比程序新
    NewerFormat,
}

impl From<RemoteError> for RoundError {
    fn from(e: RemoteError) -> Self {
        RoundError::Remote(e)
    }
}

type R<T> = Result<T, RoundError>;

fn db<H: Host, T: Send + 'static>(host: &H, f: impl FnOnce(&Connection) -> rusqlite::Result<T> + Send + 'static) -> R<T> {
    host.db(f).map_err(RoundError::Db)
}

/// 新的设备编号:16 位十六进制
pub fn new_device_id<H: Host>(host: &H) -> String {
    host.random()[..8].iter().map(|b| format!("{b:02x}")).collect()
}

/// 按设备分好的块:(第一条的序号, 文件)
type Chunks = BTreeMap<String, Vec<(u64, FileMeta)>>;

struct View {
    format: bool,
    chunks: Chunks,
    devices: BTreeMap<String, FileMeta>,
    /// 完整的快照:(hlc, 设备) → (数据, 说明)
    snapshots: Vec<((u64, String), FileMeta, FileMeta)>,
}

fn view(l: &Listing) -> View {
    let mut v = View { format: false, chunks: BTreeMap::new(), devices: BTreeMap::new(), snapshots: Vec::new() };
    let mut data: BTreeMap<(u64, String), FileMeta> = BTreeMap::new();
    let mut meta: BTreeMap<(u64, String), FileMeta> = BTreeMap::new();
    for f in &l.files {
        match layout::kind(&f.path) {
            Kind::Format => v.format = true,
            Kind::Device(d) => {
                v.devices.insert(d, f.clone());
            }
            Kind::Chunk { dev, first } => v.chunks.entry(dev).or_default().push((first, f.clone())),
            Kind::SnapData { hlc, dev } => {
                data.insert((hlc, dev), f.clone());
            }
            Kind::SnapMeta { hlc, dev } => {
                meta.insert((hlc, dev), f.clone());
            }
            Kind::Other => {}
        }
    }
    for c in v.chunks.values_mut() {
        c.sort_by_key(|(first, _)| *first);
    }
    for (k, m) in meta {
        if let Some(d) = data.remove(&k) {
            v.snapshots.push((k, d, m));
        }
    }
    v.snapshots.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

async fn latest_snapshot<Rm: Remote>(remote: &mut Rm, v: &View) -> R<Option<store::Snapshot>> {
    let Some((_, data, _)) = v.snapshots.last() else { return Ok(None) };
    match remote.download(&data.path).await? {
        Some((bytes, _)) => Ok(layout::decode_snapshot(&bytes)),
        None => Ok(None),
    }
}

/// 读一台设备的日志,从序号 `after` 之后起。返回(操作, 最后一个块, 它的 rev, 跳过的行, 有没有新版本的操作)。
/// 需要的块已经被压缩删掉时返回 `None`。
async fn read_log<Rm: Remote>(
    remote: &mut Rm,
    chunks: &[(u64, FileMeta)],
    after: u64,
    known: Option<(u64, &str)>,
) -> R<Option<(Vec<Entry>, u64, String, u64, bool)>> {
    let start = match chunks.iter().rposition(|(first, _)| *first <= after + 1) {
        Some(i) => i,
        None if chunks.is_empty() => return Ok(Some((Vec::new(), 0, String::new(), 0, false))),
        None => return Ok(None),
    };
    let mut out = Vec::new();
    let (mut last_chunk, mut last_rev) = (0, String::new());
    let mut skipped = 0;
    let mut next = after + 1;
    for (i, (first, f)) in chunks.iter().enumerate().skip(start) {
        // 游标所在的块没变、后面也没有新块:不用下载
        if i == start && i + 1 == chunks.len() && known == Some((*first, f.rev.as_str())) {
            return Ok(Some((Vec::new(), *first, f.rev.clone(), 0, false)));
        }
        let Some((bytes, rev)) = remote.download(&f.path).await? else { break };
        let c = layout::parse_chunk(&bytes);
        skipped += c.bad;
        for e in c.entries {
            if e.s < next {
                continue;
            }
            if e.s != next {
                // 不连续:这一轮不再读这台
                return Ok(Some((out, last_chunk, last_rev, skipped, false)));
            }
            next += 1;
            out.push(e);
        }
        last_chunk = *first;
        last_rev = if rev.is_empty() { f.rev.clone() } else { rev };
        if c.unknown.is_some() {
            return Ok(Some((out, last_chunk, last_rev, skipped, true)));
        }
    }
    Ok(Some((out, last_chunk, last_rev, skipped, false)))
}

/// 做一轮。`account`:首次合并时记下的账户。
pub async fn run<H: Host, Rm: Remote>(host: &H, remote: &mut Rm, tuning: &Tuning, account: &str) -> R<Report> {
    let mut rep = Report::default();
    let listing = remote.list().await?;
    rep.cursor = listing.cursor.clone();
    let v = view(&listing);

    // format.json
    let mut format = FormatFile { format: crate::FORMAT_BASE, created_ms: host.now_ms() };
    if v.format {
        if let Some((bytes, _)) = remote.download(layout::FORMAT_PATH).await?
            && let Ok(f) = serde_json::from_slice::<FormatFile>(&bytes)
        {
            if f.format > crate::FORMAT {
                return Err(RoundError::NewerFormat);
            }
            format = f;
        }
    } else {
        match remote.upload(layout::FORMAT_PATH, &serde_json::to_vec(&format).expect("能编码"), Mode::Add).await {
            Ok(_) | Err(RemoteError::Conflict) => {}
            Err(e) => return Err(e.into()),
        }
    }

    let (link, me) = db(host, |c| Ok((store::link(c)?, store::device(c)?)))?;
    // 云端的同步数据整个没了(12.17):按首次连接处理
    let wiped = link == Link::Connected && !me.is_empty() && !v.format && !v.devices.contains_key(&me) && v.chunks.is_empty();
    if link != Link::Connected || me.is_empty() || wiped {
        let snapshot = latest_snapshot(remote, &v).await?;
        let mut cloud = Cloud { snapshot, logs: Vec::new() };
        for (dev, chunks) in &v.chunks {
            let after = cloud.snapshot.as_ref().and_then(|s| s.vector.get(dev)).copied().unwrap_or(0);
            if let Some((entries, chunk, rev, skipped, _)) = read_log(remote, chunks, after, None).await? {
                rep.skipped += skipped;
                cloud.logs.push((dev.clone(), chunk, rev, entries));
            }
        }
        let me = new_device_id(host);
        let now = host.now_ms();
        let acct = account.to_string();
        let dev = me.clone();
        let merged = db(host, move |c| store::first_merge(c, &dev, &acct, &cloud, now))?;
        rep.merged = Some(merged);
        if wiped {
            rep.notice = Some(crate::status::WIPED_NOTICE);
        }
        host.changed(Changed::ALL);
    } else {
        // 设备文件:自己被移除了 → 换编号
        if let Some(f) = v.devices.get(&me)
            && let Some((bytes, _)) = remote.download(&f.path).await?
            && let Ok(d) = serde_json::from_slice::<DeviceFile>(&bytes)
            && d.removed.is_some()
        {
            let new = new_device_id(host);
            db(host, move |c| store::reidentify(c, &new))?;
            rep.notice = Some(crate::status::REMOVED_NOTICE);
        }
        pull(host, remote, &v, &mut rep).await?;
    }

    push(host, remote, tuning, &mut format, &mut rep).await?;
    let me = db(host, store::device)?;
    write_device(host, remote, tuning, &v, &me).await?;
    rep.devices = read_devices(remote, &v).await?;
    snapshot(host, remote, tuning, &v, &me, &mut format, &mut rep).await?;
    Ok(rep)
}

/// 要上传旧版本不认识的内容之前,先把云端的格式版本提上去,让旧版本停下来而不是漏掉这些内容
async fn raise_format<Rm: Remote>(remote: &mut Rm, format: &mut FormatFile, need: u32) -> R<()> {
    if format.format < need {
        format.format = need;
        remote.upload(layout::FORMAT_PATH, &serde_json::to_vec(format).expect("能编码"), Mode::Overwrite).await?;
    }
    Ok(())
}

async fn pull<H: Host, Rm: Remote>(host: &H, remote: &mut Rm, v: &View, rep: &mut Report) -> R<()> {
    let me = db(host, store::device)?;
    let mut snapshot_merged = false;
    for (dev, chunks) in &v.chunks {
        if *dev == me {
            continue;
        }
        let d = dev.clone();
        let mut cur = db(host, move |c| store::cursor(c, &d))?;
        let mut got = read_log(remote, chunks, cur.seq, Some((cur.chunk, cur.rev.as_str()))).await?;
        if got.is_none() && !snapshot_merged {
            // 需要的块被压缩删掉了:合并最新的快照再读
            snapshot_merged = true;
            if let Some(s) = latest_snapshot(remote, v).await? {
                let ch = db(host, move |c| store::merge_snapshot(c, &s))?;
                if ch.any() {
                    host.changed(ch);
                }
                let d = dev.clone();
                cur = db(host, move |c| store::cursor(c, &d))?;
                got = read_log(remote, chunks, cur.seq, None).await?;
            }
        }
        let Some((entries, chunk, rev, skipped, unknown)) = got else { continue };
        rep.skipped += skipped;
        rep.newer_version |= unknown;
        if chunk == 0 {
            continue;
        }
        let n = entries.len() as u64;
        let d = dev.clone();
        let ch = if entries.is_empty() {
            db(host, move |c| store::touch_cursor(c, &d, chunk, &rev).map(|_| Changed::default()))?
        } else {
            db(host, move |c| store::apply_remote(c, &d, &entries, chunk, &rev))?
        };
        rep.applied += n;
        if ch.any() {
            host.changed(ch);
        }
    }
    Ok(())
}

async fn push<H: Host, Rm: Remote>(host: &H, remote: &mut Rm, t: &Tuning, format: &mut FormatFile, rep: &mut Report) -> R<()> {
    for _ in 0..10_000 {
        let (me, rows, (open_first, open_rev)) = db(host, |c| Ok((store::device(c)?, store::outbox(c)?, store::open_chunk(c)?)))?;
        let fresh: Vec<&store::OutRow> = rows.iter().filter(|r| r.chunk.is_none()).collect();
        if fresh.is_empty() {
            return Ok(());
        }
        if format.format < crate::FORMAT {
            let need = rows.iter().filter_map(|r| if let Parsed::Ok(e) = parse_line(&r.body) { Some(e.op.format()) } else { None }).max();
            raise_format(remote, format, need.unwrap_or(crate::FORMAT_BASE)).await?;
        }
        let open: Vec<&store::OutRow> =
            if open_rev.is_empty() { Vec::new() } else { rows.iter().filter(|r| r.chunk == Some(open_first)).collect() };
        let first = if open.is_empty() { fresh[0].seq } else { open_first };
        let fresh_bytes: usize = fresh.iter().map(|r| r.body.len() + 1).sum();
        // 一次要传很多(首次连接的导入):直接写成封口的大块
        let bulk = open.is_empty() && fresh_bytes > t.chunk_bytes;
        let limit = if bulk { t.sealed_bytes } else { t.chunk_bytes };
        let mut lines: Vec<&str> = open.iter().map(|r| r.body.as_str()).collect();
        let mut size: usize = lines.iter().map(|l| l.len() + 1).sum();
        let mut upto = 0;
        for r in &fresh {
            if upto != 0 && size + r.body.len() + 1 > limit {
                break;
            }
            size += r.body.len() + 1;
            lines.push(&r.body);
            upto = r.seq;
        }
        let text = layout::chunk_text(&me, first, &lines);
        let path = layout::chunk_path(&me, first);
        let mode = if open.is_empty() { Mode::Add } else { Mode::Update(open_rev.clone()) };
        let rev = match remote.upload(&path, text.as_bytes(), mode).await {
            Ok(rev) => rev,
            Err(RemoteError::Conflict) => {
                // 结果不明的上传,或有别人在写本机的日志(12.9 末尾)
                match remote.download(&path).await? {
                    Some((bytes, rev)) if bytes == text.as_bytes() => rev,
                    Some((bytes, rev)) if text.as_bytes().starts_with(&bytes) && bytes.starts_with(layout::chunk_text(&me, first, &[]).as_bytes()) => {
                        // 是本机以前写的内容:按本机的重写
                        remote.upload(&path, text.as_bytes(), Mode::Update(rev)).await?
                    }
                    _ => {
                        let new = new_device_id(host);
                        db(host, move |c| store::reidentify(c, &new))?;
                        rep.notice = Some(crate::status::COPIED_NOTICE);
                        continue;
                    }
                }
            }
            Err(e) => return Err(e.into()),
        };
        let sealed = bulk || size >= t.chunk_bytes;
        rep.uploaded += fresh.iter().filter(|r| r.seq <= upto).count() as u64;
        db(host, move |c| store::mark_uploaded(c, upto, first, &rev, sealed))?;
    }
    Ok(())
}

async fn write_device<H: Host, Rm: Remote>(host: &H, remote: &mut Rm, t: &Tuning, v: &View, me: &str) -> R<()> {
    let now = host.now_ms();
    let seq = db(host, |c| Ok(store::info(c)?.seq))?;
    let old = match v.devices.get(me) {
        Some(f) => remote.download(&f.path).await?.and_then(|(b, _)| serde_json::from_slice::<DeviceFile>(&b).ok()),
        None => None,
    };
    if let Some(o) = &old
        && o.removed.is_none()
        && now - o.last_seen_ms < t.device_every_ms
        && o.name == host.computer_name()
    {
        return Ok(());
    }
    let d = DeviceFile {
        device: me.to_string(),
        name: host.computer_name(),
        joined_ms: old.as_ref().map_or(now, |o| o.joined_ms),
        last_seen_ms: now,
        last_seq: seq,
        app: t.app_version.clone(),
        format: crate::FORMAT,
        removed: None,
    };
    remote.upload(&layout::device_path(me), &serde_json::to_vec(&d).expect("能编码"), Mode::Overwrite).await?;
    Ok(())
}

async fn read_devices<Rm: Remote>(remote: &mut Rm, v: &View) -> R<Vec<DeviceFile>> {
    let mut out = Vec::new();
    for f in v.devices.values().take(50) {
        if let Some((b, _)) = remote.download(&f.path).await?
            && let Ok(d) = serde_json::from_slice::<DeviceFile>(&b)
        {
            out.push(d);
        }
    }
    Ok(out)
}

/// 移除一台设备(12.12):给它的设备文件写上 `removed`
pub async fn remove_device<Rm: Remote>(remote: &mut Rm, dev: &str, me: &str, now_ms: i64) -> Result<(), RemoteError> {
    let path = layout::device_path(dev);
    let Some((bytes, rev)) = remote.download(&path).await? else { return Ok(()) };
    let Ok(mut d) = serde_json::from_slice::<DeviceFile>(&bytes) else { return Ok(()) };
    d.removed = Some(layout::Removed { by: me.to_string(), at_ms: now_ms });
    remote.upload(&path, &serde_json::to_vec(&d).expect("能编码"), Mode::Update(rev)).await?;
    Ok(())
}

/// 快照与压缩(12.10)
async fn snapshot<H: Host, Rm: Remote>(
    host: &H,
    remote: &mut Rm,
    t: &Tuning,
    v: &View,
    me: &str,
    format: &mut FormatFile,
    rep: &mut Report,
) -> R<()> {
    let (info, cursors) = db(host, |c| Ok((store::info(c)?, store::cursors(c)?)))?;
    if info.pending > 0 || info.parked > 0 || rep.newer_version {
        return Ok(());
    }
    // 读完了全部设备的日志?
    let behind = v.chunks.keys().any(|d| d != me && !cursors.iter().any(|c| c.device == *d && c.chunk != 0));
    if behind {
        return Ok(());
    }
    let base: BTreeMap<String, u64> = match v.snapshots.last() {
        Some((_, _, m)) => match remote.download(&m.path).await? {
            Some((b, _)) => serde_json::from_slice::<SnapMeta>(&b).map(|m| m.vector).unwrap_or_default(),
            None => BTreeMap::new(),
        },
        None => BTreeMap::new(),
    };
    let total: u64 = cursors.iter().map(|c| c.seq.saturating_sub(base.get(&c.device).copied().unwrap_or(0))).sum::<u64>()
        + info.seq.saturating_sub(base.get(me).copied().unwrap_or(0));
    if total >= t.snapshot_ops {
        let s = db(host, store::build_snapshot)?;
        raise_format(remote, format, s.format()).await?;
        let data = layout::encode_snapshot(&s);
        let (dp, mp) = layout::snapshot_paths(s.hlc, me);
        remote.upload(&dp, &data, Mode::Overwrite).await?;
        let meta = SnapMeta { by: me.to_string(), hlc: s.hlc, vector: s.vector.clone(), epoch: s.epoch, size: data.len() as u64 };
        remote.upload(&mp, &serde_json::to_vec(&meta).expect("能编码"), Mode::Overwrite).await?;
        rep.snapshot = Some(mp);
    }
    compact(remote, v, rep).await
}

/// 保留最新的两个快照;删掉更旧的,以及完全被较旧的那个包含的块
async fn compact<Rm: Remote>(remote: &mut Rm, v: &View, rep: &Report) -> R<()> {
    let mut snaps: Vec<(String, String)> = v.snapshots.iter().map(|(_, d, m)| (d.path.clone(), m.path.clone())).collect();
    if let Some(new) = &rep.snapshot {
        snaps.push((new.replace(".json", ".json.gz"), new.clone()));
    }
    snaps.sort_by(|a, b| a.1.cmp(&b.1));
    snaps.dedup();
    if snaps.len() < 2 {
        return Ok(());
    }
    let older = &snaps[snaps.len() - 2];
    let Some((b, _)) = remote.download(&older.1).await? else { return Ok(()) };
    let Ok(meta) = serde_json::from_slice::<SnapMeta>(&b) else { return Ok(()) };
    for (d, m) in &snaps[..snaps.len() - 2] {
        remote.delete(m).await?;
        remote.delete(d).await?;
    }
    for (dev, chunks) in &v.chunks {
        let covered = meta.vector.get(dev).copied().unwrap_or(0);
        for w in chunks.windows(2) {
            // 块的最后一条 = 下一块的第一条 - 1
            if w[1].0 - 1 <= covered {
                remote.delete(&w[0].1.path).await?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod testhost {
    use super::*;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};

    /// 内存里的数据库和假的本机
    pub struct MemHost {
        pub conn: Mutex<Connection>,
        pub now: AtomicI64,
        pub rng: AtomicU64,
        pub changed: AtomicU64,
        pub secrets: Mutex<BTreeMap<String, String>>,
        pub name: String,
        pub opened: Mutex<Vec<String>>,
        pub statuses: Mutex<Vec<crate::status::Status>>,
    }

    impl MemHost {
        pub fn new(seed: u64, name: &str) -> Self {
            MemHost {
                conn: Mutex::new(crate::store::testdb::open()),
                now: AtomicI64::new(1_796_600_000_000),
                rng: AtomicU64::new(seed),
                changed: AtomicU64::new(0),
                secrets: Mutex::default(),
                name: name.into(),
                opened: Mutex::default(),
                statuses: Mutex::default(),
            }
        }
        pub fn local(&self, l: store::Local) {
            let now = self.now.fetch_add(1, Ordering::Relaxed);
            store::apply_local(&self.conn.lock().unwrap(), &l, now).unwrap();
        }
    }

    impl Host for MemHost {
        fn db<T, F>(&self, f: F) -> Result<T, String>
        where
            T: Send + 'static,
            F: FnOnce(&Connection) -> rusqlite::Result<T> + Send + 'static,
        {
            let c = self.conn.lock().unwrap();
            let tx = c.unchecked_transaction().map_err(|e| e.to_string())?;
            let r = f(&tx).map_err(|e| e.to_string())?;
            tx.commit().map_err(|e| e.to_string())?;
            Ok(r)
        }
        fn changed(&self, _: Changed) {
            self.changed.fetch_add(1, Ordering::Relaxed);
        }
        fn now_ms(&self) -> i64 {
            self.now.fetch_add(1, Ordering::Relaxed)
        }
        fn random(&self) -> [u8; 32] {
            let mut out = [0u8; 32];
            for b in out.iter_mut() {
                let x = self.rng.fetch_add(0x9e37_79b9_7f4a_7c15, Ordering::Relaxed);
                *b = (x.wrapping_mul(0xbf58_476d_1ce4_e5b9) >> 56) as u8;
            }
            out
        }
        fn secret_get(&self, n: &str) -> Option<String> {
            self.secrets.lock().unwrap().get(n).cloned()
        }
        fn secret_set(&self, n: &str, v: &str) -> Result<(), String> {
            let mut s = self.secrets.lock().unwrap();
            if v.is_empty() {
                s.remove(n);
            } else {
                s.insert(n.into(), v.into());
            }
            Ok(())
        }
        fn computer_name(&self) -> String {
            self.name.clone()
        }
        fn open_url(&self, url: &str) {
            self.opened.lock().unwrap().push(url.into());
        }
        fn status(&self, s: crate::status::Status) {
            self.statuses.lock().unwrap().push(s);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testhost::MemHost;
    use super::*;
    use crate::remote::MemRemote;
    use crate::store::Local;

    fn block<F: std::future::Future>(f: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(f)
    }

    fn words(h: &MemHost) -> Vec<String> {
        let c = h.conn.lock().unwrap();
        let mut q = c
            .prepare("SELECT books.name || ':' || vocab.word FROM vocab JOIN books ON books.id = vocab.book WHERE books.deleted_st IS NULL ORDER BY 1")
            .unwrap();
        q.query_map([], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap()
    }

    fn count(h: &MemHost, key: &str) -> i64 {
        h.conn.lock().unwrap().query_row("SELECT coalesce(sum(n), 0) FROM counts WHERE key = ?1", [key], |r| r.get(0)).unwrap()
    }

    #[test]
    fn two_devices_through_files() {
        let cloud = MemRemote::new();
        let t = Tuning { chunk_bytes: 300, ..Default::default() };
        let a = MemHost::new(1, "A");
        let b = MemHost::new(2, "B");
        a.local(Local::VocabAdd { book: 1, word: "go".into(), at_ms: 5 });
        a.local(Local::CountBump { key: "go".into(), at_ms: 5 });
        b.local(Local::VocabAdd { book: 1, word: "up".into(), at_ms: 6 });
        b.local(Local::CountBump { key: "go".into(), at_ms: 6 });
        block(async {
            let r = run(&a, &mut cloud.clone(), &t, "acct").await.unwrap();
            assert_eq!(r.merged.as_ref().unwrap().merged_words, 1);
            let r = run(&b, &mut cloud.clone(), &t, "acct").await.unwrap();
            assert_eq!(r.merged.as_ref().unwrap().merged_words, 2);
            run(&a, &mut cloud.clone(), &t, "acct").await.unwrap();
            assert_eq!(words(&a), ["默认生词本:go", "默认生词本:up"]);
            assert_eq!(count(&a, "go"), 2);
            // 很多改动:块会封口,换新块
            for i in 0..30 {
                a.local(Local::VocabAdd { book: 1, word: format!("w{i:02}"), at_ms: 100 + i });
            }
            run(&a, &mut cloud.clone(), &t, "acct").await.unwrap();
            run(&b, &mut cloud.clone(), &t, "acct").await.unwrap();
            b.local(Local::VocabRemove { book: 1, keys: vec!["w00".into()] });
            run(&b, &mut cloud.clone(), &t, "acct").await.unwrap();
            run(&a, &mut cloud.clone(), &t, "acct").await.unwrap();
            assert_eq!(words(&a), words(&b));
            assert_eq!(words(&a).len(), 31);
            // 没有改动的一轮:不下载块
            let before = cloud.0.lock().unwrap().requests;
            let r = run(&a, &mut cloud.clone(), &t, "acct").await.unwrap();
            assert_eq!((r.uploaded, r.applied), (0, 0));
            let after = cloud.0.lock().unwrap().requests;
            assert!(after - before <= 6, "空的一轮请求了 {} 次", after - before);
        });
        let files: Vec<String> = cloud.0.lock().unwrap().files.keys().cloned().collect();
        assert!(files.iter().filter(|f| f.starts_with("/log/")).count() > 2, "{files:?}");
    }

    #[test]
    fn snapshot_compaction_and_new_device() {
        let cloud = MemRemote::new();
        let t = Tuning { chunk_bytes: 200, snapshot_ops: 10, ..Default::default() };
        let a = MemHost::new(1, "A");
        block(async {
            run(&a, &mut cloud.clone(), &t, "acct").await.unwrap();
            for round in 0..4 {
                for i in 0..12 {
                    a.local(Local::CountBump { key: format!("k{i}"), at_ms: 1 });
                }
                a.local(Local::VocabAdd { book: 1, word: format!("r{round}"), at_ms: 1 });
                run(&a, &mut cloud.clone(), &t, "acct").await.unwrap();
            }
            let files: Vec<String> = cloud.0.lock().unwrap().files.keys().cloned().collect();
            let snaps = files.iter().filter(|f| f.ends_with(".json") && f.starts_with("/snapshot/")).count();
            assert_eq!(snaps, 2, "{files:?}");
            // 新电脑:下载快照和之后的块
            let c = MemHost::new(3, "C");
            run(&c, &mut cloud.clone(), &t, "acct").await.unwrap();
            assert_eq!(words(&c), ["默认生词本:r0", "默认生词本:r1", "默认生词本:r2", "默认生词本:r3"]);
            assert_eq!(count(&c, "k3"), 4);
            // 删掉的块确实被快照包含了:旧的块里最小的序号大于 1
            let firsts: Vec<u64> = files
                .iter()
                .filter_map(|f| if let Kind::Chunk { first, .. } = layout::kind(f) { Some(first) } else { None })
                .collect();
            assert!(!firsts.contains(&1), "{firsts:?}");
        });
    }

    /// 收藏的句子:第一次上传之前把云端的格式版本提到 2(旧版本就会停下来),经快照也能到达;没收藏过时一直是 1
    #[test]
    fn sentences_raise_format() {
        let cloud = MemRemote::new();
        let t = Tuning { chunk_bytes: 200, snapshot_ops: 10, ..Default::default() };
        let a = MemHost::new(1, "A");
        let format = || {
            let f = cloud.0.lock().unwrap().files[layout::FORMAT_PATH].clone();
            serde_json::from_slice::<FormatFile>(&f.0).unwrap()
        };
        let said = |h: &MemHost| -> Vec<String> {
            let c = h.conn.lock().unwrap();
            let mut q = c.prepare("SELECT text || '=' || translation FROM sentences ORDER BY added_ms").unwrap();
            q.query_map([], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap()
        };
        let bump = |i: i64| Local::CountBump { key: format!("k{i}"), at_ms: i };
        block(async {
            for i in 0..12 {
                a.local(bump(i));
            }
            let r = run(&a, &mut cloud.clone(), &t, "acct").await.unwrap();
            assert!(r.snapshot.is_some());
            let before = format();
            assert_eq!(before.format, crate::FORMAT_BASE);
            a.local(Local::SentenceAdd { text: "How are\nyou?".into(), translation: "你好吗?".into(), at_ms: 1 });
            run(&a, &mut cloud.clone(), &t, "acct").await.unwrap();
            assert_eq!(format(), FormatFile { format: crate::FORMAT_SENTENCES, ..before });
            // 多做几个快照,句子所在的块被压缩掉;新电脑从快照得到它
            for round in 0..4 {
                for i in 0..12 {
                    a.local(bump(round * 100 + i));
                }
                run(&a, &mut cloud.clone(), &t, "acct").await.unwrap();
            }
            let b = MemHost::new(2, "B");
            run(&b, &mut cloud.clone(), &t, "acct").await.unwrap();
            assert_eq!(said(&b), ["How are\nyou?=你好吗?"]);
            b.local(Local::SentenceRemove { key: "how are you?".into() });
            run(&b, &mut cloud.clone(), &t, "acct").await.unwrap();
            run(&a, &mut cloud.clone(), &t, "acct").await.unwrap();
            assert!(said(&a).is_empty() && said(&b).is_empty());
        });
    }

    #[test]
    fn removed_device_rejoins() {
        let cloud = MemRemote::new();
        let t = Tuning::default();
        let a = MemHost::new(1, "A");
        let b = MemHost::new(2, "B");
        block(async {
            run(&a, &mut cloud.clone(), &t, "acct").await.unwrap();
            run(&b, &mut cloud.clone(), &t, "acct").await.unwrap();
            let bid = store::device(&b.conn.lock().unwrap()).unwrap();
            let aid = store::device(&a.conn.lock().unwrap()).unwrap();
            remove_device(&mut cloud.clone(), &bid, &aid, 5).await.unwrap();
            b.local(Local::VocabAdd { book: 1, word: "later".into(), at_ms: 9 });
            let r = run(&b, &mut cloud.clone(), &t, "acct").await.unwrap();
            assert_eq!(r.notice, Some(crate::status::REMOVED_NOTICE));
            let nid = store::device(&b.conn.lock().unwrap()).unwrap();
            assert_ne!(nid, bid);
            run(&a, &mut cloud.clone(), &t, "acct").await.unwrap();
            assert_eq!(words(&a), ["默认生词本:later"]);
        });
    }

    #[test]
    fn foreign_writer_on_own_log() {
        // 复制了数据目录:两台用着同一个设备编号
        let cloud = MemRemote::new();
        let t = Tuning::default();
        let a = MemHost::new(1, "A");
        block(async {
            run(&a, &mut cloud.clone(), &t, "acct").await.unwrap();
        });
        let copy = MemHost::new(9, "COPY");
        {
            let file = std::env::temp_dir().join(format!("qy-sync-copy-{}.db", std::process::id()));
            let _ = std::fs::remove_file(&file);
            a.conn.lock().unwrap().execute("VACUUM INTO ?1", [file.to_string_lossy()]).unwrap();
            *copy.conn.lock().unwrap() = Connection::open(&file).unwrap();
        }
        a.local(Local::VocabAdd { book: 1, word: "from_a".into(), at_ms: 1 });
        copy.local(Local::VocabAdd { book: 1, word: "from_copy".into(), at_ms: 2 });
        block(async {
            run(&a, &mut cloud.clone(), &t, "acct").await.unwrap();
            let r = run(&copy, &mut cloud.clone(), &t, "acct").await.unwrap();
            assert_eq!(r.notice, Some(crate::status::COPIED_NOTICE));
            run(&a, &mut cloud.clone(), &t, "acct").await.unwrap();
            run(&copy, &mut cloud.clone(), &t, "acct").await.unwrap();
        });
        assert_eq!(words(&a), ["默认生词本:from_a", "默认生词本:from_copy"]);
        assert_eq!(words(&copy), words(&a));
    }

    #[test]
    fn offline_keeps_changes() {
        let cloud = MemRemote::new();
        let t = Tuning::default();
        let a = MemHost::new(1, "A");
        block(async {
            run(&a, &mut cloud.clone(), &t, "acct").await.unwrap();
            a.local(Local::VocabAdd { book: 1, word: "x".into(), at_ms: 1 });
            cloud.0.lock().unwrap().fail = Some(RemoteError::Offline("断网".into()));
            assert!(matches!(run(&a, &mut cloud.clone(), &t, "acct").await, Err(RoundError::Remote(RemoteError::Offline(_)))));
            assert_eq!(store::pending_count(&a.conn.lock().unwrap()).unwrap(), 1);
            let r = run(&a, &mut cloud.clone(), &t, "acct").await.unwrap();
            assert_eq!(r.uploaded, 1);
        });
    }
}
