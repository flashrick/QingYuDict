//! 词汇量测试(验收文档 D4、D5):Yes/No 式的测试——词频表按 1000 一段分 25 段,每段抽 4 个词,
//! 混进编造的假词,用户勾认识的。勾了假词的比例用来扣掉乱勾的部分(Meara 的校正)。
//!
//! 7 页由易到难;某一页认识的(扣掉假词之后)不到 15% 时提前结束,后面的段按 0 算。

use crate::words;

/// 每段多少名
pub const BAND: u32 = 1000;
/// 测多少段(前 25000 名)
pub const BANDS: usize = 25;
/// 每段抽几个词
pub const PER_BAND: usize = 4;
/// 每页的段数:前四页 4 段,后三页 3 段
pub const PAGE_BANDS: [usize; 7] = [4, 4, 4, 4, 3, 3, 3];
/// 每页几个假词
pub const FAKES_PER_PAGE: usize = 2;
/// 某页认识的低于这个比例时提前结束
pub const STOP_BELOW: f32 = 0.15;
/// 估出来的最小值
pub const MIN_SIZE: u32 = 300;
/// 勾的假词超过这个比例时提示"可能偏高"
pub const FAKE_WARN: f32 = 0.25;

/// 编造的假词:都核对过不在词频表和朗文里(见单元测试和验收文档 A-03)
pub const FAKES: [&str; 50] = [
    "plinter", "brastle", "mollic", "flendy", "gristome", "prandle", "scorbit", "tremish", "lorvent", "quintle",
    "dabbery", "spernal", "mirthwick", "colvent", "grofting", "snellow", "pernicate", "chastle", "florment", "rastical",
    "bontish", "glimber", "sporcade", "trinkle", "fendle", "morlish", "drassic", "plenture", "crombish", "stoggle",
    "frambly", "quorfish", "nemptory", "skelving", "tolbrake", "harmidge", "clempt", "wrastic", "vintrous", "gondrel",
    "pelterous", "lunder", "sprockle", "ambrade", "cravistry", "dorbent", "fluvish", "grentle", "obsolate", "pristal",
];

/// 不放进测试的词(粗口、歧视用语等)。只影响抽题,不影响别的
const BLOCKED: [&str; 40] = [
    "fuck", "shit", "bitch", "cunt", "dick", "pussy", "cock", "nigger", "nigga", "fag", "faggot", "slut", "whore", "porn",
    "ass", "asshole", "bastard", "damn", "piss", "crap", "retard", "tit", "boob", "penis", "vagina", "dildo", "cum", "horny",
    "sex", "sexy", "rape", "nazi", "jihadist", "hitler", "dyke", "wank", "twat", "bollocks", "arse", "prick",
];

/// 一道题
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub word: &'static str,
    /// 第几段(0 起);假词为 `None`
    pub band: Option<usize>,
}

/// 简单的伪随机数(splitmix64):固定种子时结果可重复
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// 0..n
    pub fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n.max(1) as u64) as usize
    }

    pub fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() {
            let j = self.below(i + 1);
            v.swap(i, j);
        }
    }
}

/// 这个词能不能当题目
fn usable(w: &str) -> bool {
    w.len() >= 3 && w.bytes().any(|b| b"aeiouy".contains(&b)) && !BLOCKED.contains(&w)
}

/// 出题:7 页,每页若干段的真词 + 2 个假词,页内打乱
pub fn make_pages(seed: u64) -> Vec<Vec<Item>> {
    let mut rng = Rng::new(seed);
    let mut fakes: Vec<&'static str> = FAKES.to_vec();
    rng.shuffle(&mut fakes);
    let mut fakes = fakes.into_iter();
    let mut band = 0;
    let mut pages = Vec::new();
    for n in PAGE_BANDS {
        let mut page = Vec::new();
        for _ in 0..n {
            let lo = band as u32 * BAND + 1;
            let hi = ((band as u32 + 1) * BAND).min(words::len() as u32);
            let mut pool: Vec<&'static str> = (lo..=hi).filter_map(words::at).filter(|w| usable(w)).collect();
            rng.shuffle(&mut pool);
            page.extend(pool.into_iter().take(PER_BAND).map(|word| Item { word, band: Some(band) }));
            band += 1;
        }
        for _ in 0..FAKES_PER_PAGE {
            if let Some(word) = fakes.next() {
                page.push(Item { word, band: None });
            }
        }
        rng.shuffle(&mut page);
        pages.push(page);
    }
    pages
}

/// 估算的结果
#[derive(Debug, Clone, PartialEq)]
pub struct Estimate {
    /// 词汇量(按 50 取整,最少 [`MIN_SIZE`])
    pub size: u32,
    pub fake_ticked: u32,
    pub fake_total: u32,
    /// 各段校正、平滑后认识的比例
    pub bands: Vec<f32>,
}

impl Estimate {
    /// 勾的假词太多,结果可能偏高
    pub fn doubtful(&self) -> bool {
        self.fake_total > 0 && self.fake_ticked as f32 / self.fake_total as f32 > FAKE_WARN
    }
}

