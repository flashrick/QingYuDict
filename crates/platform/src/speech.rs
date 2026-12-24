//! 朗读英文:用 Windows 自带的语音合成(不联网),同一时刻只念一段。
//!
//! 合成和播放都在一个后台线程上做,不阻塞界面。[`speak`] 会先停掉正在念的那段;
//! 每一段结束(念完、被停掉、出错)时恰好回调一次。
//!
//! 除了系统的语音,也能播放外面合成好的音频(在线语音):[`open`] 开一段,边合成边 [`add_clip`],
//! 最后 [`close`];各段音频接着放。
//!
//! 系统语音有两处来源:新接口(WinRT)的,和旧接口(SAPI)的。有的电脑上某个国家的语音只有旧的
//! (中文系统上常见:新接口没有美音,旧接口有 Zira),所以两处都找,新的优先。

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError, mpsc};
use std::time::Duration;

use windows::Foundation::TypedEventHandler;
use windows::Media::Core::MediaSource;
use windows::Media::Playback::{MediaPlayer, MediaPlayerAudioCategory};
use windows::Media::SpeechSynthesis::{SpeechSynthesizer, VoiceInformation};
use windows::Storage::Streams::{DataWriter, IRandomAccessStream, InMemoryRandomAccessStream};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_OUTOFMEMORY};
use windows::Win32::Media::Audio::{WAVE_FORMAT_PCM, WAVEFORMATEX};
use windows::Win32::Media::Speech::{
    ISpObjectToken, ISpObjectTokenCategory, ISpStream, ISpVoice, SPCAT_VOICES, SPF_IS_NOT_XML, SpObjectTokenCategory, SpStream,
    SpVoice,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, STATFLAG_NONAME, STATSTG, STREAM_SEEK_SET,
};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::core::{GUID, HSTRING, Interface as _, PWSTR, w};

/// 一段朗读怎样结束的
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
    /// 念完了
    Done,
    /// 被 [`stop`] 或下一段停掉
    Stopped,
    /// 系统里没有英语语音
    NoVoice,
    /// 其他错误(说明文字)
    Failed(String),
}

type OnEnd = Box<dyn FnOnce(End) + Send>;
type OnAccents = Box<dyn FnOnce(Vec<String>) + Send>;

enum Cmd {
    Speak { id: u64, text: String },
    /// 这一段结束了:放掉播放器
    Release(u64),
    /// 开始放外面合成的音频
    Open(u64),
    Clip { id: u64, bytes: Vec<u8> },
    /// 不会再有音频了
    Close(u64),
    /// 正在放的一段音频放完了
    ClipEnded(u64),
    /// 查这台电脑上有哪些口音
    Accents(OnAccents),
}

/// 正在念(或正在合成)的那一段
static CURRENT: Mutex<Option<(u64, OnEnd)>> = Mutex::new(None);
static NEXT_ID: AtomicU64 = AtomicU64::new(1);
/// 用户选的口音(如 `en-GB`);空表示自动
static ACCENT: Mutex<String> = Mutex::new(String::new());
/// 已经交来、还没开始放的音频段数
static WAITING: AtomicUsize = AtomicUsize::new(0);
static MUTED: AtomicBool = AtomicBool::new(false);
/// 测试用:不合成也不播放,等 [`FAKE_LEN`] 就算念完(Windows 沙盒里没有语音)
static FAKE: AtomicBool = AtomicBool::new(false);
const FAKE_LEN: Duration = Duration::from_millis(2500);

fn current() -> MutexGuard<'static, Option<(u64, OnEnd)>> {
    CURRENT.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 测试模式:照常合成和播放,但不出声。设了 `QINGYU_SPEECH_FAKE` 时连合成也不做,只模拟过程
pub fn mute() {
    FAKE.store(std::env::var_os("QINGYU_SPEECH_FAKE").is_some(), Ordering::SeqCst);
    MUTED.store(true, Ordering::SeqCst);
}

/// 选口音,如 `en-GB`;空表示自动。从下一段开始用;这台电脑上没有这种口音时按自动。
pub fn set_accent(accent: &str) {
    *ACCENT.lock().unwrap_or_else(PoisonError::into_inner) = accent.to_string();
}

