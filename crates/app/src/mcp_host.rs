//! MCP 服务与界面之间的桥,以及"设置 · 开发者"页。
//!
//! MCP 服务跑在自己的线程上;工具调用被转成一条命令,通过通道发给界面线程,
//! 在主窗口上执行(与用户在设置页里操作是同一批函数),结果再送回去。
//! 这里不直接读写任何文件,也没有"执行命令"之类的入口。

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ::platform::{screen, secrets};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use mcp::Content;
use mcp::protocol::*;
use serde_json::{Value, json};

use crate::theme_ui::hsla;
use crate::window::{MainWindow, View};
use crate::window::UpdateMain as _;

/// 等界面线程执行一条命令的最长时间。
const CALL_TIMEOUT: Duration = Duration::from_secs(20);
/// 预览和查看结构:等这次查询的页面加载完的上限
const PAGE_TIMEOUT: Duration = Duration::from_secs(5);
/// 再等在线词典查完的上限(在线词典慢时不拖住预览)
const ONLINE_TIMEOUT: Duration = Duration::from_secs(3);
/// 都好了之后再静止一会儿,等词典自带的样式、图片画出来
const SETTLE: Duration = Duration::from_millis(150);
/// 滚动到某本词典之后再等一会儿
const SCROLL_SETTLE: Duration = Duration::from_millis(200);
const POLL: Duration = Duration::from_millis(20);
/// 查看结构的脚本最多等多久
const INSPECT_TIMEOUT: Duration = Duration::from_secs(3);
const TOKEN_SECRET: &str = "mcp/token";
/// 状态里保留最近多少次调用
const RECENT: usize = 20;

/// 预览时主窗口没有显示的说明(第 8 阶段"待用户决定"第 7 条)
pub(crate) const NOT_SHOWN: &str = "主窗口现在没有显示(在托盘里或已最小化)。请先打开轻语词典的主窗口,再预览。";

/// Claude Code 的接入命令。`--scope user`:在任何目录里启动 Claude Code 都能用。
pub(crate) fn connect_command(url: &str, token: &str) -> String {
    format!("claude mcp add --transport http --scope user qingyu {url} --header \"Authorization: Bearer {token}\"")
}

/// 一次工具调用的记录(调试接口的状态用)。**不记参数和返回的内容**。
#[derive(Debug, Clone)]
pub(crate) struct Record {
    pub seq: u64,
    /// 距本次运行的 MCP 统计开始的毫秒数
    pub at_ms: u64,
    pub tool: String,
    pub ok: bool,
    pub ms: u64,
    /// 预览和查看结构:页面是否加载完了
    pub page_ready: Option<bool>,
}

/// 本次运行收到的工具调用
#[derive(Debug)]
pub(crate) struct Stats {
    pub started: Instant,
    pub calls: u64,
    pub recent: VecDeque<Record>,
}

impl Default for Stats {
    fn default() -> Self {
        Self { started: Instant::now(), calls: 0, recent: VecDeque::new() }
    }
}

impl Stats {
    fn record(&mut self, tool: &str, ok: bool, began: Instant, page_ready: Option<bool>) {
        self.calls += 1;
        let r = Record {
            seq: self.calls,
            at_ms: began.saturating_duration_since(self.started).as_millis() as u64,
            tool: tool.to_string(),
            ok,
            ms: began.elapsed().as_millis() as u64,
            page_ready,
        };
        if self.recent.len() == RECENT {
            self.recent.pop_front();
        }
        self.recent.push_back(r);
    }

    pub fn json(&self) -> Value {
        let rec = |r: &Record| {
            json!({"seq": r.seq, "at_ms": r.at_ms, "tool": r.tool, "ok": r.ok, "ms": r.ms, "page_ready": r.page_ready})
        };
        json!({
            "calls": self.calls,
            "last": self.recent.back().map(rec),
            "recent": self.recent.iter().map(rec).collect::<Vec<_>>(),
        })
    }
}

type Reply = std::sync::mpsc::Sender<Result<Vec<Content>, String>>;

