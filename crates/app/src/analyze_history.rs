//! 分析页的历史:最近 [`CAP`] 段原文和分析结果,存在缓存目录的 `analyze\history.json`
//! (正常模式在 `%LOCALAPPDATA%\QingYuDict`)。先写临时文件再改名;读不出(损坏、版本不对)就当是空的。
//! 不同步。
//!
//! 同一段原文只占一条,各风格的结果都记在里面,点开时不用再请求。和 `ai_cache` 不同,这里存原文,
//! 所以可以逐条删除、全部清空。

use std::path::{Path, PathBuf};

use online::ai::{Depth, Lesson, Style};
use serde::{Deserialize, Serialize};

/// 最多存多少条
pub(crate) const CAP: usize = 100;
const VERSION: u32 = 1;

/// 一段原文和它的结果
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Saved {
    /// 编号:最近一次分析的毫秒时间戳(同一毫秒的往后挪)
    pub id: i64,
    pub text: String,
    /// 最近看的风格
    pub style: Style,
    /// 各风格的结果,每种最多一个
    pub lessons: Vec<(Style, Lesson)>,
}

#[derive(Debug, Serialize, Deserialize)]
struct LessonRow {
    style: String,
    /// [`Lesson::to_json`]
    json: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct Row {
    id: i64,
    text: String,
    style: String,
    lessons: Vec<LessonRow>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct File {
    version: u32,
    #[serde(default)]
    items: Vec<Row>,
}

impl From<&Saved> for Row {
    fn from(s: &Saved) -> Self {
        Row {
            id: s.id,
            text: s.text.clone(),
            style: s.style.id().into(),
            lessons: s.lessons.iter().map(|(st, l)| LessonRow { style: st.id().into(), json: l.to_json() }).collect(),
        }
    }
}

impl Row {
    /// 一个结果都读不出时不要这一条
    fn into_saved(self) -> Option<Saved> {
        let lessons: Vec<(Style, Lesson)> = self
            .lessons
            .into_iter()
            .filter_map(|r| Some((Style::from_id(&r.style), online::ai::parse_lesson(&r.json, Depth::Full).ok()?)))
            .collect();
        let style = Style::from_id(&self.style);
        // 最近看的风格读不出时换成读得出的
        let style = if lessons.iter().any(|(s, _)| *s == style) { style } else { lessons.first()?.0 };
        Some(Saved { id: self.id, text: self.text, style, lessons })
    }
}

/// 历史:最新的在前
#[derive(Debug, Default)]
pub(crate) struct History {
    path: Option<PathBuf>,
    pub items: Vec<Saved>,
}

impl History {
    pub fn default_path() -> PathBuf {
        settings::cache_dir().join("analyze").join("history.json")
    }

    /// 读出文件;没有或读不出时是空的
    pub fn load(path: &Path) -> Self {
        let items = std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str::<File>(&s).ok())
            .filter(|f| f.version == VERSION)
            .map(|f| f.items.into_iter().filter_map(Row::into_saved).take(CAP).collect())
            .unwrap_or_default();
        Self { path: Some(path.to_path_buf()), items }
    }

    fn save(&self) -> Result<(), String> {
        let Some(path) = &self.path else { return Ok(()) };
        let file = File { version: VERSION, items: self.items.iter().map(Row::from).collect() };
        crate::reading_history::write_atomic(path, &serde_json::to_string(&file).map_err(|e| e.to_string())?)
    }

    pub fn get(&self, id: i64) -> Option<&Saved> {
        self.items.iter().find(|s| s.id == id)
    }

    /// 分析了一次:这段原文放到最前,记下这一风格的结果(别的风格的留着);超过 [`CAP`] 时丢掉最旧的
    pub fn add(&mut self, text: &str, style: Style, lesson: &Lesson, now_ms: i64) -> Result<(), String> {
        let mut s = match self.items.iter().position(|s| s.text == text) {
            Some(i) => self.items.remove(i),
            None => Saved { id: 0, text: text.into(), style, lessons: Vec::new() },
        };
        s.id = self.items.first().map_or(now_ms, |top| now_ms.max(top.id + 1));
        s.put(style, lesson);
        self.items.insert(0, s);
        self.items.truncate(CAP);
        self.save()
    }

    /// 看了这段原文已有的另一风格的结果:记下来,位置和时间不变。历史里没有这段(删掉了)时不加
    pub fn viewed(&mut self, text: &str, style: Style, lesson: &Lesson) -> Result<(), String> {
        let Some(s) = self.items.iter_mut().find(|s| s.text == text) else { return Ok(()) };
        if s.put(style, lesson) { self.save() } else { Ok(()) }
    }

    pub fn remove(&mut self, id: i64) -> Result<(), String> {
        let n = self.items.len();
        self.items.retain(|s| s.id != id);
        if self.items.len() == n { Err("历史里没有这一条".into()) } else { self.save() }
    }

    pub fn clear(&mut self) -> Result<(), String> {
        self.items.clear();
        self.save()
    }
}

impl Saved {
    /// 记下一个风格的结果,并当作最近看的;没有变化时返回假
    fn put(&mut self, style: Style, lesson: &Lesson) -> bool {
        let mut changed = std::mem::replace(&mut self.style, style) != style;
        match self.lessons.iter_mut().find(|(s, _)| *s == style) {
            Some((_, l)) if l == lesson => {}
            Some((_, l)) => {
                *l = lesson.clone();
                changed = true;
            }
            None => {
                self.lessons.push((style, lesson.clone()));
                changed = true;
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lesson(t: &str) -> Lesson {
        Lesson { corrected: t.into(), zh: "中文".into(), ..Lesson::default() }
    }

    fn texts(h: &History) -> Vec<&str> {
        h.items.iter().map(|s| s.text.as_str()).collect()
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("qy-analyze-history-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("analyze").join("history.json")
    }

    #[test]
    fn one_row_per_text() {
        let mut h = History::default();
        h.add("a", Style::Normal, &lesson("A"), 100).unwrap();
        h.add("b", Style::Normal, &lesson("B"), 100).unwrap();
        assert_eq!(texts(&h), ["b", "a"]);
        assert_eq!((h.items[0].id, h.items[1].id), (101, 100), "同一毫秒的编号往后挪");
        // 同一段再分析:还是一条,放到最前,两个风格的结果都在
        h.add("a", Style::Formal, &lesson("A formal"), 200).unwrap();
        assert_eq!(texts(&h), ["a", "b"]);
        let a = &h.items[0];
        assert_eq!((a.id, a.style), (200, Style::Formal));
        assert_eq!(a.lessons, [(Style::Normal, lesson("A")), (Style::Formal, lesson("A formal"))]);
        // 重新生成:换掉同一风格的结果
        h.add("a", Style::Formal, &lesson("A2"), 300).unwrap();
        assert_eq!(h.items[0].lessons[1], (Style::Formal, lesson("A2")));
        assert_eq!(h.items[0].lessons.len(), 2);
    }

    #[test]
    fn viewed_keeps_place() {
        let mut h = History::default();
        h.add("a", Style::Normal, &lesson("A"), 1).unwrap();
        h.add("b", Style::Normal, &lesson("B"), 2).unwrap();
        h.viewed("a", Style::Casual, &lesson("A casual")).unwrap();
        assert_eq!(texts(&h), ["b", "a"]);
        assert_eq!((h.items[1].id, h.items[1].style, h.items[1].lessons.len()), (1, Style::Casual, 2));
        // 删掉的不会因为换风格又回来
        h.remove(1).unwrap();
        h.viewed("a", Style::Normal, &lesson("A")).unwrap();
        assert_eq!(texts(&h), ["b"]);
        assert!(h.remove(1).is_err());
    }

    #[test]
    fn file_round_trip() {
        let path = temp("rt");
        let mut h = History::load(&path);
        assert!(h.items.is_empty());
        for i in 0..CAP as i64 + 5 {
            h.add(&format!("t{i}"), Style::Technical, &lesson("x"), i).unwrap();
        }
        assert_eq!((h.items.len(), h.items[0].text.as_str(), h.items[CAP - 1].text.as_str()), (CAP, "t104", "t5"), "丢掉最旧的");
        assert_eq!(History::load(&path).items, h.items);
        assert!(!path.with_extension("json.tmp").exists());
        // 删除、清空也写进文件
        let id = h.items[0].id;
        h.remove(id).unwrap();
        assert_eq!(History::load(&path).items.len(), CAP - 1);
        assert!(History::load(&path).get(id).is_none());
        h.clear().unwrap();
        assert!(History::load(&path).items.is_empty());
        assert!(!std::fs::read_to_string(&path).unwrap().contains("t50"));
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn bad_file() {
        let path = temp("bad");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        for bad in ["{oops", r#"{"version":9,"items":[]}"#] {
            std::fs::write(&path, bad).unwrap();
            assert!(History::load(&path).items.is_empty());
        }
        // 坏的结果跳过;一个都读不出的整条不要;最近看的风格读不出时换一个
        let ok = serde_json::to_string(&lesson("ok").to_json()).unwrap();
        std::fs::write(
            &path,
            format!(
                r#"{{"version":1,"items":[{{"id":2,"text":"a","style":"formal","lessons":[{{"style":"formal","json":"nope"}},{{"style":"casual","json":{ok}}}]}},{{"id":1,"text":"b","style":"normal","lessons":[]}}]}}"#
            ),
        )
        .unwrap();
        let h = History::load(&path);
        assert_eq!(h.items, [Saved { id: 2, text: "a".into(), style: Style::Casual, lessons: vec![(Style::Casual, lesson("ok"))] }]);
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }
}
