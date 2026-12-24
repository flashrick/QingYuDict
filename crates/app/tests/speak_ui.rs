//! 英文朗读的第 2 层检查:启动程序,通过调试接口检查,不操控桌面、不联网、不出声(测试模式静音)。
//!
//!   在沙盒里:powershell -File tools\sandbox\run-ui-tests.ps1 -Tests speak_ui
//!
//! 报告、截图写到 `target/qy-itest/speak/`。

mod ui;

#[path = "../../online/tests/mock/mod.rs"]
mod mock;

use std::path::Path;
use std::time::Duration;

use mock::Mock;
use serde_json::{Value, json};
use ui::{App, Report, Tmp};

const SUB: &str = "speak";
const EN: &str = "The quick brown fox jumps over the lazy dog.";
/// 超过 24 个字,取词框才直接翻译
const ZH: &str = "今天天气很好我们一起去公园散步然后再去图书馆看书吧好不好";

fn popup_state(app: &App, id: u64) -> Value {
    app.state()
        .ok()
        .and_then(|s| s["popups"].as_array().and_then(|a| a.iter().find(|p| p["id"] == json!(id)).cloned()))
        .unwrap_or_default()
}

fn popup_wait(app: &App, id: u64, f: impl Fn(&Value) -> bool) -> Result<Value, String> {
    app.wait_state(Duration::from_secs(20), |s| s["popups"].as_array().is_some_and(|a| a.iter().any(|p| p["id"] == json!(id) && f(p))))
}

fn eval_popup(app: &App, id: u64, script: &str) -> Value {
    app.post("/eval", json!({"script": script, "target": format!("popup:{id}"), "timeout_ms": 10000})).map_or_else(|e| json!(e), |r| if r["ok"] == true { r["value"].clone() } else { r })
}

/// 打开取词框并固定。沙盒自己的窗口偶尔会引起前台变化,没固定的框会因此关闭(D4),与朗读无关;
/// 还没来得及固定就关了的,重开一次。
fn popup(app: &App, text: &str) -> Result<u64, String> {
    let mut last = String::new();
    for _ in 0..4 {
        match open_pinned(app, text) {
            Ok(id) => return Ok(id),
            Err(e) => last = e,
        }
    }
    Err(last)
}

fn open_pinned(app: &App, text: &str) -> Result<u64, String> {
    let visible = |s: &Value| -> Vec<u64> {
        s["popups"].as_array().into_iter().flatten().filter(|p| p["visible"] == true).filter_map(|p| p["id"].as_u64()).collect()
    };
    let before = app.state().map(|s| visible(&s)).unwrap_or_default();
    app.action("popup", json!({"text": text}))?;
    let s = app.wait_state(Duration::from_secs(10), |s| visible(s).iter().any(|id| !before.contains(id)))?;
    let id = visible(&s).into_iter().find(|id| !before.contains(id)).ok_or("没有新的取词框")?;
    app.action("popup_action", json!({"id": id, "op": "pin"}))?;
    app.post("/wait", json!({"until": "online_idle", "timeout_ms": 20000}))?;
    popup_wait(app, id, |p| p["page_ready"] == true && p["translations"]["2000"] == "ok")?;
    Ok(id)
}

/// 页面里的朗读按钮,正在念的打星号
const BUTTONS: &str = "return Array.from(document.querySelectorAll('[data-speak]')).map(function (b) { return b.dataset.speak + (b.classList.contains('qy-on') ? '*' : ''); });";

