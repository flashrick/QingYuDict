//! 授权(架构文档 12.13):OAuth 2 授权码 + PKCE(RFC 7636),不带回调地址。
//!
//! 授权后 Dropbox 在网页上显示授权码,用户复制、粘贴进设置页;程序不在本机开端口。

use serde::Deserialize;
use sha2::{Digest, Sha256};

/// 各个主机。测试模式下换成本机的假服务器(12.14)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoints {
    pub www: String,
    pub api: String,
    pub content: String,
    pub notify: String,
}

impl Endpoints {
    pub fn dropbox() -> Self {
        Endpoints {
            www: "https://www.dropbox.com".into(),
            api: "https://api.dropboxapi.com".into(),
            content: "https://content.dropboxapi.com".into(),
            notify: "https://notify.dropboxapi.com".into(),
        }
    }

    /// 四个主机都用同一个地址(假服务器)
    pub fn single(base: &str) -> Self {
        let b = base.trim_end_matches('/').to_string();
        Endpoints { www: b.clone(), api: b.clone(), content: b.clone(), notify: b }
    }
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// base64url,不带填充
pub fn b64url(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        let chars = [n >> 18, n >> 12, n >> 6, n].map(|v| B64[(v & 63) as usize] as char);
        out.extend(&chars[..c.len() + 1]);
    }
    out
}

/// PKCE 的 verifier(32 字节随机数 → 43 个字符)和 challenge
pub fn pkce(random32: &[u8; 32]) -> (String, String) {
    let verifier = b64url(random32);
    let challenge = challenge_of(&verifier);
    (verifier, challenge)
}

pub fn challenge_of(verifier: &str) -> String {
    b64url(&Sha256::digest(verifier.as_bytes()))
}

/// 授权页的地址(不带 `redirect_uri`、`state`)
pub fn authorize_url(ep: &Endpoints, app_key: &str, challenge: &str) -> String {
    format!(
        "{}/oauth2/authorize?client_id={app_key}&response_type=code&code_challenge={challenge}&code_challenge_method=S256&token_access_type=offline",
        ep.www
    )
}

/// 整理粘贴进来的授权码:去掉首尾的空白(复制网页时常带上换行)
pub fn clean_code(raw: &str) -> Option<String> {
    let c = raw.trim();
    (!c.is_empty()).then(|| c.to_string())
}

/// 换到的令牌
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tokens {
    pub access: String,
    pub expires_in: u64,
    /// 换授权码时有;刷新时没有
    pub refresh: Option<String>,
    pub account_id: Option<String>,
}

/// 换令牌失败(12.13 第 6 步)
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthError {
    /// 400 `invalid_grant`:授权码不对、用过、过期;刷新时 = 刷新令牌失效
    InvalidGrant,
    /// 应用被拒绝(`invalid_client` 等其他 400)
    Rejected(String),
    /// 没有网络、超时、5xx
    Network(String),
    /// 回复不认识
    Bad(String),
}

#[derive(Deserialize)]
struct TokenReply {
    access_token: String,
    #[serde(default)]
    expires_in: u64,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
}

#[derive(Deserialize)]
struct OAuthError {
    error: String,
}

async fn token_request(http: &reqwest::Client, ep: &Endpoints, form: &[(&str, &str)]) -> Result<Tokens, AuthError> {
    let r = http
        .post(format!("{}/oauth2/token", ep.api))
        .form(form)
        .timeout(std::time::Duration::from_secs(60))
        .send()
        .await
        .map_err(|e| AuthError::Network(crate::dropbox::net_text(&e)))?;
    let status = r.status().as_u16();
    let body = r.text().await.map_err(|e| AuthError::Network(crate::dropbox::net_text(&e)))?;
    match status {
        200 => serde_json::from_str::<TokenReply>(&body)
            .map(|t| Tokens { access: t.access_token, expires_in: t.expires_in, refresh: t.refresh_token, account_id: t.account_id })
            .map_err(|e| AuthError::Bad(e.to_string())),
        400 | 401 => match serde_json::from_str::<OAuthError>(&body) {
            Ok(e) if e.error == "invalid_grant" => Err(AuthError::InvalidGrant),
            Ok(e) => Err(AuthError::Rejected(e.error)),
            Err(_) => Err(AuthError::Rejected(format!("HTTP {status}"))),
        },
        s if s >= 500 => Err(AuthError::Network(format!("HTTP {s}"))),
        s => Err(AuthError::Bad(format!("HTTP {s}"))),
    }
}

/// 粘贴进来的授权码换令牌(不带 `redirect_uri`、`client_secret`)
pub async fn exchange(http: &reqwest::Client, ep: &Endpoints, app_key: &str, code: &str, verifier: &str) -> Result<Tokens, AuthError> {
    token_request(
        http,
        ep,
        &[("grant_type", "authorization_code"), ("code", code), ("code_verifier", verifier), ("client_id", app_key)],
    )
    .await
}

/// 刷新令牌换访问令牌
pub async fn refresh(http: &reqwest::Client, ep: &Endpoints, app_key: &str, refresh_token: &str) -> Result<Tokens, AuthError> {
    token_request(http, ep, &[("grant_type", "refresh_token"), ("refresh_token", refresh_token), ("client_id", app_key)]).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc7636_example() {
        // RFC 7636 附录 B
        assert_eq!(challenge_of("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        let (v, c) = pkce(&[7u8; 32]);
        assert_eq!(v.len(), 43);
        assert!(v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'));
        assert_eq!(c, challenge_of(&v));
        assert_eq!(b64url(b"f"), "Zg");
        assert_eq!(b64url(b"fo"), "Zm8");
        assert_eq!(b64url(b"foo"), "Zm9v");
    }

    #[test]
    fn url_and_code() {
        let u = authorize_url(&Endpoints::dropbox(), crate::DROPBOX_APP_KEY, "CH");
        assert_eq!(
            u,
            "https://www.dropbox.com/oauth2/authorize?client_id=ip5j0igtijtxtl5&response_type=code&code_challenge=CH&code_challenge_method=S256&token_access_type=offline"
        );
        assert!(!u.contains("redirect_uri") && !u.contains("state="));
        assert_eq!(clean_code("  abc\r\n\t"), Some("abc".into()));
        assert_eq!(clean_code(" \n "), None);
    }
}
