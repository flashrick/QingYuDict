//! 主题和词典样式的运行时修改:设置页和 MCP 都走这里(同一条路径)。
//!
//! - 主题:预设主题只记编号;改过的主题存成 `%APPDATA%\QingYuDict\themes\current.toml`,
//!   配置里的主题编号记为 0。
//! - 词典样式:每本词典一个用户覆盖样式文件 `%APPDATA%\QingYuDict\styles\<标识>.css`,
//!   在词典自带的样式之后加载。不改动词典文件本身,删掉这个文件就恢复默认。
//!
//! 修改即时生效:主窗口和所有取词框都重新加载页面。

use std::collections::HashMap;
use std::path::PathBuf;

use gpui_kit::*;
use render::Theme;
use render::theme_file::ThemeFile;

use crate::manager::{Slot, SlotState};
use crate::window::MainWindow;

/// 可以调整样式的一本词典。
pub(crate) struct StyleTarget {
    /// 稳定的标识,也是样式文件名(不含扩展名)
    pub id: String,
    pub name: String,
    pub online: bool,
    pub enabled: bool,
    pub has_override: bool,
}

pub(crate) fn themes_dir() -> PathBuf {
    settings::dirs().themes()
}

fn styles_dir() -> PathBuf {
    settings::dirs().styles()
}

fn custom_theme_path() -> PathBuf {
    themes_dir().join("current.toml")
}

/// 读出自定义主题文件并校验。
pub(crate) fn read_custom_theme() -> Result<Theme, String> {
    std::fs::read_to_string(custom_theme_path())
        .map_err(|e| format!("读不到自定义主题: {e}"))
        .and_then(|t| ThemeFile::from_toml(&t))
        .and_then(|f| f.to_theme(true))
}

/// 自定义主题文件是否存在(外观页的"自定义"卡片据此显示)
pub(crate) fn custom_theme_exists() -> bool {
    custom_theme_path().is_file()
}

/// 启动时读入主题:编号 1..=20 是预设;0 是自定义主题文件,读不出来就退回默认主题。
pub(crate) fn load_theme(number: u8) -> (Theme, Option<String>) {
    if number != 0 {
        return (Theme::preset(number).unwrap_or_default(), None);
    }
    let loaded = read_custom_theme();
    match loaded {
        Ok(t) => (t, None),
        Err(e) => (Theme::default(), Some(format!("{e};已改用默认主题"))),
    }
}

impl Slot {
    /// 这本词典的样式标识。本地词典:文件名加路径的校验码(同名词典互不影响);在线词典:`online-<标识>`。
    pub(crate) fn style_id(&self, online_ids: &[&'static str]) -> String {
        match self.state {
            SlotState::Online { index, .. } => format!("online-{}", online_ids.get(index).copied().unwrap_or("x")),
            _ => {
                let stem = self.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                let short: String = stem.chars().filter(|c| c.is_alphanumeric()).take(24).collect();
                let mut h: u64 = 0xcbf29ce484222325;
                for b in self.path.to_string_lossy().to_lowercase().bytes() {
                    h ^= b as u64;
                    h = h.wrapping_mul(0x100000001b3);
                }
                format!("{short}-{:08x}", h as u32)
            }
        }
    }
}

impl MainWindow {
    pub(crate) fn online_ids(&self) -> Vec<&'static str> {
        self.store.online_dicts().iter().map(|d| d.0).collect()
    }

    /// 从磁盘读入各词典的覆盖样式(只在启动时做一次)。
    /// 文件可能被人手改过,读入时同样要校验;不合规的不使用、不删除,记进 `rejected_styles`。
    pub(crate) fn load_user_styles(&mut self) {
        if !self.persist {
            return;
        }
        let Ok(dir) = std::fs::read_dir(styles_dir()) else { return };
        for entry in dir.flatten() {
            let path = entry.path();
            let Some(stem) = path.file_stem().map(|s| s.to_string_lossy().into_owned()) else { continue };
            if path.extension().is_none_or(|e| e != "css") {
                continue;
            }
            let checked = std::fs::read_to_string(&path)
                .map_err(|e| format!("读不出来: {e}"))
                .and_then(|css| render::user_css::validate(&css));
            match checked {
                Ok(css) => {
                    self.user_styles.insert(stem, css);
                }
                Err(reason) => {
                    self.rejected_styles.insert(stem, reason);
                }
            }
        }
    }

