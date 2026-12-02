//! 随程序打包的字体(设计文档 1、3.4):Linear 风用 Inter,可爱风用 Nunito。
//!
//! - Inter 4.1(rsms/inter 发布页的 `extras/ttf`):静态的 400、600 两个字重。
//! - Nunito(googlefonts/nunito 的 `fonts/variable`):上游已不再发布静态字体,
//!   旧版静态字体里又没有设计要的 500,所以用官方的可变字体,覆盖 200 ~ 1000。
//!
//! 两者都是 SIL OFL 1.1,许可文件在 `fonts/` 里。gpui 启动时从内存注册同一份字节,
//! 网页通过 `/qy/fonts/<文件名>` 取用。

pub struct Font {
    /// `/qy/fonts/` 下的文件名
    pub file: &'static str,
    /// 字体族名
    pub family: &'static str,
    /// CSS 的 `font-weight`:静态字体是一个数,可变字体是一个范围
    pub weight: &'static str,
    pub data: &'static [u8],
}

pub const ALL: &[Font] = &[
    Font {
        file: "Inter-Regular.ttf",
        family: "Inter",
        weight: "400",
        data: include_bytes!("../fonts/Inter-Regular.ttf"),
    },
    Font {
        file: "Inter-SemiBold.ttf",
        family: "Inter",
        weight: "600",
        data: include_bytes!("../fonts/Inter-SemiBold.ttf"),
    },
    Font {
        file: "Nunito-Variable.ttf",
        family: "Nunito",
        weight: "200 1000",
        data: include_bytes!("../fonts/Nunito-Variable.ttf"),
    },
];

/// 按文件名找打包的字体。
pub fn by_file(name: &str) -> Option<&'static Font> {
    ALL.iter().find(|f| f.file == name)
}

/// 打包的字体族名(去重,按出现顺序)。
pub fn families() -> Vec<&'static str> {
    let mut out: Vec<&str> = Vec::new();
    for f in ALL {
        if !out.contains(&f.family) {
            out.push(f.family);
        }
    }
    out
}

/// 网页用的 `@font-face`。`font-display: block`:字体从本程序取,几乎立即可用,
/// 不先用替代字体再跳。
pub fn font_face_css() -> String {
    let mut css = String::new();
    for f in ALL {
        css.push_str(&format!(
            "@font-face {{ font-family: \"{}\"; font-style: normal; font-weight: {}; font-display: block; src: url(\"/qy/fonts/{}\") format(\"truetype\"); }}\n",
            f.family, f.weight, f.file
        ));
    }
    css
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_fonts_are_truetype() {
        for f in ALL {
            assert_eq!(&f.data[..4], &[0, 1, 0, 0], "{} 不是 TrueType", f.file);
        }
        assert_eq!(families(), ["Inter", "Nunito"]);
        let css = font_face_css();
        assert_eq!(css.matches("@font-face").count(), ALL.len());
        assert!(!css.contains("http"));
    }
}