/// 查这台电脑上有哪些英语口音(如 `en-GB`),在后台查完后回调(在朗读线程上)。
pub fn accents(on_done: impl FnOnce(Vec<String>) + Send + 'static) {
    send(Cmd::Accents(Box::new(on_done)));
}

/// 念一段英文,返回这一段的编号。正在念的那段先停掉。`on_end` 可能在任何线程上调用。
pub fn speak(text: &str, on_end: impl FnOnce(End) + Send + 'static) -> u64 {
    let id = begin(Box::new(on_end));
    send(Cmd::Speak { id, text: text.to_string() });
    id
}

/// 换成新的一段,正在念的先停掉
fn begin(on_end: OnEnd) -> u64 {
    let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
    let old = current().replace((id, on_end));
    // 回调在锁外面调用
    if let Some((old, f)) = old {
        send(Cmd::Release(old));
        f(End::Stopped);
    }
    id
}

/// 开始一段外面合成的朗读,音频随后用 [`add_clip`] 交来。正在念的那段先停掉。
pub fn open(on_end: impl FnOnce(End) + Send + 'static) -> u64 {
    let id = begin(Box::new(on_end));
    send(Cmd::Open(id));
    id
}

/// 交一段音频(WAV 或 MP3 文件的内容),接在前面的后面放。这一段朗读已经结束时忽略。
pub fn add_clip(id: u64, bytes: Vec<u8>) {
    if is_current(id) {
        WAITING.fetch_add(1, Ordering::SeqCst);
        send(Cmd::Clip { id, bytes });
    }
}

/// 音频都交完了:放完就算念完
pub fn close(id: u64) {
    send(Cmd::Close(id));
}

/// 合成失败:以 `reason` 结束这一段
pub fn fail(id: u64, reason: String) {
    finish(id, End::Failed(reason));
}

/// 有没有交来了还没开始放的音频(有就不必急着合成下一段)
pub fn has_waiting() -> bool {
    WAITING.load(Ordering::SeqCst) > 0
}

/// 编号为 `id` 的那段还没结束
pub fn is_active(id: u64) -> bool {
    is_current(id)
}

/// 停掉编号为 `id` 的那段;已经结束或已换成别的段时什么也不做。
pub fn stop(id: u64) {
    finish(id, End::Stopped);
}

fn is_current(id: u64) -> bool {
    current().as_ref().is_some_and(|(c, _)| *c == id)
}

fn finish(id: u64, end: End) {
    let ended = {
        let mut c = current();
        if c.as_ref().is_some_and(|(cur, _)| *cur == id) { c.take() } else { None }
    };
    if let Some((_, f)) = ended {
        send(Cmd::Release(id));
        f(end);
    }
}

fn send(cmd: Cmd) {
    static TX: OnceLock<mpsc::Sender<Cmd>> = OnceLock::new();
    let tx = TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new().name("qy-speech".into()).spawn(move || run(&rx)).expect("启动朗读线程失败");
        tx
    });
    let _ = tx.send(cmd);
}

/// 一段外面合成的朗读里排着队的音频
struct Queue {
    id: u64,
    clips: VecDeque<Vec<u8>>,
    /// 有一段正在放
    busy: bool,
    closed: bool,
}

impl Drop for Queue {
    fn drop(&mut self) {
        WAITING.fetch_sub(self.clips.len(), Ordering::SeqCst);
    }
}

/// 没有在放时放下一段;都放完了就结束。返回新的播放器
fn advance(q: &mut Queue) -> Option<MediaPlayer> {
    if q.busy {
        return None;
    }
    let id = q.id;
    let Some(clip) = q.clips.pop_front() else {
        if q.closed {
            finish(id, End::Done);
        }
        return None;
    };
    WAITING.fetch_sub(1, Ordering::SeqCst);
    q.busy = true;
    if FAKE.load(Ordering::SeqCst) {
        std::thread::spawn(move || {
            std::thread::sleep(FAKE_LEN);
            send(Cmd::ClipEnded(id));
        });
        return None;
    }
    let clip = repair_wav(clip);
    let kind = if clip.starts_with(b"RIFF") { "audio/wav" } else { "audio/mpeg" };
    match to_stream(&clip).and_then(|s| play(id, &s, &HSTRING::from(kind), move || send(Cmd::ClipEnded(id)))) {
        Ok(p) => Some(p),
        Err(e) => {
            finish(id, End::Failed(e.message()));
            None
        }
    }
}

