//! 设置页:在主窗口内整页切换(设计文档第 6 节)。
//! 侧栏变成设置导航,右侧是 gpui 原生界面,期间 WebView 隐藏。

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{Disableable as _, Icon, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use render::Theme;
use render::theme::{PRESET_COUNT, Selection};

use crate::manager::{Slot, SlotState};
use crate::theme_ui::hsla;
use crate::window::{MainWindow, ROW_HEIGHT, SIDEBAR_WIDTH, View};

/// 拖动中的词典(设置 · 词典的拖动排序,第 5 阶段 D1)
#[derive(Debug, Clone, Copy)]
struct DraggedDict {
    slot: u64,
}

/// 拖动时跟着鼠标的半透明行
#[derive(Clone)]
pub(crate) struct DragPreview {
    pub name: SharedString,
    pub bg: Hsla,
    pub text: Hsla,
    pub border: Hsla,
    pub radius: Pixels,
}

impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py_1p5()
            .min_w(px(200.))
            .rounded(self.radius)
            .border(px(1.))
            .border_color(self.border)
            .bg(self.bg)
            .text_color(self.text)
            .text_sm()
            .opacity(0.85)
            .cursor_grabbing()
            .child(self.name.clone())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SettingsTab {
    Dicts,
    Translate,
    /// 英文朗读的口音
    Speech,
    /// AI 改句:AI 服务的密钥、默认风格、快捷键
    Ai,
    Appearance,
    /// 快捷键与取词(第 10 阶段 K-01:原来的"快捷取词"页并进来)
    Capture,
    /// 生词本与历史(第 9 阶段 D4)
    Words,
    /// 同步(第 11 阶段 12.18)
    Sync,
    /// 浏览器扩展(第 15 阶段)
    Browser,
    Developer,
    /// 关于与更新(自动更新验收 U-23)
    About,
}

impl SettingsTab {
    const ALL: [SettingsTab; 11] = [
        Self::Dicts,
        Self::Translate,
        Self::Speech,
        Self::Ai,
        Self::Appearance,
        Self::Capture,
        Self::Words,
        Self::Sync,
        Self::Browser,
        Self::Developer,
        Self::About,
    ];

    /// 调试接口里的名字(`settings/<名字>`)
    pub(crate) fn slug(self) -> &'static str {
        match self {
            Self::Dicts => "dicts",
            Self::Translate => "translate",
            Self::Speech => "speech",
            Self::Ai => "ai",
            Self::Appearance => "appearance",
            Self::Capture => "shortcuts",
            Self::Words => "words",
            Self::Sync => "sync",
            Self::Browser => "browser",
            Self::Developer => "developer",
            Self::About => "about",
        }
    }

    pub(crate) fn from_slug(s: &str) -> Option<Self> {
        // 旧地址 `capture` 打开合并后的页(W-23)
        if s == "capture" {
            return Some(Self::Capture);
        }
        Self::ALL.into_iter().find(|t| t.slug() == s)
    }

    /// 页面里"去设置"要打开的页:`data-settings` 的值;没有或不认识时是翻译引擎页
    pub(crate) fn from_page(tab: Option<&str>) -> Self {
        tab.and_then(Self::from_slug).unwrap_or(Self::Translate)
    }

    fn label(self) -> &'static str {
        match self {
            Self::Dicts => "词典",
            Self::Translate => "翻译引擎",
            Self::Speech => "英文朗读",
            Self::Ai => "AI 改句",
            Self::Appearance => "外观",
            Self::Capture => "快捷键与取词",
            Self::Words => "生词本与历史",
            Self::Sync => "同步",
            Self::Browser => "浏览器扩展",
            Self::Developer => "开发者",
            Self::About => "关于",
        }
    }
}

