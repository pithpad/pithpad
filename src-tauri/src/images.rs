//! Image files for notes: saved under `<data dir>/images` by the hash of
//! their bytes, served to the window through the `pithpad-img` protocol,
//! and deleted once no note or saved version names them.

use std::borrow::Cow;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use pithpad_core::{is_image_name, IMAGE_DIR};
use sha2::{Digest, Sha256};
use tauri::http::{header, Request, Response, StatusCode};

/// The URI scheme the window loads images from.
pub const SCHEME: &str = "pithpad-img";
/// The largest image a note takes.
pub const MAX_BYTES: usize = 20 * 1024 * 1024;

pub fn dir(data_dir: &Path) -> PathBuf {
    data_dir.join(IMAGE_DIR)
}

/// The file type from the first bytes. Only these are taken: SVG can carry
/// scripts, and other formats may not display everywhere.
fn extension(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => Some("png"),
        [0xFF, 0xD8, 0xFF, ..] => Some("jpg"),
        [b'G', b'I', b'F', b'8', ..] => Some("gif"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("webp"),
        _ => None,
    }
}

fn content_type(name: &str) -> &'static str {
    match name.rsplit('.').next() {
        Some("png") => "image/png",
        Some("jpg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        _ => "application/octet-stream",
    }
}

/// Saves an image and returns the path a note uses for it, `images/<name>`.
/// The same image saved twice is one file.
pub fn save(data_dir: &Path, bytes: &[u8]) -> Result<String, String> {
    if bytes.is_empty() {
        return Err("That image is empty.".into());
    }
    if bytes.len() > MAX_BYTES {
        return Err(format!(
            "That image is too large. Images can be up to {} MB.",
            MAX_BYTES / (1024 * 1024)
        ));
    }
    let ext = extension(bytes).ok_or("Pithpad takes PNG, JPEG, GIF and WebP images.")?;
    let hash: String = Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let name = format!("{hash}.{ext}");
    let dir = dir(data_dir);
    let path = dir.join(&name);
    if !path.exists() {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        // Written whole under another name first, so a half-written file
        // is never served.
        let tmp = dir.join(format!("{name}.part"));
        std::fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    }
    Ok(format!("{IMAGE_DIR}/{name}"))
}

/// Answers a `pithpad-img://localhost/<name>` request with the file.
pub fn serve(data_dir: &Path, request: &Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    let name = request.uri().path().trim_start_matches('/');
    let found = is_image_name(name)
        .then(|| std::fs::read(dir(data_dir).join(name)).ok())
        .flatten();
    let builder = Response::builder().header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*");
    match found {
        Some(bytes) => builder
            .header(header::CONTENT_TYPE, content_type(name))
            // A name is its content's hash: it never changes.
            .header(header::CACHE_CONTROL, "max-age=31536000, immutable")
            .body(Cow::Owned(bytes)),
        None => builder
            .status(StatusCode::NOT_FOUND)
            .body(Cow::Borrowed(&[][..])),
    }
    .unwrap_or_else(|_| Response::new(Cow::Borrowed(&[][..])))
}

/// Deletes image files no note or saved version names, and leftover
/// half-written ones. Returns how many went.
pub fn remove_unused(data_dir: &Path, used: &HashSet<String>) -> usize {
    let Ok(entries) = std::fs::read_dir(dir(data_dir)) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let unused = (is_image_name(&name) && !used.contains(&name)) || name.ends_with(".part");
        if unused
            && entry.file_type().is_ok_and(|t| t.is_file())
            && std::fs::remove_file(entry.path()).is_ok()
        {
            removed += 1;
        }
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3];

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pithpad-img-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn get(data: &Path, path: &str) -> Response<Cow<'static, [u8]>> {
        let req = Request::builder()
            .uri(format!("{SCHEME}://localhost{path}"))
            .body(Vec::new())
            .unwrap();
        serve(data, &req)
    }

    #[test]
    fn saves_once_and_serves() {
        let data = temp_dir("save");
        let a = save(&data, PNG).unwrap();
        assert_eq!(save(&data, PNG).unwrap(), a);
        assert!(a.starts_with("images/") && a.ends_with(".png"));
        let res = get(&data, &format!("/{}", &a["images/".len()..]));
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.body().as_ref(), PNG);
        assert_eq!(res.headers()[header::CONTENT_TYPE], "image/png");
        std::fs::remove_dir_all(&data).unwrap();
    }

    #[test]
    fn refuses_what_is_not_an_image() {
        let data = temp_dir("refuse");
        assert!(save(&data, b"<svg onload=alert(1)>").is_err());
        assert!(save(&data, b"").is_err());
        std::fs::remove_dir_all(&data).unwrap();
    }

    #[test]
    fn serves_nothing_outside_the_folder() {
        let data = temp_dir("escape");
        std::fs::write(data.join("notes.db"), b"secret").unwrap();
        for path in ["/../notes.db", "/..%2Fnotes.db", "/notes.db", "/"] {
            assert_eq!(get(&data, path).status(), StatusCode::NOT_FOUND, "{path}");
        }
        std::fs::remove_dir_all(&data).unwrap();
    }

    #[test]
    fn removes_only_unused_files() {
        let data = temp_dir("clean");
        let kept = save(&data, PNG).unwrap()["images/".len()..].to_string();
        let gone = save(&data, &[PNG, b"other"].concat()).unwrap()["images/".len()..].to_string();
        std::fs::write(dir(&data).join("mine.txt"), b"not ours").unwrap();
        let used = HashSet::from([kept.clone()]);
        assert_eq!(remove_unused(&data, &used), 1);
        assert!(dir(&data).join(&kept).exists());
        assert!(!dir(&data).join(&gone).exists());
        assert!(dir(&data).join("mine.txt").exists());
        std::fs::remove_dir_all(&data).unwrap();
    }
}