/// 有的服务边合成边输出 WAV,文件头里的长度是占位的(0 或最大值):按实际长度改正,否则放不出来
fn repair_wav(mut b: Vec<u8>) -> Vec<u8> {
    if b.len() < 12 || &b[..4] != b"RIFF" || &b[8..12] != b"WAVE" {
        return b;
    }
    let total = (b.len() - 8) as u32;
    b[4..8].copy_from_slice(&total.to_le_bytes());
    let mut at = 12;
    while at + 8 <= b.len() {
        let size = u32::from_le_bytes([b[at + 4], b[at + 5], b[at + 6], b[at + 7]]) as usize;
        let rest = b.len() - at - 8;
        if &b[at..at + 4] == b"data" {
            if size == 0 || size > rest {
                b[at + 4..at + 8].copy_from_slice(&(rest as u32).to_le_bytes());
            }
            break;
        }
        // 各块按偶数对齐
        at = at.saturating_add(8 + size + size % 2);
    }
    b
}

fn run(rx: &mpsc::Receiver<Cmd>) {
    // SAFETY: 本线程第一次用 COM;失败时后面的调用会各自返回错误。
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let mut playing: Option<(u64, MediaPlayer)> = None;
    let mut queue: Option<Queue> = None;
    while let Ok(cmd) = rx.recv() {
        // 音频队列的几种:改完状态后看要不要放下一段
        let touched = match &cmd {
            Cmd::Open(id) | Cmd::Clip { id, .. } | Cmd::Close(id) | Cmd::ClipEnded(id) => Some(*id),
            _ => None,
        };
        match cmd {
            Cmd::Open(id) => queue = Some(Queue { id, clips: VecDeque::new(), busy: false, closed: false }),
            Cmd::Clip { id, bytes } => match queue.as_mut().filter(|q| q.id == id) {
                Some(q) => q.clips.push_back(bytes),
                None => {
                    WAITING.fetch_sub(1, Ordering::SeqCst);
                }
            },
            Cmd::Close(id) => {
                if let Some(q) = queue.as_mut().filter(|q| q.id == id) {
                    q.closed = true;
                }
            }
            Cmd::ClipEnded(id) => {
                if let Some(q) = queue.as_mut().filter(|q| q.id == id) {
                    q.busy = false;
                }
            }
            Cmd::Release(id) => {
                if queue.as_ref().is_some_and(|q| q.id == id) {
                    queue = None;
                }
                if playing.as_ref().is_some_and(|(p, _)| *p == id)
                    && let Some((_, p)) = playing.take()
                {
                    let _ = p.Close();
                }
            }
            Cmd::Accents(f) => {
                // 模拟时由环境变量列出,如 `en-GB,en-US`
                let langs = if FAKE.load(Ordering::SeqCst) {
                    let list = std::env::var("QINGYU_SPEECH_FAKE").unwrap_or_default();
                    list.split(',').map(str::to_string).collect()
                } else {
                    voices().unwrap_or_default().into_iter().map(|v| v.lang).collect()
                };
                f(english_accents(langs));
            }
            Cmd::Speak { id, text } => {
                // 排队期间已经被停掉
                if !is_current(id) {
                    continue;
                }
                if FAKE.load(Ordering::SeqCst) {
                    std::thread::spawn(move || {
                        std::thread::sleep(FAKE_LEN);
                        finish(id, End::Done);
                    });
                    continue;
                }
                match start(id, &text) {
                    Ok(Some(p)) => playing = Some((id, p)),
                    Ok(None) => finish(id, End::NoVoice),
                    // 一个语音都没装时,系统报的是"找不到文件"(在 Windows 沙盒里见到)
                    Err(e) if e.code() == ERROR_FILE_NOT_FOUND.to_hresult() => finish(id, End::NoVoice),
                    Err(e) => finish(id, End::Failed(e.message())),
                }
            }
        }
        if let Some(q) = queue.as_mut().filter(|q| Some(q.id) == touched && is_current(q.id))
            && let Some(p) = advance(q)
            && let Some((_, old)) = playing.replace((q.id, p))
        {
            let _ = old.Close();
        }
    }
}