/// 把序列改成单调不增(相邻违反单调的合并取平均,pool adjacent violators)
fn non_increasing(v: &[f32]) -> Vec<f32> {
    // 每块:(和, 个数)
    let mut blocks: Vec<(f32, usize)> = Vec::new();
    for &x in v {
        blocks.push((x, 1));
        while blocks.len() >= 2 {
            let (s2, n2) = blocks[blocks.len() - 1];
            let (s1, n1) = blocks[blocks.len() - 2];
            if s1 / n1 as f32 >= s2 / n2 as f32 {
                break;
            }
            blocks.pop();
            *blocks.last_mut().unwrap() = (s1 + s2, n1 + n2);
        }
    }
    blocks.into_iter().flat_map(|(s, n)| std::iter::repeat_n(s / n as f32, n)).collect()
}

/// 估词汇量。`bands[b]` 是第 b 段 (勾了几个, 出了几个);没出题的段(提前结束)给 (0, 0),按 0 算。
/// `fakes` 是 (勾了几个假词, 出了几个假词)。
pub fn estimate(bands: &[(u32, u32)], fakes: (u32, u32)) -> Estimate {
    let f = if fakes.1 == 0 { 0. } else { fakes.0 as f32 / fakes.1 as f32 };
    let raw: Vec<f32> = bands
        .iter()
        .map(|&(h, n)| {
            if n == 0 || f >= 0.99 {
                return 0.;
            }
            let h = h as f32 / n as f32;
            ((h - f) / (1. - f)).clamp(0., 1.)
        })
        .collect();
    let smooth = non_increasing(&raw);
    let total: f32 = smooth.iter().map(|p| p * BAND as f32).sum();
    let size = ((total / 50.).round() as u32 * 50).max(MIN_SIZE);
    Estimate { size, fake_ticked: fakes.0, fake_total: fakes.1, bands: smooth }
}

/// 一次测试的进行状态
#[derive(Debug, Clone)]
pub struct Quiz {
    pub pages: Vec<Vec<Item>>,
    /// 与 `pages` 一一对应:勾了没有
    pub ticked: Vec<Vec<bool>>,
    /// 当前第几页(0 起)
    pub page: usize,
    /// 结束了(做完或提前结束):结束在哪一页之后
    pub ended_after: Option<usize>,
}

impl Quiz {
    pub fn new(seed: u64) -> Self {
        let pages = make_pages(seed);
        let ticked = pages.iter().map(|p| vec![false; p.len()]).collect();
        Self { pages, ticked, page: 0, ended_after: None }
    }

    pub fn current(&self) -> &[Item] {
        &self.pages[self.page]
    }

    pub fn is_last(&self) -> bool {
        self.page + 1 == self.pages.len()
    }

    pub fn finished(&self) -> bool {
        self.ended_after.is_some()
    }

    /// 勾 / 取消当前页的第 i 个词;越界时返回假
    pub fn toggle(&mut self, i: usize) -> bool {
        match self.ticked.get_mut(self.page).and_then(|t| t.get_mut(i)) {
            Some(t) => {
                *t = !*t;
                true
            }
            None => false,
        }
    }

    /// 按词勾 / 取消当前页的词
    pub fn toggle_word(&mut self, word: &str) -> bool {
        match self.current().iter().position(|it| it.word == word) {
            Some(i) => self.toggle(i),
            None => false,
        }
    }

    /// 到目前为止(含当前页)假词的勾选情况
    fn fakes_so_far(&self, upto: usize) -> (u32, u32) {
        let mut t = (0, 0);
        for p in 0..=upto.min(self.pages.len() - 1) {
            for (it, on) in self.pages[p].iter().zip(&self.ticked[p]) {
                if it.band.is_none() {
                    t.1 += 1;
                    t.0 += u32::from(*on);
                }
            }
        }
        t
    }

    /// "下一页" / "完成":返回测试是否已结束(最后一页,或这一页认识的太少而提前结束)
    pub fn next_page(&mut self) -> bool {
        if self.finished() {
            return true;
        }
        let (fh, fn_) = self.fakes_so_far(self.page);
        let f = if fn_ == 0 { 0. } else { fh as f32 / fn_ as f32 };
        let (mut h, mut n) = (0u32, 0u32);
        for (it, on) in self.pages[self.page].iter().zip(&self.ticked[self.page]) {
            if it.band.is_some() {
                n += 1;
                h += u32::from(*on);
            }
        }
        let known = if n == 0 || f >= 0.99 { 0. } else { ((h as f32 / n as f32 - f) / (1. - f)).max(0.) };
        if self.is_last() || known < STOP_BELOW {
            self.ended_after = Some(self.page);
            return true;
        }
        self.page += 1;
        false
    }

    pub fn prev_page(&mut self) -> bool {
        if self.page == 0 || self.finished() {
            return false;
        }
        self.page -= 1;
        true
    }