pub(crate) struct Call {
    tool: String,
    args: Value,
    reply: Reply,
}

/// 交给 MCP 服务的执行者:只负责把调用送到界面线程并等结果。
struct Bridge {
    tx: async_channel::Sender<Call>,
}

impl mcp::Host for Bridge {
    fn call(&self, tool: &str, args: &Value) -> Result<Vec<Content>, String> {
        let (reply, result) = std::sync::mpsc::channel();
        self.tx
            .try_send(Call { tool: tool.to_string(), args: args.clone(), reply })
            .map_err(|_| "软件正在退出".to_string())?;
        result.recv_timeout(CALL_TIMEOUT).unwrap_or_else(|_| Err("界面没有及时响应".into()))
    }
}

fn text(v: impl Into<String>) -> Result<Vec<Content>, String> {
    Ok(vec![Content::Text(v.into())])
}

fn arg<'a>(args: &'a Value, name: &str) -> Result<&'a str, String> {
    args.get(name).and_then(Value::as_str).ok_or_else(|| format!("缺少参数 {name}(应为字符串)"))
}

impl MainWindow {
    /// 启动时调用一次:接好通道,并按设置决定要不要启动服务。
    pub(crate) fn start_mcp_bridge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (tx, rx) = async_channel::unbounded::<Call>();
        self.mcp_calls = Some(tx);
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(call) = rx.recv().await {
                let began = Instant::now();
                let (result, page_ready) = match call.tool.as_str() {
                    // 预览和查看结构要等页面加载,分几步做,不能卡在一次界面更新里
                    TOOL_PREVIEW => match preview(&this, &call.args, cx).await {
                        Ok((content, ready)) => (Ok(content), Some(ready)),
                        Err(e) => (Err(e), None),
                    },
                    TOOL_INSPECT_ENTRY => match inspect(&this, &call.args, cx).await {
                        Ok((content, ready)) => (Ok(content), Some(ready)),
                        Err(e) => (Err(e), None),
                    },
                    _ => match this.update_main(cx, |this, _, cx| this.run_tool(&call.tool, &call.args, cx)) {
                        Ok(r) => (r, None),
                        Err(_) => {
                            let _ = call.reply.send(Err("主窗口已关闭".into()));
                            break;
                        }
                    },
                };
                let ok = result.is_ok();
                let _ = call.reply.send(result);
                let _ = this.update(cx, |this, cx| {
                    this.mcp_stats.record(&call.tool, ok, began, page_ready);
                    cx.notify();
                });
            }
        })
        .detach();
        self.apply_mcp_settings(cx);
    }

    /// 执行一个(除预览以外的)工具。
    fn run_tool(&mut self, tool: &str, args: &Value, cx: &mut Context<Self>) -> Result<Vec<Content>, String> {
        match tool {
            TOOL_LIST_TARGETS => {
                let dicts: Vec<Value> = self
                    .style_targets()
                    .into_iter()
                    .map(|t| {
                        json!({
                            "id": t.id,
                            "name": t.name,
                            "kind": if t.online { "online" } else { "local" },
                            "enabled": t.enabled,
                            "has_custom_style": t.has_override,
                        })
                    })
                    .collect();
                let presets: Vec<Value> = (1..=render::theme::PRESET_COUNT)
                    .filter_map(render::Theme::preset)
                    .map(|t| json!({"preset": t.number, "name": t.display_name(), "style": t.shape.name}))
                    .collect();
                let out = json!({
                    "dictionaries": dicts,
                    "current_theme": self.look.theme.display_name(),
                    "theme_fields": render::theme_file::describe(),
                    "presets": presets,
                    "notes": "本地词典用它自带的样式,自定义样式叠加在后面;写之前先用 inspect_entry 看词条用了哪些类名。\
                              自定义样式里的相对地址(如 url(img/a.png))指向这本词典自己的资源。\
                              在线词典用软件内置的样式(类名以 qy- 开头),并使用主题变量,如 var(--accent-paper)、var(--paper-muted)。\
                              主题和样式改动都立即生效;用 preview 查一个词看截图。",
                });
                text(serde_json::to_string_pretty(&out).unwrap_or_default())
            }
            TOOL_GET_THEME => text(serde_json::to_string_pretty(&self.theme_json()).unwrap_or_default()),
            TOOL_SET_THEME => {
                let changes = args.get("changes").ok_or("缺少参数 changes")?;
                let theme = self.patch_theme(changes, cx)?;
                text(format!("已生效。现在的主题:\n{}", serde_json::to_string_pretty(&theme).unwrap_or_default()))
            }
            TOOL_RESET_THEME => {
                let n = match args.get("preset") {
                    None | Some(Value::Null) => render::theme::DEFAULT_PRESET,
                    Some(v) => v.as_u64().and_then(|n| u8::try_from(n).ok()).ok_or("preset 应为 1 到 20 的整数")?,
                };
                let theme = render::Theme::preset(n).ok_or("preset 应为 1 到 20 的整数")?;
                let name = theme.display_name();
                self.apply_theme(theme, cx)?;
                text(format!("已恢复为预设主题 {name}"))
            }
            TOOL_GET_DICT_STYLE => {
                let css = self.user_style(arg(args, "dict")?)?;
                text(if css.is_empty() { "(这本词典没有自定义样式)".to_string() } else { css })
            }
            TOOL_SET_DICT_STYLE => {
                let (dict, css) = (arg(args, "dict")?, arg(args, "css")?);
                self.set_user_style(dict, css, cx)?;
                text(if css.trim().is_empty() { "已清空,恢复为词典自带的样式" } else { "已生效并保存" })
            }
            TOOL_RESET_DICT_STYLE => {
                self.set_user_style(arg(args, "dict")?, "", cx)?;
                text("已恢复为词典自带的样式")
            }
            other => Err(format!("没有名为 {other} 的工具")),
        }
    }

    /// 样式标识对应的词典编号(只有启用的词典才有)。
    pub(crate) fn dict_key(&self, id: &str) -> Option<usize> {
        let ids: Vec<&'static str> = self.store.online_dicts().iter().map(|d| d.0).collect();
        let keys = crate::manager::dict_keys(&self.slots);
        self.slots.iter().zip(keys).find_map(|(s, key)| key.filter(|_| s.style_id(&ids) == id))
    }

    // ---------------- 服务的开关 ----------------

    fn mcp_token(&mut self) -> Result<String, String> {
        if let Some(t) = &self.mcp_token {
            return Ok(t.clone());
        }
        // 不保存设置时(命令行指定了词典,或设置文件读不了)用一次性的令牌,不写进凭据管理器
        let stored = if self.persist { secrets::get(TOKEN_SECRET)? } else { None };
        let token = match stored {
            Some(t) if t.len() >= 32 => t,
            _ => {
                let t = secrets::random_token()?;
                if self.persist {
                    secrets::set(TOKEN_SECRET, &t)?;
                }
                t
            }
        };
        self.mcp_token = Some(token.clone());
        Ok(token)
    }

    /// 按设置启动或停止 MCP 服务。开发者模式关闭时服务一定是停的。
    pub(crate) fn apply_mcp_settings(&mut self, cx: &mut Context<Self>) {
        self.mcp_server = None;
        self.mcp_error = None;
        if !(self.settings.developer_mode && self.settings.mcp_enabled) {
            cx.notify();
            return;
        }
        let started = self.mcp_token().and_then(|token| {
            let tx = self.mcp_calls.clone().ok_or("界面还没有准备好")?;
            mcp::Server::start(self.settings.mcp_port, token, Arc::new(Bridge { tx }))
        });
        match started {
            Ok(server) => {
                if cfg!(debug_assertions) {
                    eprintln!("[MCP] 已启动 {}", server.url());
                }
                self.mcp_server = Some(server);
            }
            Err(e) => self.mcp_error = Some(e),
        }
        cx.notify();
    }

    pub(crate) fn set_developer_mode(&mut self, on: bool, cx: &mut Context<Self>) {
        self.settings.developer_mode = on;
        if !on {
            // 调试接口能在页面里执行脚本,权限比 MCP 大,关开发者模式时同样立即停
            // (远程调试端口是 WebView2 的启动参数,要到重启才关)
            self.debug = None;
        }
        self.apply_mcp_settings(cx);
        self.save_settings(cx);
    }

    pub(crate) fn set_mcp_enabled(&mut self, on: bool, cx: &mut Context<Self>) {
        self.settings.mcp_enabled = on;
        self.apply_mcp_settings(cx);
        self.save_settings(cx);
    }

    pub(crate) fn regenerate_mcp_token(&mut self, cx: &mut Context<Self>) {
        match secrets::random_token() {
            Ok(t) => {
                if self.persist
                    && let Err(e) = secrets::set(TOKEN_SECRET, &t)
                {
                    self.set_status(e, cx);
                }
                self.mcp_token = Some(t.clone());
                // 服务在运行时只换令牌、不重启:端口不变,旧令牌立即失效
                match &self.mcp_server {
                    Some(server) => {
                        if let Err(e) = server.set_token(t) {
                            self.set_status(e, cx);
                        }
                        cx.notify();
                    }
                    None => self.apply_mcp_settings(cx),
                }
            }
            Err(e) => self.set_status(e, cx),
        }
    }

    // ---------------- 设置页 ----------------

    pub(crate) fn render_developer_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let dev = self.settings.developer_mode;
        let enabled = self.settings.mcp_enabled;
        let row = || h_flex().py_3().gap_4().items_center();
        let label = |title: &'static str, note: String| {
            // 说明可能很长(令牌、接入命令):截断显示,右边的按钮始终可见
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(title))
                .child(
                    div()
                        .text_xs()
                        .text_color(look.paper_muted)
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(note),
                )
        };
        let status = match (&self.mcp_server, &self.mcp_error) {
            (Some(s), _) => format!("正在运行:{}", s.url()),
            (None, Some(e)) => e.clone(),
            _ => "已停止".to_string(),
        };
        let failed = self.mcp_error.is_some();
        let url = self.mcp_server.as_ref().map(|s| s.url());
        let token = self.mcp_token.clone();
        let command = url.as_ref().zip(token.as_ref()).map(|(u, t)| connect_command(u, t));
        let command_note = if self.persist {
            "重新生成令牌后要重新执行这条命令"
        } else {
            "重新生成令牌后要重新执行这条命令;测试模式下每次启动令牌都不同"
        };

        v_flex()
            .gap_1()
            .children(self.render_test_mode_note())
            .child(div().text_sm().text_color(look.paper_muted).child(
                "开发者模式让你用 AI 代理来调整主题和各本词典的显示样式。\
                 代理只能读写主题和样式、查一个词并看截图,不能读写其他文件或执行命令。",
            ))
            .child(
                row()
                    .child(label("开发者模式", "关闭时 MCP 服务一定是停的".into()))
                    .child(
                        Switch::new("dev-mode")
                            .checked(dev)
                            .on_click(cx.listener(|this, on: &bool, _, cx| this.set_developer_mode(*on, cx))),
                    ),
            )
            .when(dev, |el| {
                el.child(crate::theme_ui::rule(look))
                    .child(
                        row()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .gap_1()
                                    .child(div().text_sm().font_weight(FontWeight::MEDIUM).child("启用 MCP 服务"))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(if failed { hsla(render::theme::Rgb(0xD83A2E)) } else { look.paper_muted })
                                            .child(format!("只监听本机(127.0.0.1),需要访问令牌 · {status}")),
                                    ),
                            )
                            .child(
                                Switch::new("mcp-enabled")
                                    .checked(enabled)
                                    .on_click(cx.listener(|this, on: &bool, _, cx| this.set_mcp_enabled(*on, cx))),
                            ),
                    )
                    .when_some(token.clone().filter(|_| enabled), |el, token| {
                        let shown = token.clone();
                        el.child(crate::theme_ui::rule(look)).child(
                            row()
                                .child(label("访问令牌", format!("{shown}(保存在 Windows 凭据管理器里)")))
                                .child(
                                    Button::new("copy-token").small().label("复制").on_click(cx.listener(
                                        move |_, _, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(token.clone())),
                                    )),
                                )
                                .child(
                                    Button::new("new-token")
                                        .small()
                                        .ghost()
                                        .label("重新生成")
                                        .on_click(cx.listener(|this, _, _, cx| this.regenerate_mcp_token(cx))),
                                ),
                        )
                    })
                    .when_some(command, |el, command| {
                        let shown = command.clone();
                        el.child(crate::theme_ui::rule(look)).child(
                            row()
                                .items_start()
                                .child(label("接入 Claude Code", shown).child(
                                    div().text_xs().text_color(look.paper_muted).child(command_note),
                                ))
                                .child(
                                    Button::new("copy-command").small().label("复制命令").on_click(cx.listener(
                                        move |_, _, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(command.clone())),
                                    )),
                                ),
                        )
                    })
            })
            .when(dev, |el| el.child(self.render_debug_rows(cx)))
    }
}

