//! Reading the text in a picture, with what Windows brings along. Nothing leaves the computer.
use crate::image::Pixels;
use windows::core::*;
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;

/// `None` if Windows cannot read any of the user's languages.
pub fn read(p: &Pixels) -> Result<Option<String>> {
    let Ok(engine) = OcrEngine::TryCreateFromUserProfileLanguages() else { return Ok(None) };
    let (long, most) = (p.w.max(p.h).max(1), OcrEngine::MaxImageDimension()?);
    let p = if long > most {
        &p.shrink((p.w as u64 * most as u64 / long as u64) as u32, (p.h as u64 * most as u64 / long as u64) as u32)
    } else if long * 2 <= most {
        // It reads the small letters of a screen much better at twice the size.
        &double(p)
    } else {
        p
    };
    let w = DataWriter::new()?;
    w.WriteBytes(&p.bgra)?;
    let b = SoftwareBitmap::CreateCopyFromBuffer(&w.DetachBuffer()?, BitmapPixelFormat::Bgra8, p.w as i32, p.h as i32)?;
    let lines = engine.RecognizeAsync(&b)?.join()?.Lines()?;
    let lines = lines.into_iter().map(|l| l.Text().map(|t| joined(&t.to_string()))).collect::<Result<Vec<_>>>()?;
    Ok(Some(lines.join("\r\n")))
}
fn double(p: &Pixels) -> Pixels {
    let row = |y: u32| p.bgra[(y * p.w * 4) as usize..((y + 1) * p.w * 4) as usize].as_chunks::<4>().0.iter().flat_map(|q| [*q, *q]).flatten();
    Pixels { w: p.w * 2, h: p.h * 2, bgra: (0..p.h * 2).flat_map(|y| row(y / 2)).collect() }
}
/// Windows puts a space between all "words", and in Chinese and Japanese every character is one.
fn joined(t: &str) -> String {
    let wide = |c: Option<&char>| c.is_some_and(|c| matches!(*c, '\u{3000}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{ff00}'..='\u{ffef}'));
    let c: Vec<char> = t.chars().collect();
    c.iter().enumerate().filter(|(i, x)| !(**x == ' ' && *i > 0 && wide(c.get(i - 1)) && wide(c.get(i + 1)))).map(|(_, x)| x).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn spaces_only_between_words() {
        assert_eq!(joined("画 面 の 文 字 Leiste 0.8 で す"), "画面の文字 Leiste 0.8 です");
        assert_eq!(joined("안녕 하세요 a b"), "안녕 하세요 a b");
    }
    #[test]
    fn twice_the_size() {
        let p = double(&Pixels { w: 2, h: 1, bgra: vec![1, 1, 1, 1, 2, 2, 2, 2] });
        assert_eq!((p.w, p.h, p.bgra.iter().step_by(4).copied().collect::<Vec<_>>()), (4, 2, vec![1, 1, 2, 2, 1, 1, 2, 2]));
    }
    /// Reads the picture named in `OCR`: which languages there are depends on the computer.
    #[test]
    #[ignore]
    fn reads_a_picture() {
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
        println!("{:?}", read(&crate::image::load(&std::env::var("OCR").unwrap(), 0).unwrap()).unwrap());
    }
}