/// 合成并开始播放。没有英语语音时返回 `None`。
fn start(id: u64, text: &str) -> windows::core::Result<Option<MediaPlayer>> {
    let accent = ACCENT.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let voices = voices()?;
    let Some(i) = pick_voice(&voices, &accent) else { return Ok(None) };
    let (stream, content_type): (IRandomAccessStream, HSTRING) = match &voices[i].source {
        Source::Modern(voice) => {
            let synth = SpeechSynthesizer::new()?;
            synth.SetVoice(voice)?;
            let s = synth.SynthesizeTextToStreamAsync(&HSTRING::from(text))?.join()?;
            let t = s.ContentType()?;
            (s.cast()?, t)
        }
        Source::Legacy(token) => (to_stream(&legacy_wav(token, text)?)?, HSTRING::from("audio/wav")),
    };
    play(id, &stream, &content_type, move || finish(id, End::Done)).map(Some)
}

/// 播放一段音频,放完调用 `on_end`(在系统的线程上)
fn play(
    id: u64,
    stream: &IRandomAccessStream,
    content_type: &HSTRING,
    on_end: impl Fn() + Send + 'static,
) -> windows::core::Result<MediaPlayer> {
    let player = MediaPlayer::new()?;
    // 不接管键盘的媒体键,也不出现在系统的"正在播放"里
    player.CommandManager()?.SetIsEnabled(false)?;
    player.SetAudioCategory(MediaPlayerAudioCategory::Speech)?;
    player.SetIsMuted(MUTED.load(Ordering::SeqCst))?;
    player.MediaEnded(&TypedEventHandler::new(move |_, _| {
        on_end();
        Ok(())
    }))?;
    player.MediaFailed(&TypedEventHandler::new(move |_, _| {
        finish(id, End::Failed("声音播放不了,请检查音频设备(或音频内容无法识别)".into()));
        Ok(())
    }))?;
    player.SetSource(&MediaSource::CreateFromStream(stream, content_type)?)?;
    // 合成期间被停掉的不出声(停掉时的 Release 排在后面,到时关掉播放器)
    if is_current(id) {
        player.Play()?;
    }
    Ok(player)
}

/// 一个语音。`S` 是它的来源(单元测试里用 `()`)
struct Voice<S> {
    /// 语言,如 `en-GB`
    lang: String,
    /// 系统默认的语音
    default: bool,
    /// 旧接口(SAPI)的
    legacy: bool,
    source: S,
}

enum Source {
    Modern(VoiceInformation),
    Legacy(ISpObjectToken),
}

/// 系统里的全部语音,新接口的在前。新接口出错、旧接口也没有英语时才返回错误。
fn voices() -> windows::core::Result<Vec<Voice<Source>>> {
    let mut list = Vec::new();
    let modern = SpeechSynthesizer::AllVoices();
    let default = SpeechSynthesizer::DefaultVoice().and_then(|v| v.Id()).unwrap_or_default();
    let error = match modern {
        Ok(all) => {
            list.extend(all.into_iter().map(|v| Voice {
                lang: v.Language().unwrap_or_default().to_string(),
                default: v.Id().is_ok_and(|i| i == default),
                legacy: false,
                source: Source::Modern(v),
            }));
            None
        }
        Err(e) => Some(e),
    };
    // 旧接口出错时只当作没有
    list.extend(legacy_voices().unwrap_or_default());
    match error {
        Some(e) if !list.iter().any(|v| is_english(&v.lang)) => Err(e),
        _ => Ok(list),
    }
}

fn legacy_voices() -> windows::core::Result<Vec<Voice<Source>>> {
    let mut list = Vec::new();
    // SAFETY: 本线程已初始化 COM;传出参数都是有效的局部变量。
    unsafe {
        let category: ISpObjectTokenCategory = CoCreateInstance(&SpObjectTokenCategory, None, CLSCTX_ALL)?;
        category.SetId(SPCAT_VOICES, false)?;
        let tokens = category.EnumTokens(None, None)?;
        let mut count = 0;
        tokens.GetCount(&mut count)?;
        for i in 0..count {
            let token = tokens.Item(i)?;
            let lang = token.OpenKey(w!("Attributes")).and_then(|k| k.GetStringValue(w!("Language"))).map(take_string);
            let Some(lang) = lang.ok().as_deref().and_then(legacy_lang) else { continue };
            list.push(Voice { lang: lang.to_string(), default: false, legacy: true, source: Source::Legacy(token) });
        }
    }
    Ok(list)
}

