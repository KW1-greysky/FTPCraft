//! Quick look at a file without an editor: `file.preview` (Space in the GUI) reads the start
//! of a text file or a whole image, `preview.close` ends it. Text is decoded here, images are
//! decoded by the GUI. Server data is hostile: everything read is size-limited, and only the
//! first [`TEXT_MAX`] bytes of a text file are fetched.

use std::sync::Arc;

use ftpcraft_core::VPath;
use ftpcraft_i18n::{fmt_size, tr, trf};
use ftpcraft_vfs::{Vfs, VfsError};
use serde_json::{Value as Json, json};

use crate::remote::{Op, OpOut};
use crate::{EngineError, Pending, Result, Session, Side, err};

/// How much of a text file is shown (the rest is not downloaded).
pub const TEXT_MAX: u64 = 512 * 1024;
/// Largest image that is previewed.
pub const IMAGE_MAX: u64 = 20 * 1024 * 1024;
/// File name endings shown as images (decoded by the GUI; SVG is shown as text).
pub const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp", "ico"];

/// Bytes of an image; `Debug` shows only the length.
#[derive(Clone)]
pub struct ImageData(pub Arc<Vec<u8>>);

impl std::fmt::Debug for ImageData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ImageData({} bytes)", self.0.len())
    }
}

#[derive(Clone, Debug)]
pub enum Body {
    /// Still on its way from the server.
    Loading,
    Text {
        text: Arc<str>,
        /// Only the first [`TEXT_MAX`] bytes are shown.
        truncated: bool,
    },
    Image(ImageData),
    Folder,
    /// Not text and not an image we can show.
    Binary,
    /// An image larger than [`IMAGE_MAX`].
    TooLarge,
    Failed(String),
}

impl Body {
    fn kind(&self) -> &'static str {
        match self {
            Self::Loading => "loading",
            Self::Text { .. } => "text",
            Self::Image(_) => "image",
            Self::Folder => "folder",
            Self::Binary => "binary",
            Self::TooLarge => "tooLarge",
            Self::Failed(_) => "failed",
        }
    }
}

/// The file shown in the preview.
#[derive(Clone, Debug)]
pub struct Preview {
    /// Changes with every `file.preview`; a late answer for an older one is dropped.
    pub id: u64,
    /// Tab the file belongs to.
    pub tab: u32,
    pub side: Side,
    pub dir: VPath,
    pub name: String,
    pub size: u64,
    pub body: Body,
}

impl Preview {
    /// Description for the CLI; `content` adds the text (never image bytes).
    pub fn to_json(&self, content: bool) -> Json {
        let mut v = json!({
            "id": self.id, "side": self.side, "path": self.dir.join(&self.name).map(|p| p.to_string()).unwrap_or_default(),
            "name": self.name, "size": self.size, "kind": self.body.kind(),
        });
        match &self.body {
            Body::Text { text, truncated } => {
                v["truncated"] = json!(truncated);
                if content {
                    v["text"] = json!(&**text);
                }
            }
            Body::Image(d) => v["bytes"] = json!(d.0.len()),
            Body::Failed(e) => v["error"] = json!(e),
            _ => {}
        }
        v
    }
}

/// Shown as an image (by its name).
pub fn is_image(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, ext)| IMAGE_EXTENSIONS.iter().any(|e| ext.eq_ignore_ascii_case(e)))
}

/// Read at most `max` bytes from the start of `path`. More than that is cut off (and the
/// transfer stopped); `truncated` says so.
pub fn read_head(fs: &mut dyn Vfs, path: &VPath, max: u64) -> std::result::Result<OpOut, VfsError> {
    let mut data = Vec::new();
    let mut truncated = false;
    let r = fs.download(path, 0, &mut data, &mut |done| {
        truncated = done > max;
        !truncated
    });
    match r {
        Ok(_) => {}
        Err(VfsError::Aborted) if truncated => {}
        Err(e) => return Err(e),
    }
    let keep = usize::try_from(max).unwrap_or(usize::MAX);
    if data.len() > keep {
        data.truncate(keep);
        truncated = true;
    }
    Ok(OpOut::Bytes { data, truncated })
}

