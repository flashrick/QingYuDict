//! GitHub "最新发布"的解析(U-03)和可信地址(U-04)。

use serde_json::Value;
use url::Url;

use crate::{UpdateError, Version, asset_name};

/// 附件大小的上限
pub const MAX_ASSET: u64 = 200 * 1024 * 1024;

/// 哪些下载地址可信
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trust {
    /// `https://github.com` 和 `https://*.githubusercontent.com`
    GitHub,
    /// 只信本机(`http://127.0.0.1`、`http://[::1]`);测试用的更新源(D8),发布构建里没有
    #[cfg(any(test, feature = "test-feed"))]
    Loopback,
}

impl Trust {
    pub fn allows(&self, url: &str) -> bool {
        let Ok(u) = Url::parse(url) else { return false };
        if !u.username().is_empty() || u.password().is_some() {
            return false;
        }
        match self {
            Trust::GitHub => {
                if u.scheme() != "https" || u.port().is_some() {
                    return false;
                }
                match u.host() {
                    Some(url::Host::Domain(h)) => {
                        let h = h.to_ascii_lowercase();
                        h == "github.com" || h == "api.github.com" || h.ends_with(".githubusercontent.com")
                    }
                    _ => false,
                }
            }
            #[cfg(any(test, feature = "test-feed"))]
            Trust::Loopback => {
                u.scheme() == "http"
                    && match u.host() {
                        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
                        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
                        _ => false,
                    }
            }
        }
    }
}

/// 一个可以安装的发布
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub tag: String,
    pub version: Version,
    pub asset: String,
    pub url: String,
    pub size: u64,
    /// 小写十六进制
    pub sha256: String,
    pub html_url: String,
    pub notes: String,
}

/// 检查的结果
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Check {
    UpToDate { latest: Option<String> },
    Available(Release),
    /// 有更高的版本,但它的附件不合格(不安装,只记日志)
    Rejected { tag: String, reason: String },
}

