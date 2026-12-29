//! 第 9 阶段:侧栏的三个视图(候选 / 历史 / 生词本)、查词历史、生词本、星标、添加文件夹。
//! 设计见验收文档 D3、D4。界面操作和调试接口调用的是这里的同一组函数。

use std::cell::Cell;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Instant;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use render::theme::Selection;
use serde_json::{Value, json};

use crate::folder_scan::{FolderResult, MAX_ADD, RealFs, folder_notice, scan_folder};
use crate::history::{WordList, clean_word};
use crate::theme_ui::Look;
use crate::vocab::{Vocab, VocabError};
use crate::window::{MainWindow, ROW_HEIGHT, View};
use crate::wordlog;
use crate::words_db::{Cmd, Loaded};
use crate::window::UpdateMain as _;

/// 切换条的高度、标题行的高度(D3)
const SWITCH_HEIGHT: f32 = 32.;
const HEADER_HEIGHT: f32 = 24.;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SideView {
    Candidates,
    History,
    Vocab,
}

impl SideView {
    pub fn slug(self) -> &'static str {
        match self {
            Self::Candidates => "candidates",
            Self::History => "history",
            Self::Vocab => "vocab",
        }
    }

    pub fn from_slug(s: &str) -> Option<Self> {
        [Self::Candidates, Self::History, Self::Vocab].into_iter().find(|v| v.slug() == s)
    }
}

/// 侧栏的状态
pub(crate) struct Sidebar {
    pub view: SideView,
    /// 历史或生词本视图里选中的一项
    pub selected: Option<usize>,
    pub history_scroll: UniformListScrollHandle,
    pub vocab_scroll: UniformListScrollHandle,
    /// 生词本视图标题行展开的生词本列表(X2 的退路:在侧栏里原地展开)
    pub picker_open: bool,
    /// 上一帧画出的行数(W-14)
    pub rendered_rows: Rc<Cell<usize>>,
    /// 最近一次切换视图的耗时(到下一帧画完)
    pub switch_started: Option<Instant>,
    pub switch_ms: Rc<Cell<Option<f64>>>,
}

impl Default for Sidebar {
    fn default() -> Self {
        Self {
            view: SideView::Candidates,
            selected: None,
            history_scroll: UniformListScrollHandle::new(),
            vocab_scroll: UniformListScrollHandle::new(),
            picker_open: false,
            rendered_rows: Rc::new(Cell::new(0)),
            switch_started: None,
            switch_ms: Rc::new(Cell::new(None)),
        }
    }
}

/// 查词历史的运行状态(第 10 阶段起存在数据库里,见 words_db.rs)
#[derive(Default)]
pub(crate) struct SearchHistory {
    pub list: WordList,
    pub loaded: bool,
    /// 本次运行记入的次数
    pub records: u64,
    pub confirming: bool,
    /// 读完之前记入的(词, 时间);读完后合并到最前(H-09)
    early: Vec<(String, i64)>,
    pub record_us: Option<f64>,
}

/// 数据库的情况(调试状态的 `words_db`)
#[derive(Default)]
pub(crate) struct WordsDbInfo {
    pub loaded: bool,
    pub load_ms: Option<f64>,
    pub load_error: Option<String>,
    pub migration: crate::words_db::Migration,
}

#[derive(Default)]
pub(crate) struct FolderScan {
    pub running: bool,
    pub last: Option<FolderResult>,
}

/// 设置 · 生词本与历史里正在编辑的名称(新建或改名)
pub(crate) struct NameEdit {
    /// `None` 表示新建
    pub id: Option<u64>,
    pub input: Entity<gpui_kit::component::input::InputState>,
    pub error: Option<String>,
    _sub: Subscription,
}

pub(crate) fn vocab_error_text(e: &VocabError) -> String {
    match e {
        VocabError::Bad(m) | VocabError::Refused(m) => m.clone(),
        VocabError::NoSuchBook(id) => format!("没有编号为 {id} 的生词本"),
    }
}

impl MainWindow {
    // ---------------- 启动 ----------------

