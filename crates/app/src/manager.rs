//! 词典管理:添加、移除、启用/停用、调整顺序、深色主题下反色,以及后台打开词典和建索引。
//!
//! 每本词典一个"槽位"。槽位的顺序就是显示顺序,与 `settings.toml` 里的顺序一致。
//! 每本词典各自在后台任务里打开,互不等待;建索引的进度按槽位显示。
//! 任何变化之后都重新组装"可用词典"(已打开且已启用的,按顺序)交给查询层。
//!
//! 界面上的操作和调试接口的操作调用的是这里的同一组函数(第 5 阶段 D6)。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use dict_core::{Library, LocalDict};
use gpui_kit::*;
use settings::{DictEntry, same_path};

use crate::open_error::{OpenFailure, directory_failure, open_failure};
use crate::window::MainWindow;
use crate::window::UpdateMain as _;

pub(crate) struct Slot {
    pub id: u64,
    pub path: PathBuf,
    pub enabled: bool,
    /// 深色主题下反色(只对本地词典有效)
    pub invert_dark: bool,
    pub state: SlotState,
    /// 收到的建索引进度上报次数(调试状态用)
    pub progress_updates: u32,
    /// 开始打开、打开结束的时刻(距进程创建的毫秒数;调试接口没打开时为 `None`)
    pub started_ms: Option<f64>,
    pub ready_ms: Option<f64>,
}

pub(crate) enum SlotState {
    /// 正在打开;`Some(进度 0..=1)` 表示正在建索引
    Loading(Option<f32>),
    Ready(Arc<LocalDict>),
    /// 打不开,附原因(open_error.rs)
    Failed(OpenFailure),
    /// 在线词典:预设列表里的第几个,以及它的名称和说明
    Online { index: usize, name: &'static str, note: &'static str },
}

/// 设置文件的情况(调试状态的 `settings`)
#[derive(Debug, Default)]
pub(crate) struct SettingsInfo {
    /// 读设置文件失败的原因
    pub load_error: Option<String>,
    /// 启动时改正无效值的说明
    pub notice: Option<String>,
    /// 一直显示在标题栏状态里的提示(读设置失败、改正了无效值、主题文件有问题)
    pub notices: Vec<String>,
    /// 本次运行写盘成功的次数
    pub saves: u32,
    /// 最近一次保存失败的原因;之后保存成功时清掉
    pub last_save_error: Option<String>,
    /// 最近一次添加的说明(跳过了几个文件);下一次添加时更新
    pub add_notice: Option<String>,
}

impl Slot {
    fn new(id: u64, path: PathBuf, enabled: bool, invert_dark: bool, state: SlotState) -> Self {
        Self { id, path, enabled, invert_dark, state, progress_updates: 0, started_ms: None, ready_ms: None }
    }

    /// 列表里显示的名称
    pub fn name(&self) -> String {
        match &self.state {
            SlotState::Ready(d) => d.title().to_string(),
            SlotState::Online { name, .. } => name.to_string(),
            _ => self.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
        }
    }

    /// 列表里显示的说明文字(设计文档第 6 节)
    pub fn description(&self) -> String {
        match &self.state {
            SlotState::Loading(None) => "正在打开…".to_string(),
            SlotState::Loading(Some(p)) => format!("正在建立索引 {}%", (p * 100.) as u32),
            SlotState::Failed(f) => f.text.clone(),
            SlotState::Online { note, .. } => online_description(note),
            SlotState::Ready(d) => ready_description(d.entry_count(), d.mdd_paths().next().is_some()),
        }
    }

    /// 启用开关能否打开:已打开的本地词典和在线词典
    pub fn is_usable(&self) -> bool {
        matches!(self.state, SlotState::Ready(_) | SlotState::Online { .. })
    }

    pub fn is_online(&self) -> bool {
        matches!(self.state, SlotState::Online { .. })
    }

    pub fn failure(&self) -> Option<&OpenFailure> {
        match &self.state {
            SlotState::Failed(f) => Some(f),
            _ => None,
        }
    }
}

fn ready_description(entries: u64, has_mdd: bool) -> String {
    let count = if entries >= 10_000 { format!("{:.1} 万词条", entries as f64 / 10_000.) } else { format!("{entries} 词条") };
    if has_mdd { format!("{count} · 含资源文件") } else { count }
}

fn online_description(note: &str) -> String {
    format!("{note} · 开启后,查的词会发送给这个网站")
}