/// 解析 `releases/latest` 的回应。
pub fn parse_latest(status: u16, body: &str, trust: Trust, current: Version) -> Result<Check, UpdateError> {
    match status {
        200 => {}
        404 => return Ok(Check::UpToDate { latest: None }), // 还没有任何发布
        403 | 429 => return Err(UpdateError::RateLimited),
        s => return Err(UpdateError::BadResponse(format!("HTTP {s}"))),
    }
    let root: Value = serde_json::from_str(body).map_err(|e| UpdateError::BadResponse(format!("不是 JSON:{e}")))?;
    let tag = root.get("tag_name").and_then(Value::as_str).unwrap_or("").to_string();
    if root.get("draft").and_then(Value::as_bool) == Some(true) || root.get("prerelease").and_then(Value::as_bool) == Some(true) {
        return Ok(Check::UpToDate { latest: Some(tag) });
    }
    let Some(version) = Version::parse_tag(&tag) else {
        return Ok(Check::Rejected { tag, reason: "版本号不是 vX.Y.Z".into() });
    };
    if version <= current {
        return Ok(Check::UpToDate { latest: Some(tag) });
    }
    let reject = |reason: &str| Ok(Check::Rejected { tag: tag.clone(), reason: reason.to_string() });
    let want = asset_name(&tag);
    let Some(asset) = root
        .get("assets")
        .and_then(Value::as_array)
        .and_then(|a| a.iter().find(|x| x.get("name").and_then(Value::as_str) == Some(want.as_str())))
    else {
        return reject(&format!("没有附件 {want}"));
    };
    let url = asset.get("browser_download_url").and_then(Value::as_str).unwrap_or("");
    if !trust.allows(url) {
        return reject(&format!("下载地址不可信:{url}"));
    }
    let Some(digest) = asset.get("digest").and_then(Value::as_str) else {
        return reject("附件没有 SHA-256 摘要");
    };
    let Some(hex) = digest.strip_prefix("sha256:") else {
        return reject("附件的摘要不是 SHA-256");
    };
    let sha = hex.trim().to_ascii_lowercase();
    if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return reject("附件的 SHA-256 格式不对");
    }
    let size = asset.get("size").and_then(Value::as_u64).unwrap_or(0);
    if size == 0 || size > MAX_ASSET {
        return reject("附件大小不对");
    }
    Ok(Check::Available(Release {
        tag: tag.clone(),
        version,
        asset: want,
        url: url.to_string(),
        size,
        sha256: sha,
        html_url: root.get("html_url").and_then(Value::as_str).unwrap_or("").to_string(),
        notes: root.get("body").and_then(Value::as_str).unwrap_or("").to_string(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SHA: &str = "7f3aa62cfac7340cb79120a404e1da1fe8ae0017e71974225641b33478022519";

    fn sample(tag: &str, name: &str, digest: Value, url: &str) -> String {
        json!({
            "tag_name": tag, "draft": false, "prerelease": false,
            "html_url": format!("https://github.com/flashrick/QingYuDict/releases/tag/{tag}"),
            "body": "说明",
            "assets": [
                {"name": "other.txt", "browser_download_url": "https://github.com/x", "size": 3, "digest": format!("sha256:{SHA}")},
                {"name": name, "browser_download_url": url, "size": 1234, "digest": digest}
            ]
        })
        .to_string()
    }

    fn ok(tag: &str) -> String {
        let url = format!("https://github.com/flashrick/QingYuDict/releases/download/{tag}/{}", asset_name(tag));
        sample(tag, &asset_name(tag), json!(format!("sha256:{}", SHA.to_uppercase())), &url)
    }

    const CUR: Version = Version::new(0, 1, 0);

    fn rejected(body: &str) -> String {
        match parse_latest(200, body, Trust::GitHub, CUR).unwrap() {
            Check::Rejected { reason, .. } => reason,
            other => panic!("应当拒绝: {other:?}"),
        }
    }

    /// U-03
    #[test]
    fn u03_parse_latest() {
        match parse_latest(200, &ok("v0.1.1"), Trust::GitHub, CUR).unwrap() {
            Check::Available(r) => {
                assert_eq!(r.tag, "v0.1.1");
                assert_eq!(r.version, Version::new(0, 1, 1));
                assert_eq!(r.asset, "QingYuDict-v0.1.1-win-x64.zip");
                assert_eq!(r.sha256, SHA, "统一成小写");
                assert_eq!(r.size, 1234);
                assert_eq!(r.notes, "说明");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(parse_latest(404, "", Trust::GitHub, CUR).unwrap(), Check::UpToDate { latest: None });
        assert!(matches!(parse_latest(200, &ok("v0.1.0"), Trust::GitHub, CUR).unwrap(), Check::UpToDate { .. }));
        assert!(matches!(parse_latest(200, &ok("v0.0.9"), Trust::GitHub, CUR).unwrap(), Check::UpToDate { .. }));
        for flag in ["draft", "prerelease"] {
            let mut v: Value = serde_json::from_str(&ok("v0.2.0")).unwrap();
            v[flag] = json!(true);
            assert!(matches!(parse_latest(200, &v.to_string(), Trust::GitHub, CUR).unwrap(), Check::UpToDate { .. }), "{flag}");
        }
        assert_eq!(parse_latest(403, "", Trust::GitHub, CUR), Err(UpdateError::RateLimited));
        assert_eq!(parse_latest(429, "", Trust::GitHub, CUR), Err(UpdateError::RateLimited));
        assert!(matches!(parse_latest(502, "", Trust::GitHub, CUR), Err(UpdateError::BadResponse(_))));
        assert!(matches!(parse_latest(200, "<html>", Trust::GitHub, CUR), Err(UpdateError::BadResponse(_))));

        let url = "https://github.com/flashrick/QingYuDict/releases/download/v0.2.0/QingYuDict-v0.2.0-win-x64.zip";
        let name = asset_name("v0.2.0");
        assert!(rejected(&sample("v0.2.0", "QingYuDict-v0.2.0-win-arm64.zip", json!(format!("sha256:{SHA}")), url)).contains("附件"));
        assert!(rejected(&sample("v0.2.0", &name, Value::Null, url)).contains("摘要"));
        assert!(rejected(&sample("v0.2.0", &name, json!("md5:abc"), url)).contains("SHA-256"));
        assert!(rejected(&sample("v0.2.0", &name, json!("sha256:xyz"), url)).contains("格式"));
        assert!(rejected(&sample("v0.2.0", &name, json!(format!("sha256:{}", &SHA[1..])), url)).contains("格式"));
        assert!(rejected(&sample("v0.2.0", &name, json!(format!("sha256:{SHA}")), "https://evil.example.com/x.zip")).contains("不可信"));
        let mut v: Value = serde_json::from_str(&ok("v0.2.0")).unwrap();
        v["assets"][1]["size"] = json!(0);
        assert!(rejected(&v.to_string()).contains("大小"));
        v["assets"][1]["size"] = json!(MAX_ASSET + 1);
        assert!(rejected(&v.to_string()).contains("大小"));
        assert!(rejected(&ok("v0.2")).contains("版本号"));
    }

    /// U-04
    #[test]
    fn u04_trust() {
        let t = Trust::GitHub;
        for good in [
            "https://github.com/flashrick/QingYuDict/releases/download/v0.1.0/a.zip",
            "https://GitHub.com/x",
            "https://objects.githubusercontent.com/github-production-release-asset/x",
            "https://release-assets.githubusercontent.com/x?sig=1",
        ] {
            assert!(t.allows(good), "{good}");
        }
        for bad in [
            "http://github.com/x",
            "https://evilgithub.com/x",
            "https://githubusercontent.com.evil.com/x",
            "https://user@github.com/x",
            "https://u:p@github.com/x",
            "https://github.com:8443/x",
            "https://140.82.112.3/x",
            "https://[::1]/x",
            "ftp://github.com/x",
            "not a url",
            "",
        ] {
            assert!(!t.allows(bad), "{bad}");
        }
        let l = Trust::Loopback;
        assert!(l.allows("http://127.0.0.1:8080/x") && l.allows("http://[::1]:1/x"));
        assert!(!l.allows("http://localhost:8080/x") && !l.allows("http://example.invalid/x") && !l.allows("https://github.com/x"));
    }
}