    /// 启动时被忽略的覆盖样式,在状态栏说明(词典列表加载之后调用,才有词典的名字)。
    pub(crate) fn rejected_styles_notice(&self) -> Option<String> {
        if self.rejected_styles.is_empty() {
            return None;
        }
        let ids = self.online_ids();
        // 只说词典列表里还有的词典(已移除的词典留下的文件不提)
        let names: Vec<String> = self
            .rejected_styles
            .keys()
            .filter_map(|id| self.slots.iter().find(|s| &s.style_id(&ids) == id).map(|s| s.name()))
            .collect();
        Some(match names.as_slice() {
            [] => return None,
            [one] => format!("{one} 的自定义样式不合规,已忽略"),
            many => format!("{} 本词典的自定义样式不合规,已忽略", many.len()),
        })
    }

    /// 把覆盖样式按"词典编号 → 样式"交给 `Store`(词典列表或样式变化后调用)。
    pub(crate) fn sync_user_styles(&mut self) {
        let ids = self.online_ids();
        let mut by_key = HashMap::new();
        let mut inverted = std::collections::HashSet::new();
        let mut local = 0usize;
        for s in self.slots.iter().filter(|s| s.enabled) {
            let key = match s.state {
                SlotState::Ready(_) => {
                    local += 1;
                    local - 1
                }
                SlotState::Online { index, .. } => crate::store::ONLINE_KEY_BASE + index,
                _ => continue,
            };
            if let Some(css) = self.user_styles.get(&s.style_id(&ids)) {
                by_key.insert(key, css.clone());
            }
            if s.invert_dark && !s.is_online() {
                inverted.insert(key);
            }
        }
        self.store.set_user_styles(by_key);
        self.store.set_inverted(inverted);
    }

    /// 让改动在所有窗口里生效。
    pub(crate) fn reload_everywhere(&mut self, cx: &mut Context<Self>) {
        self.reload_page(cx);
        self.popups_theme_changed(cx);
    }

    // ---------------- 主题 ----------------

    /// 换成任意一个主题,立即生效并保存。
    pub(crate) fn apply_theme(&mut self, theme: Theme, cx: &mut Context<Self>) -> Result<(), String> {
        if theme.number == 0 && self.persist {
            let dir = themes_dir();
            std::fs::create_dir_all(&dir)
                .and_then(|_| std::fs::write(dir.join("current.toml"), ThemeFile::from_theme(&theme).to_toml()))
                .map_err(|e| format!("主题没有保存: {e}"))?;
        }
        crate::theme_ui::apply(&theme, cx);
        self.look = crate::theme_ui::Look::new(&theme);
        if theme.number == 0 {
            self.custom_card = Some(Ok(theme.clone()));
        }
        self.store.set_theme(theme);
        self.reload_everywhere(cx);
        self.save_settings(cx);
        cx.refresh_windows();
        Ok(())
    }

    /// 切换到第 `n` 套预设主题。
    pub(crate) fn set_theme(&mut self, n: u8, cx: &mut Context<Self>) {
        if let Some(theme) = Theme::preset(n) {
            let _ = self.apply_theme(theme, cx);
        }
    }

    /// 重新读一次自定义主题文件,给外观页的"自定义"卡片用。
    pub(crate) fn refresh_custom_card(&mut self) {
        self.custom_card = if !self.persist {
            // 不保存设置时不读写主题文件;用着自定义主题时卡片就是它
            (self.look.theme.number == 0).then(|| Ok(self.look.theme.clone()))
        } else {
            custom_theme_exists().then(read_custom_theme)
        };
    }

    /// 重新读自定义主题文件并换上(外观页的"自定义"卡片;调试操作 `set_theme {custom: true}`)。
    /// 读不出来或校验不过时主题不变,在状态栏说明原因。
    pub(crate) fn load_custom(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let read = if self.persist {
            read_custom_theme()
        } else {
            self.custom_card.clone().unwrap_or_else(|| Err("还没有自定义主题".into()))
        };
        let result = read.and_then(|theme| self.apply_theme(theme, cx));
        self.refresh_custom_card();
        if let Err(e) = &result {
            self.set_status(format!("自定义主题没有换上:{e}"), cx);
        }
        result
    }

    /// 当前主题的文件形式(JSON)。
    pub(crate) fn theme_json(&self) -> serde_json::Value {
        serde_json::to_value(ThemeFile::from_theme(&self.look.theme)).unwrap_or_default()
    }

    /// 用一份"只写要改的项"的 JSON 修改当前主题。整份校验通过才生效,否则不动。
    pub(crate) fn patch_theme(&mut self, patch: &serde_json::Value, cx: &mut Context<Self>) -> Result<serde_json::Value, String> {
        if !patch.is_object() {
            return Err("要改的内容应该是一个对象,如 {\"colors\": {\"accent\": \"#FF6600\"}}".into());
        }
        let mut current = self.theme_json();
        merge(&mut current, patch);
        let file: ThemeFile = serde_json::from_value(current).map_err(|e| format!("主题内容不对: {e}"))?;
        let theme = file.to_theme(true)?;
        self.apply_theme(theme, cx)?;
        Ok(self.theme_json())
    }