/// Text in UTF-8 (or Latin-1 when it is not), or `None` for binary data.
pub fn decode_text(data: &[u8]) -> Option<String> {
    let data = data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data);
    let sample = &data[..data.len().min(8192)];
    if sample.contains(&0) {
        return None;
    }
    let control = sample
        .iter()
        .filter(|&&b| b < 0x20 && !matches!(b, b'\n' | b'\r' | b'\t' | 0x0c | 0x1b))
        .count();
    // More than 2 % control characters: not text.
    if control * 50 > sample.len() {
        return None;
    }
    match std::str::from_utf8(data) {
        Ok(t) => Some(t.to_string()),
        // Only the start was read and it ends inside a character.
        Err(e) if e.error_len().is_none() => std::str::from_utf8(&data[..e.valid_up_to()]).ok().map(str::to_string),
        Err(_) => Some(data.iter().map(|&b| char::from(b)).collect()),
    }
}

fn body_from(name: &str, data: Vec<u8>, truncated: bool) -> Body {
    if is_image(name) {
        // The file grew past the limit since it was listed.
        if truncated {
            return Body::TooLarge;
        }
        return Body::Image(ImageData(Arc::new(data)));
    }
    match decode_text(&data) {
        Some(text) => Body::Text {
            text: text.into(),
            truncated,
        },
        None => Body::Binary,
    }
}

impl Session {
    /// The data for preview `id` arrived (or failed).
    pub(crate) fn finish_preview(&mut self, id: u64, result: std::result::Result<OpOut, VfsError>) {
        let Some(p) = self.preview.as_mut().filter(|p| p.id == id) else {
            return;
        };
        p.body = match result {
            Ok(OpOut::Bytes { data, truncated }) => body_from(&p.name, data, truncated),
            Ok(_) => Body::Failed(tr("Unexpected answer from the server").into()),
            Err(e) => Body::Failed(EngineError::from(e).0),
        };
    }

    /// The connection of the current tab is gone: a server preview still loading never arrives.
    pub(crate) fn preview_connection_lost(&mut self) {
        let tab = self.tab.id;
        if let Some(p) = self.preview.as_mut()
            && p.tab == tab
            && p.side == Side::Remote
            && matches!(p.body, Body::Loading)
        {
            p.body = Body::Failed(tr("The connection was lost").into());
        }
    }
}

/// `file.preview {side?, name?}`: show a file; without `name` the selected one.
pub(crate) fn file_preview(s: &mut Session, p: &Json) -> Result<Json> {
    let side = crate::cmd::side(s, p)?;
    if side == Side::Remote && !s.is_online() {
        return err(tr("Not connected"));
    }
    let pane = s.pane(side);
    let name = match p.get("name").and_then(Json::as_str) {
        Some(n) => n.to_string(),
        None => match pane.anchor.clone().filter(|a| pane.selected.contains(a)) {
            Some(a) => a,
            None => match (pane.selected.len(), pane.selected.iter().next()) {
                (1, Some(n)) => n.clone(),
                _ => return err(tr("Select one file to preview")),
            },
        },
    };
    let Some(entry) = pane.listing.iter().find(|e| e.name == name).cloned() else {
        return err(trf("Not found: {path}", &[("path", &name)]));
    };
    let dir = pane.path.clone();
    let path = dir.join(&name)?;
    let image = is_image(&name);
    let body = if entry.is_dir() {
        Body::Folder
    } else if image && entry.size > IMAGE_MAX {
        Body::TooLarge
    } else {
        Body::Loading
    };
    s.preview_seq += 1;
    let id = s.preview_seq;
    let load = matches!(body, Body::Loading);
    s.preview = Some(Preview {
        id,
        tab: s.tab.id,
        side,
        dir,
        name,
        size: entry.size,
        body,
    });
    if load {
        let max = if image { IMAGE_MAX } else { TEXT_MAX };
        if side == Side::Remote && s.tab.worker.is_some() {
            if let Err(e) = s.send(Op::Read(path, max), Pending::Preview { id }) {
                s.finish_preview(id, Err(VfsError::Io(e.0)));
            }
        } else {
            let out = match s.fs_mut(side) {
                Ok(fs) => read_head(fs.as_mut(), &path, max),
                Err(e) => Err(VfsError::Io(e.0)),
            };
            s.finish_preview(id, out);
        }
    }
    Ok(s.preview.as_ref().map(|p| p.to_json(false)).unwrap_or(Json::Null))
}

