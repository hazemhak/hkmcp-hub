//! Talking with the chat: the microphone, speech to text, and reading answers aloud.
//! The microphone is only open while it says "Listening", and what was said is only kept until it is text.
use crate::{
    ai::{self, Trouble},
    brain::{self, Order},
    chat::{self, Show},
    ears::{Ears, Heard, PIECE, RATE, arabic, length, plain, wav},
    shared::SHARED,
    ui::t,
};
use std::{
    sync::{
        atomic::{AtomicU64, Ordering::SeqCst},
        mpsc,
    },
    time::{Duration, Instant},
};
use windows::{
    Media::SpeechSynthesis::SpeechSynthesizer,
    Storage::Streams::DataReader,
    Win32::{
        Foundation::CloseHandle,
        Media::{Audio::*, Speech::*},
        System::{
            Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree},
            Threading::{CreateEventW, WaitForSingleObject},
        },
        UI::Shell::SHCreateMemStream,
    },
    core::{HSTRING, IUnknown, Interface, PCWSTR, PWSTR},
};

/// Sound as WAVEFORMATEX describes it. The name in the SDK is SPDFID_WaveFormatEx.
const DESCRIBED: windows::core::GUID = windows::core::GUID::from_u128(0xC31ADBAE_527F_4FF5_A230_F62BB61FF70C);
/// Odd while somebody talks. Each start and stop counts one up, so an old thread knows that it is over.
static ROUND: AtomicU64 = AtomicU64::new(0);
pub fn on() -> bool {
    ROUND.load(SeqCst) % 2 == 1
}
pub fn end() {
    let n = ROUND.load(SeqCst);
    if n % 2 == 1 {
        let _ = ROUND.compare_exchange(n, n + 1, SeqCst, SeqCst);
    }
    chat::show(Show::Voice);
}
pub fn begin() {
    let n = ROUND.load(SeqCst);
    if n % 2 == 1 || ROUND.compare_exchange(n, n + 1, SeqCst, SeqCst).is_err() {
        return;
    }
    chat::show(Show::Voice);
    std::thread::spawn(move || {
        // The stop key also ends the talking.
        let go = move || ROUND.load(SeqCst) == n + 1 && !SHARED.stopped.load(SeqCst);
        if let Err(e) = talk(&go)
            && go()
        {
            chat::show(Show::Error(e.to_string()));
        }
        if ROUND.load(SeqCst) == n + 1 {
            end();
        }
        chat::show(Show::State(String::new()));
    });
}

/// One after the other: listen, answer, read aloud. While the computer speaks it does not listen, so it never hears itself.
fn talk(go: &dyn Fn() -> bool) -> Result<(), Trouble> {
    while go() {
        chat::show(Show::State(t("Listening…", "يستمع…").into()));
        let Some(sound) = listen(go)? else { return Ok(()) };
        chat::show(Show::State(t("Understanding…", "يفهم ما قيل…").into()));
        let text = understand(&sound)?;
        if text.is_empty() || !go() {
            continue;
        }
        chat::show(Show::Person(text.clone()));
        let (tx, rx) = mpsc::channel();
        brain::order(Order::Say { text, back: Some(tx) });
        let said = loop {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(s) => break s,
                // The work goes on when only the talking ends.
                Err(mpsc::RecvTimeoutError::Timeout) if go() => {}
                Err(_) => return Ok(()),
            }
        };
        if let Some(s) = said.map(|s| plain(&s)).filter(|s| !s.is_empty() && brain::store().aloud) {
            chat::show(Show::State(t("Speaking…", "يتحدث…").into()));
            if let Err(e) = speak(&s, go) {
                chat::show(Show::Step(e.to_string()));
            }
        }
    }
    Ok(())
}

