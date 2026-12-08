//! AI 改句的本地缓存:同样的原文、风格、服务、模型和深度(弹框 / 分析页)直接用上次的回复;
//! 同样的句子直接用上次的中文译文(弹框的译文走翻译引擎)。
//!
//! 存在缓存目录的 `ai-cache.json`(正常模式在 `%LOCALAPPDATA%\QingYuDict`)。各最多记
//! [`CAP`] 条,超出时去掉最久没用的。读不出(损坏、版本不对)就当是空的。
//! 键是内容的 FNV-1a 64 位哈希,文件里不存原文,只存结果。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use online::ai::{Depth, Lesson};
use serde::{Deserialize, Serialize};

/// 回复、译文各最多记多少条
pub(crate) const CAP: usize = 500;

/// 第 2 版:一次请求的整个回复(第 1 版改句和讲解分开存,读到时当空的)
const VERSION: u32 = 2;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    /// [`Lesson::to_json`]
    json: String,
    at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Zh {
    text: String,
    at: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct File {
    version: u32,
    #[serde(default)]
    lesson: HashMap<String, Entry>,
    #[serde(default)]
    zh: HashMap<String, Zh>,
}

/// 缓存本身(纯数据,测试里直接用)
#[derive(Debug)]
pub(crate) struct Cache {
    path: PathBuf,
    file: File,
    /// 每次读写加一,当作"最近用过"的时间
    clock: u64,
}

fn fnv(s: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// 回复的键:服务和模型、深度、风格、原文
pub(crate) fn lesson_key(model: &str, depth: Depth, style: &str, text: &str) -> String {
    fnv(&format!("{model}\u{1}{}\u{1}{style}\u{1}{text}", depth.id()))
}

fn evict<V>(map: &mut HashMap<String, V>, at: impl Fn(&V) -> u64) {
    if map.len() <= CAP {
        return;
    }
    let mut ages: Vec<(u64, String)> = map.iter().map(|(k, v)| (at(v), k.clone())).collect();
    ages.sort();
    for (_, k) in ages.into_iter().take(map.len() - CAP) {
        map.remove(&k);
    }
}

impl Cache {
    /// 读出文件;没有或读不出时是空的
    pub fn load(path: &Path) -> Self {
        let file = std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str::<File>(&s).ok())
            .filter(|f| f.version == VERSION)
            .unwrap_or(File {
                version: VERSION,
                ..File::default()
            });
        let clock = file
            .lesson
            .values()
            .map(|e| e.at)
            .chain(file.zh.values().map(|z| z.at))
            .max()
            .unwrap_or(0);
        Self {
            path: path.to_path_buf(),
            file,
            clock,
        }
    }

    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    /// 写回文件(先写临时文件再改名)
    fn save(&self) {
        let Ok(json) = serde_json::to_string(&self.file) else {
            return;
        };
        if let Some(dir) = self.path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = self.path.with_extension("json.tmp");
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, &self.path);
        }
    }

    pub fn get_lesson(&mut self, key: &str, depth: Depth) -> Option<Lesson> {
        let now = self.tick();
        let e = self.file.lesson.get_mut(key)?;
        e.at = now;
        online::ai::parse_lesson(&e.json, depth).ok()
    }

    pub fn put_lesson(&mut self, key: &str, lesson: &Lesson) {
        let now = self.tick();
        self.file.lesson.insert(
            key.to_string(),
            Entry {
                json: lesson.to_json(),
                at: now,
            },
        );
        evict(&mut self.file.lesson, |e| e.at);
        self.save();
    }

    pub fn get_zh(&mut self, text: &str) -> Option<String> {
        let now = self.tick();
        let z = self.file.zh.get_mut(&fnv(text))?;
        z.at = now;
        Some(z.text.clone())
    }

    pub fn put_zh(&mut self, text: &str, zh: &str) {
        let now = self.tick();
        self.file.zh.insert(
            fnv(text),
            Zh {
                text: zh.to_string(),
                at: now,
            },
        );
        evict(&mut self.file.zh, |z| z.at);
        self.save();
    }

    pub fn len(&self) -> (usize, usize) {
        (self.file.lesson.len(), self.file.zh.len())
    }
}

static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

/// 进程里共用的缓存(第一次用时从缓存目录读出)
pub(crate) fn with<R>(f: impl FnOnce(&mut Cache) -> R) -> R {
    let mut guard = CACHE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let cache =
        guard.get_or_insert_with(|| Cache::load(&settings::cache_dir().join("ai-cache.json")));
    f(cache)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("qingyu-ai-cache-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("ai-cache.json")
    }

    #[test]
    fn round_trip() {
        let path = temp("rt");
        let m = "openai\u{1}gpt-6-luna";
        let k = lesson_key(m, Depth::Quick, "normal", "I has a apple.");
        assert_ne!(k, lesson_key(m, Depth::Quick, "formal", "I has a apple."));
        assert_ne!(k, lesson_key(m, Depth::Full, "normal", "I has a apple."));
        let mut c = Cache::load(&path);
        assert_eq!(c.get_lesson(&k, Depth::Quick), None);
        let l = Lesson {
            corrected: "I have an apple.".into(),
            changes: vec![online::ai::Change {
                from: "has".into(),
                to: "have".into(),
                why: "说自己用 have".into(),
            }],
            ..Lesson::default()
        };
        c.put_lesson(&k, &l);
        c.put_zh("I have an apple.", "我有一个苹果。");
        // 重新读文件
        let mut c = Cache::load(&path);
        assert_eq!(c.get_lesson(&k, Depth::Quick), Some(l));
        assert_eq!(
            c.get_zh("I have an apple.").as_deref(),
            Some("我有一个苹果。")
        );
        // 文件里不存原文
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(!raw.contains("I has a apple"));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn bad_file_and_eviction() {
        let path = temp("evict");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "not json").unwrap();
        let mut c = Cache::load(&path);
        assert_eq!(c.len(), (0, 0));
        let l = Lesson {
            corrected: "x".into(),
            ..Lesson::default()
        };
        for i in 0..CAP + 3 {
            c.put_lesson(&format!("k{i}"), &l);
        }
        assert_eq!(c.len().0, CAP);
        // 最早的几条被去掉了
        assert_eq!(c.get_lesson("k0", Depth::Quick), None);
        assert_eq!(c.get_lesson(&format!("k{}", CAP + 2), Depth::Quick), Some(l));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
