//! 集成测试:本机的假服务器扮演 GitHub(U-04 ~ U-07)。不联网:更新源只信 127.0.0.1。

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use sha2::{Digest, Sha256};
use update::net::{Client, Feed};
use update::{Check, Trust, UpdateError, Version};

const CUR: Version = Version::new(0, 1, 0);

/// 每个请求的请求头
type Headers = Vec<(String, String)>;

/// 假服务器:`/latest` 给发布信息,`/zip` 给附件,`/redirect` 跳到 `/zip`,`/evil` 跳到外面
struct Mock {
    base: String,
    headers: Arc<Mutex<Vec<Headers>>>,
    paths: Arc<Mutex<Vec<String>>>,
}

fn sha(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

fn start(latest_status: u16, digest: String, asset_path: &str, zip: Vec<u8>) -> Mock {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let base = format!("http://127.0.0.1:{}", server.server_addr().to_ip().unwrap().port());
    let headers = Arc::new(Mutex::new(Vec::new()));
    let paths = Arc::new(Mutex::new(Vec::new()));
    let (h, p, b) = (headers.clone(), paths.clone(), base.clone());
    let asset_url = format!("{base}{asset_path}");
    let size = zip.len();
    std::thread::spawn(move || {
        for req in server.incoming_requests() {
            let url = req.url().to_string();
            p.lock().unwrap().push(url.clone());
            h.lock().unwrap().push(req.headers().iter().map(|x| (x.field.to_string(), x.value.to_string())).collect());
            let resp = match url.as_str() {
                "/latest" => {
                    let body = serde_json::json!({
                        "tag_name": "v0.2.0", "draft": false, "prerelease": false, "html_url": format!("{b}/page"), "body": "",
                        "assets": [{"name": "QingYuDict-v0.2.0-win-x64.zip", "browser_download_url": asset_url, "size": size, "digest": digest}]
                    });
                    tiny_http::Response::from_string(body.to_string()).with_status_code(latest_status)
                }
                "/zip" => tiny_http::Response::from_data(zip.clone()),
                "/redirect" => tiny_http::Response::from_string("")
                    .with_status_code(302)
                    .with_header(tiny_http::Header::from_bytes("Location", format!("{b}/zip")).unwrap()),
                "/evil" => tiny_http::Response::from_string("")
                    .with_status_code(302)
                    .with_header(tiny_http::Header::from_bytes("Location", "http://example.invalid/x.zip").unwrap()),
                _ => tiny_http::Response::from_string("").with_status_code(404),
            };
            let _ = req.respond(resp);
        }
    });
    Mock { base, headers, paths }
}

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("qy-update-mock-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn client() -> Client {
    Client::new(&update::user_agent(CUR), Trust::Loopback).unwrap()
}

fn available(m: &Mock) -> update::Release {
    match client().check(&Feed { url: format!("{}/latest", m.base), trust: Trust::Loopback }, CUR).unwrap() {
        Check::Available(r) => r,
        other => panic!("{other:?}"),
    }
}

/// U-05、U-07:检查、下载、校验;请求头只有通用的那几项
#[test]
fn u05_u07_check_and_download() {
    let zip = b"PK fake zip bytes".to_vec();
    let m = start(200, format!("sha256:{}", sha(&zip)), "/zip", zip.clone());
    let r = available(&m);
    assert_eq!(r.tag, "v0.2.0");
    let dir = temp("ok");
    let seen = Mutex::new(Vec::new());
    let path = client().download(&r, &dir, &|got, total| seen.lock().unwrap().push((got, total)), &AtomicBool::new(false)).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), zip);
    assert_eq!(seen.lock().unwrap().last(), Some(&(zip.len() as u64, zip.len() as u64)));
    assert!(!dir.join("QingYuDict-v0.2.0-win-x64.zip.part").exists());

    // 再下一次:已有同样哈希的文件,不再请求
    let before = m.paths.lock().unwrap().len();
    client().download(&r, &dir, &|_, _| {}, &AtomicBool::new(false)).unwrap();
    assert_eq!(m.paths.lock().unwrap().len(), before);

    for hs in m.headers.lock().unwrap().iter() {
        let get = |k: &str| hs.iter().find(|(n, _)| n.eq_ignore_ascii_case(k)).map(|(_, v)| v.as_str());
        assert_eq!(get("User-Agent"), Some("QingYuDict/0.1.0"));
        assert!(get("Cookie").is_none() && get("Authorization").is_none());
        for (n, _) in hs {
            let n = n.to_ascii_lowercase();
            assert!(
                ["user-agent", "accept", "accept-encoding", "host", "x-github-api-version", "connection"].contains(&n.as_str()),
                "多余的请求头 {n}"
            );
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// U-07:哈希不一致 → 删除,报校验失败
#[test]
fn u07_checksum_mismatch() {
    let zip = b"real".to_vec();
    let m = start(200, format!("sha256:{}", sha(b"other")), "/zip", zip);
    let r = available(&m);
    let dir = temp("bad");
    let e = client().download(&r, &dir, &|_, _| {}, &AtomicBool::new(false)).unwrap_err();
    assert_eq!(e, UpdateError::Checksum);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "没有 zip 和 .part");
    let _ = std::fs::remove_dir_all(&dir);
}

/// U-04:可信地址之间的跳转照常;跳到不可信地址 → 中止,不写文件
#[test]
fn u04_redirects() {
    let zip = b"data".to_vec();
    let m = start(200, format!("sha256:{}", sha(&zip)), "/redirect", zip.clone());
    let r = available(&m);
    let dir = temp("redir");
    assert_eq!(std::fs::read(client().download(&r, &dir, &|_, _| {}, &AtomicBool::new(false)).unwrap()).unwrap(), zip);
    let _ = std::fs::remove_dir_all(&dir);

    let m = start(200, format!("sha256:{}", sha(&zip)), "/evil", zip);
    let r = available(&m);
    let dir = temp("evil");
    let e = client().download(&r, &dir, &|_, _| {}, &AtomicBool::new(false)).unwrap_err();
    assert!(matches!(e, UpdateError::Untrusted(_)), "{e:?}");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// U-06:出错归类,不 panic
#[test]
fn u06_errors() {
    let feed = |m: &Mock| Feed { url: format!("{}/latest", m.base), trust: Trust::Loopback };
    let m = start(429, String::new(), "/zip", vec![]);
    assert_eq!(client().check(&feed(&m), CUR), Err(UpdateError::RateLimited));
    let m = start(500, String::new(), "/zip", vec![]);
    assert!(matches!(client().check(&feed(&m), CUR), Err(UpdateError::BadResponse(_))));
    // 连不上(端口没人监听)
    let dead = { tiny_http::Server::http("127.0.0.1:0").unwrap().server_addr().to_ip().unwrap().port() };
    let e = client().check(&Feed { url: format!("http://127.0.0.1:{dead}/latest"), trust: Trust::Loopback }, CUR);
    assert!(matches!(e, Err(UpdateError::Network(_))), "{e:?}");
    // 更新源本身不可信
    let e = Client::new("x", Trust::GitHub).unwrap().check(&Feed { url: "http://127.0.0.1:1/latest".into(), trust: Trust::GitHub }, CUR);
    assert!(matches!(e, Err(UpdateError::Untrusted(_))));
}
