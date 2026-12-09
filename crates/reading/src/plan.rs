//! 生成设置的计算(验收文档 D7、D8、D10):放几个生词、每个出现几次、选多了怎么提示。

/// 生词百分比的选项;默认 2%
pub const PERCENTS: [u8; 5] = [1, 2, 3, 5, 8];
pub const DEFAULT_PERCENT: u8 = 2;
/// 字数的选项;默认 300
pub const LENGTHS: [u32; 5] = [150, 300, 500, 800, 1200];
pub const DEFAULT_LENGTH: u32 = 300;
/// 最多选几个生词
pub const MAX_PICK: usize = 30;
/// "按推荐数选"最多选几个
pub const MAX_RECOMMEND: usize = 20;
/// 每个生词最多出现几次
pub const MAX_REPS: u32 = 3;

/// 百分比按钮下面的说明
pub fn percent_note(p: u8) -> &'static str {
    match p {
        0..=2 => "轻松:98% 以上的词都认识,读得顺,又能从上下文学到新词(推荐)",
        3..=5 => "有挑战:每 20 ~ 30 个词里有一个生词,要多靠上下文猜",
        _ => "吃力:生词太密,读起来会卡,适合想集中突击生词时用",
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    /// 生词预算:文中可以有多少个生词(按词数算)
    pub budget: f32,
    /// 推荐选几个生词(每个出现 2 次)
    pub recommended: usize,
    /// 选了 `picked` 个时每个出现几次(没选时为 0)
    pub reps: u32,
    /// 按这样放,预计的生词占比(百分数)
    pub expected_pct: f32,
    /// 选多了:建议最多选几个、建议把字数加到多少(没有更长的选项时为 `None`)
    pub too_many: Option<(usize, Option<u32>)>,
}

pub fn plan(length: u32, percent: u8, picked: usize) -> Plan {
    let budget = length as f32 * percent as f32 / 100.;
    let recommended = ((budget / 2.).round() as usize).clamp(1, MAX_RECOMMEND);
    let reps = if picked == 0 { 0 } else { ((budget / picked as f32).round() as u32).clamp(1, MAX_REPS) };
    let expected_pct = if length == 0 { 0. } else { picked as f32 * reps as f32 * 100. / length as f32 };
    let too_many = (picked > 0 && expected_pct > percent as f32 * 1.5).then(|| {
        let max = ((budget * 1.5).floor() as usize).max(1);
        let need = picked as f32 * 100. / percent as f32;
        (max, LENGTHS.iter().copied().find(|&l| l as f32 >= need && l > length))
    });
    Plan { budget, recommended, reps, expected_pct, too_many }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage16_a06_plan() {
        let p = plan(300, 2, 3);
        assert_eq!((p.budget, p.recommended, p.reps, p.too_many), (6., 3, 2, None));
        assert!((p.expected_pct - 2.).abs() < 1e-4);
        // 选 6 个:每个 1 次,2% 的 1.5 倍以内(6/300 = 2%),不算多
        let p = plan(300, 2, 6);
        assert_eq!((p.reps, p.too_many), (1, None));
        // 选 12 个:4%,偏多;建议最多 9 个,字数加到 800(12 / 2% = 600)
        let p = plan(300, 2, 12);
        assert_eq!((p.reps, p.too_many), (1, Some((9, Some(800)))));
        // 最长的也不够
        assert_eq!(plan(1200, 1, 30).too_many, Some((18, None)));
        // 推荐数的上下限
        assert_eq!(plan(1200, 8, 0).recommended, MAX_RECOMMEND);
        assert_eq!(plan(150, 1, 0).recommended, 1);
        assert_eq!(plan(150, 1, 0).reps, 0);
        // 次数在 1 ~ 3
        assert_eq!(plan(1200, 8, 1).reps, MAX_REPS);
        for &l in &LENGTHS {
            for &pc in &PERCENTS {
                for k in 1..=MAX_PICK {
                    let r = plan(l, pc, k).reps;
                    assert!((1..=MAX_REPS).contains(&r));
                }
            }
        }
        assert!(percent_note(2).contains("推荐") && percent_note(8).contains("吃力"));
    }
}