    /// 结果:只算做过的页
    pub fn estimate(&self) -> Estimate {
        let last = self.ended_after.unwrap_or(self.page);
        let mut bands = vec![(0u32, 0u32); BANDS];
        for p in 0..=last {
            for (it, on) in self.pages[p].iter().zip(&self.ticked[p]) {
                if let Some(b) = it.band {
                    bands[b].1 += 1;
                    bands[b].0 += u32::from(*on);
                }
            }
        }
        estimate(&bands, self.fakes_so_far(last))
    }

    /// 模拟一个认识前 `n` 名、不勾假词的人做完整个测试(调试操作和单元测试用)
    pub fn answer_until(&mut self, n: u32) {
        while !self.finished() {
            for (i, it) in self.pages[self.page].iter().enumerate() {
                self.ticked[self.page][i] = it.band.is_some() && words::rank(it.word).is_some_and(|r| r <= n);
            }
            self.next_page();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn stage16_a03_pages() {
        let a = make_pages(7);
        assert_eq!(a, make_pages(7), "固定种子可重复");
        assert_ne!(a, make_pages(8));
        assert_eq!(a.len(), 7);
        let mut seen = HashSet::new();
        let mut per_band = [0usize; BANDS];
        for (p, page) in a.iter().enumerate() {
            assert_eq!(page.iter().filter(|i| i.band.is_none()).count(), FAKES_PER_PAGE);
            assert_eq!(page.len(), PAGE_BANDS[p] * PER_BAND + FAKES_PER_PAGE);
            for it in page {
                assert!(seen.insert(it.word), "重复:{}", it.word);
                match it.band {
                    Some(b) => {
                        per_band[b] += 1;
                        let r = words::rank(it.word).unwrap();
                        assert!((b as u32 * BAND + 1..=(b as u32 + 1) * BAND).contains(&r), "{} 不在第 {b} 段", it.word);
                        assert!(it.word.len() >= 3 && !BLOCKED.contains(&it.word));
                    }
                    None => assert!(words::rank(it.word).is_none() && words::word_rank(it.word).is_none(), "{}", it.word),
                }
            }
        }
        assert_eq!(per_band, [PER_BAND; BANDS]);
        assert_eq!(seen.len(), 100 + 7 * FAKES_PER_PAGE);
        // 所有假词都不是真词
        for f in FAKES {
            assert!(words::word_rank(f).is_none(), "{f}");
        }
        assert_eq!(FAKES.iter().collect::<HashSet<_>>().len(), FAKES.len());
    }

    #[test]
    fn stage16_a04_estimate() {
        for n in [1000u32, 3000, 6000, 12000] {
            let mut errs = Vec::new();
            for seed in 0..20 {
                let mut q = Quiz::new(seed);
                q.answer_until(n);
                let e = q.estimate();
                assert!(!e.doubtful());
                errs.push((e.size as f32 - n as f32).abs() / n as f32);
                // 平滑后单调不增
                assert!(e.bands.windows(2).all(|w| w[0] >= w[1] - 1e-6), "{:?}", e.bands);
            }
            let mean = errs.iter().sum::<f32>() / errs.len() as f32;
            assert!(mean <= 0.25, "N={n} 平均误差 {mean}:{errs:?}");
        }
        // 全不勾
        let mut q = Quiz::new(1);
        while !q.next_page() {}
        assert_eq!(q.estimate().size, MIN_SIZE);
        // 全勾(含假词):扣完为 0,标"可能偏高"
        let mut q = Quiz::new(1);
        loop {
            for i in 0..q.current().len() {
                q.toggle(i);
            }
            if q.next_page() {
                break;
            }
        }
        let e = q.estimate();
        assert_eq!(e.size, MIN_SIZE);
        assert!(e.doubtful());
        // 勾一半假词:真词按比例扣
        let e = estimate(&[(4, 4), (3, 4), (2, 4), (0, 4)], (1, 2));
        assert_eq!(e.bands, vec![1., 0.5, 0., 0.]);
        assert_eq!(e.size, 1500);
        assert_eq!(non_increasing(&[1., 0.5, 0.75, 0.]), vec![1., 0.625, 0.625, 0.]);
    }

    #[test]
    fn stage16_a05_stop_early() {
        let mut q = Quiz::new(3);
        // 认识前 1500 名:第 2 页(4001 ~ 8000 名)几乎都不认识,做完第 2 页就结束
        let mut pages = 0;
        while !q.finished() {
            for (i, it) in q.pages[q.page].clone().iter().enumerate() {
                q.ticked[q.page][i] = it.band.is_some() && words::rank(it.word).is_some_and(|r| r <= 1500);
            }
            q.next_page();
            pages += 1;
        }
        assert_eq!(pages, 2, "提前结束");
        assert_eq!(q.ended_after, Some(1));
        let e = q.estimate();
        assert!(e.bands[8..].iter().all(|&p| p == 0.));
        // 结束后不能再翻页
        assert!(!q.prev_page());
        assert!(q.next_page());
        // 勾词:越界、按词
        let mut q = Quiz::new(3);
        assert!(!q.toggle(99));
        let w = q.current()[0].word;
        assert!(q.toggle_word(w) && q.ticked[0][0]);
        assert!(!q.toggle_word("nope"));
        assert!(!q.prev_page());
    }
}
