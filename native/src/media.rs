//! Only local, owner-private copies of allowlisted raster formats reach the system viewer.
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

use crate::client::{Client, failure, prepare_directory};
use anyhow::{Context, Result, bail, ensure};
use sable_core::{
    Core,
    protocol::{Outgoing, SendAttachmentRequest},
    ruma::RoomId,
};
use std::sync::Arc;
use tempfile::TempPath;

const LIMIT: u64 = 100 * 1024 * 1024;
const LIFETIME: Duration = Duration::from_secs(15 * 60);

fn format(bytes: &[u8]) -> Result<(&'static str, &'static str)> {
    ensure!(bytes.len() as u64 <= LIMIT, "图片超过 100 MiB");
    let kind = match bytes {
        [137, 80, 78, 71, 13, 10, 26, 10, ..] => ("png", "image/png"),
        [255, 216, 255, ..] => ("jpg", "image/jpeg"),
        _ if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") => ("gif", "image/gif"),
        _ if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") => {
            ("webp", "image/webp")
        }
        _ if bytes.get(4..8) == Some(b"ftyp") => match bytes.get(8..12) {
            Some(b"avif" | b"avis") => ("avif", "image/avif"),
            Some(b"heic" | b"heix" | b"heim" | b"heis" | b"hevc" | b"hevx" | b"mif1" | b"msf1") => {
                ("heic", "image/heic")
            }
            _ => bail!("不支持的图片格式"),
        },
        _ => bail!("请选择 PNG、JPEG、GIF、WebP、AVIF 或 HEIC 图片"),
    };
    Ok(kind)
}

fn temporary_copy(directory: &Path, bytes: &[u8]) -> Result<TempPath> {
    let (extension, _) = format(bytes)?;
    prepare_directory(directory)?;
    let mut copy = tempfile::Builder::new()
        .prefix("view-")
        .suffix(&format!(".{extension}"))
        .tempfile_in(directory)
        .context("无法创建临时图片")?;
    copy.write_all(bytes).context("无法保存临时图片")?;
    Ok(copy.into_temp_path())
}

// A viewer may hold files open on Windows. Reclaim only our own expired files
// from a previous run while this profile is exclusively held.
pub(crate) fn clean(directory: &Path) {
    if let Ok(entries) = fs::read_dir(directory) {
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().starts_with("view-")
                && entry.file_type().is_ok_and(|kind| kind.is_file())
            {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

pub(crate) async fn open_image(core: Arc<Core>, source: String, directory: PathBuf) -> Result<()> {
    let bytes = core
        .fetch_media(source, 0, 0, false)
        .await
        .map_err(failure)?;
    let file = tokio::task::spawn_blocking(move || -> Result<TempPath> {
        let path = temporary_copy(&directory, &bytes)?;
        open::that(&path).context("无法启动系统默认看图程序")?;
        Ok(path)
    })
    .await??;
    // Dropping the runtime or cancelling this task also removes the decrypted copy.
    tokio::time::sleep(LIFETIME).await;
    drop(file);
    Ok(())
}

impl Client {
    pub async fn send_image(&self, room: &str, path: PathBuf) -> Result<()> {
        let (filename, mime, frame) = tokio::task::spawn_blocking(move || -> Result<_> {
            let file = fs::File::open(&path).context("无法读取所选图片")?;
            let metadata = file.metadata()?;
            ensure!(
                metadata.is_file() && metadata.len() <= LIMIT,
                "请使用 100 MiB 以内的本地图片"
            );
            let filename = path
                .file_name()
                .and_then(|name| name.to_str())
                .context("图片名称无效")?
                .to_owned();
            // Shared core's attachment frame has two u64 lengths and two u32 dimensions.
            let mut frame = vec![0u8; 24];
            file.take(LIMIT + 1).read_to_end(&mut frame)?;
            let (_, mime) = format(&frame[24..])?;
            let length = (frame.len() - 24) as u64;
            frame[..8].copy_from_slice(&length.to_le_bytes());
            Ok((filename, mime.to_owned(), frame))
        })
        .await??;
        let request = SendAttachmentRequest {
            room_id: RoomId::parse(room).context("房间 ID 无效")?,
            filename,
            mime,
            caption: None,
            formatted_caption: None,
            info: None,
            spoiler: false,
            outgoing: Outgoing {
                thread_root: None,
                in_reply_to: None,
                silent_reply: false,
                mentions: vec![],
                mentions_room: false,
                persona: None,
            },
        };
        self.core
            .send_attachment(request, frame)
            .await
            .map_err(failure)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_html_svg_or_named_lookalikes() {
        for invalid in [
            b"".as_slice(),
            b"<svg></svg>",
            b"fake.jpg",
            b"RIFF1234WAVE",
            b"GIF",
            b"1234ftypmp42",
        ] {
            assert!(format(invalid).is_err());
        }
        assert_eq!(format(b"1234ftypavif").unwrap().0, "avif");
        assert_eq!(format(b"RIFF1234WEBP").unwrap().0, "webp");
    }

    #[test]
    fn copy_uses_private_permissions_random_name_and_scope_cleanup() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("images");
        let path = temporary_copy(
            &directory,
            include_bytes!("../../static/icons/logo-192x192.png"),
        )
        .unwrap();
        assert_eq!(path.extension().unwrap(), "png");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&directory).unwrap().permissions().mode() & 0o077,
                0
            );
            assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o077, 0);
        }
        let saved = path.to_path_buf();
        drop(path);
        assert!(!saved.exists());
        fs::write(&saved, b"stale").unwrap();
        fs::write(directory.join("other"), b"keep").unwrap();
        clean(&directory);
        assert!(!saved.exists());
        assert!(directory.join("other").exists());
    }
}
