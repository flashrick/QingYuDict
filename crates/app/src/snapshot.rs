//! 截下窗口的画面并编码成 PNG。MCP 的 `preview` 和调试接口的截图共用。
//! 截图和编码都比较慢,调用方应放到后台线程。

use ::platform::screen;

/// 一张截图
pub(crate) struct Png {
    pub width: u32,
    pub height: u32,
    pub bytes: Vec<u8>,
}

/// 截下窗口(`PrintWindow`,包括里面的 WebView)并编码成 PNG。
pub(crate) fn capture_png(hwnd: isize) -> Result<Png, String> {
    let (width, height, rgba) = screen::capture_window(hwnd).ok_or("截图失败")?;
    let bytes = encode_png(width, height, &rgba)?;
    Ok(Png { width, height, bytes })
}

fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|e| format!("生成图片失败: {e}"))?;
    writer.write_image_data(rgba).map_err(|e| format!("生成图片失败: {e}"))?;
    writer.finish().map_err(|e| format!("生成图片失败: {e}"))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_png() {
        let png = encode_png(2, 1, &[255, 0, 0, 255, 0, 0, 255, 255]).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        // IHDR 里的宽和高
        assert_eq!(&png[16..24], &[0, 0, 0, 2, 0, 0, 0, 1]);
        assert!(encode_png(2, 2, &[0; 4]).is_err(), "像素数不够");
    }
}
