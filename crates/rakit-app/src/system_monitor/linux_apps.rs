//! Resolve visible applications on the monitor's background worker.
use super::{Arc, HashSet, Image, ImageFormat, Snapshot};
use image::ImageEncoder;
use x11rb::{
    connection::Connection,
    protocol::xproto::{AtomEnum, ConnectionExt},
};

fn png(mut data: &[u32]) -> Option<Vec<u8>> {
    let mut best = None;
    while let [w, h, rest @ ..] = data {
        let n = usize::try_from(w.checked_mul(*h)?).ok()?;
        let (pixels, tail) = rest.split_at_checked(n)?;
        if w == h
            && (1..=256).contains(w)
            && best
                .as_ref()
                .is_none_or(|(size, _): &(u32, &[u32])| size.abs_diff(48) > w.abs_diff(48))
        {
            best = Some((*w, pixels));
        }
        data = tail;
    }
    let (size, pixels) = best?;
    let rgba: Vec<_> = pixels
        .iter()
        .flat_map(|argb| argb.rotate_left(8).to_be_bytes())
        .collect();
    let mut bytes = Vec::new();
    image::codecs::png::PngEncoder::new(&mut bytes)
        .write_image(&rgba, size, size, image::ExtendedColorType::Rgba8)
        .ok()?;
    Some(bytes)
}

pub(super) fn collect(
    snapshot: &mut Snapshot,
    known: &HashSet<String>,
) -> Vec<(String, Arc<Image>)> {
    let mut icons = Vec::new();
    let Ok((c, screen)) = x11rb::connect(None) else {
        return icons;
    };
    let atom = |name: &[u8]| {
        c.intern_atom(true, name)
            .ok()?
            .reply()
            .ok()
            .map(|a| a.atom)
            .filter(|a| *a != 0)
    };
    let (Some(list), Some(pid), Some(icon)) = (
        atom(b"_NET_CLIENT_LIST"),
        atom(b"_NET_WM_PID"),
        atom(b"_NET_WM_ICON"),
    ) else {
        return icons;
    };
    let root = c.setup().roots[screen].root;
    let Some(windows) = c
        .get_property(false, root, list, AtomEnum::WINDOW, 0, 1024)
        .ok()
        .and_then(|q| q.reply().ok())
    else {
        return icons;
    };
    let mut processes: std::collections::HashMap<_, _> = snapshot
        .system
        .processes
        .iter_mut()
        .flatten()
        .map(|p| (p.pid, p))
        .collect();
    for window in windows.value32().into_iter().flatten() {
        let Some(id) = c
            .get_property(false, window, pid, AtomEnum::CARDINAL, 0, 1)
            .ok()
            .and_then(|q| q.reply().ok())
            .and_then(|v| v.value32()?.next())
        else {
            continue;
        };
        let Some(p) = processes.get_mut(&(id as i32)) else {
            continue;
        };
        p.is_app = true;
        if known.contains(&p.identity) || icons.len() >= 128 {
            continue;
        }
        let Some(data) = c
            .get_property(false, window, icon, AtomEnum::CARDINAL, 0, 131072)
            .ok()
            .and_then(|q| q.reply().ok())
        else {
            continue;
        };
        if let Some(words) = data.value32()
            && let Some(bytes) = png(&words.collect::<Vec<_>>())
        {
            icons.push((
                p.identity.clone(),
                Arc::new(Image::from_bytes(ImageFormat::Png, bytes)),
            ));
            processes.remove(&(id as i32));
        }
    }
    icons
}

#[test]
fn bounds_and_decodes_window_icons() {
    assert!(png(&[u32::MAX, 2]).is_none());
    assert!(png(&[64, 64, 1]).is_none());
    let bytes = png(&[1, 1, 0x80112233]).unwrap();
    assert_eq!(
        image::load_from_memory(&bytes).unwrap().to_rgba8().as_raw(),
        &[17, 34, 51, 128]
    );
}