    // ---------------- 词典样式 ----------------

    /// 一本词典的样式状态(词典页用):有覆盖样式、有被忽略的样式,或都没有
    pub(crate) fn style_state(&self, slot: &Slot) -> StyleState {
        let id = slot.style_id(&self.online_ids());
        if self.user_styles.contains_key(&id) {
            StyleState::Custom
        } else if self.rejected_styles.contains_key(&id) {
            StyleState::Rejected
        } else {
            StyleState::Default
        }
    }

    pub(crate) fn style_targets(&self) -> Vec<StyleTarget> {
        let ids = self.online_ids();
        self.slots
            .iter()
            .filter(|s| s.is_usable())
            .map(|s| {
                let id = s.style_id(&ids);
                StyleTarget {
                    has_override: self.user_styles.contains_key(&id),
                    id,
                    name: s.name(),
                    online: s.is_online(),
                    enabled: s.enabled,
                }
            })
            .collect()
    }

    fn check_target(&self, id: &str) -> Result<(), String> {
        if self.style_targets().iter().any(|t| t.id == id) {
            Ok(())
        } else {
            Err(format!("没有标识为 {id} 的词典;先用 list_targets 看有哪些"))
        }
    }

    pub(crate) fn user_style(&self, id: &str) -> Result<String, String> {
        self.check_target(id)?;
        Ok(self.user_styles.get(id).cloned().unwrap_or_default())
    }

    /// 词典页的"恢复默认样式":按词典在列表里的位置。
    pub(crate) fn reset_style_at(&mut self, slot: usize, cx: &mut Context<Self>) -> Result<(), String> {
        let ids = self.online_ids();
        let id = self.slots.get(slot).ok_or_else(|| format!("没有第 {slot} 本词典"))?.style_id(&ids);
        self.set_user_style(&id, "", cx)
    }

    /// 写入一本词典的覆盖样式;空内容等于恢复默认。
    pub(crate) fn set_user_style(&mut self, id: &str, css: &str, cx: &mut Context<Self>) -> Result<(), String> {
        self.check_target(id)?;
        let css = render::user_css::validate(css)?;
        let path = styles_dir().join(format!("{id}.css"));
        // 写入或恢复之后,启动时记下的"不合规"就不再适用
        let was_rejected = self.rejected_styles.remove(id).is_some();
        if css.is_empty() {
            self.user_styles.remove(id);
            if self.persist {
                let _ = std::fs::remove_file(&path);
            }
        } else {
            if self.persist {
                std::fs::create_dir_all(styles_dir())
                    .and_then(|_| std::fs::write(&path, &css))
                    .map_err(|e| format!("样式没有保存: {e}"))?;
            }
            self.user_styles.insert(id.to_string(), css);
        }
        self.sync_user_styles();
        self.reload_everywhere(cx);
        if was_rejected {
            self.refresh_status(cx);
        }
        cx.notify();
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StyleState {
    Default,
    Custom,
    /// 启动时读到的样式文件不合规,没有使用(D3)
    Rejected,
}

/// 把 `patch` 里的项逐层覆盖到 `base` 上。`null` 表示去掉这一项(如 accent_paper)。
fn merge(base: &mut serde_json::Value, patch: &serde_json::Value) {
    match (base, patch) {
        (serde_json::Value::Object(b), serde_json::Value::Object(p)) => {
            for (k, v) in p {
                if v.is_null() {
                    b.remove(k);
                } else {
                    merge(b.entry(k.clone()).or_insert(serde_json::Value::Null), v);
                }
            }
        }
        (b, p) => *b = p.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::merge;
    use serde_json::json;

    #[test]
    fn deep_merge() {
        let mut base = json!({"name": "a", "colors": {"accent": "#111111", "accent_paper": "#222222"}, "shape": {"r": 1}});
        merge(&mut base, &json!({"colors": {"accent": "#FF6600", "accent_paper": null}, "shape": {"r": 8}}));
        assert_eq!(base, json!({"name": "a", "colors": {"accent": "#FF6600"}, "shape": {"r": 8}}));
    }

    /// A-07:`merge` 里 null 去掉 accent_paper 后,读回的 accent_paper() 等于 accent
    #[test]
    fn a07_null_accent_paper() {
        use render::theme_file::ThemeFile;
        let mut v = serde_json::to_value(ThemeFile::from_theme(&render::Theme::preset(12).unwrap())).unwrap();
        assert!(v["colors"]["accent_paper"].is_string());
        merge(&mut v, &json!({"colors": {"accent_paper": null}}));
        let t = serde_json::from_value::<ThemeFile>(v).unwrap().to_theme(true).unwrap();
        assert_eq!(t.palette.accent_paper(), t.palette.accent);
    }
}