impl MainWindow {
    pub(crate) fn render_settings_nav(&self, current: SettingsTab, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let style = look.theme.shape.selection;
        v_flex().w(px(SIDEBAR_WIDTH)).h_full().flex_shrink_0().px_2().gap_0p5().children(
            SettingsTab::ALL.into_iter().enumerate().map(|(i, tab)| {
                let selected = tab == current;
                let mut row = h_flex()
                    .id(("settings-nav", i))
                    .h(px(ROW_HEIGHT + 4.))
                    .px_2()
                    .gap_2()
                    .items_center()
                    .rounded(look.radius)
                    .text_sm()
                    .text_color(if selected { look.shell_text } else { look.shell_muted })
                    .cursor_pointer()
                    .hover(|s| s.bg(look.hover))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.set_view(View::Settings(tab), window, cx)
                    }));
                if selected {
                    row = match style {
                        Selection::Fill => row.rounded(px(0.)).bg(look.accent).text_color(look.accent_on),
                        Selection::SoftPill => row.bg(look.accent_soft).text_color(look.accent),
                        Selection::SolidPill => row
                            .rounded_full()
                            .bg(look.accent)
                            .text_color(look.accent_on)
                            .font_weight(FontWeight::BOLD),
                        Selection::Dot => row.child(div().size(px(5.)).rounded_full().bg(look.accent)),
                        Selection::BoldTrailingDot => row.font_weight(FontWeight::BOLD),
                    };
                }
                row.child(tab.label())
            }),
        )
    }

    pub(crate) fn render_settings_content(&self, tab: SettingsTab, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let body = match tab {
            SettingsTab::Dicts => self.render_dicts_page(cx).into_any_element(),
            SettingsTab::Appearance => self.render_appearance_page(cx).into_any_element(),
            SettingsTab::Translate => self.render_translators_page(cx).into_any_element(),
            SettingsTab::Speech => self.render_speech_page(cx).into_any_element(),
            SettingsTab::Ai => self.render_ai_page(cx).into_any_element(),
            SettingsTab::Capture => self.render_capture_page(cx).into_any_element(),
            SettingsTab::Words => self.render_words_page(cx).into_any_element(),
            SettingsTab::Sync => self.render_sync_page(cx).into_any_element(),
            SettingsTab::Browser => self.render_browser_page(cx).into_any_element(),
            SettingsTab::Developer => self.render_developer_page(cx).into_any_element(),
            SettingsTab::About => self.render_about_page(cx).into_any_element(),
        };
        let (inset, border) = look.theme.shape.paper_card.unwrap_or((0., 0.));
        div().flex_1().h_full().min_w_0().pr(px(inset)).pb(px(inset)).child(
            v_flex()
                .id("settings-content")
                .track_scroll(&self.settings_scroll)
                .size_full()
                .overflow_y_scroll()
                .bg(look.paper_bg)
                .text_color(look.paper_text)
                .border(px(border))
                .border_color(look.paper_line)
                .when(border == 0., |el| el.border_l(look.line).border_color(look.shell_line))
                .p_6()
                .gap_4()
                .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child(tab.label()))
                .child(body),
        )
    }

    // ---------------- 词典 ----------------

    fn render_dicts_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let count = self.slots.len();
        let mut rows: Vec<AnyElement> = Vec::new();
        for (i, s) in self.slots.iter().enumerate() {
            rows.push(self.render_dict_row(i, s, cx).into_any_element());
            // 移除前确认(A-05),与删除生词本相同的确认行
            if self.remove_confirming == Some(s.id) {
                let id = s.id;
                rows.push(
                    crate::sidebar::confirm_row(
                        look,
                        format!("从列表里移除「{}」?词典文件不会删除,以后可以再添加。", s.name()),
                        "移除",
                        ("dict-remove-yes", i),
                        ("dict-remove-no", i),
                        cx.listener(move |this, _, window, cx| {
                            this.remove_confirming = None;
                            let _ = this.remove_dict(id, window, cx);
                        }),
                        cx.listener(|this, _, _, cx| {
                            this.remove_confirming = None;
                            cx.notify();
                        }),
                    )
                    .into_any_element(),
                );
            }
        }
        let accent = look.accent;
        v_flex()
            .gap_3()
            .child(div().text_sm().text_color(look.paper_muted).child(
                "查词时按这里的顺序显示结果,拖动左边的手柄调整顺序。移除只是不再使用,不会删除词典文件。",
            ))
            // 添加按钮和添加结果放在列表上面(2026-11-19 复测:放在下面时,词典一多就要往下滚才看得到提示)
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(
                        Button::new("add-local")
                            .primary()
                            .label("添加本地词典")
                            .on_click(cx.listener(|this, _, window, cx| this.add_dicts(window, cx))),
                    )
                    .child(
                        Button::new("add-folder")
                            .label("添加文件夹")
                            .loading(self.folder_scan.running)
                            .disabled(self.folder_scan.running)
                            .on_click(cx.listener(|this, _, window, cx| this.pick_dict_folder(window, cx))),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(look.paper_muted)
                            .child("在线词典已在列表里,打开开关即可使用;默认不启用。"),
                    ),
            )
            // 最近一次添加的结果,留到下一次操作(B-02:原来只在标题栏里,字小、容易看漏)
            .when_some(self.settings_info.add_notice.clone(), |el, text| {
                el.child(
                    h_flex()
                        .id("add-notice")
                        .gap_2()
                        .items_center()
                        .px_3()
                        .py_2()
                        .rounded(look.radius)
                        .bg(look.accent_soft)
                        .text_sm()
                        .text_color(look.paper_text)
                        .child(Icon::new(gpui_kit::assets::IconName::Info).text_color(look.accent))
                        .child(text),
                )
            })
            .when(count == 0, |el| {
                el.child(
                    div()
                        .py_8()
                        .text_sm()
                        .text_color(look.paper_muted)
                        .child("还没有词典。点上面的按钮添加 MDX 词典,同名的 MDD 资源文件会自动关联。"),
                )
            })
            .child(
                v_flex()
                    .rounded(look.radius)
                    .when(count > 0, |el| el.border(look.line).border_color(look.paper_line))
                    .when(look.theme.shape.line_dashed, |el| el.border_dashed())
                    .children(rows)
                    // 列表末尾的放置区:放在这里表示"放到最后"
                    .when(count > 0, |el| {
                        el.child(
                            div()
                                .id("dict-drop-end")
                                .h(px(8.))
                                .drag_over::<DraggedDict>(move |st, _, _, _| st.border_t(px(2.)).border_color(accent))
                                .on_drop(cx.listener(move |this, d: &DraggedDict, window, cx| {
                                    this.drop_dict(d.slot, count, window, cx)
                                })),
                        )
                    }),
            )
    }

    /// 抓手光标(A-04):设置页里拖动排序时是握紧的手,停在手柄上是张开的手,其他时候不管
    pub(crate) fn sync_hand_cursor(&self, cx: &App) {
        use ::platform::cursor::Hand;
        use crate::window::View;
        let hand = match self.view {
            View::Settings(_) if cx.has_active_drag() => Some(Hand::Closed),
            View::Settings(_) if self.grip_hover.is_some() => Some(Hand::Open),
            _ => None,
        };
        ::platform::cursor::set(self.own_hwnd, hand);
    }

    /// 鼠标进出拖动手柄
    pub(crate) fn grip_hovered(&mut self, key: (bool, u64), hovered: bool, cx: &mut Context<Self>) {
        let before = self.grip_hover;
        if hovered {
            self.grip_hover = Some(key);
        } else if self.grip_hover == Some(key) {
            self.grip_hover = None;
        }
        if before != self.grip_hover {
            self.sync_hand_cursor(cx);
        }
    }

    /// 点 ×:先出确认行(A-05)
    pub(crate) fn ask_remove_dict(&mut self, id: u64, cx: &mut Context<Self>) {
        self.remove_confirming = Some(id);
        cx.notify();
    }

    /// 拖动后放在第 `before` 行前面(`before` 等于行数表示放到最后)
    fn drop_dict(&mut self, slot: u64, before: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(from) = self.slots.iter().position(|s| s.id == slot) {
            let _ = self.move_dict_to(slot, crate::manager::drop_position(from, before), window, cx);
        }
    }

    fn render_dict_row(&self, i: usize, s: &Slot, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let id = s.id;
        let failed = s.failure().is_some();
        let progress = match s.state {
            SlotState::Loading(Some(p)) => Some(p),
            _ => None,
        };
        let accent = look.accent;
        let hwnd = self.own_hwnd;
        let preview = DragPreview {
            name: s.name().into(),
            bg: look.paper_bg,
            text: look.paper_text,
            border: look.paper_line,
            radius: look.radius,
        };
        let dark = look.theme.is_dark();
        let style_note = match self.style_state(s) {
            crate::styling::StyleState::Default => None,
            crate::styling::StyleState::Custom => Some(("已自定义样式", look.paper_muted)),
            crate::styling::StyleState::Rejected => {
                Some(("自定义样式不合规,没有使用", hsla(render::theme::Rgb(0xD83A2E))))
            }
        };
        // 反色选项:只对已打开的本地词典显示(设计文档第 7 节)
        let invert = matches!(s.state, SlotState::Ready(_)).then_some(s.invert_dark);
        let grip_cell = (i == 0).then(|| self.grip_bounds.clone());
        h_flex()
            .id(("dict-row", id as usize))
            .px_3()
            .py_2p5()
            .gap_3()
            .items_center()
            .when(i > 0, |el| el.border_t(look.line).border_color(look.paper_line))
            .when(look.theme.shape.line_dashed, |el| el.border_dashed())
            // 拖到这一行上面:放在它前面,上边画一条强调色的线
            .drag_over::<DraggedDict>(move |st, _, _, _| st.border_t(px(2.)).border_color(accent))
            .on_drop(cx.listener(move |this, d: &DraggedDict, window, cx| this.drop_dict(d.slot, i, window, cx)))
            // 拖动手柄:只有这里能开始拖动
            .child(
                div()
                    .id(("dict-grip", id as usize))
                    // 记下位置(调试状态用)
                    .when_some(grip_cell, |el, cell| {
                        el.relative().child(
                            canvas(move |b, _, _| cell.set(Some(b)), |_, _, _, _| {}).absolute().top_0().left_0().size_full(),
                        )
                    })
                    .flex_shrink_0()
                    .p_0p5()
                    // 停在上面是张开的手,按住和拖动时是握紧的手(A-04)。拖动期间的光标取自这里的基本样式
                    .cursor_grabbing()
                    .hover(|s| s.cursor_grab())
                    .active(|s| s.cursor_grabbing())
                    .text_color(look.paper_muted)
                    .child(Icon::new(gpui_kit::assets::IconName::GripVertical).small())
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| this.grip_hovered((false, id), *h, cx)))
                    .on_drag(DraggedDict { slot: id }, move |_, _, _, cx| {
                        cx.stop_propagation();
                        ::platform::cursor::set(hwnd, Some(::platform::cursor::Hand::Closed));
                        let p = preview.clone();
                        cx.new(|_| p)
                    }),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(s.name()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(if failed { hsla(render::theme::Rgb(0xD83A2E)) } else { look.paper_muted })
                            .child(s.description()),
                    )
                    .when_some(progress, |el, p| {
                        el.child(div().h(px(3.)).child(Progress::new(("index-progress", i)).value(p * 100.)))
                    })
                    // 自定义样式(第 8 阶段 D7):有覆盖样式或被忽略的样式时,给一个恢复的入口
                    .when_some(style_note, |el, (note, color)| {
                        el.child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(div().text_xs().text_color(color).child(note))
                                .child(
                                    Button::new(("reset-style", id as usize))
                                        .link()
                                        .xsmall()
                                        .label("恢复默认样式")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Err(e) = this.reset_style_at(i, cx) {
                                                this.set_status(e, cx);
                                            }
                                        })),
                                ),
                        )
                    })
                    .when_some(invert, |el, on| {
                        el.child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(
                                    Checkbox::new(("invert", id as usize))
                                        .small()
                                        .checked(on)
                                        .label("深色主题下反色")
                                        .on_click(cx.listener(move |this, on: &bool, _, cx| {
                                            let _ = this.set_dict_invert(id, *on, cx);
                                        })),
                                )
                                .when(!dark, |el| {
                                    el.child(div().text_xs().text_color(look.paper_muted).child("换成深色主题后生效"))
                                }),
                        )
                    }),
            )
            .child(
                div()
                    .px_2()
                    .py_0p5()
                    .rounded(look.radius)
                    .border(px(1.))
                    .border_color(look.paper_line)
                    .text_xs()
                    .text_color(look.paper_muted)
                    .child(if s.is_online() { "在线" } else { "本地" }),
            )
            .child(
                Switch::new(("enabled", i))
                    .checked(s.enabled && !failed)
                    .disabled(!s.is_usable())
                    .on_click(cx.listener(move |this, on: &bool, window, cx| {
                        let _ = this.set_dict_enabled(id, *on, window, cx);
                    })),
            )
            // 预设的在线词典不能移除,只能停用;留一个等宽的空位保持对齐
            // × 放在固定宽度的格子里,在线词典那一行留同样的空格,两种行的开关才对齐(B-07)
            .child(div().w(px(32.)).flex_shrink_0().flex().justify_center().when(!s.is_online(), |el| {
                el.child(
                    Button::new(("remove", i))
                        .ghost()
                        .small()
                        .icon(IconName::Close)
                        .tooltip("移除")
                        .on_click(cx.listener(move |this, _, _, cx| this.ask_remove_dict(id, cx))),
                )
            }))
    }

    // ---------------- 快捷键与取词 ----------------

    /// 上半页程序内的快捷键(D5),下半页取词(D4)
    fn render_capture_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let enabled = self.settings.capture_enabled;
        let working = self.watcher.is_some();
        let interval = self.settings.capture_interval_ms;
        let row = || h_flex().py_3().gap_4().items_center();
        let heading = |t: &'static str| div().pt_2().text_base().font_weight(FontWeight::SEMIBOLD).child(t);
        let danger = crate::theme_ui::hsla(render::theme::Rgb(0xD83A2E));
        v_flex()
            .gap_1()
            .child(heading("程序内的快捷键"))
            .child(div().text_sm().text_color(look.paper_muted).child(
                "在主窗口里有效(焦点在搜索框、列表、词条区里都算)。点一格后按下新的组合键;Esc 取消,Backspace 或 Delete 设为未设置。",
            ))
            .child(self.render_shortcut_rows(cx))
            .child(div().pt_4().child(crate::theme_ui::rule(look)))
            .child(heading("快捷键取词"))
            .child(
                div().text_sm().text_color(look.paper_muted).child(
                    "在任意程序里选中文字,按住 Ctrl 连按两次 C,就会在鼠标位置弹出取词框。\
                     第一次 Ctrl+C 照常完成复制,不会被拦截。",
                ),
            )
            .child(
                row()
                    .child(
                        v_flex()
                            .flex_1()
                            .gap_1()
                            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child("启用 Ctrl+C+C 取词"))
                            .child(div().text_xs().text_color(look.paper_muted).child(if !enabled {
                                "已关闭,键盘钩子已卸下"
                            } else if working {
                                "正在监听"
                            } else {
                                "键盘钩子安装失败,取词不可用"
                            })),
                    )
                    .child(
                        Switch::new("capture-enabled")
                            .checked(enabled)
                            .on_click(cx.listener(|this, on: &bool, _, cx| this.set_capture_enabled(*on, cx))),
                    ),
            )
            .child(crate::theme_ui::rule(look))
            .child(
                row()
                    .child(
                        v_flex()
                            .flex_1()
                            .gap_1()
                            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child("两次按 C 的最长间隔"))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(look.paper_muted)
                                    .child(if [300, 400, 500, 700, 1000].contains(&interval) {
                                        "间隔短不容易误触发,间隔长按起来更从容".to_string()
                                    } else {
                                        // 手改设置文件得到的值不在按钮里,照样显示出来
                                        format!("现在是 {interval} 毫秒。间隔短不容易误触发,间隔长按起来更从容")
                                    }),
                            ),
                    )
                    .child(h_flex().gap_1().children([300u32, 400, 500, 700, 1000].into_iter().map(|ms| {
                        Button::new(("interval", ms as usize))
                            .small()
                            .label(format!("{ms} 毫秒"))
                            .when_else(ms == interval, |b| b.primary(), |b| b.ghost())
                            .disabled(!enabled)
                            .on_click(cx.listener(move |this, _, _, cx| this.set_capture_interval(ms, cx)))
                    }))),
            )
            .child(crate::theme_ui::rule(look))
            .child(
                row()
                    .child(
                        v_flex()
                            .flex_1()
                            .gap_1()
                            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child("取词组合键"))
                            .child(div().text_xs().text_color(look.paper_muted).child(
                                "选中文字后按它就查,不需要先复制。至少要有两个修饰键,如 Ctrl+Alt+Q",
                            ))
                            .when_some(self.hotkey_error(), |el, e| {
                                el.child(div().text_xs().text_color(danger).child(e))
                            }),
                    )
                    .child(self.render_hotkey_cell(cx)),
            )
            .children(self.shortcut_feedback(crate::shortcuts::Act::CaptureHotkey, danger, cx))
            .child(div().pt_4().child(crate::theme_ui::rule(look)))
            .child(heading("鼠标取词"))
            .child(self.render_select_section(cx))
            .child(crate::theme_ui::rule(look))
            .child(
                div().pt_3().text_xs().text_color(look.paper_muted).child(
                    "已知限制:以管理员权限运行的程序里收不到按键和鼠标;个别安全软件会提示键盘或鼠标钩子;\
                     模拟复制的那一次会留在 Win+V 的剪贴板历史里。",
                ),
            )
    }

    // ---------------- 外观 ----------------

    fn render_appearance_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let current = look.theme.number;
        // 20 套预设,自定义主题文件存在时后面多一张"自定义"卡片(第 8 阶段 D6),编号记为 0
        let mut cards: Vec<(Theme, String)> =
            (1..=PRESET_COUNT).filter_map(Theme::preset).map(|t| (t.clone(), t.display_name())).collect();
        if let Some(custom) = &self.custom_card {
            cards.push(match custom {
                Ok(t) => (t.clone(), format!("自定义 · {}", t.palette.name)),
                Err(_) => (Theme { number: 0, ..Theme::default() }, "自定义(文件有误)".to_string()),
            });
        }
        v_flex()
            .gap_3()
            .child(div().text_sm().text_color(look.paper_muted).child(if current == 0 {
                format!(
                    "现在用的是自定义主题「{}」(来自主题文件或 MCP)。点击预设可以换走,点「自定义」卡片换回来;\
                     手改了主题文件后,点「自定义」卡片就会重新读入。",
                    look.theme.palette.name
                )
            } else {
                "点击立即生效。".to_string()
            }))
            .child(div().grid().grid_cols(4).gap_3().children(cards.into_iter().map(|(t, name)| {
                let n = t.number;
                let p = &t.palette;
                let selected = n == current;
                v_flex()
                    .id(("theme", n as usize))
                    .gap_1p5()
                    .p_1p5()
                    .rounded(look.radius)
                    .border(px(2.))
                    .border_color(if selected { look.accent } else { look.paper_bg })
                    .cursor_pointer()
                    .hover(|s| s.bg(look.hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if n == 0 {
                            let _ = this.load_custom(cx);
                        } else {
                            this.set_theme(n, cx)
                        }
                    }))
                    .child(
                        // 缩略图:左侧外壳底色加一条强调色,右侧词条区底色
                        h_flex()
                            .h(px(52.))
                            .rounded(look.radius)
                            .overflow_hidden()
                            .border(px(1.))
                            .border_color(look.paper_line)
                            .child(
                                v_flex()
                                    .w(relative(0.34))
                                    .h_full()
                                    .bg(hsla(p.shell_bg))
                                    .justify_center()
                                    .px_1p5()
                                    .child(div().h(px(5.)).rounded_full().bg(hsla(p.accent))),
                            )
                            .child(div().flex_1().h_full().bg(hsla(p.paper_bg))),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(if selected { look.paper_text } else { look.paper_muted })
                            .child(name),
                    )
            })))
    }
}