fn no_microphone(code: u32) -> Trouble {
    let m = if unsafe { waveInGetNumDevs() } == 0 {
        t("This computer has no microphone.", "لا يوجد ميكروفون في هذا الكمبيوتر.").into()
    } else {
        format!(
            "{} ({code})",
            t(
                "The microphone could not be opened. Look at Settings, Privacy & security, Microphone, and whether desktop apps may use it.",
                "تعذّر فتح الميكروفون. راجع الإعدادات، الخصوصية والأمان، الميكروفون، وهل يُسمح لتطبيقات سطح المكتب باستخدامه."
            )
        )
    };
    Trouble::Other(m)
}
fn format() -> WAVEFORMATEX {
    WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: 1,
        nSamplesPerSec: RATE,
        nAvgBytesPerSec: RATE * 2,
        nBlockAlign: 2,
        wBitsPerSample: 16,
        cbSize: 0,
    }
}
/// Waits until somebody spoke and is done. None when nobody wants it any more.
fn listen(go: &dyn Fn() -> bool) -> Result<Option<Vec<i16>>, Trouble> {
    unsafe {
        let event = CreateEventW(None, false, false, None).map_err(|e| Trouble::Other(e.message()))?;
        let mut h = HWAVEIN::default();
        let r = waveInOpen(Some(&mut h), WAVE_MAPPER, &format(), Some(event.0 as usize), None, CALLBACK_EVENT);
        if r != 0 {
            let _ = CloseHandle(event);
            return Err(no_microphone(r));
        }
        let mut sound = vec![[0i16; PIECE]; 8];
        let size = size_of::<WAVEHDR>() as u32;
        let mut heads: Vec<WAVEHDR> = sound
            .iter_mut()
            .map(|s| WAVEHDR { lpData: windows::core::PSTR(s.as_mut_ptr().cast()), dwBufferLength: (PIECE * 2) as u32, ..Default::default() })
            .collect();
        for x in &mut heads {
            waveInPrepareHeader(h, x, size);
            waveInAddBuffer(h, x, size);
        }
        waveInStart(h);
        let (mut ears, mut next, mut heard, mut silent) = (Ears::new(), 0, None, 0);
        let mut last = Instant::now();
        let mut trouble = None;
        while go() && heard.is_none() && trouble.is_none() {
            WaitForSingleObject(event, 200);
            // Windows fills them in the order they were given.
            while (&raw const heads[next].dwFlags).read_volatile() & WHDR_DONE != 0 {
                last = Instant::now();
                let p = &sound[next];
                // Even a quiet room is never exactly nothing. This is what a forbidden microphone sounds like.
                silent = if p.iter().all(|s| *s == 0) { silent + 1 } else { 0 };
                if silent > 100 {
                    trouble = Some(no_microphone(0));
                    break;
                }
                if ears.hear(p) == Heard::Done {
                    heard = Some(());
                    break;
                }
                waveInAddBuffer(h, &mut heads[next], size);
                next = (next + 1) % heads.len();
            }
            if last.elapsed() > Duration::from_secs(5) {
                trouble = Some(no_microphone(1));
            }
        }
        waveInReset(h);
        for x in &mut heads {
            waveInUnprepareHeader(h, x, size);
        }
        waveInClose(h);
        let _ = CloseHandle(event);
        match trouble {
            Some(e) => Err(e),
            None => Ok(heard.map(|()| ears.take())),
        }
    }
}

fn understand(sound: &[i16]) -> Result<String, Trouble> {
    match brain::hearing() {
        Some(s) => ai::transcribe(&s, &wav(sound, RATE)),
        None => windows_hears(sound).map_err(|e| {
            Trouble::Other(format!(
                "{} ({})",
                t(
                    "Windows has no speech recognition for your language. Add an OpenAI or Gemini API key under AI models, and it is used for speech.",
                    "لا يوجد في ويندوز تعرّف على الكلام بلغتك. أضف مفتاح API من OpenAI أو Gemini في نماذج الذكاء الاصطناعي ليُستخدم للكلام."
                ),
                e.message()
            ))
        }),
    }
}
/// The speech recognition that Windows brings along. It works without the internet, but only knows some languages.
fn windows_hears(sound: &[i16]) -> windows::core::Result<String> {
    unsafe {
        let data: Vec<u8> = sound.iter().flat_map(|s| s.to_le_bytes()).collect();
        let memory = SHCreateMemStream(Some(&data)).ok_or_else(windows::core::Error::from_thread)?;
        let stream: ISpStream = CoCreateInstance(&SpStream, None, CLSCTX_ALL)?;
        stream.SetBaseStream(&memory, &DESCRIBED, &format())?;
        let r: ISpRecognizer = CoCreateInstance(&SpInprocRecognizer, None, CLSCTX_ALL)?;
        r.SetInput(&stream.cast::<IUnknown>()?, true)?;
        let c = r.CreateRecoContext()?;
        c.SetNotifyWin32Event()?;
        let flag = |e: SPEVENTENUM| 1u64 << e.0 | 1 << 30 | 1 << 33;
        let all = flag(SPEI_RECOGNITION) | flag(SPEI_END_SR_STREAM);
        c.SetInterest(all, all)?;
        let g = c.CreateGrammar(1)?;
        g.LoadDictation(PCWSTR::null(), SPLO_STATIC)?;
        g.SetDictationState(SPRS_ACTIVE)?;
        let end = Instant::now() + Duration::from_secs(30);
        let mut text: Vec<String> = vec![];
        'wait: while Instant::now() < end {
            let _ = c.WaitForNotifyEvent(500);
            loop {
                let (mut e, mut n) = (SPEVENT::default(), 0);
                if c.GetEvents(1, &mut e, &mut n).is_err() || n == 0 {
                    break;
                }
                let id = e._bitfield & 0xFFFF;
                if id == SPEI_RECOGNITION.0 && e.lParam.0 != 0 {
                    let r = ISpRecoResult::from_raw(e.lParam.0 as *mut _);
                    let mut p = PWSTR::null();
                    if r.GetText(u32::MAX, u32::MAX, true, &mut p, None).is_ok() && !p.is_null() {
                        text.push(p.to_string().unwrap_or_default());
                        CoTaskMemFree(Some(p.0.cast()));
                    }
                } else if id == SPEI_END_SR_STREAM.0 {
                    break 'wait;
                }
            }
        }
        Ok(text.join(" ").trim().into())
    }
}