/// 取出 COM 分配的字符串并释放
fn take_string(p: PWSTR) -> String {
    // SAFETY: `p` 是接口刚返回的、以 0 结尾的字符串,归调用方释放,只在这里用一次。
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

/// 旧接口里的语言是十六进制编号,可能有几个(如 `409;9`);只认英语的
fn legacy_lang(ids: &str) -> Option<&'static str> {
    ids.split(';').find_map(|id| match u32::from_str_radix(id.trim(), 16).ok()? {
        0x409 => Some("en-US"),
        0x809 => Some("en-GB"),
        0xc09 => Some("en-AU"),
        0x1009 => Some("en-CA"),
        0x1809 => Some("en-IE"),
        0x4009 => Some("en-IN"),
        _ => None,
    })
}

/// 旧接口合成的声音:22.05 kHz、16 位、单声道
const RATE: u32 = 22050;

/// 用旧接口合成,返回 WAV 文件的内容
fn legacy_wav(token: &ISpObjectToken, text: &str) -> windows::core::Result<Vec<u8>> {
    /// `SPDFID_WaveFormatEx`(windows crate 里没有)
    const WAVE_FORMAT: GUID = GUID::from_u128(0xc31adbae_527f_4ff5_a230_f62bb61ff70c);
    let format = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: 1,
        nSamplesPerSec: RATE,
        nAvgBytesPerSec: RATE * 2,
        nBlockAlign: 2,
        wBitsPerSample: 16,
        cbSize: 0,
    };
    // SAFETY: 本线程已初始化 COM;指针都指向有效的局部变量,读入的长度不超过缓冲区。
    unsafe {
        let memory = SHCreateMemStream(None).ok_or_else(|| windows::core::Error::from(ERROR_OUTOFMEMORY))?;
        let out: ISpStream = CoCreateInstance(&SpStream, None, CLSCTX_ALL)?;
        out.SetBaseStream(&memory, &WAVE_FORMAT, &format)?;
        let voice: ISpVoice = CoCreateInstance(&SpVoice, None, CLSCTX_ALL)?;
        voice.SetOutput(&out, false)?;
        voice.SetVoice(token)?;
        voice.Speak(&HSTRING::from(text), SPF_IS_NOT_XML.0 as u32, None)?;
        let mut stat = STATSTG::default();
        memory.Stat(&mut stat, STATFLAG_NONAME)?;
        let mut pcm = vec![0u8; stat.cbSize as usize];
        memory.Seek(0, STREAM_SEEK_SET, None)?;
        let mut read = 0;
        memory.Read(pcm.as_mut_ptr().cast(), pcm.len() as u32, Some(&mut read)).ok()?;
        pcm.truncate(read as usize);
        Ok(wav(&pcm))
    }
}

