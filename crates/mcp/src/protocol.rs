//! JSON-RPC 消息的处理和工具定义。

use serde_json::{Value, json};

use crate::{Content, Host};

/// 支持的协议版本,新的在前。客户端要求的版本在其中就照它的,否则用最新的。
/// 2026-07-28 去掉了 `initialize` 握手,与这里的实现不兼容,暂不支持(第 8 阶段 X4)。
pub const VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

pub const TOOL_LIST_TARGETS: &str = "list_targets";
pub const TOOL_GET_THEME: &str = "get_theme";
pub const TOOL_SET_THEME: &str = "set_theme";
pub const TOOL_RESET_THEME: &str = "reset_theme";
pub const TOOL_GET_DICT_STYLE: &str = "get_dict_style";
pub const TOOL_SET_DICT_STYLE: &str = "set_dict_style";
pub const TOOL_RESET_DICT_STYLE: &str = "reset_dict_style";
pub const TOOL_PREVIEW: &str = "preview";
pub const TOOL_INSPECT_ENTRY: &str = "inspect_entry";

fn tool(name: &str, title: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    json!({
        "name": name,
        "title": title,
        "description": description,
        "inputSchema": {
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": false,
        }
    })
}

/// 全部工具的定义。
pub fn tools() -> Value {
    let dict = json!({ "type": "string", "description": "词典的标识,来自 list_targets" });
    json!([
        tool(
            TOOL_LIST_TARGETS,
            "列出可调整的对象",
            "列出可以调整的对象:有哪些词典(本地和在线,附标识、是否已有自定义样式),以及主题里有哪些可改的项和取值范围。先调用它。",
            json!({}),
            &[],
        ),
        tool(TOOL_GET_THEME, "读取主题", "读取当前主题的全部内容(名称、风格、11 个颜色、形状参数)。", json!({}), &[]),
        tool(
            TOOL_SET_THEME,
            "改主题",
            "修改当前主题。只写要改的项,其余保持不变,例如 {\"changes\": {\"colors\": {\"accent\": \"#FF6600\"}, \"shape\": {\"control_radius\": 8}}}。整份校验通过才生效;立即显示在界面上并保存。返回修改后的完整主题。",
            json!({ "changes": { "type": "object", "description": "要改的项,结构与 get_theme 的结果相同;把 accent_paper 设为 null 表示跟着 accent" } }),
            &["changes"],
        ),
        tool(
            TOOL_RESET_THEME,
            "恢复预设主题",
            "把主题恢复成一套预设。不给 preset 时恢复默认主题(09 晴空蓝)。",
            json!({ "preset": { "type": "integer", "minimum": 1, "maximum": 20, "description": "预设主题的编号 1–20" } }),
            &[],
        ),
        tool(
            TOOL_GET_DICT_STYLE,
            "读取词典样式",
            "读取某本词典的用户覆盖样式(CSS)。没有自定义过时是空的。",
            json!({ "dict": dict }),
            &["dict"],
        ),
        tool(
            TOOL_SET_DICT_STYLE,
            "改词典样式",
            "写入某本词典的用户覆盖样式(CSS)。它在词典自带的样式之后加载,只影响这本词典的词条;不会改动词典文件。整份替换原来的覆盖样式。不能用 @import,url() 和字符串都不能指向外部地址,最大 64 KB。相对地址(如 url(img/a.png))指向这本词典自己的资源。写本地词典的样式前,先用 inspect_entry 看词条用了哪些类名。",
            json!({ "dict": dict, "css": { "type": "string", "description": "完整的覆盖样式" } }),
            &["dict", "css"],
        ),
        tool(TOOL_RESET_DICT_STYLE, "恢复词典样式", "删除某本词典的用户覆盖样式,恢复词典自带的样子。", json!({ "dict": dict }), &["dict"]),
        tool(
            TOOL_PREVIEW,
            "预览",
            "让软件在主窗口里查询一个词(不记进历史),等页面加载完后返回主窗口的截图(PNG),用来检查主题或样式改动的效果。给了 dict 时会先滚动到那本词典。主窗口在托盘里或最小化时会出错,请用户先打开主窗口。",
            json!({
                "word": { "type": "string", "description": "要查的词" },
                "dict": { "type": "string", "description": "可选:滚动到这本词典(标识来自 list_targets)" }
            }),
            &["word"],
        ),
        tool(
            TOOL_INSPECT_ENTRY,
            "查看词条结构",
            "在主窗口里查询一个词(不记进历史),返回某本词典这条词条的结构:用到的样式表、出现最多的类名,以及标记的提纲(标签名.类名#id 和前 40 个字,最多 10 层、500 行)。用来决定覆盖样式该写哪些选择器。只读。",
            json!({
                "word": { "type": "string", "description": "要查的词" },
                "dict": dict
            }),
            &["word", "dict"],
        ),
    ])
}

