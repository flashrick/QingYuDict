# Lantern `v2` — a tiny static site builder

[![build](https://img.example/b.svg)](https://ci.example/x) [![license](https://img.example/l.svg)](https://ci.example/license)

Lantern turns a folder of **Markdown files** into a fast, *accessible* website. It has no
runtime dependencies, starts in under `50 ms`, and ships as a single binary. Read the
[getting started guide](https://example.com/guide "Guide") or browse the
<https://example.com/docs> pages. The project home is https://example.com/path?a=1&b=2 and
old releases are ~~no longer supported~~ archived.

Use **bold** words sparingly, and keep a *very* important `flag` close to the text it
changes.

Why Lantern?
------------

Most site builders grow until they need a manual of their own. Lantern stays small on
purpose: one config file, one template language, one command.

## Features

- Fast incremental builds
  - Only changed pages are rebuilt
    - Templates are cached between runs, see [the cache notes](https://example.com/cache)
    - Images are copied *without* being re-encoded
  - Watch mode reloads the browser
- **Plain files**: your content stays readable in any editor
- Works offline, with no account required

## Installation

1. Download the binary for your platform.
2. Put it somewhere on your `PATH`:

   ```bash
   # install into the user bin folder
   mkdir -p ~/.local/bin
   cp lantern ~/.local/bin/
   ```

3. Check that it runs:

   ```bash
   lantern --version
   ```

## Usage

Create a page and build the site:

```rust
// The smallest possible plugin.
fn main() {
    let greeting = "hello **world**";
    println!("{greeting}"); // prints the greeting
}
```

The table below lists the most common options.

| Option | Default | Meaning |
|:-------|:-------:|--------:|
| `--out` | `public` | Where the finished site is written |
| `--drafts` | off | Include pages marked as [drafts](https://example.com/drafts) |
| `--base` | `/` | Prefix for every link, such as `a\|b` style paths |

> **Note:** the builder never deletes files it did not create.
>
> If you need a clean output folder:
> - remove it by hand
> - or run the `clean` command

## Roadmap

- [x] Incremental builds
- [ ] Search index
- [ ] Image resizing

The first line of a poem  
keeps its line break, and so does this one.

---

See the [contributing guide][contrib] for details on pull requests, and the footnote about
licensing[^license].

[contrib]: https://example.com/contributing "Contributing"

[^license]: Lantern is released under the MIT license.

<details>
<summary>Release history</summary>

Version 1 was written in a weekend.

</details>

![Screenshot of the main window](docs/shot.png "Main window")