/// 每个槽位在词典库里的编号(即页面里的 `data-dict`),与 `slots` 一一对应;不可用的为 `None`。
/// 启用且已打开的本地词典按顺序从 0 编号,在线词典是 `ONLINE_KEY_BASE + 预设序号`。
pub(crate) fn dict_keys(slots: &[Slot]) -> Vec<Option<usize>> {
    let mut local = 0usize;
    slots
        .iter()
        .map(|s| {
            if !s.enabled {
                return None;
            }
            match s.state {
                SlotState::Ready(_) => {
                    local += 1;
                    Some(local - 1)
                }
                SlotState::Online { index, .. } => Some(crate::store::ONLINE_KEY_BASE + index),
                _ => None,
            }
        })
        .collect()
}

/// 把第 `from` 项移到第 `to` 位(移动之后它所在的位置)。返回是否有变化;位置越界时返回错误。
pub(crate) fn move_to<T>(v: &mut Vec<T>, from: usize, to: usize) -> Result<bool, String> {
    let n = v.len();
    if from >= n || to >= n {
        return Err(format!("位置超出范围:共 {n} 本词典,位置从 0 到 {}", n.saturating_sub(1)));
    }
    if from == to {
        return Ok(false);
    }
    let x = v.remove(from);
    v.insert(to, x);
    Ok(true)
}

/// 拖动时放在第 `before` 行前面(`before` 等于行数时表示放到最后),第 `from` 行最终的位置。
/// 把读设置时留下的"不认识"的条目按原来的位置插回去(第 7 阶段 D11、A-17)。
/// `unknown` 按位置从小到大;位置超出时放到最后。
pub(crate) fn merge_unknown<T: Clone>(mut known: Vec<T>, unknown: &[(usize, T)]) -> Vec<T> {
    for (pos, item) in unknown {
        let at = (*pos).min(known.len());
        known.insert(at, item.clone());
    }
    known
}

pub(crate) fn drop_position(from: usize, before: usize) -> usize {
    if before > from { before - 1 } else { before }
}

/// 词典文件的指纹:文件大小加前 64 KB 的哈希。路径不同、内容相同的词典(复制了一份的文件夹)指纹相同。
pub(crate) type Fingerprint = (u64, u64);

/// 读不出来时返回 `None`(不当作重复)
pub(crate) fn file_fingerprint(path: &Path) -> Option<Fingerprint> {
    use std::hash::{Hash, Hasher};
    use std::io::Read;
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let mut head = Vec::with_capacity(64 * 1024);
    f.by_ref().take(64 * 1024).read_to_end(&mut head).ok()?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    head.hash(&mut h);
    Some((len, h.finish()))
}

/// 一次添加被跳过的文件,按原因分开计数
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Skipped {
    /// 不是 `.mdx`
    pub not_mdx: usize,
    /// 已在列表里,或同一批里重复选的(按路径)
    pub same_path: usize,
    /// 路径不同,但内容和列表里的某本词典相同(B-03)
    pub same_content: usize,
}

impl Skipped {
    pub fn total(&self) -> usize {
        self.not_mdx + self.same_path + self.same_content
    }
}

/// 添加时的过滤:扩展名不分大小写;不是 `.mdx` 的、已在列表里的、同一批里重复选的、
/// 内容和已有词典相同的(`fp` 算出的指纹相同)都跳过。返回要添加的路径和跳过的情况。
pub(crate) fn filter_new_paths(
    existing: &[&Path],
    picked: Vec<PathBuf>,
    fp: impl Fn(&Path) -> Option<Fingerprint>,
) -> (Vec<PathBuf>, Skipped) {
    let mut added: Vec<PathBuf> = Vec::new();
    let mut skipped = Skipped::default();
    let mut prints: Option<Vec<Fingerprint>> = None;
    for p in picked {
        if !p.extension().is_some_and(|e| e.eq_ignore_ascii_case("mdx")) {
            skipped.not_mdx += 1;
            continue;
        }
        if existing.iter().any(|e| !e.as_os_str().is_empty() && same_path(e, &p)) || added.iter().any(|a| same_path(a, &p)) {
            skipped.same_path += 1;
            continue;
        }
        // 已有词典的指纹只在需要时算一次
        let prints =
            prints.get_or_insert_with(|| existing.iter().filter(|e| !e.as_os_str().is_empty()).filter_map(|e| fp(e)).collect());
        match fp(&p) {
            Some(f) if prints.contains(&f) => skipped.same_content += 1,
            Some(f) => {
                prints.push(f);
                added.push(p);
            }
            None => added.push(p),
        }
    }
    (added, skipped)
}

