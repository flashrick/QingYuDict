//! 多本词典:并行查询、联想归并、拼写建议。

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use fst::automaton::Str;
use fst::map::OpBuilder;
use fst::{Automaton as _, Streamer};

use crate::{CancelToken, DictResult, LocalDict, Outcome};

/// 用户启用的词典,按用户设定的显示顺序排列。
#[derive(Clone, Default)]
pub struct Library {
    dicts: Vec<Arc<LocalDict>>,
}

impl Library {
    pub fn new(dicts: Vec<Arc<LocalDict>>) -> Self {
        Self { dicts }
    }

    pub fn dicts(&self) -> &[Arc<LocalDict>] {
        &self.dicts
    }

    /// 各词典并行查询;每本查完立即回调(先完成的先交出)。取消后不再回调。
    /// 本函数在全部词典查完或取消后返回。
    pub fn query(&self, word: &str, cancel: &CancelToken, on_result: &(dyn Fn(DictResult) + Sync)) {
        std::thread::scope(|s| {
            for (i, d) in self.dicts.iter().enumerate() {
                s.spawn(move || {
                    if cancel.is_cancelled() {
                        return;
                    }
                    let t = Instant::now();
                    let outcome = match d.lookup(word, cancel) {
                        Ok(Some(f)) => Outcome::Found(f),
                        Ok(None) => Outcome::NotFound,
                        Err(crate::Error::Cancelled) => return,
                        Err(e) => Outcome::Failed(e),
                    };
                    if !cancel.is_cancelled() {
                        on_result(DictResult { dict: i, outcome, elapsed: t.elapsed() });
                    }
                });
            }
        });
    }

    /// 查询并按词典顺序返回全部结果。
    pub fn query_all(&self, word: &str, cancel: &CancelToken) -> Vec<DictResult> {
        let out = std::sync::Mutex::new(Vec::new());
        self.query(word, cancel, &|r| out.lock().unwrap().push(r));
        let mut v = out.into_inner().unwrap();
        v.sort_by_key(|r| r.dict);
        v
    }

    /// 前缀联想:各词典的 FST 流式归并,按字典序取前 `limit` 个不重复的词。
    pub fn suggest(&self, prefix: &str, limit: usize) -> Vec<String> {
        let norms: Vec<String> = self.dicts.iter().map(|d| d.index().normalize().apply(prefix)).collect();
        if limit == 0 || norms.iter().all(String::is_empty) {
            return Vec::new();
        }
        let mut op = OpBuilder::new();
        for (d, n) in self.dicts.iter().zip(&norms) {
            op.push(d.index().fst().search(Str::new(n).starts_with()));
        }
        let mut stream = op.union();
        let mut out = Vec::with_capacity(limit);
        while let Some((key, vals)) = stream.next() {
            let word = String::from_utf8_lossy(key).into_owned();
            out.push(self.display_form(&word, vals[0].index, vals[0].value));
            if out.len() >= limit {
                break;
            }
        }
        out
    }

    /// 联想列表里显示的写法:优先用词典里的原始词头(保留大小写),
    /// 原始词头与归一化结果差别较大时(如带音节点)用归一化结果。
    fn display_form(&self, word: &str, dict: usize, group: u64) -> String {
        self.dicts[dict]
            .index()
            .entries(group)
            .into_iter()
            .map(|e| e.key)
            .find(|k| k.trim().to_lowercase() == word)
            .unwrap_or_else(|| word.to_string())
    }

    /// 拼写相近的建议:在各词典的 FST 上并行找编辑距离 2 以内的词,
    /// 合并后按距离(字母互换算 1 步)、长度排序。
    ///
    /// 直接用距离 2:字母互换(recieve、teh)在自动机里是 2 步,用距离 1 找不到;
    /// 多出来的远距离结果会被排序压到后面。
    pub fn spelling(&self, word: &str, limit: usize) -> Vec<String> {
        let target = word.trim().to_lowercase();
        let chars: Vec<char> = target.chars().collect();
        // 每本词典先多取一些,合并后再截断,避免某本词典的截断丢掉好结果。
        let pool = limit.saturating_mul(20).max(200);
        let per_dict: Vec<Vec<index::Hit>> = std::thread::scope(|s| {
            let handles: Vec<_> = self
                .dicts
                .iter()
                .map(|d| s.spawn(move || d.index().fuzzy(word, 2, pool).unwrap_or_default()))
                .collect();
            handles.into_iter().map(|h| h.join().unwrap_or_default()).collect()
        });
        // 词 → (距离, 收录它的词典数)
        let mut best: HashMap<String, (usize, usize)> = HashMap::new();
        for h in per_dict.into_iter().flatten() {
            if h.word == target {
                continue;
            }
            let dist = index::edit_distance(&chars, &h.word);
            let e = best.entry(h.word).or_insert((dist, 0));
            e.0 = e.0.min(dist);
            e.1 += 1;
        }
        // 排序:距离近的优先;同距离时,收录的词典越多越可能是常用词(teh → the 而不是 tbh);
        // 再按与原词长度差、字母序。
        let qlen = chars.len();
        let mut v: Vec<(String, (usize, usize))> = best.into_iter().collect();
        v.sort_by_cached_key(|(w, (dist, count))| {
            (*dist, std::cmp::Reverse(*count), w.chars().count().abs_diff(qlen), w.clone())
        });
        v.into_iter().take(limit).map(|(w, _)| w).collect()
    }
}

