# 灯笼:一个很小的静态网站生成器

灯笼把一个文件夹里的 Markdown 文件变成网站。它用 `Rust` 写成,预览窗口用的是 `WebView2`,
没有运行时依赖,只有一个可执行文件。

## 为什么做它

大多数网站生成器越长越大,最后要专门写一本手册来讲怎么用。灯笼故意保持很小:一个配置文件、
一种模板语言、一条命令。**“注意”**:它不会删除不是它自己生成的文件。

## 用法

下面是生成网站的主要代码,照抄即可:

```rust
// Build the whole site into the output folder. This is the main entry point of the
// program, and it is called once for every run of the command line tool. It walks over
// all of the pages in the site, skips the drafts when the user did not ask for them,
// renders each page with the template, copies the images, and makes the style sheets
// smaller before it writes them out. When a variable in the config file is empty, it
// prints a warning so that the user can fix it before the site goes live. If any of the
// steps fails, the error is returned to the caller and nothing else is written, which
// means that the output folder is never left in a state that is only half finished.
fn build(site: &Site, out: &Path) -> Result<(), Error> {
    for page in site.pages() {
        if page.is_draft() && !site.config.drafts {
            continue;
        }
        let html = render(page, &site.template)?;
        for asset in page.assets() {
            if asset.is_image() {
                copy(asset, out)?;
            } else if asset.is_style() {
                minify(asset, out)?;
            }
        }
        write(out.join(page.path()), html)?;
    }
    for (name, value) in site.config.vars.iter() {
        if value.is_empty() {
            warn(name);
        }
    }
    Ok(())
}

// Render one page with the template and return the finished text. The template is a
// list of blocks, and each block is either plain text that is copied as it is, or a slot
// where the body of the page is put. There is no other kind of block, which keeps the
// template language small enough that it can be learned in a few minutes by anyone who
// has seen a web page before, and it also means that the renderer is easy to test.
// The function does not touch the disk at all, so it is safe to call it from any thread.
fn render(page: &Page, template: &Template) -> Result<String, Error> {
    let mut out = String::new();
    for block in template.blocks() {
        if block.is_slot() {
            out.push_str(&page.body);
        } else {
            out.push_str(block.text());
        }
    }
    Ok(out)
}
```

## 常用选项

| 选项 | 默认值 | 说明 |
|---|---|---|
| `--out` | `public` | 生成的网站放在哪里 |
| `--drafts` | 关 | 是否包括草稿 |

> 提示:第一次运行时会在当前文件夹里建一个 `lantern.toml`。

更多说明见[使用手册](https://example.com/zh/guide)。