/// 用"添加本地词典"添加之后的提示(B-02)
pub(crate) fn add_files_notice(added: usize, s: Skipped) -> String {
    let mut why: Vec<String> = Vec::new();
    if s.not_mdx > 0 {
        why.push(format!("{} 个不是 .mdx 文件", s.not_mdx));
    }
    if s.same_path > 0 {
        why.push(format!("{} 本已在列表里", s.same_path));
    }
    if s.same_content > 0 {
        why.push(format!("{} 本和列表里的词典内容相同", s.same_content));
    }
    match (added, why.is_empty()) {
        (0, true) => "没有选中文件".into(),
        (0, false) => format!("没有添加词典:{}", why.join("、")),
        (n, true) => format!("添加了 {n} 本词典"),
        (n, false) => format!("添加了 {n} 本词典;跳过了 {} 个:{}", s.total(), why.join("、")),
    }
}

/// 新加的本地词典插在哪里:最后一本本地词典之后;没有本地词典时放在最前(在线词典之前)。
pub(crate) fn insert_position(slots: &[Slot]) -> usize {
    slots.iter().rposition(|s| !s.is_online()).map_or(0, |i| i + 1)
}

/// 词条区的提示页显示什么(第 5 阶段 D4)。只在没有查询时显示。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Welcome {
    Loading,
    Ready,
    NoDicts,
    AllDisabled,
    AllFailed,
}

impl Welcome {
    pub fn text(self) -> &'static str {
        match self {
            Self::Loading => "正在加载词典…",
            Self::Ready => "输入单词开始查询",
            Self::NoDicts => "还没有词典",
            Self::AllDisabled => "没有启用的词典",
            Self::AllFailed => "词典都打不开",
        }
    }

    /// 按钮的文字;按钮都进入 设置 · 词典
    pub fn button(self) -> Option<&'static str> {
        match self {
            Self::Loading | Self::Ready => None,
            Self::NoDicts => Some("添加词典"),
            Self::AllDisabled | Self::AllFailed => Some("去设置"),
        }
    }
}

pub(crate) fn welcome_kind(slots: &[Slot]) -> Welcome {
    let local = || slots.iter().filter(|s| !s.is_online());
    if local().any(|s| s.enabled && matches!(s.state, SlotState::Loading(_))) {
        Welcome::Loading
    } else if slots.iter().any(|s| s.enabled && s.is_usable()) {
        Welcome::Ready
    } else if local().next().is_none() {
        Welcome::NoDicts
    } else if !local().any(|s| s.enabled) {
        Welcome::AllDisabled
    } else {
        Welcome::AllFailed
    }
}

/// 取词框在没有可用词典时显示哪种提示(第 6 阶段 D7);有可用的词典时为 `None`。
/// 与主窗口不同:有一本可用,其余还在打开时照常查询。
pub(crate) fn popup_notice(slots: &[Slot]) -> Option<Welcome> {
    if slots.iter().any(|s| s.enabled && s.is_usable()) {
        return None;
    }
    Some(welcome_kind(slots))
}

/// 词典管理操作的错误:调试接口据此回 400 / 409
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ManageError {
    NoSuchSlot(u64),
    /// 参数不对(位置越界)
    Bad(String),
    /// 当前状态下不能这样做(在线词典不能移除、打不开的不能启用)
    Refused(String),
}