fn wait_buttons(app: &App, id: u64, want: Value) -> (bool, Value) {
    let mut got = Value::Null;
    for _ in 0..60 {
        got = eval_popup(app, id, BUTTONS);
        if got == want {
            return (true, got);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    (false, got)
}

fn shot(app: &App, r: &mut Report, target: &str, name: &str) {
    std::thread::sleep(Duration::from_millis(300));
    match app.screenshot(target) {
        Ok((png, w, h)) => {
            ui::save_in(SUB, name, &png);
            r.note("截图", format!("{name}({w}×{h})"));
        }
        Err(e) => r.fail("截图", format!("{name}:{e}")),
    }
}

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn speak_english() {
    let mut r = Report::new_in(SUB, "英文朗读", "speak");
    let m = Mock::start();
    let tmp = Tmp::new("speak");
    ui::write_settings(&tmp.path().join("config").join("settings.toml"), &[], "developer_mode = true\ndebug_api = true\n[tts]\nprovider = \"gemini\"\n[tts.models]\ngemini = \"m\"\n");
    let app = App::launch_env(
        // 沙盒里没有语音:模拟播放过程;真的合成和播放见 platform::speech 的 plays_and_stops
        &[("QINGYU_DATA_DIR", tmp.path()), ("QINGYU_SPEECH_FAKE", Path::new("en-GB,en-US,en-GB"))],
        &[],
        &tmp.path().join("cache").join("debug-endpoint.json"),
        &tmp.path().join("app.log"),
    );
    let e = m.endpoints();
    r.ok(
        "准备",
        app.post(
            "/options",
            json!({"activate_popups": false, "open_external": false, "clipboard": "memory",
                   "online": {"block_external": true, "endpoints": {"azure": e.azure, "google": e.google, "google_tts": e.google_tts}}}),
        ),
    );
    for id in ["azure", "google"] {
        r.ok("准备", app.action("translator_set", json!({"id": id, "fields": {"key": format!("ok-{id}-key")}, "enabled": true})));
    }
    let tr = |body: Value| app.action("translate", body);
    let wait = |f: &dyn Fn(&Value) -> bool| app.wait_state(Duration::from_secs(20), |s| f(&s["translate"])).map(|s| s["translate"].clone());

    // ---------- 翻译页 ----------
    r.ok("翻译页", app.action("set_view", json!({"view": "translate"})));
    r.ok("翻译页", tr(json!({"op": "set_text", "text": EN})));
    let t = r.ok("翻译页", wait(&|t| t["speaking"]["can"]["source"] == true)).unwrap_or_default();
    r.check("翻译页", t["speaking"]["can"] == json!({"source": true, "result": false}), format!("英文原文:只有原文能念 {}", t["speaking"]));
    r.ok("翻译页", tr(json!({"op": "submit"})));
    r.ok("翻译页", wait(&|t| t["state"] == "done"));
    r.ok("翻译页", tr(json!({"op": "speak", "part": "source"})));
    let t = wait(&|t| t["speaking"]["part"] == "source").unwrap_or_default();
    r.check("翻译页", t["speaking"]["part"] == "source", format!("开始念原文 {}", t["speaking"]));
    shot(&app, &mut r, "main", "main-speaking.png");
    let t = wait(&|t| t["speaking"]["part"].is_null()).unwrap_or_default();
    r.check("翻译页", t["speaking"]["done"] == 1 && t["speaking"]["error"].is_null(), format!("念完了,按钮恢复 {}", t["speaking"]));
    // 再点一次停止
    r.ok("翻译页", tr(json!({"op": "speak", "part": "source"})));
    r.ok("翻译页", tr(json!({"op": "speak", "part": "source"})));
    let s = app.state().unwrap_or_default()["translate"]["speaking"].clone();
    r.check("翻译页", s["part"].is_null() && s["done"] == 1, format!("再点一次就停 {s}"));
    // 离开页面停止
    r.ok("翻译页", tr(json!({"op": "speak", "part": "source"})));
    r.ok("翻译页", app.action("set_view", json!({"view": "lookup"})));
    let s = app.state().unwrap_or_default()["translate"]["speaking"].clone();
    r.check("翻译页", s["part"].is_null(), format!("离开翻译页就停 {s}"));
    r.ok("翻译页", app.action("set_view", json!({"view": "translate"})));
    // 中译英:译文(假服务器回 `azure:<原文>`,方向是英文)有按钮,原文没有
    r.ok("翻译页", tr(json!({"op": "set_text", "text": ZH})));
    r.ok("翻译页", tr(json!({"op": "submit"})));
    r.ok("翻译页", wait(&|t| t["state"] == "done" && t["submitted"] == ZH));
    let t = wait(&|t| t["speaking"]["can"]["result"] == true).unwrap_or_default();
    r.check("翻译页", t["speaking"]["can"] == json!({"source": false, "result": true}), format!("中译英:只有译文能念 {}", t["speaking"]));
    r.check("翻译页", tr(json!({"op": "speak", "part": "source"})).is_err(), "中文原文不能念");
    r.ok("翻译页", tr(json!({"op": "speak", "part": "result"})));
    r.ok("翻译页", wait(&|t| t["speaking"]["part"] == "result"));
    shot(&app, &mut r, "main", "main-result.png");
    r.ok("翻译页", tr(json!({"op": "tab", "key": 2001})));
    let s = app.state().unwrap_or_default()["translate"]["speaking"].clone();
    r.check("翻译页", s["part"].is_null(), format!("换引擎就停 {s}"));

    // ---------- 设置 · 英文朗读 ----------
    let saved = || std::fs::read_to_string(tmp.path().join("config").join("settings.toml")).unwrap_or_default();
    r.ok("设置", app.action("set_view", json!({"view": "settings/speech"})));
    let s = app.wait_state(Duration::from_secs(10), |s| s["speech"]["installed"].is_array()).unwrap_or_default();
    r.check("设置", s["speech"]["accent"] == "" && s["speech"]["installed"] == json!(["en-GB", "en-US"]), format!("默认自动,列出已有的口音 {}", s["speech"]));
    shot(&app, &mut r, "main", "settings-auto.png");
    r.ok("设置", app.action("speech_accent", json!({"accent": "en-US"})));
    let s = app.state().unwrap_or_default();
    r.check("设置", s["speech"]["accent"] == "en-US" && saved().contains("speech_accent = \"en-US\""), "选美国,写进设置");
    r.ok("设置", app.action("speech_sample", json!({})));
    let t = wait(&|t| t["speaking"]["part"] == "sample").unwrap_or_default();
    r.check("设置", t["speaking"]["part"] == "sample", format!("试听 {}", t["speaking"]));
    shot(&app, &mut r, "main", "settings-sample.png");
    r.ok("设置", app.action("speech_accent", json!({"accent": "en-GB"})));
    r.check("设置", app.state().unwrap_or_default()["translate"]["speaking"]["part"].is_null(), "换口音就停止试听");
    r.ok("设置", app.action("speech_sample", json!({})));
    r.ok("设置", app.action("set_view", json!({"view": "translate"})));
    r.check("设置", app.state().unwrap_or_default()["translate"]["speaking"]["part"].is_null(), "从设置回到翻译页,试听停止");
    r.ok("设置", app.action("set_view", json!({"view": "settings/speech"})));
    r.ok("设置", app.action("speech_accent", json!({"accent": "en-AU"})));
    shot(&app, &mut r, "main", "settings-missing.png");
    r.ok("设置", app.action("speech_accent", json!({"accent": ""})));
    // 在线语音
    let tts = |b: Value| app.action("tts_set", b);
    let state = || app.state().unwrap_or_default()["speech"]["tts"].clone();
    let speaking = || app.state().unwrap_or_default()["translate"]["speaking"].clone();
    r.check("在线语音", state()["active"].is_null() && state()["providers"].as_array().map(Vec::len) == Some(2), "设置里留着去掉的服务(gemini)时用 Windows 自带的,只有两家");
    r.check("在线语音", tts(json!({"provider": "google", "op": "use"})).is_err(), "没有密钥不能选用");
    r.ok("在线语音", tts(json!({"provider": "google", "key": "bad-gg", "op": "test"})));
    let s = app.wait_state(Duration::from_secs(10), |s| s["speech"]["tts"]["providers"][1]["test"] == "failed").unwrap_or_default();
    r.check("在线语音", s["speech"]["tts"]["providers"][1]["message"].to_string().contains("密钥无效"), "坏密钥:测试说明原因");
    r.ok("在线语音", tts(json!({"provider": "google", "key": "ok-gg", "voice": "en-GB-Neural2-B", "op": "test"})));
    let s = app.wait_state(Duration::from_secs(10), |s| s["speech"]["tts"]["providers"][1]["test"] == "passed");
    r.check("在线语音", s.is_ok() && saved().find("en-GB-Neural2-B").is_none(), "好密钥:测试通过,没有存盘");
    r.ok("在线语音", tts(json!({"provider": "google"})));
    r.check("在线语音", state()["active"].is_null() && state()["providers"][1]["usable"] == true, "保存密钥后不自动换过去");
    r.check("在线语音", saved().contains("en-GB-Neural2-B") && !saved().contains("ok-gg"), "声音写进设置,密钥不写");
    r.ok("在线语音", tts(json!({"provider": "google", "op": "use"})));
    r.check("在线语音", state()["active"] == "google" && saved().contains("provider = \"google\""), "选用 Google");
    shot(&app, &mut r, "main", "settings-google.png");
    m.clear();
    let done = speaking()["done"].as_u64().unwrap_or(0);
    r.ok("在线语音", app.action("speech_sample", json!({})));
    let t = wait(&|t| t["speaking"]["done"].as_u64() == Some(done + 1)).unwrap_or_default();
    r.check("在线语音", t["speaking"]["error"].is_null() && t["speaking"]["part"].is_null(), format!("试听念完 {}", t["speaking"]));
    let sent = m.requests().into_iter().filter(|q| q.service() == "google-tts").map(|q| q.body).collect::<Vec<_>>();
    r.check("在线语音", sent.len() == 1 && sent[0].contains("en-GB-Neural2-B"), format!("请求带选的声音 {sent:?}"));
    r.ok("在线语音", app.action("speech_sample", json!({})));
    let _ = wait(&|t| t["speaking"]["done"].as_u64() == Some(done + 2));
    r.check("在线语音", m.count("google-tts") == 1, "重听不再请求");
    // 长文字分几段;念到第一段就停,后面的不再请求
    r.ok("在线语音", app.action("set_view", json!({"view": "translate"})));
    r.ok("在线语音", tr(json!({"op": "set_text", "text": format!("{EN} ").repeat(40)})));
    r.ok("在线语音", wait(&|t| t["speaking"]["can"]["source"] == true));
    m.clear();
    r.ok("在线语音", tr(json!({"op": "speak", "part": "source"})));
    std::thread::sleep(Duration::from_millis(1200));
    r.ok("在线语音", tr(json!({"op": "speak", "part": "source"})));
    let early = m.count("google-tts");
    std::thread::sleep(Duration::from_millis(3000));
    r.check("在线语音", (1..=2).contains(&early) && m.count("google-tts") == early, format!("5 段里只合成了 {early} 段,停掉后不再请求"));
    // 出错提示
    r.ok("在线语音", tts(json!({"provider": "google", "key": "bad-gg"})));
    r.ok("在线语音", tr(json!({"op": "speak", "part": "source"})));
    let t = wait(&|t| t["speaking"]["error"].is_string()).unwrap_or_default();
    r.check("在线语音", t["speaking"]["error"].to_string().contains("密钥无效"), format!("朗读失败的提示 {}", t["speaking"]));
    shot(&app, &mut r, "main", "main-tts-error.png");
    // Azure:要有区域才能用
    r.ok("在线语音", tts(json!({"provider": "azure", "key": "ok-az"})));
    r.check("在线语音", tts(json!({"provider": "azure", "op": "use"})).is_err(), "Azure 没填区域不能选用");
    r.ok("在线语音", tts(json!({"provider": "azure", "region": format!("{}/azure-tts", m.base), "voice": "en-GB-SoniaNeural"})));
    r.ok("在线语音", tts(json!({"provider": "azure", "op": "use"})));
    r.ok("在线语音", app.action("set_view", json!({"view": "settings/speech"})));
    shot(&app, &mut r, "main", "settings-azure.png");
    let done = speaking()["done"].as_u64().unwrap_or(0);
    r.ok("在线语音", app.action("speech_sample", json!({})));
    let t = wait(&|t| t["speaking"]["done"].as_u64() == Some(done + 1)).unwrap_or_default();
    r.check("在线语音", t["speaking"]["error"].is_null() && m.count("azure-tts") == 1, "用 Azure 念完试听");
    // 清掉正在用的一家的密钥:回到 Windows 自带的
    r.ok("在线语音", tts(json!({"provider": "azure", "key": ""})));
    r.check("在线语音", state()["active"].is_null() && !saved().contains("provider = \"azure\""), "清掉密钥后用回 Windows 自带的");
    r.ok("在线语音", app.action("set_view", json!({"view": "settings/speech"})));
    r.ok("在线语音", app.action("speech_accent", json!({"accent": ""})));
    r.check("设置", !saved().contains("speech_accent"), "改回自动后不写这一项");

    // ---------- 取词框 ----------
    if let Some(id) = r.ok("取词框", popup(&app, EN)) {
        // 假服务器的译文是 `azure:<英文>`,也算英文,所以两边都有按钮
        let (ok, b) = wait_buttons(&app, id, json!(["source", "result"]));
        r.check("取词框", ok, format!("朗读按钮 {b}"));
        let click = |part: &str| eval_popup(&app, id, &format!("document.querySelector('[data-speak={part}]').click(); return true;"));
        shot(&app, &mut r, &format!("popup:{id}"), "popup.png");
        click("source");
        let (ok, b) = wait_buttons(&app, id, json!(["source*", "result"]));
        r.check("取词框", ok, format!("点原文的按钮:变成停止 {b}"));
        r.ok("取词框", popup_wait(&app, id, |p| p["speaking"]["done"] == 1));
        let (ok, b) = wait_buttons(&app, id, json!(["source", "result"]));
        r.check("取词框", ok, format!("念完,按钮恢复 {b} {}", popup_state(&app, id)["speaking"]));
        click("source");
        let _ = wait_buttons(&app, id, json!(["source*", "result"]));
        click("result");
        let (ok, b) = wait_buttons(&app, id, json!(["source", "result*"]));
        r.check("取词框", ok, format!("念原文时点译文:换成译文 {b}"));
        click("result");
        let (ok, b) = wait_buttons(&app, id, json!(["source", "result"]));
        r.check("取词框", ok, format!("再点一次就停 {b}"));
        // 念原文时换引擎:页面重新加载,原文继续念,按钮状态补上
        click("source");
        r.ok("取词框", popup_wait(&app, id, |p| p["speaking"]["part"] == "source"));
        r.ok("取词框", app.action("popup_action", json!({"id": id, "op": "tab", "key": 2001})));
        // 先等新的页面(Google 的译文)出来,免得查到的是旧页面
        let mut loaded = false;
        for _ in 0..60 {
            loaded = eval_popup(&app, id, "return document.body.innerText.indexOf('google:') >= 0;") == json!(true);
            if loaded {
                break;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        r.check("取词框", loaded, "换成了 Google 的译文");
        let (ok, b) = wait_buttons(&app, id, json!(["source*", "result"]));
        r.check("取词框", ok, format!("换引擎后原文仍在念,按钮是停止 {b}"));
        // 出错提示(文字按纯文本放进页面)
        let v = eval_popup(&app, id, "qy.speaking(null, '<b>x</b>'); var e = document.querySelector('.qy-speak-error'); return [e.textContent, e.children.length];");
        r.check("取词框", v == json!(["<b>x</b>", 0]), format!("出错提示 {v}"));
        r.ok("取词框", app.action("popup_action", json!({"id": id, "op": "close"})));
    }
    if let Some(id) = r.ok("取词框", popup(&app, ZH)) {
        let v = eval_popup(&app, id, BUTTONS);
        r.check("取词框", !v.to_string().contains("source"), format!("中文原文没有按钮 {v}"));
        r.ok("取词框", app.action("popup_action", json!({"id": id, "op": "close"})));
    }
    let _ = app.quit(tmp.path());
    r.finish();
}
