//! 在线词典结果的后到流程,主窗口和取词框共用。
//!
//! 本地词典的结果先显示;结果页里给每本启用的在线词典留了一个隐藏的占位段,
//! 标签栏上先出现一个"加载中"的标签。在线结果到了之后:
//! - 有结果:把词条页存进 `Store`,让页面显示占位段;
//! - 没有这个词:去掉标签;
//! - 出错:在它的位置显示"该词典暂时不可用",不影响其他词典。
//!
//! 全部在线词典都回来、且哪里都没有结果时,整页换成"没有找到"加拼写建议。

use std::sync::Arc;

use gpui_kit::*;
use gpui_webview::WebView;
use render::online::OnlineEntry;

use crate::store::{ONLINE_KEY_BASE, Store, Tab};

/// 显示查询结果的界面(主窗口、取词框)。
pub(crate) trait ResultHost: Sized + 'static {
    fn store(&self) -> &Arc<Store>;
    /// 当前显示的查询编号。晚到的在线结果如果不属于它,直接丢弃。
    fn current_query(&self) -> u64;
    /// 最近一次发起的查询编号(主窗口的结果是查完才显示的,可能比 `current_query` 新)。
    /// 推迟发出的在线请求到点时看它:已经发起了别的查询,这个请求就不用发了。
    fn latest_query(&self) -> u64 {
        self.current_query()
    }
    /// 请求记录里的窗口名(`main`、`popup:<编号>`)
    fn origin(&self) -> String;
    fn tabs_mut(&mut self) -> &mut Vec<Tab>;
    fn active_tab_mut(&mut self) -> &mut Option<usize>;
    fn result_webview(&self) -> &Entity<WebView>;
    /// 重新加载当前页面(整页换成"没有找到"时用)
    fn reload(&mut self, cx: &mut Context<Self>);
    /// 查不到一句话时给不给"去翻译"(只有主窗口,第 12 阶段 D18)
    fn offers_translate(&self) -> bool {
        false
    }
    /// 本地和在线词典都没有结果。默认显示"没有找到"加拼写建议;
    /// 取词框在有可用的翻译引擎时改为翻译(功能文档 2.3)。
    fn nothing_found(&mut self, query: u64, word: &str, cx: &mut Context<Self>) {
        self.store().put_not_found_page(query, word, self.offers_translate());
        self.reload(cx);
    }
}

/// 浏览候选词时,在线请求推迟这么久再发;期间又换了词就不发了。
pub(crate) const BROWSE_DELAY: std::time::Duration = std::time::Duration::from_millis(350);

fn reveal<H: ResultHost>(host: &H, key: usize, again: bool, cx: &App) {
    let _ = host.result_webview().read(cx).raw().evaluate_script(&format!("window.qy && qy.reveal({key}, {again})"));
}

/// 在线词典出错页上点了"重试"(第 7 阶段 D7):标签换回"加载中",重新查一次。
pub(crate) fn retry_online<H: ResultHost>(host: &mut H, key: usize, word: &str, cx: &mut Context<H>) {
    let Some(tab) = host.tabs_mut().iter_mut().find(|t| t.key == key) else { return };
    if tab.loading {
        return;
    }
    tab.loading = true;
    let query = host.current_query();
    spawn_lookup(host, query, key, word.to_string(), std::time::Duration::ZERO, true, cx);
    cx.notify();
}

fn spawn_lookup<H: ResultHost>(
    _host: &mut H,
    query: u64,
    key: usize,
    word: String,
    delay: std::time::Duration,
    again: bool,
    cx: &mut Context<H>,
) {
    cx.spawn(async move |this, cx| {
        if !delay.is_zero() {
            cx.background_executor().timer(delay).await;
        }
        // 等待期间已经换了别的词(包括新的查询还没显示出来时):这个请求不用发了
        let rx = this.update(cx, |host, _| {
            (host.current_query() == query && host.latest_query() == query)
                .then(|| host.store().online_lookup(key, &word, &host.origin()))
                .flatten()
        });
        let Ok(Some(rx)) = rx else { return };
        let result = rx.recv().await.unwrap_or_else(|_| Err(online::Error::Network("请求被中断".into())));
        let _ = this.update(cx, |host, cx| finish(host, query, key, &word, result, again, cx));
    })
    .detach();
}

/// 对每个"加载中"的标签发起在线查询。在显示完本地结果之后调用。
pub(crate) fn start_online<H: ResultHost>(
    host: &mut H,
    query: u64,
    word: &str,
    delay: std::time::Duration,
    cx: &mut Context<H>,
) {
    let pending: Vec<usize> = host.tabs_mut().iter().filter(|t| t.loading).map(|t| t.key).collect();
    for key in pending {
        spawn_lookup(host, query, key, word.to_string(), delay, false, cx);
    }
}

fn finish<H: ResultHost>(
    host: &mut H,
    query: u64,
    key: usize,
    word: &str,
    result: online::LookupResult,
    again: bool,
    cx: &mut Context<H>,
) {
    if host.current_query() != query {
        return;
    }
    let page = match result {
        Ok(Some(entry)) => Some(render::online::entry_page(key, &to_view(entry))),
        Ok(None) => None,
        Err(e) => {
            let (detail, retry) = crate::notices::online_notice(&e);
            Some(render::online::error_page(key, &detail, retry))
        }
    };
    match page {
        Some(html) => {
            host.store().put_entry(query, key, html);
            if let Some(t) = host.tabs_mut().iter_mut().find(|t| t.key == key) {
                t.loading = false;
            }
            reveal(host, key, again, cx);
        }
        None => host.tabs_mut().retain(|t| t.key != key),
    }
    if host.active_tab_mut().is_none() {
        *host.active_tab_mut() = host.tabs_mut().iter().find(|t| !t.loading).map(|t| t.key);
    }
    // 哪里都没有结果
    if host.tabs_mut().is_empty() {
        host.nothing_found(query, word, cx);
    }
    cx.notify();
}

/// 页面加载完成后调用:在线结果可能比页面先到(比如来自缓存),
/// 那时"显示占位段"的指令发早了,页面加载完再补发一次。
pub(crate) fn page_ready<H: ResultHost>(host: &mut H, cx: &App) {
    let keys: Vec<usize> =
        host.tabs_mut().iter().filter(|t| t.key >= ONLINE_KEY_BASE && !t.loading).map(|t| t.key).collect();
    for key in keys {
        reveal(host, key, false, cx);
    }
}

fn to_view(e: online::Entry) -> OnlineEntry {
    OnlineEntry {
        headword: e.headword,
        prons: e.prons.into_iter().map(|p| (p.label, p.ipa, p.audio)).collect(),
        senses: e.senses.into_iter().map(|s| (s.pos, s.text)).collect(),
        forms: e.forms.into_iter().map(|f| (f.label, f.word)).collect(),
        examples: e.examples.into_iter().map(|x| (x.en, x.zh)).collect(),
    }
}