/// 查一个词(不记历史),等这次的页面加载完、在线词典查完(各有上限),再静止一会儿。
/// 返回页面是否在上限之内加载完。
async fn look_up_and_wait(this: &WeakEntity<MainWindow>, word: &str, cx: &mut AsyncWindowContext) -> Result<bool, String> {
    let gone = |_| "主窗口已关闭".to_string();
    let query = this
        .update_main(cx, |this, window, cx| {
            this.set_view(View::Lookup, window, cx);
            this.lookup_unrecorded(word, window, cx)
        })
        .map_err(gone)?
        .ok_or("word 不能是空的")?;
    let start = Instant::now();
    let mut ready = false;
    while start.elapsed() < PAGE_TIMEOUT {
        if this.update(cx, |this, _| this.max_ready >= query && this.page_ready()).map_err(gone)? {
            ready = true;
            break;
        }
        cx.background_executor().timer(POLL).await;
    }
    let start = Instant::now();
    while ready && start.elapsed() < ONLINE_TIMEOUT {
        if this.update(cx, |this, cx| this.online_idle(cx)).map_err(gone)? {
            break;
        }
        cx.background_executor().timer(POLL).await;
    }
    cx.background_executor().timer(SETTLE).await;
    Ok(ready)
}

fn word_arg(args: &Value) -> Result<String, String> {
    let word = arg(args, "word")?.trim().to_string();
    if word.is_empty() { Err("word 不能是空的".into()) } else { Ok(word) }
}

