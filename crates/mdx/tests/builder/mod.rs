//! 按 MDX 1.2 / 2.0 的磁盘格式构造词典文件,与解析代码相互独立。
//!
//! `crates/mdx/tests/synthetic.rs` 用它检查解析;`crates/realdict` 的测试通过
//! `#[path]` 引用同一份代码,构造带跳转循环、带损坏数据块的词典。
#![allow(dead_code)]

use std::io::Write;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Comp {
    None = 0,
    Lzo = 1,
    Zlib = 2,
}

pub struct Spec {
    pub version: &'static str,
    pub extra_attrs: &'static str,
    pub comp: Comp,
    /// 每个内容块放几个词条
    pub per_block: usize,
    pub entries: Vec<(String, String)>,
}

impl Spec {
    pub fn new(version: &'static str, comp: Comp) -> Self {
        let entries = (0..40)
            .map(|i| (format!("word{i:02}"), format!("<b>word{i:02}</b> 释义 {} 结束", "内容".repeat(i + 1))))
            .collect();
        Self { version, extra_attrs: "", comp, per_block: 7, entries }
    }

    /// 小一些的文件,给逐字节破坏的测试用。
    pub fn small(version: &'static str, comp: Comp) -> Self {
        let mut s = Self::new(version, comp);
        s.entries.truncate(10);
        s.per_block = 4;
        s
    }

    fn v2(&self) -> bool {
        self.version.starts_with('2')
    }

    fn num(&self, out: &mut Vec<u8>, n: usize) {
        if self.v2() {
            out.extend_from_slice(&(n as u64).to_be_bytes());
        } else {
            out.extend_from_slice(&(n as u32).to_be_bytes());
        }
    }

    fn pack(&self, data: &[u8]) -> Vec<u8> {
        let mut out = (self.comp as u32).to_le_bytes().to_vec();
        out.extend_from_slice(&[0; 4]); // 校验和,解析时不检查
        match self.comp {
            Comp::None => out.extend_from_slice(data),
            Comp::Zlib => out.extend_from_slice(&zlib(data)),
            Comp::Lzo => {
                let mut buf = vec![0u8; rust_lzo::worst_compress(data.len())];
                let mut ctx = rust_lzo::LZOContext::new();
                let (res, err) = ctx.compress_to_slice(data, &mut buf);
                assert!(err == rust_lzo::LZOError::OK, "LZO 压缩失败");
                out.extend_from_slice(res);
            }
        }
        out
    }

    pub fn header(&self) -> Vec<u8> {
        let xml = format!(
            "<Dictionary GeneratedByEngineVersion=\"{}\" RequiredEngineVersion=\"{}\" Format=\"Html\" \
             Encoding=\"UTF-8\" Title=\"构造的词典\" {}/>\r\n\0",
            self.version, self.version, self.extra_attrs
        );
        let bytes: Vec<u8> = xml.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let mut out = (bytes.len() as u32).to_be_bytes().to_vec();
        out.extend_from_slice(&bytes);
        out.extend_from_slice(&[0; 4]);
        out
    }

    pub fn build(&self) -> Vec<u8> {
        let mut out = self.header();

        // 内容区:每块 per_block 条,每条以 \0 结尾
        let mut offsets = Vec::new();
        let mut record_blocks: Vec<(Vec<u8>, usize)> = Vec::new();
        let mut pos = 0usize;
        for chunk in self.entries.chunks(self.per_block) {
            let mut raw = Vec::new();
            for (_, text) in chunk {
                offsets.push(pos + raw.len());
                raw.extend_from_slice(text.as_bytes());
                raw.push(0);
            }
            pos += raw.len();
            record_blocks.push((self.pack(&raw), raw.len()));
        }

        // 关键字区:两个关键字块
        let half = self.entries.len() / 2;
        let mut key_blocks = Vec::new();
        let mut info = Vec::new();
        for range in [0..half, half..self.entries.len()] {
            let mut raw = Vec::new();
            for i in range.clone() {
                self.num(&mut raw, offsets[i]);
                raw.extend_from_slice(self.entries[i].0.as_bytes());
                raw.push(0);
            }
            let packed = self.pack(&raw);
            self.num(&mut info, range.len());
            for key in [&self.entries[range.start].0, &self.entries[range.end - 1].0] {
                if self.v2() {
                    info.extend_from_slice(&(key.len() as u16).to_be_bytes());
                    info.extend_from_slice(key.as_bytes());
                    info.push(0);
                } else {
                    info.push(key.len() as u8);
                    info.extend_from_slice(key.as_bytes());
                }
            }
            self.num(&mut info, packed.len());
            self.num(&mut info, raw.len());
            key_blocks.extend_from_slice(&packed);
        }
        let info_packed = if self.v2() {
            let mut p = vec![2, 0, 0, 0, 0, 0, 0, 0];
            p.extend_from_slice(&zlib(&info));
            p
        } else {
            info.clone()
        };
        self.num(&mut out, 2);
        self.num(&mut out, self.entries.len());
        if self.v2() {
            self.num(&mut out, info.len());
        }
        self.num(&mut out, info_packed.len());
        self.num(&mut out, key_blocks.len());
        if self.v2() {
            out.extend_from_slice(&[0; 4]);
        }
        out.extend_from_slice(&info_packed);
        out.extend_from_slice(&key_blocks);

        // 内容区目录
        let width = if self.v2() { 8 } else { 4 };
        self.num(&mut out, record_blocks.len());
        self.num(&mut out, self.entries.len());
        self.num(&mut out, record_blocks.len() * width * 2);
        self.num(&mut out, record_blocks.iter().map(|(b, _)| b.len()).sum());
        for (b, decomp) in &record_blocks {
            self.num(&mut out, b.len());
            self.num(&mut out, *decomp);
        }
        for (b, _) in &record_blocks {
            out.extend_from_slice(b);
        }
        out
    }
}

pub fn zlib(data: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    e.write_all(data).unwrap();
    e.finish().unwrap()
}
