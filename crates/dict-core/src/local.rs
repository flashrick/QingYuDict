//! 本地词典:一个 MDX 加上同名的 MDD 资源文件,各自带索引。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use index::Index;
use mdx::{BlockCache, MdxFile};

use crate::{Article, CancelToken, Error, Found, Result, Via};

/// 跟随 `@@@LINK=` 的最大次数,防止循环。
const MAX_LINK_HOPS: usize = 5;

pub struct LocalDict {
    title: String,
    mdx: MdxFile,
    index: Index,
    mdds: Vec<(MdxFile, Index)>,
}

/// 打开词典时的进度:(当前文件序号, 文件总数, 该文件的建索引进度 0..=1)。
pub type Progress<'a> = &'a mut dyn FnMut(usize, usize, f32);

/// 打开词典失败:出错的是哪个文件(MDX 本身,或某个 MDD),以及原因。
#[derive(Debug, thiserror::Error)]
#[error("{}: {source}", file.display())]
pub struct OpenError {
    pub file: PathBuf,
    /// 出错的是 MDD 资源文件
    pub mdd: bool,
    pub source: Error,
}

impl LocalDict {
    /// 打开 MDX,并自动关联同目录下的同名 MDD(`名字.mdd`、`名字.1.mdd`、`名字.2.mdd`……)。
    /// 索引缺失时现场构建并存入 `cache_dir`。
    pub fn open(
        path: &Path,
        cache_dir: &Path,
        cache: Arc<BlockCache>,
        progress: Progress,
    ) -> std::result::Result<Self, OpenError> {
        let mdd_paths = find_mdds(path);
        let total = 1 + mdd_paths.len();
        let fail = |file: &Path, mdd: bool| {
            let file = file.to_path_buf();
            move |e: index::Error| OpenError { file, mdd, source: Error::Index(e) }
        };

        let mdx = MdxFile::open(path, cache.clone()).map_err(|e| fail(path, false)(e.into()))?;
        let (index, _) = Index::open_or_build(&mdx, cache_dir, &mut |p| progress(0, total, p)).map_err(fail(path, false))?;

        let mut mdds = Vec::new();
        for (i, p) in mdd_paths.iter().enumerate() {
            let f = MdxFile::open(p, cache.clone()).map_err(|e| fail(p, true)(e.into()))?;
            let (ix, _) = Index::open_or_build(&f, cache_dir, &mut |x| progress(i + 1, total, x)).map_err(fail(p, true))?;
            mdds.push((f, ix));
        }

        let title = match mdx.header().title().trim() {
            t if t.is_empty() || t.starts_with("Title (") => {
                path.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string()
            }
            t => t.to_string(),
        };
        Ok(Self { title, mdx, index, mdds })
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn path(&self) -> &Path {
        self.mdx.path()
    }

    /// 文件头声明的词条数。
    pub fn entry_count(&self) -> u64 {
        self.mdx.num_entries()
    }

    pub fn mdd_paths(&self) -> impl Iterator<Item = &Path> {
        self.mdds.iter().map(|(f, _)| f.path())
    }

    /// 文件头里的 `StyleSheet` 属性(编号样式表),供渲染层替换词条里的 `` `1` `` 标记。
    pub fn stylesheet(&self) -> Option<&str> {
        self.mdx.header().get("StyleSheet").filter(|s| !s.trim().is_empty())
    }

    pub fn index(&self) -> &Index {
        &self.index
    }

    /// 查词:原样查(含大小写归一)→ 跟随词典内跳转 → 词形还原候选逐个查。
    pub fn lookup(&self, word: &str, cancel: &CancelToken) -> Result<Option<Found>> {
        let word = word.trim();
        if word.is_empty() {
            return Ok(None);
        }
        if let Some(found) = self.resolve(word, cancel)? {
            return Ok(Some(found));
        }
        for cand in lemma::candidates(word) {
            cancel.check()?;
            if let Some(mut found) = self.resolve(&cand.word, cancel)? {
                found.via = Via::Lemma { from: word.to_string(), to: cand.word, source: cand.source };
                return Ok(Some(found));
            }
        }
        Ok(None)
    }

    /// 精确查找一个词,并展开其中的 `@@@LINK=`。
    fn resolve(&self, word: &str, cancel: &CancelToken) -> Result<Option<Found>> {
        let mut seen = HashSet::new();
        let mut articles = Vec::new();
        let mut direct = false;
        self.expand(word, 0, &mut seen, &mut articles, &mut direct, cancel)?;
        if articles.is_empty() {
            return Ok(None);
        }
        let headword = articles[0].key.clone();
        let via = if direct { Via::Direct } else { Via::Link { from: word.to_string() } };
        Ok(Some(Found { headword, via, articles }))
    }

    fn expand(
        &self,
        word: &str,
        depth: usize,
        seen: &mut HashSet<(u32, u32)>,
        out: &mut Vec<Article>,
        direct: &mut bool,
        cancel: &CancelToken,
    ) -> Result<()> {
        let Some(mut entries) = self.index.exact(word) else { return Ok(()) };
        // 大小写完全一致的条目排在前面(查 `Polish` 时先显示 `Polish`)。
        entries.sort_by_key(|e| e.key.trim() != word);
        for e in entries {
            cancel.check()?;
            if !seen.insert((e.block, e.offset)) {
                continue;
            }
            let text = self.mdx.read_text_at(e.block, e.offset, e.len)?;
            match link_target(&text) {
                Some(target) if depth < MAX_LINK_HOPS => {
                    self.expand(target, depth + 1, seen, out, &mut false, cancel)?;
                }
                Some(_) => {}
                None => {
                    if depth == 0 {
                        *direct = true;
                    }
                    out.push(Article { key: e.key, text });
                }
            }
        }
        Ok(())
    }

    /// 读取资源(样式、脚本、图片、音频、字体)。先找词典目录里的同名文件,再找 MDD。
    /// 很多词典把样式和脚本放在 MDX 旁边而不是 MDD 里(GoldenDict、欧路词典也这样找),
    /// 目录里的文件优先,便于用新版样式覆盖 MDD 里的旧版。MDD 里的路径大小写和 `/`、`\` 不敏感。
    pub fn resource(&self, path: &str) -> Result<Option<Vec<u8>>> {
        let path = path.split(['?', '#']).next().unwrap_or(path);
        // 读不出来(被占用、没有权限)时不报错,接着找 MDD。
        if let Some(data) = self.loose_file(path).and_then(|f| std::fs::read(f).ok()) {
            return Ok(Some(data));
        }
        for (f, ix) in &self.mdds {
            if let Some(entries) = ix.exact(path)
                && let Some(e) = entries.first()
            {
                return Ok(Some(f.read_at(e.block, e.offset, e.len)?));
            }
        }
        Ok(None)
    }

    /// 资源路径对应的词典目录里的文件。只接受目录内的相对路径:
    /// 含 `..`、`.`、盘符或 `:`(备用数据流)的路径一律不认,防止读到目录外的文件。
    /// 词典文件本身(`.mdx`、`.mdd`)不作为资源返回。
    fn loose_file(&self, path: &str) -> Option<PathBuf> {
        let dir = self.mdx.path().parent()?;
        loose_path(dir, path)
    }
}

fn loose_path(dir: &Path, path: &str) -> Option<PathBuf> {
    let mut out = dir.to_path_buf();
    let mut any = false;
    for part in path.split(['/', '\\']).filter(|p| !p.is_empty()) {
        if part == "." || part == ".." || part.contains(':') {
            return None;
        }
        out.push(part);
        any = true;
    }
    let ext = out.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    (any && ext != "mdx" && ext != "mdd" && out.is_file()).then_some(out)
}

/// `@@@LINK=目标` 形式的词条返回目标词。
fn link_target(text: &str) -> Option<&str> {
    let t = text.trim_start_matches('\u{feff}').trim();
    let target = t.strip_prefix("@@@LINK=")?;
    // 少数词典在一条里放多个跳转,取第一行。
    let target = target.lines().next().unwrap_or("").trim();
    (!target.is_empty()).then_some(target)
}

fn find_mdds(mdx: &Path) -> Vec<PathBuf> {
    let (Some(dir), Some(stem)) = (mdx.parent(), mdx.file_stem().and_then(|s| s.to_str())) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let first = dir.join(format!("{stem}.mdd"));
    if first.is_file() {
        out.push(first);
    }
    for i in 1.. {
        let p = dir.join(format!("{stem}.{i}.mdd"));
        if !p.is_file() {
            break;
        }
        out.push(p);
    }
    out
}

impl From<mdx::Error> for Error {
    fn from(e: mdx::Error) -> Self {
        Error::Index(index::Error::Mdx(e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link() {
        assert_eq!(link_target("@@@LINK=go\r\n\0"), Some("go"));
        assert_eq!(link_target("\u{feff}@@@LINK= go "), Some("go"));
        assert_eq!(link_target("<b>go</b>"), None);
        assert_eq!(link_target("@@@LINK="), None);
    }

    #[test]
    fn loose_resources() {
        let root = std::env::temp_dir().join(format!("qy-loose-{}", std::process::id()));
        let dir = root.join("dict");
        std::fs::create_dir_all(dir.join("img")).unwrap();
        std::fs::write(dir.join("a.css"), "x").unwrap();
        std::fs::write(dir.join("img").join("b.png"), "x").unwrap();
        std::fs::write(dir.join("d.mdd"), "x").unwrap();
        std::fs::write(root.join("secret.txt"), "x").unwrap();

        assert_eq!(loose_path(&dir, "a.css"), Some(dir.join("a.css")));
        assert_eq!(loose_path(&dir, "\\a.css"), Some(dir.join("a.css")));
        assert_eq!(loose_path(&dir, "/img/b.png"), Some(dir.join("img").join("b.png")));
        assert_eq!(loose_path(&dir, "img\\b.png"), Some(dir.join("img").join("b.png")));
        assert_eq!(loose_path(&dir, "missing.css"), None);
        assert_eq!(loose_path(&dir, ""), None);
        assert_eq!(loose_path(&dir, "/"), None);
        assert_eq!(loose_path(&dir, "img"), None, "目录不是资源");
        assert_eq!(loose_path(&dir, "d.mdd"), None, "词典文件不作为资源");
        assert_eq!(loose_path(&dir, "../secret.txt"), None);
        assert_eq!(loose_path(&dir, "img/../../secret.txt"), None);
        assert_eq!(loose_path(&dir, "C:\\Windows\\win.ini"), None);
        assert_eq!(loose_path(&dir, "a.css:stream"), None);

        std::fs::remove_dir_all(&root).unwrap();
    }
}
