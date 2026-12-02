//! 版本号的解析与比较(U-02)。

use std::fmt;

/// `X.Y.Z`,按数字比较
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl Version {
    pub const fn new(major: u32, minor: u32, patch: u32) -> Self {
        Self { major, minor, patch }
    }

    /// 正好三段十进制数字;不接受前导零、空段、超出 `u32` 的数字
    pub fn parse(s: &str) -> Option<Version> {
        let mut it = s.split('.');
        let mut next = || -> Option<u32> {
            let p = it.next()?;
            if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) || (p.len() > 1 && p.starts_with('0')) {
                return None;
            }
            p.parse().ok()
        };
        let v = Version::new(next()?, next()?, next()?);
        if it.next().is_some() {
            return None;
        }
        Some(v)
    }

    /// 发布的 tag:可以带 `v`,`-` 或 `+` 之后的部分不算
    pub fn parse_tag(tag: &str) -> Option<Version> {
        let s = tag.trim();
        let s = s.strip_prefix(['v', 'V']).unwrap_or(s);
        let s = s.split(['-', '+']).next().unwrap_or("");
        Version::parse(s)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

#[cfg(test)]
mod tests {
    use super::Version;

    /// U-02
    #[test]
    fn u02_parse_and_compare() {
        let v = Version::new;
        assert_eq!(Version::parse_tag("v0.1.1"), Some(v(0, 1, 1)));
        assert_eq!(Version::parse_tag("0.1.1"), Some(v(0, 1, 1)));
        assert_eq!(Version::parse_tag("V2.0.0"), Some(v(2, 0, 0)));
        assert_eq!(Version::parse_tag("v1.2.3-beta.1"), Some(v(1, 2, 3)));
        assert_eq!(Version::parse_tag("v1.2.3+build5"), Some(v(1, 2, 3)));
        for bad in ["v1.2", "v1.2.3.4", "vx.1.0", "", "v", "v01.2.3", "v1..3", "v1.2.99999999999", "v-1.2.3"] {
            assert_eq!(Version::parse_tag(bad), None, "{bad:?}");
        }
        assert_eq!(Version::parse_tag(" v1.2.3 "), Some(v(1, 2, 3)), "首尾空白去掉");
        let cur = v(0, 1, 0);
        for newer in ["v0.1.1", "v0.2.0", "v1.0.0"] {
            assert!(Version::parse_tag(newer).unwrap() > cur, "{newer}");
        }
        for older in ["v0.1.0", "v0.0.9"] {
            assert!(Version::parse_tag(older).unwrap() <= cur, "{older}");
        }
        assert!(v(0, 10, 0) > v(0, 9, 0));
        assert_eq!(v(1, 2, 3).to_string(), "1.2.3");
        assert_eq!(crate::current_version().to_string(), env!("CARGO_PKG_VERSION"));
    }
}