/// 参数里有工具没声明的项时,返回第一个这样的项的名字。
fn unknown_argument(name: &str, args: &Value) -> Option<String> {
    let tools = tools();
    let schema = tools.as_array()?.iter().find(|t| t["name"] == name)?;
    let props = schema["inputSchema"]["properties"].as_object()?;
    args.as_object()?.keys().find(|k| !props.contains_key(k.as_str())).cloned()
}

fn ok(id: &Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn error(id: &Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn content_json(c: &Content) -> Value {
    match c {
        Content::Text(t) => json!({ "type": "text", "text": t }),
        Content::Png(bytes) => json!({ "type": "image", "data": base64(bytes), "mimeType": "image/png" }),
    }
}

/// 处理一条 JSON-RPC 消息。通知(没有 `id`)不需要回复,返回 `None`。
pub fn handle(host: &dyn Host, message: &Value) -> Option<Value> {
    let Some(method) = message.get("method").and_then(Value::as_str) else {
        // 不是请求也不是通知(比如客户端发来的回复):没有 id 就忽略
        let id = message.get("id")?;
        return Some(error(id, -32600, "不是有效的请求"));
    };
    let id = message.get("id").filter(|v| !v.is_null())?;
    let params = message.get("params").cloned().unwrap_or(Value::Null);

    Some(match method {
        "initialize" => {
            let asked = params.get("protocolVersion").and_then(Value::as_str).unwrap_or("");
            let version = if VERSIONS.contains(&asked) { asked } else { VERSIONS[0] };
            ok(
                id,
                json!({
                    "protocolVersion": version,
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "qingyu-dict", "title": "轻语词典", "version": env!("CARGO_PKG_VERSION") },
                    "instructions": "轻语词典的外观调整服务。先用 list_targets 看有哪些词典和主题项;改主题用 set_theme,改某本词典的显示样式用 set_dict_style;改完用 preview 查一个词、看截图确认效果。所有改动都可以用 reset_theme、reset_dict_style 撤回。",
                }),
            )
        }
        "ping" => ok(id, json!({})),
        "tools/list" => ok(id, json!({ "tools": tools() })),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return Some(error(id, -32602, "缺少工具名"));
            };
            let known = tools().as_array().is_some_and(|t| t.iter().any(|t| t["name"] == name));
            if !known {
                return Some(error(id, -32602, &format!("没有名为 {name} 的工具")));
            }
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            if !args.is_object() {
                return Some(error(id, -32602, "arguments 应是对象"));
            }
            if let Some(extra) = unknown_argument(name, &args) {
                return Some(error(id, -32602, &format!("工具 {name} 没有参数 {extra}")));
            }
            // 工具执行出错不是协议错误:放在结果里并标记 isError,代理能看到原因并自行修正
            match host.call(name, &args) {
                Ok(content) => ok(id, json!({ "content": content.iter().map(content_json).collect::<Vec<_>>(), "isError": false })),
                Err(message) => ok(id, json!({ "content": [{ "type": "text", "text": message }], "isError": true })),
            }
        }
        _ => error(id, -32601, &format!("不支持的方法 {method}")),
    })
}

