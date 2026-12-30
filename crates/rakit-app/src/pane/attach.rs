//! Prepare bounded, regular files for local paste and SSH uploads.

mod agent;
mod bar;
mod clipboard;
#[cfg(test)]
mod tests;
mod upload;

pub(crate) use agent::{agent_icon, is_agent_executable};
pub(super) use agent::{agent_named, custom_agent};

use super::Pane;
use crate::agent_send::Host;
use crate::icons::icon;
use crate::prefs::{Prefs, ui_text};
use crate::workspace::{ToggleExplorer, ToggleGit};
use gpui::{
    AnyElement, AnyWindowHandle, App, ClipboardEntry, ClipboardItem, Context, Image, ImageFormat,
    PathPromptOptions, Window, div, prelude::*, px, rgb,
};
use rakit_core::i18n::t;
use rakit_core::theme::Theme;
use std::{
    collections::HashMap,
    fs::OpenOptions,
    io::Read,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
    time::Duration,
};

const BATCH_LIMIT: usize = 16 * 1024 * 1024;

fn image_kind(extension: &str) -> Option<u8> {
    Some(match extension.to_ascii_lowercase().as_str() {
        "png" => 0,
        "jpg" | "jpeg" => 1,
        "gif" => 2,
        "webp" => 3,
        "tif" | "tiff" => 4,
        "bmp" => 5,
        "ico" => 6,
        _ => return None,
    })
}

const FILE_LIMIT: usize = 16;
const LIMITS: &str = "SSH uploads take up to 16 regular files, 16 MiB in total.";

fn read_attachment(
    path: &Path,
    remaining: &mut usize,
    limit_error: &str,
) -> Result<Vec<u8>, String> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| "Unable to read an attachment.")?;
    let metadata = file
        .metadata()
        .map_err(|_| "Unable to read an attachment.")?;
    if !metadata.is_file() || metadata.len() > *remaining as u64 {
        return Err(limit_error.into());
    }
    let mut bytes = Vec::new();
    file.take(*remaining as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Unable to read an attachment.")?;
    if bytes.len() > *remaining {
        return Err(limit_error.into());
    }
    *remaining -= bytes.len();
    Ok(bytes)
}

fn path_images(paths: Vec<PathBuf>) -> Result<Vec<(u8, Vec<u8>)>, String> {
    if paths.len() > FILE_LIMIT {
        return Err("Select up to 16 supported images.".into());
    }
    let mut images = Vec::with_capacity(paths.len());
    let mut remaining = BATCH_LIMIT;
    for path in paths {
        let kind = image_kind(
            path.extension()
                .and_then(|extension| extension.to_str())
                .unwrap_or(""),
        )
        .ok_or("Unsupported attachment format.")?;
        let bytes = read_attachment(
            &path,
            &mut remaining,
            "SSH attachments must be regular image files and total at most 16 MiB.",
        )?;
        images.push((kind, bytes));
    }
    Ok(images)
}

const NO_UPLOAD: &str = "Files can't be uploaded from this SSH session.";

/// Dropped files of any type with their names, for an upload.
fn read_files(paths: Vec<PathBuf>) -> Result<Vec<(String, Vec<u8>)>, String> {
    if paths.len() > FILE_LIMIT {
        return Err(LIMITS.into());
    }
    let mut files = Vec::with_capacity(paths.len());
    let mut remaining = BATCH_LIMIT;
    for path in paths {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("Unable to read an attachment.")?
            .to_owned();
        let bytes = read_attachment(&path, &mut remaining, LIMITS)?;
        files.push((name, bytes));
    }
    Ok(files)
}

fn is_image(path: &Path) -> bool {
    let Some(text) = path.to_str() else {
        return false;
    };
    path.is_absolute()
        && text.len() <= 4096
        && !text.chars().any(char::is_control)
        && path
            .extension()
            .and_then(|ext| ext.to_str())
            .and_then(image_kind)
            .is_some()
}

impl Pane {
    pub(super) fn attach_paths(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) -> bool {
        let Some(agent) = self.detected_agent() else {
            return false;
        };
        let images: Vec<_> = paths
            .iter()
            .filter(|path| is_image(path))
            .cloned()
            .collect();
        if images.is_empty() {
            return false;
        }
        if images.len() > FILE_LIMIT {
            self.attachment_error = Some("Select up to 16 supported images.".into());
            cx.notify();
            return true;
        }
        if self.in_ssh() {
            self.upload_attachment(agent, move || path_images(images), cx);
        } else {
            self.paste_local_images(agent, images, cx);
        }
        true
    }
}
