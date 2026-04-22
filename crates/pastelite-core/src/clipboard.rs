use std::borrow::Cow;
use std::io::Cursor;
use std::path::PathBuf;
use std::thread;
use std::time::Duration;

use arboard::{Clipboard, ImageData};
use image::io::Reader as ImageReader;
use image::{DynamicImage, ImageBuffer, RgbaImage};
use serde::{Deserialize, Serialize};

use crate::error::{PasteLiteCoreError, Result};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClipboardPayloadKind {
    Text,
    Image,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipboardWriteResult {
    pub kind: ClipboardPayloadKind,
    pub paste_dispatched: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipboardReadImage {
    pub png_bytes: Vec<u8>,
}

#[derive(Debug, Default)]
pub struct ClipboardService;

pub trait PasteActionDispatcher {
    fn dispatch_paste_action(&self) -> Result<bool>;
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoopPasteActionDispatcher;

impl PasteActionDispatcher for NoopPasteActionDispatcher {
    fn dispatch_paste_action(&self) -> Result<bool> {
        Ok(false)
    }
}

#[cfg(target_os = "macos")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MacPasteActionDispatcher {
    delay_ms: u64,
}

#[cfg(target_os = "macos")]
impl MacPasteActionDispatcher {
    pub fn new(delay_ms: u64) -> Self {
        Self { delay_ms }
    }
}

#[cfg(target_os = "macos")]
impl Default for MacPasteActionDispatcher {
    fn default() -> Self {
        Self { delay_ms: 40 }
    }
}

#[cfg(target_os = "macos")]
impl PasteActionDispatcher for MacPasteActionDispatcher {
    fn dispatch_paste_action(&self) -> Result<bool> {
        if self.delay_ms > 0 {
            thread::sleep(Duration::from_millis(self.delay_ms));
        }

        use core_graphics::event::{CGEvent, CGEventFlags, CGEventTapLocation};
        use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};

        let event_source =
            CGEventSource::new(CGEventSourceStateID::CombinedSessionState).map_err(|_| {
                PasteLiteCoreError::PasteAction("failed to create CGEvent source".to_string())
            })?;

        let key_down =
            CGEvent::new_keyboard_event(event_source.clone(), 0x09, true).map_err(|_| {
                PasteLiteCoreError::PasteAction("failed to create key down event".to_string())
            })?;
        key_down.set_flags(CGEventFlags::CGEventFlagCommand);
        key_down.post(CGEventTapLocation::HID);

        thread::sleep(Duration::from_millis(18));

        let key_up = CGEvent::new_keyboard_event(event_source, 0x09, false).map_err(|_| {
            PasteLiteCoreError::PasteAction("failed to create key up event".to_string())
        })?;
        key_up.set_flags(CGEventFlags::CGEventFlagCommand);
        key_up.post(CGEventTapLocation::HID);

        Ok(true)
    }
}

impl ClipboardService {
    pub fn new() -> Self {
        Self
    }

    pub fn write_text(&self, text: impl AsRef<str>) -> Result<ClipboardWriteResult> {
        let mut clipboard = Clipboard::new()?;
        clipboard.set_text(text.as_ref().to_string())?;
        Ok(ClipboardWriteResult {
            kind: ClipboardPayloadKind::Text,
            paste_dispatched: false,
        })
    }

    pub fn paste_text(
        &self,
        dispatcher: &dyn PasteActionDispatcher,
        text: impl AsRef<str>,
    ) -> Result<ClipboardWriteResult> {
        self.write_text(text.as_ref())?;
        let paste_dispatched = dispatcher.dispatch_paste_action()?;
        Ok(ClipboardWriteResult {
            kind: ClipboardPayloadKind::Text,
            paste_dispatched,
        })
    }

    pub fn write_png_bytes(&self, png_bytes: &[u8]) -> Result<ClipboardWriteResult> {
        let dynamic_image = image::load_from_memory(png_bytes)
            .map_err(|error| PasteLiteCoreError::Clipboard(error.to_string()))?;
        self.write_dynamic_image(dynamic_image, false)
    }

    pub fn paste_png_bytes(
        &self,
        dispatcher: &dyn PasteActionDispatcher,
        png_bytes: &[u8],
    ) -> Result<ClipboardWriteResult> {
        let dynamic_image = image::load_from_memory(png_bytes)
            .map_err(|error| PasteLiteCoreError::Clipboard(error.to_string()))?;
        self.write_dynamic_image(dynamic_image, false)?;
        let paste_dispatched = dispatcher.dispatch_paste_action()?;
        Ok(ClipboardWriteResult {
            kind: ClipboardPayloadKind::Image,
            paste_dispatched,
        })
    }

    pub fn write_image_file(&self, path: impl Into<PathBuf>) -> Result<ClipboardWriteResult> {
        let path = path.into();
        if !path.exists() {
            return Err(PasteLiteCoreError::MissingImage(path));
        }

        let dynamic_image = ImageReader::open(&path)
            .map_err(PasteLiteCoreError::from)?
            .decode()
            .map_err(|error| PasteLiteCoreError::Clipboard(error.to_string()))?;
        self.write_dynamic_image(dynamic_image, false)
    }

    pub fn paste_image_file(
        &self,
        dispatcher: &dyn PasteActionDispatcher,
        path: impl Into<PathBuf>,
    ) -> Result<ClipboardWriteResult> {
        let path = path.into();
        if !path.exists() {
            return Err(PasteLiteCoreError::MissingImage(path));
        }

        let dynamic_image = ImageReader::open(&path)
            .map_err(PasteLiteCoreError::from)?
            .decode()
            .map_err(|error| PasteLiteCoreError::Clipboard(error.to_string()))?;
        self.write_dynamic_image(dynamic_image, false)?;
        let paste_dispatched = dispatcher.dispatch_paste_action()?;
        Ok(ClipboardWriteResult {
            kind: ClipboardPayloadKind::Image,
            paste_dispatched,
        })
    }

    fn write_dynamic_image(
        &self,
        dynamic_image: image::DynamicImage,
        paste_dispatched: bool,
    ) -> Result<ClipboardWriteResult> {
        let rgba = dynamic_image.to_rgba8();
        let width = rgba.width() as usize;
        let height = rgba.height() as usize;
        let bytes = rgba.into_raw();

        let mut clipboard = Clipboard::new()?;
        clipboard.set_image(ImageData {
            width,
            height,
            bytes: Cow::Owned(bytes),
        })?;

        Ok(ClipboardWriteResult {
            kind: ClipboardPayloadKind::Image,
            paste_dispatched,
        })
    }

    pub fn read_text(&self) -> Result<Option<String>> {
        let mut clipboard = Clipboard::new()?;
        match clipboard.get_text() {
            Ok(text) => Ok(Some(text)),
            Err(arboard::Error::ContentNotAvailable) => Ok(None),
            Err(error) => Err(PasteLiteCoreError::Clipboard(error.to_string())),
        }
    }

    pub fn read_png_image(&self) -> Result<Option<ClipboardReadImage>> {
        let mut clipboard = Clipboard::new()?;
        let image = match clipboard.get_image() {
            Ok(image) => image,
            Err(arboard::Error::ContentNotAvailable) => return Ok(None),
            Err(error) => return Err(PasteLiteCoreError::Clipboard(error.to_string())),
        };

        let expected_bytes_per_row = image.width * 4;
        let actual_bytes_per_row = image.bytes.len() / image.height.max(1);

        let rgba_bytes = if actual_bytes_per_row == expected_bytes_per_row {
            image.bytes.into_owned()
        } else {
            let mut cleaned = Vec::with_capacity(expected_bytes_per_row * image.height);
            for row in 0..image.height {
                let row_start = row * actual_bytes_per_row;
                let row_end = row_start + expected_bytes_per_row;
                cleaned.extend_from_slice(&image.bytes[row_start..row_end]);
            }
            cleaned
        };

        let rgba: RgbaImage =
            ImageBuffer::from_raw(image.width as u32, image.height as u32, rgba_bytes).ok_or_else(
                || PasteLiteCoreError::Clipboard("failed to decode clipboard image".to_string()),
            )?;

        let mut buffer = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(rgba)
            .write_to(&mut buffer, image::ImageOutputFormat::Png)
            .map_err(|error| PasteLiteCoreError::Clipboard(error.to_string()))?;

        Ok(Some(ClipboardReadImage {
            png_bytes: buffer.into_inner(),
        }))
    }
}
