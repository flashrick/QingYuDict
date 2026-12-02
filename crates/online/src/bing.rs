//! Bing 词典:抓取网页,提取规则见 `bing_rules.rs`。
//!
//! 请求必须带 `mkt=zh-CN`:不带时,海外网络出口会得到"没有结果"的空页面
//! (见 docs/在线词典验证.md)。

use crate::{BoxFuture, LookupResult, Net, OnlineDict, bing_rules, status_error};

pub(crate) struct Bing;

const PATH: &str = "/dict/search";

impl OnlineDict for Bing {
    fn id(&self) -> &'static str {
        "bing"
    }

    fn name(&self) -> &'static str {
        "Bing 词典"
    }

    fn note(&self) -> &'static str {
        "依赖网页结构,可能失效"
    }

    fn needs_key(&self) -> bool {
        false
    }

    fn lookup<'a>(&'a self, net: &'a Net, word: &'a str) -> BoxFuture<'a, LookupResult> {
        Box::pin(async move {
            let request = net
                .client()
                .get(net.url("bing", PATH))
                .query(&[("q", word), ("mkt", "zh-CN"), ("setlang", "zh-CN")])
                .header("Accept-Language", "zh-CN,zh;q=0.9");
            let (status, html) = net.send(request).await?;
            if !(200..300).contains(&status) {
                return Err(status_error(status));
            }
            bing_rules::parse(&html)
        })
    }
}