    /// 启动时:在数据库线程上打开 `words.db`、迁移旧的 TXT、读出全部(不拖慢启动,T-09)。
    pub(crate) fn start_words(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (tx, rx) = async_channel::unbounded::<()>();
        self.words_changed = Some(tx.clone());
        // 数据库每提交一次:刷新状态栏(写失败的提示)
        cx.spawn(async move |this, cx| {
            while rx.recv().await.is_ok() {
                while rx.try_recv().is_ok() {}
                if this.update(cx, |this, cx| this.refresh_status(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();

        let (ltx, lrx) = async_channel::bounded::<Loaded>(1);
        let today = crate::words_db::local_date(wordlog::now_ms(), ::platform::time::utc_offset_ms());
        let (rtx, rrx) = async_channel::unbounded::<crate::words_db::Reloaded>();
        let init = crate::sync_ui::sync_init();
        let db = crate::words_db::start(settings::dirs().config.clone(), today, crate::words_db::FailAt::Never, init, ltx, tx, rtx);
        // 别人的操作改变了数据:换上重新读出的列表
        cx.spawn(async move |this, cx| {
            while let Ok(r) = rrx.recv().await {
                if this.update(cx, |this, cx| this.words_reloaded(r, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        self.words_db = Some(db.clone());
        // 正常退出:把没写的写完、合并 WAL,不留 -wal、-shm(W-34)
        let sync_slot = self.sync_ui.handle.clone();
        let sub = cx.on_app_quit(move |_, _| {
            // 先停同步(有待上传的最多再推一次),再关数据库
            if let Some(h) = sync_slot.lock().ok().and_then(|mut s| s.take()) {
                h.quit();
            }
            db.close(std::time::Duration::from_secs(2));
            async {}
        });
        self.debug_subscriptions.push(sub);
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(l) = lrx.recv().await {
                let _ = this.update_in(cx, |this, window, cx| this.words_loaded(l, window, cx));
            }
        })
        .detach();
    }

    fn words_loaded(&mut self, l: Loaded, window: &mut Window, cx: &mut Context<Self>) {
        let ok = l.load_error.is_none();
        let db = if ok { self.words_db.clone() } else { None };
        // 历史:读出来的,再把读的时候已经记入的合并到最前
        let h = &mut self.search_history;
        h.loaded = true;
        let early = std::mem::take(&mut h.early);
        let mut list = l.snapshot.history_list();
        for (w, at) in &early {
            list.put_front(w, *at);
        }
        h.list = list;
        self.counts.set_loaded(l.snapshot.counts.clone());
        self.set_sentences(crate::sentences::Sentences::from_snapshot(&l.snapshot, db.clone()));
        self.vocab = crate::vocab::Vocab::from_snapshot(&l.snapshot, db);
        if !ok {
            // 打不开:本次只在内存里,不再给数据库线程发命令(R-09)
            self.words_db = None;
        }
        self.words_db_info = WordsDbInfo { loaded: true, load_ms: Some(l.load_ms), load_error: l.load_error, migration: l.migration };
        if ok {
            self.start_sync(window, cx);
        }
        self.refresh_status(cx);
        self.notify_popups(cx);
        cx.notify();
    }

    /// 别的电脑的改动到了(12.4):换上重新读出的列表,再重做还没执行的本机命令
    fn words_reloaded(&mut self, r: crate::words_db::Reloaded, cx: &mut Context<Self>) {
        let Some(db) = self.words_db.clone() else { return };
        let mut snap = r.snapshot;
        crate::words_db::replay_pending(&mut snap, &db.unexecuted_after(r.upto));
        if r.changed.history {
            self.search_history.list = snap.history_list();
            if self.sidebar.view == SideView::History
                && self.sidebar.selected.is_some_and(|s| s >= self.search_history.list.len())
            {
                self.sidebar.selected = None;
            }
        }
        if r.changed.history || r.changed.counts {
            self.counts.set_loaded(snap.counts.clone());
        }
        if r.changed.books {
            self.vocab = crate::vocab::Vocab::from_snapshot(&snap, Some(db.clone()));
        }
        if r.changed.sentences {
            self.set_sentences(crate::sentences::Sentences::from_snapshot(&snap, Some(db)));
        }
        self.after_vocab_change(cx);
    }

    /// 状态栏里与历史、生词本有关的提示
    pub(crate) fn words_notices(&self) -> Vec<String> {
        let mut out = Vec::new();
        let info = &self.words_db_info;
        if info.load_error.is_some() {
            out.push("查词记录数据库打不开,本次的改动不会保存".to_string());
        }
        if let Some(e) = &info.migration.error {
            out.push(format!("旧的查词记录:{e}"));
        }
        if !info.migration.skipped.is_empty() {
            out.push(format!("有 {} 个旧文件没有迁移(版本不认识或读不出来),留在原处", info.migration.skipped.len()));
        }
        if let Some(e) = self.words_db.as_ref().and_then(|d| d.status().last_write_error) {
            out.push(format!("查词记录没有保存:{e}"));
        }
        out
    }

    // ---------------- 查词历史 ----------------

    /// 记入查词历史和查询次数(A-12、A-13;第 10 阶段 A-32)。由 `start_lookup` 在用户主动查词时调用。
    pub(crate) fn record_search(&mut self, word: &str, cx: &mut Context<Self>) {
        let Some(word) = clean_word(word) else { return };
        let start = Instant::now();
        let at = wordlog::now_ms();
        let h = &mut self.search_history;
        h.list.put_front(&word, at);
        h.records += 1;
        if !h.loaded {
            h.early.push((word.clone(), at));
        }
        if let Some(db) = &self.words_db {
            db.send(Cmd::HistoryPut { word: word.clone(), at_ms: at });
        }
        self.bump_count(&word, at);
        self.search_history.record_us = Some(start.elapsed().as_secs_f64() * 1e6);
        // 历史视图打开时,选中的仍是原来那个词(A-14)
        if self.sidebar.view == SideView::History
            && let Some(sel) = self.sidebar.selected
        {
            let n = self.search_history.list.len();
            self.sidebar.selected = Some((sel + 1).min(n.saturating_sub(1)));
        }
        cx.notify();
    }

    /// 次数加一(60 秒规则在 `Counts` 里)
    pub(crate) fn bump_count(&mut self, word: &str, at: i64) {
        if let Some(key) = self.counts.bump(word, at)
            && let Some(db) = &self.words_db
        {
            db.send(Cmd::CountBump { key, at_ms: at });
        }
    }

    /// 经词形还原查到时,原形也算一次(A-34)。`word` 是查的词,`lemma` 是星标收藏的词。
    pub(crate) fn count_lemma(&mut self, word: &str, lemma: &str, cx: &mut Context<Self>) {
        if crate::history::key_of(word.trim()) != crate::history::key_of(lemma) {
            self.bump_count(lemma, wordlog::now_ms());
            cx.notify();
        }
    }

    /// 清空历史:`ask` 出确认行,`confirm` 清空(查询次数一起清零,R-04),`cancel` 收起(D4)。
    pub(crate) fn history_clear(&mut self, step: &str, cx: &mut Context<Self>) -> Result<(), String> {
        let h = &mut self.search_history;
        match step {
            "ask" => {
                if h.list.is_empty() {
                    return Err("没有查词历史".into());
                }
                h.confirming = true;
            }
            "cancel" => h.confirming = false,
            "confirm" => {
                if !h.confirming {
                    return Err("还没有确认".into());
                }
                h.confirming = false;
                h.list.clear();
                h.early.clear();
                self.counts.clear();
                if let Some(db) = &self.words_db {
                    db.send(Cmd::HistoryClear);
                }
                if self.sidebar.view == SideView::History {
                    self.sidebar.selected = None;
                }
                self.notify_popups(cx);
            }
            other => return Err(format!("step 应为 ask、confirm 或 cancel,而不是 {other}")),
        }
        cx.notify();
        Ok(())
    }

    // ---------------- 侧栏视图 ----------------

    pub(crate) fn set_side_view(&mut self, view: SideView, cx: &mut Context<Self>) {
        if self.sidebar.view != view {
            self.sidebar.switch_started = Some(Instant::now());
        }
        self.sidebar.view = view;
        self.sidebar.selected = None;
        self.sidebar.picker_open = false;
        // 切到历史或生词本时回到最上面(A-14)
        match view {
            SideView::History => self.sidebar.history_scroll.scroll_to_item(0, ScrollStrategy::Top),
            SideView::Vocab => self.sidebar.vocab_scroll.scroll_to_item(0, ScrollStrategy::Top),
            SideView::Candidates => {}
        }
        cx.notify();
    }

    /// 当前视图(历史或生词本)第 `i` 项的词
    fn side_word(&self, view: SideView, i: usize) -> Option<String> {
        match view {
            SideView::History => self.search_history.list.get(i).map(|e| e.word.clone()),
            SideView::Vocab => self.vocab.current_book()?.words.get(i).map(|e| e.word.clone()),
            SideView::Candidates => None,
        }
    }

    pub(crate) fn side_len(&self, view: SideView) -> usize {
        match view {
            SideView::History => self.search_history.list.len(),
            SideView::Vocab => self.vocab.current_book().map_or(0, |b| b.words.len()),
            SideView::Candidates => self.nav.candidates().len(),
        }
    }

    /// 历史或生词本视图里的一行:`click` 为真时查它(记入后退 / 前进,不改查词历史),
    /// 否则与方向键浏览相同(不记入任何记录)。
    pub(crate) fn side_select(&mut self, view: SideView, i: usize, click: bool, window: &mut Window, cx: &mut Context<Self>) -> Option<u64> {
        let word = self.side_word(view, i)?;
        self.sidebar.selected = Some(i);
        match view {
            SideView::History => self.sidebar.history_scroll.scroll_to_item(i, ScrollStrategy::Nearest),
            SideView::Vocab => self.sidebar.vocab_scroll.scroll_to_item(i, ScrollStrategy::Nearest),
            SideView::Candidates => {}
        }
        let l = if click { self.nav.revisit(&word) } else { self.nav.lookup(&word, false) }?;
        self.start_lookup(l, window, cx);
        Some(self.last_started)
    }

    /// 方向键:候选视图交给原来的逻辑,其余视图在自己的列表里移动
    pub(crate) fn side_move(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let view = self.sidebar.view;
        if view == SideView::Candidates {
            self.move_selection(delta, window, cx);
            return;
        }
        let n = self.side_len(view);
        if n == 0 {
            return;
        }
        let next = self.sidebar.selected.map_or(0, |s| (s as isize + delta).clamp(0, n as isize - 1) as usize);
        self.side_select(view, next, false, window, cx);
    }

    /// 回车:历史或生词本视图里有选中项时查它(不改查词历史);否则返回假,照常处理
    pub(crate) fn side_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let view = self.sidebar.view;
        if view == SideView::Candidates {
            return false;
        }
        match self.sidebar.selected {
            Some(i) => self.side_select(view, i, true, window, cx).is_some(),
            None => false,
        }
    }

    // ---------------- 生词本 ----------------

    /// 当前词能收藏的词;没有时(提示页、翻译)为 `None`
    pub(crate) fn star_state(&self) -> Value {
        star_json(&self.vocab, self.star.as_deref())
    }

    /// 星标:把 `word` 加入(`on`)或移出当前生词本。
    pub(crate) fn vocab_set(&mut self, word: &str, on: bool, cx: &mut Context<Self>) -> Result<bool, VocabError> {
        let start = Instant::now();
        let r = self.vocab.set_current_word(word, on);
        self.vocab_star_us = Some(start.elapsed().as_secs_f64() * 1e6);
        self.after_vocab_change(cx);
        r
    }

    /// 主窗口的星标(按钮和 Ctrl+D)
    pub(crate) fn toggle_star(&mut self, cx: &mut Context<Self>) -> Result<(), VocabError> {
        let Some(word) = self.star.clone() else {
            return Err(VocabError::Refused("没有可收藏的词".into()));
        };
        let on = !self.vocab.contains(&word);
        self.vocab_set(&word, on, cx).map(|_| ())
    }

    pub(crate) fn after_vocab_change(&mut self, cx: &mut Context<Self>) {
        self.vocab_page.mark_dirty();
        if self.sidebar.view == SideView::Vocab {
            let n = self.side_len(SideView::Vocab);
            if self.sidebar.selected.is_some_and(|s| s >= n) {
                self.sidebar.selected = None;
            }
        }
        self.refresh_status(cx);
        self.notify_popups(cx);
        cx.notify();
    }

    /// 已显示的取词框跟着更新星标的状态(放到下一轮:取词框可能正在更新中)
    pub(crate) fn notify_popups(&self, cx: &mut Context<Self>) {
        let views: Vec<_> = self.popups.iter().map(|p| p.view.clone()).collect();
        let main = cx.entity();
        cx.defer(move |cx| {
            main.update(cx, |m, cx| {
                for v in &views {
                    m.push_star_info(v, cx);
                }
            });
        });
    }

    /// 某个词在星标上的状态
    pub(crate) fn star_info(&self, word: &str) -> crate::popup::StarInfo {
        crate::popup::StarInfo {
            on: self.vocab.contains(word),
            usable: self.vocab.usable(),
            book: self.vocab.current_book().map_or(String::new(), |b| b.meta.name.clone()),
            count: self.counts.get(word),
        }
    }

    /// 把星标的状态推给一个取词框(取词框画面时不读主窗口,见 `Popup::render_star`)
    pub(crate) fn push_star_info(&self, popup: &Entity<crate::popup::Popup>, cx: &mut Context<Self>) {
        let p = popup.read(cx);
        let info = match p.sentence() {
            Some(s) => Some(crate::popup::StarInfo {
                on: self.sentences.contains(s),
                usable: self.sentences.loaded,
                ..Default::default()
            }),
            None => p.star.as_deref().map(|w| self.star_info(w)),
        };
        popup.update(cx, |p, cx| p.set_star_info(info, cx));
    }

    pub(crate) fn vocab_set_current(&mut self, id: u64, cx: &mut Context<Self>) -> Result<(), VocabError> {
        self.vocab.set_current(id)?;
        self.sidebar.selected = None;
        self.sidebar.picker_open = false;
        self.sidebar.vocab_scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.after_vocab_change(cx);
        Ok(())
    }

    pub(crate) fn vocab_create(&mut self, name: &str, cx: &mut Context<Self>) -> Result<u64, VocabError> {
        let id = self.vocab.create(name)?;
        self.after_vocab_change(cx);
        Ok(id)
    }

    pub(crate) fn vocab_rename(&mut self, id: u64, name: &str, cx: &mut Context<Self>) -> Result<(), VocabError> {
        self.vocab.rename(id, name)?;
        self.after_vocab_change(cx);
        Ok(())
    }

    /// 删除:`ask` 出确认行,`confirm` 删除,`cancel` 收起
    pub(crate) fn vocab_delete(&mut self, id: u64, step: &str, cx: &mut Context<Self>) -> Result<(), VocabError> {
        let count = self.vocab.book(id).ok_or(VocabError::NoSuchBook(id))?.words.len();
        match step {
            "ask" => {
                if !self.vocab.can_delete() {
                    return Err(VocabError::Refused("只剩一个生词本,不能删除".into()));
                }
                self.vocab_confirming = Some((id, count));
            }
            "cancel" => self.vocab_confirming = None,
            "confirm" => {
                if self.vocab_confirming.map(|c| c.0) != Some(id) {
                    return Err(VocabError::Refused("还没有确认".into()));
                }
                self.vocab_confirming = None;
                self.vocab.delete(id)?;
            }
            other => return Err(VocabError::Bad(format!("step 应为 ask、confirm 或 cancel,而不是 {other}"))),
        }
        self.after_vocab_change(cx);
        Ok(())
    }

    pub(crate) fn vocab_remove(&mut self, word: &str, id: Option<u64>, cx: &mut Context<Self>) -> Result<bool, VocabError> {
        let id = id.unwrap_or(self.vocab.current);
        let r = self.vocab.set_word(id, word, false);
        self.after_vocab_change(cx);
        r
    }

    /// 导出到 `path`(后台写)
    pub(crate) fn vocab_export_to(&mut self, id: u64, path: PathBuf, cx: &mut Context<Self>) -> Result<(), VocabError> {
        let text = self.vocab.export(id)?;
        let task = cx.background_spawn(async move {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::write(&path, text)
        });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |this, cx| {
                this.vocab_export_result = Some(r.map_err(|e| wordlog::io_text(&e)));
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    /// 设置页的"导出":保存对话框
    pub(crate) fn vocab_export_dialog(&mut self, id: u64, cx: &mut Context<Self>) {
        let name = self.vocab.book(id).map_or("生词本".to_string(), |b| b.meta.name.clone());
        let dir = std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("Documents")).unwrap_or_default();
        let picked = cx.prompt_for_new_path(&dir, Some(&format!("{name}.txt")));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = picked.await else { return };
            let _ = this.update(cx, |this, cx| this.vocab_export_to(id, path, cx));
        })
        .detach();
    }

    /// 开始新建或改名(设置页里出现一行输入框)
    fn begin_name_edit(&mut self, id: Option<u64>, window: &mut Window, cx: &mut Context<Self>) {
        let initial = match id {
            Some(id) => self.vocab.book(id).map(|b| b.meta.name.clone()).unwrap_or_default(),
            None => self.vocab.suggested_name(),
        };
        let input = cx.new(|cx| gpui_kit::component::input::InputState::new(window, cx).default_value(initial));
        let sub = cx.subscribe_in(&input, window, |this, _, e: &gpui_kit::component::input::InputEvent, _, cx| {
            if let gpui_kit::component::input::InputEvent::PressEnter { .. } = e {
                this.commit_name_edit(cx);
            }
        });
        input.update(cx, |s, cx| {
            s.focus(window, cx);
            s.select_all(window, cx);
        });
        self.name_edit = Some(NameEdit { id, input, error: None, _sub: sub });
        cx.notify();
    }

    fn commit_name_edit(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = &self.name_edit else { return };
        let name = edit.input.read(cx).value().to_string();
        let r = match edit.id {
            Some(id) => self.vocab_rename(id, &name, cx),
            None => self.vocab_create(&name, cx).map(|_| ()),
        };
        match r {
            Ok(()) => self.name_edit = None,
            Err(e) => {
                if let Some(edit) = &mut self.name_edit {
                    edit.error = Some(vocab_error_text(&e));
                }
            }
        }
        cx.notify();
    }

    // ---------------- 添加文件夹 ----------------

    /// 弹出文件夹选择框(F-10:一次一个)
    pub(crate) fn pick_dict_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.folder_scan.running {
            return;
        }
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("添加文件夹".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let _ = this.update_main(cx, |this, window, cx| this.add_dict_folder(path, window, cx));
        })
        .detach();
    }

    /// 选完文件夹之后的处理(调试接口的 `add_dict_folder` 也走这里):后台扫描,回来后添加。
    /// 扫描中再调用返回假。
    pub(crate) fn add_dict_folder(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.folder_scan.running {
            return false;
        }
        self.folder_scan.running = true;
        self.settings_info.add_notice = Some("正在查找文件夹里的词典…".into());
        self.refresh_status(cx);
        let root = path.clone();
        let task = cx.background_spawn(async move {
            let start = Instant::now();
            let r = scan_folder(&RealFs, &root);
            (r, start.elapsed().as_secs_f64() * 1000.)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (r, ms) = task.await;
            let _ = this.update_main(cx, |this, window, cx| {
                this.folder_scan.running = false;
                let mut res = FolderResult { path, ms, ..Default::default() };
                match r {
                    Err(e) => res.error = Some(e),
                    Ok(scan) => {
                        res.found = scan.found.len();
                        res.unreadable = scan.unreadable;
                        res.links = scan.links;
                        res.truncated = scan.truncated;
                        let existing: Vec<&std::path::Path> = this.slots.iter().map(|s| s.path.as_path()).collect();
                        let (new, skipped) =
                            crate::manager::filter_new_paths(&existing, scan.found, crate::manager::file_fingerprint);
                        res.already = skipped.same_path;
                        res.same_content = skipped.same_content;
                        if new.len() > MAX_ADD {
                            res.too_many = true;
                        } else {
                            res.added = new.len();
                            this.insert_dicts(new, window, cx);
                        }
                    }
                }
                this.settings_info.add_notice = Some(folder_notice(&res));
                this.folder_scan.last = Some(res);
                this.refresh_status(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
        true
    }

    // ---------------- 界面 ----------------

    /// 切换条(D3)
    pub(crate) fn render_side_switch(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let current = self.sidebar.view;
        let seg = |view: SideView, icon: Lucide, label: &'static str| {
            let on = view == current;
            h_flex()
                .id(("side-view", view as usize))
                .flex_1()
                .h_full()
                .justify_center()
                .items_center()
                .gap_1()
                .rounded(look.radius)
                // 字号从 xs 调到 sm(A-06,2026-11-19 用户觉得偏小)
                .text_sm()
                .cursor_pointer()
                .when_else(
                    on,
                    |el| el.bg(look.accent_soft).text_color(look.accent).font_weight(FontWeight::MEDIUM),
                    |el| el.text_color(look.shell_muted).hover(|s| s.bg(look.hover)),
                )
                .child(Icon::new(icon).small())
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| this.set_side_view(view, cx)))
        };
        h_flex()
            .h(px(SWITCH_HEIGHT))
            .mx_2()
            .mb_1()
            .gap_0p5()
            .flex_shrink_0()
            .child(seg(SideView::Candidates, Lucide::List, "候选"))
            .child(seg(SideView::History, Lucide::Clock, "历史"))
            .child(seg(SideView::Vocab, Lucide::Star, "生词本"))
    }

    /// 标题行的文字(候选视图没有)
    pub(crate) fn side_header(&self) -> Option<String> {
        match self.sidebar.view {
            SideView::Candidates => None,
            SideView::History if !self.search_history.loaded => Some("正在读取查词历史…".into()),
            SideView::History => Some(format!("查词历史 · 共 {} 条", self.search_history.list.len())),
            SideView::Vocab if !self.vocab.loaded => Some("正在读取生词本…".into()),
            SideView::Vocab => {
                let b = self.vocab.current_book()?;
                Some(format!("{} · {} 个词", b.meta.name, b.words.len()))
            }
        }
    }

    /// 空状态的两行
    pub(crate) fn side_empty(&self) -> Option<(&'static str, &'static str)> {
        match self.sidebar.view {
            SideView::History if self.search_history.loaded && self.search_history.list.is_empty() => {
                Some(("还没有查词历史", "回车或点击候选词查过的词会记在这里"))
            }
            SideView::Vocab if self.vocab.loaded && self.side_len(SideView::Vocab) == 0 => {
                Some(("这个生词本还是空的", "查词时点标签栏右边的星标(Ctrl+D)加入"))
            }
            _ => None,
        }
    }

    /// 历史或生词本视图的标题行和列表
    pub(crate) fn render_side_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let look = self.look.clone();
        let view = self.sidebar.view;
        let header: AnyElement = match view {
            SideView::Vocab if self.vocab.loaded => self.render_vocab_picker(cx).into_any_element(),
            _ => div()
                .h(px(HEADER_HEIGHT))
                .px_3()
                .flex_shrink_0()
                .flex()
                .items_center()
                .text_xs()
                .text_color(look.shell_muted)
                .children(self.side_header())
                .into_any_element(),
        };
        let body: AnyElement = if let Some((a, b)) = self.side_empty() {
            v_flex()
                .flex_1()
                .justify_center()
                .items_center()
                .gap_1()
                .px_4()
                .child(div().text_sm().text_color(look.shell_text).child(a))
                .child(div().text_xs().text_color(look.shell_muted).text_center().child(b))
                .into_any_element()
        } else {
            let count = self.side_len(view);
            let rows_look = look.clone();
            let counter = self.sidebar.rendered_rows.clone();
            let (id, scroll) = match view {
                SideView::Vocab => ("vocab-list", &self.sidebar.vocab_scroll),
                _ => ("history-list", &self.sidebar.history_scroll),
            };
            // 列表上叠一条滚动条(R-05:10 万条历史时看不出位置、也没法拖)
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(
                    uniform_list(
                        id,
                        count,
                        cx.processor(move |this, range: Range<usize>, _window, cx| {
                            counter.set(range.len());
                            range.map(|i| this.render_side_row(view, i, &rows_look, cx).into_any_element()).collect::<Vec<_>>()
                        }),
                    )
                    .track_scroll(scroll)
                    .size_full()
                    // 右边多留一点,滚动条不压在行上
                    .pl_2()
                    .pr_3(),
                )
                .child(gpui_kit::component::scroll::Scrollbar::vertical(scroll))
                .into_any_element()
        };
        // 行要撑满侧栏宽度,悬停和选中的底色才铺满整行(B-06)
        v_flex().flex_1().min_h_0().w_full().child(header).child(body).into_any_element()
    }

    /// 生词本视图的标题行:当前生词本的名称和词数,点开在原地列出全部生词本(X2 的退路)
    fn render_vocab_picker(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let open = self.sidebar.picker_open;
        let (name, count) = self.vocab.current_book().map_or((String::new(), 0), |b| (b.meta.name.clone(), b.words.len()));
        let mut col = v_flex().flex_shrink_0().px_2().child(
            h_flex().w_full().items_center().gap_0p5().child(
            h_flex()
                .id("vocab-picker")
                .flex_1()
                .min_w_0()
                .h(px(HEADER_HEIGHT))
                .px_1()
                .gap_1()
                .items_center()
                .rounded(look.radius)
                .cursor_pointer()
                .hover(|s| s.bg(look.hover))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.sidebar.picker_open = !this.sidebar.picker_open;
                    cx.notify();
                }))
                .child(Icon::new(Lucide::BookMarked).xsmall().text_color(look.accent))
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(look.shell_text)
                        .child(name),
                )
                .child(div().flex_shrink_0().text_xs().text_color(look.shell_muted).child(format!(" · {count} 个词")))
                .child(Icon::new(Lucide::ChevronDown).xsmall().text_color(look.shell_muted)),
            )
            // 进入生词本页(第 10 阶段 W-24)
            .child(
                Button::new("open-vocab-page")
                    .ghost()
                    .xsmall()
                    .icon(Icon::new(Lucide::BookOpen))
                    .tooltip("打开生词本页")
                    .on_click(cx.listener(|this, _, window, cx| this.open_vocab_page(window, cx))),
            ),
        );
        if open {
            let current = self.vocab.current;
            let mut menu = v_flex().py_1().mb_1().rounded(look.radius).border_1().border_color(look.shell_line);
            for (i, b) in self.vocab.books.iter().enumerate() {
                let id = b.meta.id;
                menu = menu.child(
                    h_flex()
                        .id(("vocab-pick", i))
                        .h(px(ROW_HEIGHT - 4.))
                        .px_2()
                        .gap_1()
                        .items_center()
                        .text_xs()
                        .cursor_pointer()
                        .hover(|s| s.bg(look.hover))
                        .child(div().w(px(14.)).when(id == current, |el| el.child(Icon::new(Lucide::Check).xsmall().text_color(look.accent))))
                        .child(div().flex_1().overflow_hidden().text_ellipsis().whitespace_nowrap().child(b.meta.name.clone()))
                        .child(div().text_color(look.shell_muted).child(b.words.len().to_string()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let _ = this.vocab_set_current(id, cx);
                        })),
                );
            }
            menu = menu.child(
                div()
                    .id("vocab-manage")
                    .h(px(ROW_HEIGHT - 4.))
                    .px_2()
                    .flex()
                    .items_center()
                    .text_xs()
                    .text_color(look.shell_muted)
                    .cursor_pointer()
                    .hover(|s| s.bg(look.hover).text_color(look.shell_text))
                    .child("管理生词本…")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.sidebar.picker_open = false;
                        this.set_view(View::Settings(crate::settings_page::SettingsTab::Words), window, cx);
                    })),
            );
            col = col.child(menu);
        }
        col
    }

    fn render_side_row(&self, view: SideView, i: usize, look: &Look, cx: &mut Context<Self>) -> impl IntoElement {
        let word = match view {
            SideView::History => self.search_history.list.get(i).map(|e| e.word.clone()),
            _ => self.vocab.current_book().and_then(|b| b.words.get(i)).map(|e| e.word.clone()),
        }
        .unwrap_or_default();
        let selected = self.sidebar.selected == Some(i);
        let style = look.theme.shape.selection;
        let group: SharedString = format!("side-row-{i}").into();
        let mut row = h_flex()
            .id(("side-row", i))
            .group(group.clone())
            .w_full()
            .h(px(ROW_HEIGHT))
            .px_2()
            .gap_2()
            .items_center()
            .rounded(look.radius)
            .text_sm()
            .text_color(if selected { look.shell_text } else { look.shell_muted })
            .cursor_pointer()
            .hover(|s| s.bg(look.hover))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.side_select(view, i, true, window, cx);
            }));
        if selected {
            row = match style {
                Selection::Fill => row.rounded(px(0.)).bg(look.accent).text_color(look.accent_on),
                Selection::SoftPill | Selection::Dot => row.bg(look.accent_soft).text_color(look.accent),
                Selection::SolidPill => row.rounded_full().bg(look.accent).text_color(look.accent_on).font_weight(FontWeight::BOLD),
                Selection::BoldTrailingDot => row.font_weight(FontWeight::BOLD),
            };
        }
        // 行首图标:历史是时钟(灰),生词本是星(强调色)
        let (icon, icon_color) = match view {
            SideView::History => (Lucide::Clock, look.shell_muted),
            _ => (Lucide::Star, look.accent),
        };
        row = row
            .child(Icon::new(icon).size(px(12.)).text_color(if selected && style == Selection::Fill { look.accent_on } else { icon_color }))
            .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(word.clone()));
        match view {
            // 历史不显示时间,时间只用来排序(A-06,2026-11-19 用户要求)
            SideView::History => row,
            _ => row.child(
                div().flex_shrink_0().invisible().group_hover(group, |s| s.visible()).child(
                    Button::new(("vocab-remove", i))
                        .ghost()
                        .xsmall()
                        .icon(Icon::new(Lucide::X))
                        .tooltip("从生词本移除")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            let _ = this.vocab_remove(&word, None, cx);
                        })),
                ),
            ),
        }
    }

    /// 标签栏右端的星标(D4)
    pub(crate) fn render_star(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let word = self.star.clone()?;
        let look = &self.look;
        let on = self.vocab.contains(&word);
        let name = self.vocab.current_book().map_or(String::new(), |b| b.meta.name.clone());
        let key = crate::shortcut_page::star_key_hint();
        let tip = if on { format!("从「{name}」移除{key}") } else { format!("加入「{name}」{key}") };
        let cell = self.star_bounds.clone();
        // 星标左边的查询次数(第 10 阶段 D7)
        let count = self.count_text();
        Some(
            h_flex()
                .flex_shrink_0()
                .items_center()
                .when_some(count, |el, t| {
                    el.child(div().pl_2().text_xs().text_color(look.shell_muted).whitespace_nowrap().child(t))
                })
                .child(
            div().flex_shrink_0().pl_1().on_children_prepainted(move |b, _, _| cell.set(b.first().copied())).child(
                Button::new("star")
                    // 标准大小(32px,标签行高 36px)。原来是 small,150% 缩放下仍嫌小(A-07)
                    .icon(Icon::new(if on { Lucide::StarFill } else { Lucide::Star }))
                    .when_else(on, |b| b.primary(), |b| b.outline())
                    // 没收藏时也用强调色,和标签区分开、一眼找得到(A-07)
                    .when(!on, |b| b.text_color(look.accent))
                    .disabled(!self.vocab.usable())
                    // 提示往左弹:往下会伸进词条区,被 WebView2 的原生窗口挡住(B-05)
                    .tooltip_placement(gpui_kit::component::Placement::Left)
                    .tooltip(tip)
                    .on_click(cx.listener(|this, _, _, cx| {
                        let _ = this.toggle_star(cx);
                    })),
            ),
                ),
        )
    }

    /// 主窗口顶部的次数文字(A-35):星标会收藏的那个词的次数
    pub(crate) fn count_text(&self) -> Option<String> {
        let star = self.star.as_deref()?;
        let query = self.nav.current().unwrap_or(star);
        crate::counts::count_text(star, query, self.counts.get(star))
    }

    // ---------------- 设置 · 生词本与历史 ----------------

    pub(crate) fn render_words_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let danger = crate::theme_ui::hsla(render::theme::Rgb(0xD83A2E));
        let mut books = v_flex().rounded(look.radius).border(look.line).border_color(look.paper_line);
        for (i, b) in self.vocab.books.iter().enumerate() {
            let id = b.meta.id;
            let current = id == self.vocab.current;
            let editing = self.name_edit.as_ref().filter(|e| e.id == Some(id));
            let mut row = h_flex()
                .id(("book-row", i))
                .px_3()
                .py_2()
                .gap_3()
                .items_center()
                .when(i > 0, |el| el.border_t(look.line).border_color(look.paper_line))
                .child(
                    div()
                        .id(("book-current", i))
                        .size(px(14.))
                        .flex_shrink_0()
                        .rounded_full()
                        .border(px(if current { 4. } else { 1.5 }))
                        .border_color(if current { look.accent } else { look.paper_muted })
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let _ = this.vocab_set_current(id, cx);
                        })),
                );
            row = match editing {
                Some(edit) => row.child(
                    v_flex()
                        .flex_1()
                        .gap_1()
                        .child(gpui_kit::component::input::Input::new(&edit.input).small())
                        .when_some(edit.error.clone(), |el, e| el.child(div().text_xs().text_color(danger).child(e))),
                ),
                None => row.child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .text_sm()
                        .child(div().font_weight(FontWeight::MEDIUM).overflow_hidden().text_ellipsis().whitespace_nowrap().child(b.meta.name.clone()))
                        .child(div().text_color(look.paper_muted).child(format!(" · {} 个词", b.words.len()))),
                ),
            };
            row = if editing.is_some() {
                row.child(Button::new(("book-save", i)).small().primary().label("保存").on_click(cx.listener(|this, _, _, cx| this.commit_name_edit(cx))))
                    .child(Button::new(("book-cancel", i)).small().ghost().label("取消").on_click(cx.listener(|this, _, _, cx| {
                        this.name_edit = None;
                        cx.notify();
                    })))
            } else {
                row.child(Button::new(("book-rename", i)).small().ghost().label("改名").on_click(cx.listener(move |this, _, window, cx| {
                    this.begin_name_edit(Some(id), window, cx)
                })))
                .child(Button::new(("book-open", i)).small().ghost().label("打开").on_click(cx.listener(move |this, _, window, cx| {
                    this.open_vocab_book(id, window, cx)
                })))
                .child(Button::new(("book-export", i)).small().ghost().label("导出").on_click(cx.listener(move |this, _, _, cx| {
                    this.vocab_export_dialog(id, cx)
                })))
                .child(
                    Button::new(("book-delete", i))
                        .small()
                        .ghost()
                        .label("删除")
                        .disabled(!self.vocab.can_delete())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let _ = this.vocab_delete(id, "ask", cx);
                        })),
                )
            };
            books = books.child(row);
            if let Some((cid, n)) = self.vocab_confirming
                && cid == id
            {
                books = books.child(confirm_row(
                    look,
                    format!("删除「{}」连同其中 {n} 个词?删除后不能恢复。", b.meta.name),
                    "删除",
                    ("book-del-yes", i),
                    ("book-del-no", i),
                    cx.listener(move |this, _, _, cx| {
                        let _ = this.vocab_delete(id, "confirm", cx);
                    }),
                    cx.listener(move |this, _, _, cx| {
                        let _ = this.vocab_delete(id, "cancel", cx);
                    }),
                ));
            }
        }
        // 新建:直接出现一行输入框
        if let Some(edit) = self.name_edit.as_ref().filter(|e| e.id.is_none()) {
            books = books.child(
                h_flex()
                    .px_3()
                    .py_2()
                    .gap_3()
                    .items_center()
                    .border_t(look.line)
                    .border_color(look.paper_line)
                    .child(
                        v_flex()
                            .flex_1()
                            .gap_1()
                            .child(gpui_kit::component::input::Input::new(&edit.input).small())
                            .when_some(edit.error.clone(), |el, e| el.child(div().text_xs().text_color(danger).child(e))),
                    )
                    .child(Button::new("book-create-save").small().primary().label("新建").on_click(cx.listener(|this, _, _, cx| this.commit_name_edit(cx))))
                    .child(Button::new("book-create-cancel").small().ghost().label("取消").on_click(cx.listener(|this, _, _, cx| {
                        this.name_edit = None;
                        cx.notify();
                    }))),
            );
        }
        let export_note = self.vocab_export_result.as_ref().map(|r| match r {
            Ok(()) => ("已导出".to_string(), look.paper_muted),
            Err(e) => (format!("导出失败:{e}"), danger),
        });

        let h = &self.search_history;
        let count = h.list.len();
        let mut history = v_flex()
            .gap_2()
            .child(div().text_sm().text_color(look.paper_muted).child(format!(
                "共 {count} 条,保存在 {}",
                settings::dirs().history().display()
            )))
            .child(
                h_flex().child(
                    Button::new("history-clear")
                        .small()
                        .danger()
                        .label("清空历史")
                        .disabled(count == 0)
                        .on_click(cx.listener(|this, _, _, cx| {
                            let _ = this.history_clear("ask", cx);
                        })),
                ),
            );
        if h.confirming {
            history = history.child(confirm_row(
                look,
                format!("清空全部 {count} 条查词历史?清空后不能恢复。"),
                "清空",
                ("history-clear-yes", 0),
                ("history-clear-no", 0),
                cx.listener(|this, _, _, cx| {
                    let _ = this.history_clear("confirm", cx);
                }),
                cx.listener(|this, _, _, cx| {
                    let _ = this.history_clear("cancel", cx);
                }),
            ));
        }

        v_flex()
            .gap_3()
            .child(self.render_sync_hint(cx))
            .child(div().text_base().font_weight(FontWeight::SEMIBOLD).child("生词本"))
            .child(div().text_sm().text_color(look.paper_muted).child(
                "查词时点标签栏右边的星标(Ctrl+D),把词加入当前生词本;左边的圆圈选择当前生词本。",
            ))
            .child(books)
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(Button::new("book-create").small().label("新建生词本").on_click(cx.listener(|this, _, window, cx| {
                        this.begin_name_edit(None, window, cx)
                    })))
                    .when_some(export_note, |el, (t, c)| el.child(div().text_xs().text_color(c).child(t))),
            )
            .child(crate::theme_ui::rule(look))
            .child(div().text_base().font_weight(FontWeight::SEMIBOLD).child("查词历史"))
            .child(history)
    }

    // ---------------- 调试状态 ----------------

    pub(crate) fn sidebar_debug(&self) -> Value {
        json!({
            "view": self.sidebar.view.slug(),
            "header": self.side_header(),
            "empty_text": self.side_empty().map(|e| e.0),
            "selected": if self.sidebar.view == SideView::Candidates { self.nav.selected() } else { self.sidebar.selected },
            "rendered_rows": self.sidebar.rendered_rows.get(),
            "picker_open": self.sidebar.picker_open,
        })
    }

    pub(crate) fn history_debug(&self, n: usize) -> Value {
        let h = &self.search_history;
        json!({
            "loaded": h.loaded,
            "count": h.list.len(),
            "items": h.list.iter().take(n).map(|e| json!({"word": e.word, "at_ms": e.at_ms})).collect::<Vec<_>>(),
            "file": self.words_db_file(),
            "writable": self.words_db.is_some() && self.words_db_info.loaded,
            "load_error": self.words_db_info.load_error,
            "last_write_error": self.words_db.as_ref().and_then(|d| d.status().last_write_error),
            "load_ms": self.words_db_info.load_ms,
            "records": h.records,
            "confirming": h.confirming,
        })
    }

    pub(crate) fn vocab_debug(&self, n: usize) -> Value {
        let v = &self.vocab;
        json!({
            "loaded": v.loaded,
            "writable": self.words_db.is_some() && self.words_db_info.loaded,
            "load_error": self.words_db_info.load_error,
            "last_write_error": self.words_db.as_ref().and_then(|d| d.status().last_write_error),
            "current": v.current,
            "file": self.words_db_file(),
            "load_ms": self.words_db_info.load_ms,
            "books": v.books.iter().map(|b| json!({
                "id": b.meta.id,
                "name": b.meta.name,
                "count": b.words.len(),
                "current": b.meta.id == v.current,
                "can_delete": v.can_delete(),
            })).collect::<Vec<_>>(),
            "items": v.current_book().map(|b| b.words.iter().take(n).map(|e| json!({"word": e.word, "at_ms": e.at_ms})).collect::<Vec<_>>()).unwrap_or_default(),
            "star": self.star_state(),
            "confirming": self.vocab_confirming.map(|(id, count)| json!({"id": id, "count": count})),
            "export": self.vocab_export_result.as_ref().map(|r| match r { Ok(()) => json!({"ok": true}), Err(e) => json!({"ok": false, "error": e}) }),
        })
    }

    fn words_db_file(&self) -> PathBuf {
        settings::dirs().config.join(crate::words_db::FILE)
    }

    /// 调试状态的 `words_db`(D10)
    pub(crate) fn words_db_debug(&self) -> Value {
        let info = &self.words_db_info;
        let st = self.words_db.as_ref().map(|d| d.status());
        json!({
            "file": self.words_db_file(),
            "loaded": info.loaded,
            "load_ms": info.load_ms,
            "writable": st.as_ref().is_some_and(|s| s.writable),
            "load_error": info.load_error,
            "last_write_error": st.as_ref().and_then(|s| s.last_write_error.clone()),
            "pending": st.as_ref().map_or(0, |s| s.pending),
            "writes": st.as_ref().map_or(0, |s| s.writes),
            "write_ms": st.as_ref().and_then(|s| s.write_ms),
            "migration": info.migration,
            "counts": self.counts.len(),
        })
    }

    pub(crate) fn folder_debug(&self) -> Value {
        json!({
            "running": self.folder_scan.running,
            "last": self.folder_scan.last.as_ref().map(|r| json!({
                "path": r.path,
                "found": r.found,
                "added": r.added,
                "already": r.already,
                "same_content": r.same_content,
                "unreadable": r.unreadable,
                "links": r.links,
                "truncated": r.truncated,
                "too_many": r.too_many,
                "error": r.error.map(|e| format!("{e:?}")),
                "ms": r.ms,
            })),
        })
    }

    /// `busy` 里新增的几项,以及它们是否都空闲
    pub(crate) fn words_busy(&self) -> (Value, bool) {
        // 数据库还有没写完的命令(写失败而在等下一次补写的不算忙)
        let writing = self.words_db.as_ref().is_some_and(|d| {
            let s = d.status();
            s.pending > 0 && s.last_write_error.is_none()
        });
        let v = json!({
            "folder_scan": self.folder_scan.running,
            "history_loading": !self.search_history.loaded,
            "vocab_loading": !self.vocab.loaded,
            "wordlog_writing": writing,
        });
        (v, !self.folder_scan.running && self.search_history.loaded && self.vocab.loaded && !writing)
    }

    pub(crate) fn words_timings(&self) -> Value {
        json!({
            "sidebar": {"switch_ms": self.sidebar.switch_ms.get()},
            "history_record_us": self.search_history.record_us,
            "vocab_star_us": self.vocab_star_us,
            "db_write_ms": self.words_db.as_ref().and_then(|d| d.status().write_ms),
        })
    }
}

/// 星标的状态(主窗口和取词框共用,D5 的 `star`)
pub(crate) fn star_json(v: &Vocab, word: Option<&str>) -> Value {
    match word {
        Some(w) => json!({"word": w, "visible": true, "enabled": v.usable(), "on": v.contains(w)}),
        None => json!({"word": null, "visible": false, "enabled": false, "on": false}),
    }
}

/// 确认行:"……?[确定](危险色)[取消]"
#[allow(clippy::too_many_arguments)]
pub(crate) fn confirm_row(
    look: &Look,
    text: String,
    ok: &'static str,
    ok_id: (&'static str, usize),
    cancel_id: (&'static str, usize),
    on_ok: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_cancel: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    h_flex()
        .px_3()
        .py_2()
        .gap_3()
        .items_center()
        .bg(look.accent_soft)
        .rounded(look.radius)
        .child(div().flex_1().text_sm().child(text))
        .child(Button::new(ok_id).small().danger().label(ok).on_click(on_ok))
        .child(Button::new(cancel_id).small().ghost().label("取消").on_click(on_cancel))
}