/// 给 [`RATE`]、16 位、单声道的采样加上 WAV 文件头
fn wav(pcm: &[u8]) -> Vec<u8> {
    let len = pcm.len() as u32;
    let mut out = Vec::with_capacity(44 + pcm.len());
    out.extend(b"RIFF");
    out.extend((36 + len).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend(1u16.to_le_bytes()); // PCM
    out.extend(1u16.to_le_bytes()); // 单声道
    out.extend(RATE.to_le_bytes());
    out.extend((RATE * 2).to_le_bytes());
    out.extend(2u16.to_le_bytes());
    out.extend(16u16.to_le_bytes());
    out.extend(b"data");
    out.extend(len.to_le_bytes());
    out.extend(pcm);
    out
}

fn to_stream(bytes: &[u8]) -> windows::core::Result<IRandomAccessStream> {
    let stream = InMemoryRandomAccessStream::new()?;
    let writer = DataWriter::CreateDataWriter(&stream)?;
    writer.WriteBytes(bytes)?;
    writer.StoreAsync()?.join()?;
    writer.DetachStream()?;
    stream.Seek(0)?;
    stream.cast()
}

fn is_english(lang: &str) -> bool {
    lang.get(..2).is_some_and(|l| l.eq_ignore_ascii_case("en")) && matches!(lang.as_bytes().get(2), None | Some(b'-'))
}

/// 英语的那些,去掉重复的,保持原来的顺序
fn english_accents(langs: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for l in langs {
        if is_english(&l) && !out.iter().any(|o| o.eq_ignore_ascii_case(&l)) {
            out.push(l);
        }
    }
    out
}

/// 选语音。有所选口音的就用它(系统默认的那个优先);没选或没有这种口音时:
/// 系统默认语音是英语就用它,否则美音优先,再否则第一个英语语音;旧接口的只在新接口没有英语时才用。
fn pick_voice<S>(voices: &[Voice<S>], accent: &str) -> Option<usize> {
    let find = |f: &dyn Fn(&Voice<S>) -> bool| voices.iter().position(f);
    let is = |v: &Voice<S>, lang: &str| v.lang.eq_ignore_ascii_case(lang);
    if !accent.is_empty()
        && let Some(i) = find(&|v| v.default && is(v, accent)).or_else(|| find(&|v| is(v, accent)))
    {
        return Some(i);
    }
    find(&|v| v.default && is_english(&v.lang))
        .or_else(|| find(&|v| !v.legacy && is(v, "en-US")))
        .or_else(|| find(&|v| !v.legacy && is_english(&v.lang)))
        .or_else(|| find(&|v| is(v, "en-US")))
        .or_else(|| find(&|v| is_english(&v.lang)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_choice() {
        // (语言, 系统默认, 旧接口)
        let pick = |list: &[(&str, bool, bool)], accent: &str| {
            let v: Vec<_> =
                list.iter().map(|&(l, default, legacy)| Voice { lang: l.into(), default, legacy, source: () }).collect();
            pick_voice(&v, accent)
        };
        let v = |list: &[(&str, bool, bool)]| pick(list, "");
        assert_eq!(v(&[("zh-CN", true, false), ("en-GB", false, false), ("en-US", false, false)]), Some(2), "默认是中文:美音优先");
        assert_eq!(v(&[("en-US", false, false), ("en-GB", true, false)]), Some(1), "默认语音是英语就用它");
        assert_eq!(v(&[("zh-CN", true, false), ("en-GB", false, false), ("en-US", false, true)]), Some(1), "自动时新接口的优先");
        assert_eq!(v(&[("zh-CN", true, false), ("en-GB", false, true), ("en-US", false, true)]), Some(2), "只有旧接口的");
        assert_eq!(v(&[("zh-CN", true, false), ("ja-JP", false, false)]), None);
        assert_eq!(v(&[]), None);

        let all = [("en-GB", true, false), ("en-US", false, false), ("en-GB", false, true), ("en-US", false, true)];
        assert_eq!(pick(&all, "en-US"), Some(1), "按选的口音,新接口的优先");
        assert_eq!(pick(&all, "en-gb"), Some(0));
        assert_eq!(pick(&[("en-GB", true, false), ("en-US", false, true)], "en-US"), Some(1), "只有旧接口有这种口音");
        assert_eq!(pick(&all, "en-AU"), Some(0), "没有这种口音:按自动");
        assert_eq!(pick(&[("zh-CN", true, false)], "en-US"), None);
    }

    #[test]
    fn accent_names() {
        assert_eq!(legacy_lang("409;9"), Some("en-US"));
        assert_eq!(legacy_lang("809"), Some("en-GB"));
        assert_eq!(legacy_lang("804"), None);
        assert_eq!(legacy_lang(""), None);
        let l = |v: &[&str]| english_accents(v.iter().map(|s| s.to_string()).collect());
        assert_eq!(l(&["zh-CN", "en-GB", "en-GB", "en-US", "enm", "1"]), ["en-GB", "en-US"]);
    }

    #[test]
    fn wav_header() {
        let w = wav(&[1, 2, 3, 4]);
        assert_eq!(w.len(), 48);
        assert_eq!(&w[4..8], &40u32.to_le_bytes());
        assert_eq!(&w[40..], &[4, 0, 0, 0, 1, 2, 3, 4]);
    }

    /// 本机的每种口音都真的能念完(静音)
    #[test]
    #[ignore = "需要英语语音和音频设备"]
    fn plays_each_accent() {
        let _one = PLAY.lock().unwrap_or_else(PoisonError::into_inner);
        mute();
        let (tx, rx) = mpsc::channel();
        accents(move |a| tx.send(a).unwrap());
        let list = rx.recv_timeout(Duration::from_secs(20)).unwrap();
        println!("口音:{list:?}");
        assert!(!list.is_empty());
        for a in &list {
            set_accent(a);
            let (tx, rx) = mpsc::channel();
            speak("Hello, a < b & c.", move |e| tx.send(e).unwrap());
            assert_eq!(rx.recv_timeout(Duration::from_secs(20)).expect("没有回调"), End::Done, "{a}");
        }
        set_accent("");
    }

    #[test]
    fn wav_repair() {
        let good = wav(&[1, 2, 3, 4]);
        assert_eq!(repair_wav(good.clone()), good);
        for size in [0u32, u32::MAX] {
            let mut b = good.clone();
            b[4..8].copy_from_slice(&size.to_le_bytes());
            b[40..44].copy_from_slice(&size.to_le_bytes());
            assert_eq!(repair_wav(b), good);
        }
        assert_eq!(repair_wav(b"ID3abc".to_vec()), b"ID3abc");
        assert_eq!(repair_wav(b"RIFF".to_vec()), b"RIFF");
    }

    /// 外面合成的音频:两段接着放完才算念完;中途停掉;内容坏掉时报错
    #[test]
    #[ignore = "需要音频设备"]
    fn plays_clips() {
        let _one = PLAY.lock().unwrap_or_else(PoisonError::into_inner);
        mute();
        let (tx, rx) = mpsc::channel();
        let start = |name: &'static str| {
            let tx = tx.clone();
            open(move |e| tx.send((name, e)).unwrap())
        };
        let next = || rx.recv_timeout(Duration::from_secs(10)).expect("没有回调");
        // 半秒的静音
        let clip = || wav(&vec![0; RATE as usize]);
        let t = std::time::Instant::now();
        let a = start("a");
        add_clip(a, clip());
        std::thread::sleep(Duration::from_millis(1200));
        assert!(is_active(a), "没有 close 就不算完");
        add_clip(a, clip());
        close(a);
        assert_eq!(next(), ("a", End::Done));
        assert!(t.elapsed() > Duration::from_millis(1600), "两段都放了");
        let b = start("b");
        for _ in 0..3 {
            add_clip(b, clip());
        }
        std::thread::sleep(Duration::from_millis(200));
        assert!(has_waiting());
        stop(b);
        assert_eq!(next(), ("b", End::Stopped));
        add_clip(b, clip());
        let c = start("c");
        add_clip(c, b"not audio at all".to_vec());
        assert!(matches!(next(), ("c", End::Failed(_))));
        std::thread::sleep(Duration::from_millis(100));
        assert!(!has_waiting());
    }

    /// 真的播放的几个测试共用一个朗读线程,不能同时跑
    static PLAY: Mutex<()> = Mutex::new(());

    /// 真的合成并(静音)播放:念完回调 `Done`,换下一段和停掉时回调 `Stopped`。
    /// 要有英语语音和音频设备,所以默认不跑。
    #[test]
    #[ignore = "需要英语语音和音频设备"]
    fn plays_and_stops() {
        let _one = PLAY.lock().unwrap_or_else(PoisonError::into_inner);
        mute();
        let (tx, rx) = mpsc::channel();
        let say = |name: &'static str, text: &str| {
            let tx = tx.clone();
            speak(text, move |e| tx.send((name, e)).unwrap())
        };
        let next = || rx.recv_timeout(Duration::from_secs(20)).expect("没有回调");
        let long = "The quick brown fox jumps over the lazy dog. ".repeat(20);
        let a = say("a", &long);
        std::thread::sleep(Duration::from_millis(1500));
        let b = say("b", &long);
        assert_eq!(next(), ("a", End::Stopped));
        stop(a);
        assert!(is_current(b), "停已经结束的段不影响正在念的");
        stop(b);
        assert_eq!(next(), ("b", End::Stopped));
        say("c", "Hello.");
        assert_eq!(next(), ("c", End::Done));
        assert!(rx.recv_timeout(Duration::from_millis(500)).is_err(), "每段只回调一次");
    }
}