/// 标准 Base64(带填充)。
pub fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Mock;
    impl Host for Mock {
        fn call(&self, tool: &str, args: &Value) -> Result<Vec<Content>, String> {
            match tool {
                TOOL_GET_THEME => Ok(vec![Content::Text("{\"name\":\"x\"}".into())]),
                TOOL_PREVIEW => Ok(vec![Content::Text(format!("查了 {}", args["word"])), Content::Png(vec![1, 2, 3])]),
                TOOL_SET_DICT_STYLE => Err("url() 不能指向外部地址".into()),
                _ => Ok(vec![]),
            }
        }
    }

    fn call(msg: Value) -> Option<Value> {
        handle(&Mock, &msg)
    }

    #[test]
    fn initialize_negotiates_version() {
        let r = call(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"t","version":"1"}}})).unwrap();
        assert_eq!(r["id"], 1);
        assert_eq!(r["result"]["protocolVersion"], "2025-03-26");
        assert!(r["result"]["capabilities"]["tools"].is_object());
        let r = call(json!({"jsonrpc":"2.0","id":"a","method":"initialize","params":{"protocolVersion":"1999-01-01"}})).unwrap();
        assert_eq!(r["result"]["protocolVersion"], VERSIONS[0]);
        assert_eq!(r["id"], "a");
    }

    #[test]
    fn notifications_get_no_reply() {
        assert_eq!(call(json!({"jsonrpc":"2.0","method":"notifications/initialized"})), None);
        assert_eq!(call(json!({"jsonrpc":"2.0","id":null,"method":"ping"})), None);
        // 客户端发来的回复:忽略
        assert_eq!(call(json!({"jsonrpc":"2.0","result":{}})), None);
    }

    #[test]
    fn lists_tools() {
        let r = call(json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})).unwrap();
        let tools = r["result"]["tools"].as_array().unwrap();
        let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(
            names,
            [
                "list_targets",
                "get_theme",
                "set_theme",
                "reset_theme",
                "get_dict_style",
                "set_dict_style",
                "reset_dict_style",
                "preview",
                "inspect_entry"
            ]
        );
        for t in tools {
            assert_eq!(t["inputSchema"]["type"], "object");
            assert_eq!(t["inputSchema"]["additionalProperties"], false);
            assert!(!t["title"].as_str().unwrap().is_ascii(), "{t}");
            assert!(!t["description"].as_str().unwrap().is_empty());
        }
        assert_eq!(tools[5]["inputSchema"]["required"], json!(["dict", "css"]));
    }

    #[test]
    fn calls_tools() {
        let r = call(json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"get_theme"}})).unwrap();
        assert_eq!(r["result"]["isError"], false);
        assert_eq!(r["result"]["content"][0], json!({"type":"text","text":"{\"name\":\"x\"}"}));

        let r = call(json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"preview","arguments":{"word":"go"}}})).unwrap();
        assert_eq!(r["result"]["content"][1], json!({"type":"image","data":"AQID","mimeType":"image/png"}));

        // 工具自己报的错:放在结果里
        let r = call(json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"set_dict_style","arguments":{"dict":"a","css":"x"}}})).unwrap();
        assert_eq!(r["result"]["isError"], true);
        assert!(r["result"]["content"][0]["text"].as_str().unwrap().contains("外部地址"));
    }

    #[test]
    fn protocol_errors() {
        let r = call(json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"run_command"}})).unwrap();
        assert_eq!(r["error"]["code"], -32602);
        let r = call(json!({"jsonrpc":"2.0","id":7,"method":"resources/list"})).unwrap();
        assert_eq!(r["error"]["code"], -32601);
        let r = call(json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{}})).unwrap();
        assert_eq!(r["error"]["code"], -32602);
        // A-12:参数里有工具没声明的项
        let r = call(json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"set_theme","arguments":{"changes":{},"script":"x"}}})).unwrap();
        assert_eq!(r["error"]["code"], -32602);
        assert!(r["error"]["message"].as_str().unwrap().contains("script"));
        let r = call(json!({"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"get_theme","arguments":"x"}})).unwrap();
        assert_eq!(r["error"]["code"], -32602);
        let r = call(json!({"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"preview","arguments":{"word":"go","dict":"a"}}})).unwrap();
        assert_eq!(r["result"]["isError"], false);
    }

    #[test]
    fn base64_padding() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }
}