/// A voice of Windows for this text, or None when none of them knows its language.
fn windows_speaks(text: &str) -> windows::core::Result<Option<Vec<u8>>> {
    let s = SpeechSynthesizer::new()?;
    let of =
        |v: &windows::Media::SpeechSynthesis::VoiceInformation| v.Language().map(|l| l.to_string_lossy().to_lowercase().starts_with("ar")).unwrap_or(false);
    let want = arabic(text);
    if of(&SpeechSynthesizer::DefaultVoice()?) != want {
        let Some(v) = SpeechSynthesizer::AllVoices()?.into_iter().find(|v| of(v) == want) else { return Ok(None) };
        s.SetVoice(&v)?;
    }
    let sound = s.SynthesizeTextToStreamAsync(&HSTRING::from(text))?.join()?;
    let n = sound.Size()? as u32;
    let r = DataReader::CreateDataReader(&sound.GetInputStreamAt(0)?)?;
    r.LoadAsync(n)?.join()?;
    let mut b = vec![0; n as usize];
    r.ReadBytes(&mut b)?;
    Ok(Some(b))
}
fn speak(text: &str, go: &dyn Fn() -> bool) -> Result<(), Trouble> {
    let own = windows_speaks(text).map_err(|e| Trouble::Other(e.message()))?;
    let file = match own {
        Some(f) => f,
        None => {
            let s = brain::store();
            let key = s.key(ai::Kind::Gemini);
            if key.is_empty() {
                return Err(Trouble::Other(
                    t(
                        "Windows has no voice for this language. Add one under Settings, Time & language, Speech, or add a Gemini API key.",
                        "لا يوجد في ويندوز صوت لهذه اللغة. أضف صوتًا من الإعدادات، الوقت واللغة، الكلام، أو أضف مفتاح Gemini API.",
                    )
                    .into(),
                ));
            }
            wav(&ai::speak(ai::GEMINI_NATIVE, &key, text)?, 24_000)
        }
    };
    let end = Instant::now() + Duration::from_millis(length(&file) + 200);
    unsafe {
        if !PlaySoundW(PCWSTR(file.as_ptr().cast()), None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT).as_bool() {
            return Err(Trouble::Other(t("The answer could not be played.", "تعذّر تشغيل الإجابة صوتيًا.").into()));
        }
        while go() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(50));
        }
        // Windows reads from `file` until this returns.
        let _ = PlaySoundW(PCWSTR::null(), None, SND_FLAGS(0));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Windows speaks and Windows listens, without a loudspeaker or microphone.
    #[test]
    fn windows_understands_itself() {
        let Ok(Some(f)) = windows_speaks("Open the calculator, please.") else {
            println!("this Windows has no voice");
            return;
        };
        println!("SPEECH {} ms, rate {}", length(&f), u32::from_le_bytes([f[24], f[25], f[26], f[27]]));
        assert!(f.starts_with(b"RIFF") && length(&f) > 500);
        // From its rate to that of the microphone.
        let rate = u32::from_le_bytes([f[24], f[25], f[26], f[27]]) as usize;
        let s: Vec<i16> = f[44..].as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)).collect();
        let s: Vec<i16> = (0..s.len() * RATE as usize / rate).map(|i| s[i * rate / RATE as usize]).collect();
        let mut e = Ears::new();
        let quiet = [3i16; PIECE];
        let mut done = false;
        for p in std::iter::repeat_n(&quiet[..], 10).chain(s.chunks(PIECE)).chain(std::iter::repeat_n(&quiet[..], 40)) {
            if e.hear(p) == Heard::Done {
                done = true;
                break;
            }
        }
        assert!(done, "the end of the sentence was not found");
        match windows_hears(&e.take()) {
            Ok(t) => {
                println!("SPEECH heard: {t}");
                assert!(t.to_lowercase().contains("calculator"), "{t}");
            }
            Err(e) => println!("SPEECH no recognition here: {e}"),
        }
    }
}