/// `preview.show`: the file in the preview, with its text.
pub(crate) fn preview_show(s: &mut Session, _: &Json) -> Result<Json> {
    Ok(s.preview.as_ref().map(|p| p.to_json(true)).unwrap_or(Json::Null))
}

/// `preview.close`.
pub(crate) fn preview_close(s: &mut Session, _: &Json) -> Result<Json> {
    s.preview = None;
    Ok(json!({}))
}

/// Text for "too large" (GUI and CLI).
pub fn too_large_text(size: u64) -> String {
    trf(
        "Too large for a preview ({size}; at most {max})",
        &[("size", &fmt_size(size)), ("max", &fmt_size(IMAGE_MAX))],
    )
}

/// Demo scene `preview`: a web page from the local folder.
pub fn demo_preview(s: &mut Session) {
    let name = "index.html".to_string();
    s.tab.local.selected = [name.clone()].into();
    s.tab.local.anchor = Some(name.clone());
    s.preview_seq += 1;
    s.preview = Some(Preview {
        id: s.preview_seq,
        tab: s.tab.id,
        side: Side::Local,
        dir: s.tab.local.path.clone(),
        name,
        size: DEMO_PAGE.len() as u64,
        body: Body::Text {
            text: DEMO_PAGE.into(),
            truncated: false,
        },
    });
}

const DEMO_PAGE: &str = r#"<!doctype html>
<html lang="de">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>Kundenportal – Anmeldung</title>
  <link rel="stylesheet" href="/assets/portal.css">
</head>
<body>
  <header class="top">
    <img src="/images/logo.svg" alt="Kundenportal" width="140" height="32">
    <nav>
      <a href="/hilfe">Hilfe</a>
      <a href="/kontakt.html">Kontakt</a>
    </nav>
  </header>

  <main class="login">
    <h1>Anmelden</h1>
    <form method="post" action="/login">
      <label>E-Mail <input type="email" name="email" autocomplete="username" required></label>
      <label>Passwort <input type="password" name="password" autocomplete="current-password" required></label>
      <button type="submit">Anmelden</button>
    </form>
    <p><a href="/passwort-vergessen">Passwort vergessen?</a></p>
  </main>

  <footer>
    <p>&copy; 2026 Kundenportal · <a href="/impressum">Impressum</a> · <a href="/datenschutz">Datenschutz</a></p>
  </footer>
  <script src="/assets/portal.js" defer></script>
</body>
</html>
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_in_utf8_and_latin1_binary_rejected() {
        assert_eq!(decode_text("Grüße\n".as_bytes()).as_deref(), Some("Grüße\n"));
        assert_eq!(decode_text(b"\xEF\xBB\xBFbom").as_deref(), Some("bom"));
        // Latin-1 "Grüße" is not UTF-8.
        assert_eq!(decode_text(b"Gr\xfc\xdfe").as_deref(), Some("Grüße"));
        // Cut inside "ü" at the end.
        assert_eq!(decode_text(b"Gr\xc3").as_deref(), Some("Gr"));
        assert_eq!(decode_text(b"PK\x03\x04\x00\x00"), None);
        assert_eq!(decode_text(&[1, 2, 3, 4, 5, 6, 7, 8, b'a']), None);
        assert_eq!(decode_text(b"").as_deref(), Some(""));
    }

    #[test]
    fn images_by_name() {
        assert!(is_image("Logo.PNG"));
        assert!(is_image("photo.jpeg"));
        assert!(!is_image("logo.svg"));
        assert!(!is_image("png"));
    }
}
