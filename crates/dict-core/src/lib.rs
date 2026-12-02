//! 词典的统一抽象、本地词典实现、多词典并行查询与结果聚合。
//!
//! 本 crate 不依赖任何线程池或异步运行时:[`Library::query`] 用标准库的作用域线程
//! 并行查询各本词典,每本查完立即通过回调交出结果;界面层可以把整个调用放到
//! 自己的后台执行器里。

mod library;
mod local;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub use library::Library;
pub use local::{LocalDict, OpenError, Progress};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Index(#[from] index::Error),
    #[error("查询已取消")]
    Cancelled,
}

pub type Result<T> = std::result::Result<T, Error>;

/// 取消标记。新的输入到来时调用 [`CancelToken::cancel`],旧查询在下一个检查点退出。
#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
    pub(crate) fn check(&self) -> Result<()> {
        if self.is_cancelled() { Err(Error::Cancelled) } else { Ok(()) }
    }
}

/// 结果是怎么查到的。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Via {
    /// 词典里直接有这个词
    Direct,
    /// 词典里这个词只是跳转(`@@@LINK=`),内容来自跳转目标
    Link { from: String },
    /// 原词查不到,通过词形还原查到。界面据此显示"`from` 是 `to` 的变形"。
    Lemma { from: String, to: String, source: lemma::Source },
}

/// 一条词条的原始内容(MDX 里的 HTML 或文本,未经渲染处理)。
#[derive(Debug, Clone)]
pub struct Article {
    pub key: String,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct Found {
    /// 实际命中的词头(第一条词条的原始写法)
    pub headword: String,
    pub via: Via,
    pub articles: Vec<Article>,
}

#[derive(Debug)]
pub enum Outcome {
    Found(Found),
    NotFound,
    Failed(Error),
}

/// 一本词典的查询结果。`dict` 是该词典在 [`Library`] 里的位置(即用户设定的顺序)。
#[derive(Debug)]
pub struct DictResult {
    pub dict: usize,
    pub outcome: Outcome,
    pub elapsed: Duration,
}
