//! 启动时怎样决定用哪份设置、要不要写回(第 5 阶段 D5)。纯函数,不读写文件。

use std::path::PathBuf;

use settings::{DictEntry, Settings};

/// 启动时决定的设置
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Boot {
    pub settings: Settings,
    /// 是否把改动写回 `settings.toml`
    pub persist: bool,
    /// 设置文件读不出来时的原因
    pub load_error: Option<String>,
    /// 改正了无效值时的说明(只提示一次,下次保存时写回)
    pub notice: Option<String>,
}

impl Boot {
    /// 标题栏上要显示的提示:读不出来时说明"本次的改动不会保存";否则是改正无效值的说明。
    pub fn status(&self) -> Option<String> {
        match (&self.load_error, &self.notice) {
            (Some(e), _) => Some(format!("{e};本次的改动不会保存")),
            (None, Some(n)) => Some(n.clone()),
            (None, None) => None,
        }
    }
}

/// `args`:命令行里的词典路径;`loaded`:读设置文件的结果。
///
/// - 有路径时只用这些词典,不写回(开发用的入口);
/// - 设置文件读不出来时用默认设置,不写回,免得覆盖用户的文件;
/// - 读出来之后改正无效值(`Settings::normalize`)。
pub(crate) fn decide(args: Vec<PathBuf>, loaded: Result<Settings, String>) -> Boot {
    let from_args = !args.is_empty();
    let (mut settings, load_error) = match loaded {
        Ok(s) => (s, None),
        Err(e) => (Settings::default(), Some(e)),
    };
    if from_args {
        settings.dicts = args.into_iter().map(DictEntry::local).collect();
    }
    let notes = settings.normalize();
    let notice = (!notes.is_empty()).then(|| format!("设置里有 {} 处无效的值,已改正:{}", notes.len(), notes.join(";")));
    Boot { persist: !from_args && load_error.is_none(), settings, load_error, notice }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved() -> Settings {
        Settings { theme: 4, dicts: vec![DictEntry::local(r"C:\a.mdx"), DictEntry::local(r"C:\b.mdx")], ..Settings::default() }
    }

    /// A-07:命令行有没有词典路径 × 设置文件读不读得出
    #[test]
    fn a07_four_combinations() {
        let b = decide(vec![], Ok(saved()));
        assert_eq!((b.persist, b.status()), (true, None));
        assert_eq!(b.settings, saved());

        let b = decide(vec![r"C:\c.mdx".into()], Ok(saved()));
        assert!(!b.persist);
        assert_eq!(b.settings.theme, 4, "其余设置照用");
        assert_eq!(b.settings.dicts, vec![DictEntry::local(r"C:\c.mdx")]);
        assert_eq!(b.status(), None);

        let b = decide(vec![], Err("配置文件格式错误: x".into()));
        assert!(!b.persist);
        assert_eq!(b.settings, Settings::default());
        assert_eq!(b.status().as_deref(), Some("配置文件格式错误: x;本次的改动不会保存"));

        let b = decide(vec![r"C:\c.mdx".into()], Err("配置文件格式错误: x".into()));
        assert!(!b.persist);
        assert_eq!(b.settings.dicts.len(), 1);
        assert!(b.status().unwrap().contains("本次的改动不会保存"));
    }

    #[test]
    fn invalid_values_are_fixed_with_a_notice() {
        let mut s = saved();
        s.theme = 25;
        s.capture_interval_ms = 50;
        let b = decide(vec![], Ok(s));
        assert!(b.persist);
        assert_eq!((b.settings.theme, b.settings.capture_interval_ms), (9, 300));
        let status = b.status().unwrap();
        assert!(status.starts_with("设置里有 2 处无效的值,已改正"), "{status}");
    }
}
