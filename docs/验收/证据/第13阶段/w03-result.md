# azure:Lantern `v2` — a tiny static site builder

azure:[![build](https://img.example/b.svg)](https://ci.example/x) [![license](https://img.example/l.svg)](https://ci.example/license)

azure:Lantern turns a folder of **Markdown files** into a fast, *accessible* website. It has no runtime dependencies, starts in under `50 ms`, and ships as a single binary. Read the [getting started guide](https://example.com/guide "Guide") or browse the <https://example.com/docs> pages. The project home is https://example.com/path?a=1&b=2 and old releases are ~~no longer supported~~ archived.

azure:Use **bold** words sparingly, and keep a *very* important `flag` close to the text it changes.

azure:Why Lantern?
------------

azure:Most site builders grow until they need a manual of their own. Lantern stays small on purpose: one config file, one template language, one command.

## azure:Features

- azure:Fast incremental builds
  - azure:Only changed pages are rebuilt
    - azure:Templates are cached between runs, see [the cache notes](https://example.com/cache)
    - azure:Images are copied *without* being re-encoded
  - azure:Watch mode reloads the browser
- azure:**Plain files**: your content stays readable in any editor
- azure:Works offline, with no account required

## azure:Installation

1. azure:Download the binary for your platform.
2. azure:Put it somewhere on your `PATH`:

   ```bash
   # install into the user bin folder
   mkdir -p ~/.local/bin
   cp lantern ~/.local/bin/
   ```

3. azure:Check that it runs:

   ```bash
   lantern --version
   ```

## azure:Usage

azure:Create a page and build the site:

```rust
// The smallest possible plugin.
fn main() {
    let greeting = "hello **world**";
    println!("{greeting}"); // prints the greeting
}
```

azure:The table below lists the most common options.

| azure:Option | azure:Default | azure:Meaning |
|:-------|:-------:|--------:|
| `--out` | `public` | azure:Where the finished site is written |
| `--drafts` | azure:off | azure:Include pages marked as [drafts](https://example.com/drafts) |
| `--base` | `/` | azure:Prefix for every link, such as `a\|b` style paths |

> azure:**Note:** the builder never deletes files it did not create.
>
> azure:If you need a clean output folder:
> - azure:remove it by hand
> - azure:or run the `clean` command

## azure:Roadmap

- [x] azure:Incremental builds
- [ ] azure:Search index
- [ ] azure:Image resizing

azure:The first line of a poem  
keeps its line break, and so does this one.

---

azure:See the [contributing guide][contrib] for details on pull requests, and the footnote about licensing[^license].

[contrib]: https://example.com/contributing "Contributing"

[^license]: azure:Lantern is released under the MIT license.

<details>
<summary>Release history</summary>

azure:Version 1 was written in a weekend.

</details>

azure:![Screenshot of the main window](docs/shot.png "Main window")