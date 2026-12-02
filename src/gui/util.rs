use std::{any::TypeId, ops::Range};
use uk_ui::egui::text::CharIndex;
use anyhow::{Context, Result};

pub fn response(url: &str) -> Result<Vec<u8>> {
    let url = url.try_into()?;
    let mut buf = Vec::new();
    http_req::request::Request::new(&url)
        .header("User-Agent", "UKMM")
        .method(http_req::request::Method::GET)
        .send(&mut buf)
        .context("HTTP request file")
        .and_then(|res| {
            if let Some(url) = res
                .status_code()
                .is_redirect()
                .then(|| res.headers().get("Location"))
                .flatten()
            {
                response(url)
            } else {
                Ok(buf)
            }
        })
}

pub struct SmartStringWrapper<'a>(pub &'a mut smartstring::alias::String);

impl uk_ui::egui::TextBuffer for SmartStringWrapper<'_> {
    fn is_mutable(&self) -> bool {
        true
    }

    #[inline]
    fn as_str(&self) -> &str {
        self.0.as_str()
    }

    #[inline]
    fn insert_text(&mut self, text: &str, char_index: CharIndex) -> usize {
        let index = self.byte_index_from_char_index(char_index);
        self.0.insert_str(index.0, text);
        text.chars().count()
    }

    #[inline]
    fn delete_char_range(&mut self, char_range: Range<CharIndex>) {
        assert!(char_range.start <= char_range.end);
        let start = self.byte_index_from_char_index(char_range.start);
        let end = self.byte_index_from_char_index(char_range.end);
        self.0.drain(start.0..end.0);
    }

    #[inline]
    fn type_id(&self) -> TypeId {
        TypeId::of::<smartstring::alias::String>()
    }
}