fn dict_key_of(this: &WeakEntity<MainWindow>, id: &str, cx: &mut AsyncWindowContext) -> Result<usize, String> {
    this.update(cx, |this, _| this.dict_key(id))
        .map_err(|_| "主窗口已关闭".to_string())?
        .ok_or_else(|| format!("没有启用标识为 {id} 的词典;先用 list_targets 看有哪些"))
}

/// 预览:在主窗口里查一个词,等页面加载完,截下主窗口。返回内容和页面是否加载完。
async fn preview(
    this: &WeakEntity<MainWindow>,
    args: &Value,
    cx: &mut AsyncWindowContext,
) -> Result<(Vec<Content>, bool), String> {
    let gone = |_| "主窗口已关闭".to_string();
    let word = word_arg(args)?;
    let key = match args.get("dict").and_then(Value::as_str) {
        Some(id) => Some(dict_key_of(this, id, cx)?),
        None => None,
    };
    let hwnd = this.update(cx, |this, _| this.own_hwnd).map_err(gone)?;
    if !screen::is_visible(hwnd) || screen::is_minimized(hwnd) {
        return Err(NOT_SHOWN.into());
    }
    let ready = look_up_and_wait(this, &word, cx).await?;
    if let Some(key) = key {
        this.update(cx, |this, cx| this.scroll_to_dict(key, cx)).map_err(gone)?;
        cx.background_executor().timer(SCROLL_SETTLE).await;
    }
    // 截图和编码放到后台线程
    let png = cx.background_spawn(async move { crate::snapshot::capture_png(hwnd) }).await?.bytes;
    let note = if ready { "" } else { "(页面还没有加载完,截图可能不完整)" };
    Ok((vec![Content::Text(format!("已在主窗口查询「{word}」,下面是截图。{note}")), Content::Png(png)], ready))
}