impl MainWindow {
    /// 启动时:按配置里的词典列表建槽位并开始打开。
    pub(crate) fn load_all_dicts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entries = self.settings.dicts.clone();
        let presets = self.store.online_dicts();
        for (pos, e) in entries.into_iter().enumerate() {
            match &e.online {
                None => self.add_slot(e.path, e.enabled, e.invert_dark, window, cx),
                Some(id) => match presets.iter().position(|p| p.0 == id) {
                    Some(index) => self.add_online_slot(index, presets[index], e.enabled),
                    // 程序不认识的在线词典(包括网络线程起不来、预设为空时):不显示、不参与查询,
                    // 保存时按原位置写回,不丢用户的启用状态和顺序(第 7 阶段 D11)
                    None => self.unknown_dicts.push((pos, e)),
                },
            }
        }
        // 配置里还没有的预设在线词典:排在最后,默认不启用
        // (启用后查的词会发到对方网站,要用户自己打开)
        for (index, preset) in presets.iter().enumerate() {
            let listed = self.slots.iter().any(|s| matches!(s.state, SlotState::Online { index: i, .. } if i == index));
            if !listed {
                self.add_online_slot(index, *preset, false);
            }
        }
        self.rebuild_library(window, cx);
    }

    fn add_online_slot(&mut self, index: usize, preset: (&'static str, &'static str, &'static str), enabled: bool) {
        let id = self.next_slot;
        self.next_slot += 1;
        let state = SlotState::Online { index, name: preset.1, note: preset.2 };
        self.slots.push(Slot::new(id, PathBuf::new(), enabled, false, state));
    }

    /// 启用所有在线词典(调试接口的 `enable_all_online`)。
    pub(crate) fn enable_all_online(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for s in self.slots.iter_mut().filter(|s| s.is_online()) {
            s.enabled = true;
        }
        self.save_settings(cx);
        self.rebuild_library(window, cx);
    }

    fn add_slot(&mut self, path: PathBuf, enabled: bool, invert_dark: bool, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.next_slot;
        self.next_slot += 1;
        let mut slot = Slot::new(id, path.clone(), enabled, invert_dark, SlotState::Loading(None));
        slot.started_ms = crate::debug::recorder::now_ms();
        self.slots.push(slot);

        let (tx, rx) = async_channel::unbounded::<f32>();
        let cache = self.block_cache.clone();
        let open = cx.background_spawn(async move {
            if path.is_dir() {
                return Err(directory_failure(&path));
            }
            let mut last = -1i32;
            LocalDict::open(&path, &settings::index_dir(), cache, &mut |file, total, f| {
                // 一本词典可能带几个 MDD,合成一个总进度;每变化 1% 才上报一次
                let overall = (file as f32 + f) / total.max(1) as f32;
                let pct = (overall * 100.) as i32;
                if pct != last {
                    last = pct;
                    let _ = tx.try_send(overall);
                }
            })
            .map(Arc::new)
            .map_err(|e| open_failure(&e))
        });

        // 进度:打开任务结束时发送端被丢弃,循环随之结束
        cx.spawn(async move |this, cx| {
            while let Ok(p) = rx.recv().await {
                let alive = this.update(cx, |this, cx| {
                    if let Some(s) = this.slots.iter_mut().find(|s| s.id == id)
                        && matches!(s.state, SlotState::Loading(_))
                    {
                        s.state = SlotState::Loading(Some(p));
                        s.progress_updates += 1;
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();

        cx.spawn_in(window, async move |this, cx| {
            let result = open.await;
            let _ = this.update_main(cx, |this, window, cx| {
                // 打开期间词典可能已被移除
                let Some(s) = this.slots.iter_mut().find(|s| s.id == id) else { return };
                s.ready_ms = crate::debug::recorder::now_ms();
                s.state = match result {
                    Ok(d) => SlotState::Ready(d),
                    Err(f) => {
                        #[cfg(debug_assertions)]
                        eprintln!("轻语词典:词典打不开:{}", f.detail);
                        SlotState::Failed(f)
                    }
                };
                this.rebuild_library(window, cx);
            });
        })
        .detach();
    }

    /// 重新组装可用词典,交给查询层,并更新提示页和标题栏上的加载状态。
    pub(crate) fn rebuild_library(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // 按槽位顺序收集启用的词典:本地词典进词典库,编号是它在库里的位置;
        // 在线词典的编号另有一段。`order` 就是查词结果的显示顺序。
        let mut dicts: Vec<Arc<LocalDict>> = Vec::new();
        let mut order: Vec<usize> = Vec::new();
        for s in self.slots.iter().filter(|s| s.enabled) {
            match &s.state {
                SlotState::Ready(d) => {
                    order.push(dicts.len());
                    dicts.push(d.clone());
                }
                SlotState::Online { index, .. } => order.push(crate::store::ONLINE_KEY_BASE + index),
                _ => {}
            }
        }
        self.store.set_sources(Library::new(dicts), order);
        let welcome = welcome_kind(&self.slots);
        self.store.set_welcome(welcome.text(), welcome.button());
        self.store.set_unavailable(popup_notice(&self.slots).map(|w| (w.text(), w.button())));
        self.sync_user_styles();
        self.refresh_status(cx);
        self.library_changed(window, cx);
        // 词典编号可能已经重排:已显示的取词框跟着重查,否则页面再请求 /res/<编号>/ 会拿到别的词典的资源
        self.popups_library_changed(cx);
    }

    /// 标题栏的状态文字:保存失败、添加时跳过的文件、词典加载情况、启动时的提示,依次用分号连起来。
    pub(crate) fn refresh_status(&mut self, cx: &mut Context<Self>) {
        let mut parts: Vec<String> = Vec::new();
        if let Some(e) = &self.settings_info.last_save_error {
            parts.push(format!("设置没有保存:{e}"));
        }
        parts.extend(self.settings_info.add_notice.clone());
        parts.extend(self.words_notices());
        parts.extend(self.sync_notice());
        let loading = self.slots.iter().filter(|s| matches!(s.state, SlotState::Loading(_))).count();
        let failed = self.slots.iter().filter(|s| s.failure().is_some()).count();
        if loading > 0 {
            parts.push(format!("正在加载词典,还剩 {loading} 本"));
        } else if failed > 0 {
            parts.push(format!("{failed} 本词典打不开,详见设置"));
        }
        parts.extend(self.rejected_styles_notice());
        parts.extend(self.settings_info.notices.iter().cloned());
        self.set_status(parts.join(";"), cx);
    }

    /// 加一条一直显示的提示(如主题文件有问题)
    pub(crate) fn add_notice(&mut self, text: String, cx: &mut Context<Self>) {
        self.settings_info.notices.push(text);
        self.refresh_status(cx);
    }

    pub(crate) fn save_settings(&mut self, cx: &mut Context<Self>) {
        let presets = self.store.online_dicts();
        let known = self
            .slots
            .iter()
            .map(|s| match s.state {
                SlotState::Online { index, .. } => DictEntry::online(presets.get(index).map_or("", |p| p.0), s.enabled),
                _ => DictEntry { path: s.path.clone(), online: None, enabled: s.enabled, invert_dark: s.invert_dark },
            })
            .collect();
        self.settings.dicts = merge_unknown(known, &self.unknown_dicts);
        self.settings.theme = self.look.theme.number;
        if !self.persist {
            return;
        }
        match self.settings.save(&settings::settings_path()) {
            Ok(()) => {
                self.settings_info.saves += 1;
                self.settings_info.last_save_error = None;
            }
            Err(e) => self.settings_info.last_save_error = Some(e.to_string()),
        }
        self.refresh_status(cx);
    }

    /// 弹出文件选择框,添加选中的 `.mdx`。选文件框默认只列 `.mdx`(A-03),"所有文件"作为备选。
    pub(crate) fn add_dicts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use ::platform::dialog::{FileType, open_files};
        let owner = crate::popup::hwnd_of(window);
        // 对话框是模态的、会转消息循环,放进前台任务里调用,不在实体的更新中
        cx.spawn_in(window, async move |this, cx| {
            let types = [
                FileType { name: "MDX 词典 (*.mdx)", pattern: "*.mdx" },
                FileType { name: "所有文件 (*.*)", pattern: "*.*" },
            ];
            let paths = match open_files(owner, "添加本地词典", &types, true) {
                Ok(Some(paths)) => paths,
                Ok(None) => return,
                Err(e) => {
                    let _ = this.update(cx, |this, cx| this.set_status(e, cx));
                    return;
                }
            };
            let _ = this.update_main(cx, |this, window, cx| this.add_dict_paths(paths, window, cx));
        })
        .detach();
    }

    /// 文件选择框选完之后的处理(调试接口的 `add_dicts` 也走这里)。
    /// 已在列表里的和不是 `.mdx` 的跳过。返回 (添加的个数, 跳过的个数)。
    pub(crate) fn add_dict_paths(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> (usize, usize) {
        let existing: Vec<&Path> = self.slots.iter().map(|s| s.path.as_path()).collect();
        let (added, skipped) = filter_new_paths(&existing, paths, file_fingerprint);
        let count = added.len();
        let skipped_total = skipped.total();
        // 提示显示在设置页的按钮下面(B-02),也留在状态栏里;词典打开完成、状态刷新时不会被冲掉
        self.settings_info.add_notice = Some(add_files_notice(count, skipped));
        if count > 0 {
            self.insert_dicts(added, window, cx);
        } else {
            self.refresh_status(cx);
        }
        cx.notify();
        (count, skipped_total)
    }

    /// 把新词典插在已有本地词典之后、在线词典之前(第 9 阶段 F-04),保存并重组词典库。
    pub(crate) fn insert_dicts(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        let at = insert_position(&self.slots);
        let n = paths.len();
        for p in paths {
            self.add_slot(p, true, true, window, cx); // 第 10 阶段 I-01:新加的本地词典默认反色
        }
        // add_slot 加在最后:整批移到插入的位置,保持原来的顺序
        let tail: Vec<Slot> = self.slots.drain(self.slots.len() - n..).collect();
        for (k, s) in tail.into_iter().enumerate() {
            self.slots.insert(at + k, s);
        }
        self.save_settings(cx);
        self.rebuild_library(window, cx);
    }

    fn slot_index(&self, id: u64) -> Result<usize, ManageError> {
        self.slots.iter().position(|s| s.id == id).ok_or(ManageError::NoSuchSlot(id))
    }

    /// 从列表里移除。只是不再使用,不删除词典文件,也不删它的索引。在线词典只能停用。
    pub(crate) fn remove_dict(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) -> Result<(), ManageError> {
        let i = self.slot_index(id)?;
        self.settings_info.add_notice = None;
        if self.slots[i].is_online() {
            return Err(ManageError::Refused("在线词典不能移除,只能停用".into()));
        }
        self.slots.remove(i);
        self.save_settings(cx);
        self.rebuild_library(window, cx);
        Ok(())
    }

    pub(crate) fn set_dict_enabled(
        &mut self,
        id: u64,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), ManageError> {
        let i = self.slot_index(id)?;
        self.settings_info.add_notice = None;
        let s = &mut self.slots[i];
        if enabled && !s.is_usable() {
            return Err(ManageError::Refused("这本词典还没打开或打不开,不能启用".into()));
        }
        if s.enabled == enabled {
            return Ok(());
        }
        s.enabled = enabled;
        self.save_settings(cx);
        self.rebuild_library(window, cx);
        Ok(())
    }

    /// 移到第 `to` 位(拖动后放下,以及调试接口的 `move_dict`)。位置没变时什么都不做。
    pub(crate) fn move_dict_to(&mut self, id: u64, to: usize, window: &mut Window, cx: &mut Context<Self>) -> Result<(), ManageError> {
        let i = self.slot_index(id)?;
        self.settings_info.add_notice = None;
        if move_to(&mut self.slots, i, to).map_err(ManageError::Bad)? {
            self.save_settings(cx);
            self.rebuild_library(window, cx);
        }
        Ok(())
    }

    /// 深色主题下反色。改动后所有窗口重新载入页面(与换主题相同),不需要重查。
    pub(crate) fn set_dict_invert(&mut self, id: u64, on: bool, cx: &mut Context<Self>) -> Result<(), ManageError> {
        let i = self.slot_index(id)?;
        self.settings_info.add_notice = None;
        let s = &mut self.slots[i];
        if s.is_online() {
            return Err(ManageError::Refused("在线词典随主题变色,没有反色选项".into()));
        }
        if s.invert_dark == on {
            return Ok(());
        }
        s.invert_dark = on;
        self.save_settings(cx);
        self.sync_user_styles();
        self.reload_everywhere(cx);
        cx.notify();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{
        Fingerprint, OpenFailure, Skipped, Slot, SlotState, Welcome, add_files_notice, dict_keys, drop_position, file_fingerprint, filter_new_paths, merge_unknown, move_to,
        popup_notice, ready_description, welcome_kind,
    };

    /// A-17:不认识的条目按原位置写回,写出来的文件与原来一致
    #[test]
    fn a17_unknown_entries_kept() {
        use settings::{DictEntry, Settings, TranslatorEntry};
        let text = "[[dict]]\npath = 'C:/a.mdx'\n\n[[dict]]\nonline = 'cambridge'\nenabled = true\n\n\
                    [[dict]]\nonline = 'bing'\nenabled = true\n\n[[translator]]\nid = 'baidu'\nenabled = true\n\n\
                    [[translator]]\nid = 'azure'\nenabled = false\n";
        let dir = std::env::temp_dir().join(format!("qy-a17-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.toml");
        std::fs::write(&path, text).unwrap();
        let s = Settings::load(&path).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        // 读的一方:认识的进列表,不认识的连同位置留下
        let unknown_dicts: Vec<(usize, DictEntry)> =
            s.dicts.iter().cloned().enumerate().filter(|(_, d)| d.online.as_deref() == Some("cambridge")).collect();
        let known: Vec<DictEntry> = s.dicts.iter().filter(|d| d.online.as_deref() != Some("cambridge")).cloned().collect();
        assert_eq!(merge_unknown(known, &unknown_dicts), s.dicts);
        // 网络线程起不来、预设为空:Bing 也是"不认识",同样保留
        let all: Vec<(usize, DictEntry)> = s.dicts.iter().cloned().enumerate().filter(|(_, d)| d.online.is_some()).collect();
        let locals: Vec<DictEntry> = s.dicts.iter().filter(|d| d.online.is_none()).cloned().collect();
        assert_eq!(merge_unknown(locals, &all), s.dicts);
        let t = vec![TranslatorEntry { id: "azure".into(), enabled: false }];
        assert_eq!(merge_unknown(t, &[(0, s.translators[0].clone())]), s.translators);
        // 位置超出时放到最后
        assert_eq!(merge_unknown(vec![1, 2], &[(9, 3)]), vec![1, 2, 3]);
        assert_eq!(merge_unknown(vec![1, 2], &[(0, 0), (2, 9)]), vec![0, 1, 9, 2]);
    }

    fn slot(id: u64, enabled: bool, state: SlotState) -> Slot {
        Slot::new(id, PathBuf::from(format!(r"C:\d\{id}.mdx")), enabled, false, state)
    }

    fn failed() -> SlotState {
        SlotState::Failed(OpenFailure { kind: "not_found", text: "找不到".into(), detail: String::new() })
    }

    fn online() -> SlotState {
        SlotState::Online { index: 0, name: "Bing 词典", note: "依赖网页结构,可能失效" }
    }

    /// A-10:说明文字
    #[test]
    fn a10_descriptions() {
        assert_eq!(ready_description(185_000, true), "18.5 万词条 · 含资源文件");
        assert_eq!(ready_description(9_999, false), "9999 词条");
        assert_eq!(ready_description(10_000, false), "1.0 万词条");
        assert_eq!(slot(1, true, SlotState::Loading(None)).description(), "正在打开…");
        assert_eq!(slot(1, true, SlotState::Loading(Some(0.623))).description(), "正在建立索引 62%");
        assert_eq!(slot(1, true, failed()).description(), "找不到");
        assert_eq!(slot(1, true, online()).description(), "依赖网页结构,可能失效 · 开启后,查的词会发送给这个网站");
    }

    /// A-12:移动和编号
    #[test]
    fn a12_move_and_keys() {
        let mut v = vec!['a', 'b', 'c', 'd'];
        assert_eq!(move_to(&mut v, 2, 0), Ok(true));
        assert_eq!(v, ['c', 'a', 'b', 'd']);
        assert_eq!(move_to(&mut v, 0, 3), Ok(true));
        assert_eq!(v, ['a', 'b', 'd', 'c']);
        assert_eq!(move_to(&mut v, 1, 1), Ok(false));
        assert_eq!(v, ['a', 'b', 'd', 'c']);
        assert!(move_to(&mut v, 0, 4).is_err());
        assert!(move_to(&mut v, 4, 0).is_err());
        assert!(move_to(&mut Vec::<u8>::new(), 0, 0).is_err());

        // 拖动:放在第 before 行前面
        assert_eq!(drop_position(3, 0), 0);
        assert_eq!(drop_position(0, 4), 3, "放到最后");
        assert_eq!(drop_position(1, 1), 1);
        assert_eq!(drop_position(1, 2), 1, "放在紧跟着的下一行前面:不动");
        assert_eq!(drop_position(1, 3), 2);

        let slots = vec![
            slot(1, true, SlotState::Loading(None)),
            slot(2, true, failed()),
            slot(3, false, online()),
            slot(4, true, online()),
        ];
        assert_eq!(dict_keys(&slots), vec![None, None, None, Some(crate::store::ONLINE_KEY_BASE)]);
    }

    /// 第 9 阶段 F-04:新词典插在已有本地词典之后、在线词典之前
    #[test]
    fn stage9_insert_position() {
        use super::insert_position;
        assert_eq!(insert_position(&[]), 0);
        assert_eq!(insert_position(&[slot(1, false, online())]), 0);
        assert_eq!(insert_position(&[slot(1, true, failed()), slot(2, false, online())]), 1);
        assert_eq!(insert_position(&[slot(1, true, failed()), slot(2, false, online()), slot(3, true, failed())]), 3);
    }

    /// A-13:添加时的过滤
    #[test]
    fn a13_filter_new_paths() {
        let existing = [Path::new(r"C:\d\a.mdx"), Path::new("")];
        let picked = vec![
            PathBuf::from(r"C:\d\B.MDX"),
            PathBuf::from(r"C:\d\b.mdx"),
            PathBuf::from(r"c:/d/A.mdx"),
            PathBuf::from(r"C:\d\说明.txt"),
            PathBuf::from(r"C:\d\c.mdd"),
            PathBuf::from(r"C:\d\noext"),
            PathBuf::from(r"C:\d\合成.mdx"),
        ];
        let (added, skipped) = filter_new_paths(&existing, picked, |_| None);
        assert_eq!(added, vec![PathBuf::from(r"C:\d\B.MDX"), PathBuf::from(r"C:\d\合成.mdx")]);
        assert_eq!(skipped, Skipped { not_mdx: 3, same_path: 2, same_content: 0 });
    }

    /// B-03:路径不同、内容相同的词典跳过(复制了一份的文件夹);同一批里两份相同的只加一份
    #[test]
    fn b03_same_content() {
        let fp = |p: &Path| -> Option<Fingerprint> {
            let name = p.file_name()?.to_str()?.to_lowercase();
            Some(match name.as_str() {
                "a.mdx" => (1, 1),
                "b.mdx" => (2, 2),
                _ => return None,
            })
        };
        let existing = [Path::new(r"C:\d\a.mdx")];
        let picked = vec![
            PathBuf::from(r"C:\copy\a.mdx"),
            PathBuf::from(r"C:\copy\b.mdx"),
            PathBuf::from(r"C:\copy2\b.mdx"),
            PathBuf::from(r"C:\copy\x.mdx"),
        ];
        let (added, skipped) = filter_new_paths(&existing, picked, fp);
        assert_eq!(added, vec![PathBuf::from(r"C:\copy\b.mdx"), PathBuf::from(r"C:\copy\x.mdx")]);
        assert_eq!(skipped, Skipped { not_mdx: 0, same_path: 0, same_content: 2 });
    }

    /// B-03:真实文件的指纹:复制一份相同,改一个字节就不同
    #[test]
    fn b03_file_fingerprint() {
        let dir = std::env::temp_dir().join(format!("qy-b03-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let data: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let (a, b, c) = (dir.join("a.mdx"), dir.join("b.mdx"), dir.join("c.mdx"));
        std::fs::write(&a, &data).unwrap();
        std::fs::write(&b, &data).unwrap();
        let mut other = data.clone();
        other[10] ^= 1;
        std::fs::write(&c, &other).unwrap();
        assert_eq!(file_fingerprint(&a), file_fingerprint(&b));
        assert_ne!(file_fingerprint(&a), file_fingerprint(&c));
        assert_eq!(file_fingerprint(&dir.join("missing.mdx")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// B-02:添加后的提示
    #[test]
    fn b02_add_files_notice() {
        let s = |not_mdx, same_path, same_content| Skipped { not_mdx, same_path, same_content };
        assert_eq!(add_files_notice(3, s(0, 0, 0)), "添加了 3 本词典");
        assert_eq!(add_files_notice(0, s(1, 0, 0)), "没有添加词典:1 个不是 .mdx 文件");
        assert_eq!(
            add_files_notice(2, s(1, 1, 1)),
            "添加了 2 本词典;跳过了 3 个:1 个不是 .mdx 文件、1 本已在列表里、1 本和列表里的词典内容相同"
        );
    }

    /// A-15(提示页的选择):五种情况
    #[test]
    fn a15_welcome_kinds() {
        use SlotState::Loading;
        let k = |v: Vec<Slot>| welcome_kind(&v);
        assert_eq!(k(vec![]), Welcome::NoDicts);
        assert_eq!(k(vec![slot(1, false, online())]), Welcome::NoDicts, "只有停用的在线词典");
        assert_eq!(k(vec![slot(1, true, online())]), Welcome::Ready);
        assert_eq!(k(vec![slot(1, true, Loading(None)), slot(2, true, online())]), Welcome::Loading);
        assert_eq!(k(vec![slot(1, false, Loading(None))]), Welcome::AllDisabled, "停用的不算正在加载");
        assert_eq!(k(vec![slot(1, true, failed()), slot(2, false, failed())]), Welcome::AllFailed);
        assert_eq!(k(vec![slot(1, true, failed()), slot(2, false, online())]), Welcome::AllFailed);

        assert_eq!(Welcome::NoDicts.button(), Some("添加词典"));
        assert_eq!((Welcome::AllDisabled.text(), Welcome::AllDisabled.button()), ("没有启用的词典", Some("去设置")));
        assert_eq!((Welcome::AllFailed.text(), Welcome::AllFailed.button()), ("词典都打不开", Some("去设置")));
        assert_eq!(Welcome::Loading.button(), None);
        assert_eq!(Welcome::Ready.text(), "输入单词开始查询");
    }

    /// 第 6 阶段 A-16:取词框在没有可用词典时显示的提示
    #[test]
    fn stage6_a16_popup_notice() {
        use SlotState::Loading;
        let k = |v: Vec<Slot>| popup_notice(&v);
        assert_eq!(k(vec![]), Some(Welcome::NoDicts));
        assert_eq!(k(vec![slot(1, false, failed())]), Some(Welcome::AllDisabled));
        assert_eq!(k(vec![slot(1, true, failed())]), Some(Welcome::AllFailed));
        assert_eq!(k(vec![slot(1, true, Loading(None))]), Some(Welcome::Loading));
        // 有一本可用(这里是启用的在线词典),其余还在打开:照常查询
        assert_eq!(k(vec![slot(1, true, Loading(None)), slot(2, true, online())]), None);
        assert_eq!(k(vec![slot(1, true, online())]), None);
    }
}
