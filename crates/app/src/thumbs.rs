//! Video thumbnails from the Windows shell, the same ones File Explorer shows. They come out of
//! Windows' own thumbnail cache, so there is no ffmpeg to ship and repeat views are nearly free.
//! One worker thread, lazy requests, a small texture cache: gentle on slow PCs.

use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::SystemTime;

use eframe::egui;
use windows::core::PCWSTR;
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{
    DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, DIB_RGB_COLORS, HGDIOBJ,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_THUMBNAILONLY,
};

const THUMB_W: i32 = 320;
const THUMB_H: i32 = 180;
const MAX_TEXTURES: usize = 96;

struct Raw {
    w: usize,
    h: usize,
    rgba: Vec<u8>,
}

type Key = (PathBuf, SystemTime);

struct Entry {
    /// The version of the file this is for; a rewritten clip gets a new thumbnail.
    modified: SystemTime,
    state: State,
    /// The tick it was last drawn on, for LRU eviction.
    used: u64,
}

enum State {
    Asked,
    /// `None`: Windows has no thumbnail for it.
    Done(Option<egui::TextureHandle>),
}

pub struct Thumbs {
    tx: Sender<Key>,
    rx: Receiver<(Key, Option<Raw>)>,
    entries: HashMap<PathBuf, Entry>,
    tick: u64,
}

impl Thumbs {
    pub fn new(ctx: egui::Context) -> Self {
        let (tx, req_rx) = channel::<Key>();
        let (res_tx, rx) = channel();
        std::thread::Builder::new()
            .name("rewind-thumbs".into())
            .spawn(move || {
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                }
                while let Ok(key) = req_rx.recv() {
                    let raw = shell_thumbnail(&key.0);
                    if res_tx.send((key, raw)).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
                unsafe {
                    CoUninitialize();
                }
            })
            .ok();
        Self {
            tx,
            rx,
            entries: HashMap::new(),
            tick: 0,
        }
    }

    /// Texture for this clip if its thumbnail is ready; otherwise queue it (once) and return None.
    pub fn get(
        &mut self,
        ctx: &egui::Context,
        path: &Path,
        modified: SystemTime,
    ) -> Option<egui::TextureHandle> {
        self.drain(ctx);
        self.tick += 1;
        if let Some(e) = self.entries.get_mut(path) {
            if e.modified == modified {
                e.used = self.tick;
                return match &e.state {
                    State::Asked => None,
                    State::Done(t) => t.clone(),
                };
            }
        }
        self.entries.insert(
            path.to_path_buf(),
            Entry {
                modified,
                state: State::Asked,
                used: self.tick,
            },
        );
        let _ = self.tx.send((path.to_path_buf(), modified));
        None
    }

    fn drain(&mut self, ctx: &egui::Context) {
        while let Ok(((path, modified), raw)) = self.rx.try_recv() {
            // Evict the least recently drawn thumbnail instead of dropping the whole cache:
            // clearing everything made a library of 100+ clips reload thumbnails forever.
            let done = |e: &Entry| matches!(e.state, State::Done(_));
            while self.entries.values().filter(|e| done(e)).count() >= MAX_TEXTURES {
                let oldest = self
                    .entries
                    .iter()
                    .filter(|(_, e)| done(e))
                    .min_by_key(|(_, e)| e.used)
                    .map(|(k, _)| k.clone());
                let Some(oldest) = oldest else { break };
                self.entries.remove(&oldest);
            }
            // Forgotten, or the file changed again since: not wanted any more.
            let Some(e) = self
                .entries
                .get_mut(&path)
                .filter(|e| e.modified == modified)
            else {
                continue;
            };
            e.state = State::Done(raw.map(|r| {
                let image = egui::ColorImage::from_rgba_unmultiplied([r.w, r.h], &r.rgba);
                ctx.load_texture(path.to_string_lossy(), image, egui::TextureOptions::LINEAR)
            }));
        }
    }

    /// Forget everything, for example after the thumbnails setting is switched off.
    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

fn shell_thumbnail(path: &Path) -> Option<Raw> {
    unsafe {
        let wide: Vec<u16> = path
            .to_string_lossy()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let factory: IShellItemImageFactory =
            SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None).ok()?;
        let hbmp = factory
            .GetImage(
                SIZE {
                    cx: THUMB_W,
                    cy: THUMB_H,
                },
                SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK,
            )
            .ok()?;
        let obj = HGDIOBJ(hbmp.0);

        let mut bm: BITMAP = zeroed();
        if GetObjectW(
            obj,
            size_of::<BITMAP>() as i32,
            Some(&mut bm as *mut BITMAP as *mut c_void),
        ) == 0
        {
            let _ = DeleteObject(obj);
            return None;
        }
        let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
        if w <= 0 || h <= 0 {
            let _ = DeleteObject(obj);
            return None;
        }
        let mut bmi: BITMAPINFO = zeroed();
        bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = w;
        bmi.bmiHeader.biHeight = -h; // top-down
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB.0;
        let mut px = vec![0u8; (w * h * 4) as usize];
        let hdc = GetDC(None);
        let lines = GetDIBits(
            hdc,
            hbmp,
            0,
            h as u32,
            Some(px.as_mut_ptr() as *mut c_void),
            &mut bmi,
            DIB_RGB_COLORS,
        );
        ReleaseDC(None, hdc);
        let _ = DeleteObject(obj);
        if lines == 0 {
            return None;
        }
        // BGRA -> RGBA; video thumbnails are opaque.
        for p in px.as_chunks_mut::<4>().0 {
            p.swap(0, 2);
            p[3] = 255;
        }
        Some(Raw {
            w: w as usize,
            h: h as usize,
            rgba: px,
        })
    }
}