/// 查看词条结构:查词(不要求主窗口可见),在主窗口执行程序内置的脚本,整理后返回。
async fn inspect(
    this: &WeakEntity<MainWindow>,
    args: &Value,
    cx: &mut AsyncWindowContext,
) -> Result<(Vec<Content>, bool), String> {
    let word = word_arg(args)?;
    let key = dict_key_of(this, arg(args, "dict")?, cx)?;
    let ready = look_up_and_wait(this, &word, cx).await?;
    // 固定脚本,词典编号只以数字拼进去;`return (` 包一层,免得脚本开头的注释让 return 提前结束
    let script = format!("return (\n{}\n);", render::inspect::script(key));
    let result = eval_main(this, &script, INSPECT_TIMEOUT, cx).await?;
    if result["ok"] != json!(true) {
        return Err(format!("读取词条结构失败:{}", result["error"]));
    }
    let raw: render::inspect::Raw =
        serde_json::from_value(result["value"].clone()).map_err(|e| format!("读取词条结构失败:{e}"))?;
    let summary = render::inspect::summarize(raw)?;
    Ok((vec![Content::Text(serde_json::to_string_pretty(&summary).unwrap_or_default())], ready))
}

/// 在主窗口的页面里执行一段脚本(同调试接口的 eval),返回 `{ok, value}` 或 `{ok: false, error}`。
async fn eval_main(
    this: &WeakEntity<MainWindow>,
    script: &str,
    timeout: Duration,
    cx: &mut AsyncWindowContext,
) -> Result<Value, String> {
    let (tx, rx) = async_channel::bounded::<String>(1);
    let wrapped = crate::debug::server::wrap_script(script);
    this.update(cx, |this, cx| {
        this.webview
            .read(cx)
            .raw()
            .evaluate_script_with_callback(&wrapped, move |raw| {
                let _ = tx.try_send(raw);
            })
            .map_err(|e| format!("执行脚本失败: {e}"))
    })
    .map_err(|_| "主窗口已关闭".to_string())??;
    let start = Instant::now();
    loop {
        if let Ok(raw) = rx.try_recv() {
            return Ok(crate::debug::server::unwrap_result(&raw));
        }
        if start.elapsed() >= timeout {
            return Err("页面没有及时回应".into());
        }
        cx.background_executor().timer(POLL).await;
    }
}

#[cfg(test)]
mod tests {
    // 不能 `use super::*`:那样会连 gpui 的 `test` 属性宏一起引入,盖过标准的 #[test]
    use super::{RECENT, Stats, connect_command};
    use std::time::Instant;

    /// A-14:接入命令逐字等于核实过的写法
    #[test]
    fn a14_connect_command() {
        assert_eq!(
            connect_command("http://127.0.0.1:47821/mcp", "ab12"),
            "claude mcp add --transport http --scope user qingyu http://127.0.0.1:47821/mcp --header \"Authorization: Bearer ab12\""
        );
    }

    #[test]
    fn stats_keep_recent() {
        let mut s = Stats::default();
        for i in 0..25 {
            s.record(if i % 2 == 0 { "get_theme" } else { "preview" }, i != 3, Instant::now(), None);
        }
        let v = s.json();
        assert_eq!(v["calls"], 25);
        assert_eq!(v["recent"].as_array().unwrap().len(), RECENT);
        assert_eq!(v["last"]["seq"], 25);
        assert_eq!(v["recent"][0]["seq"], 6);
    }
}
