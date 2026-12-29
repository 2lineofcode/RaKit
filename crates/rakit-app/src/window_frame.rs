use async_channel::Sender;
use gpui::{
    App, AppContext, Bounds, DisplayId, Pixels, Size, Window, WindowBounds, point, px, size,
};
use rakit_core::DataDir;
use std::{io::Write, time::Duration};

const FILE: &str = "native-window-frame.json";
pub type Frame = (Option<String>, [f32; 4]);

pub fn minimum_size() -> Size<Pixels> {
    size(px(640.), px(420.))
}

pub fn load(data: &DataDir) -> Option<Frame> {
    serde_json::from_str(&data.read_small(FILE, 1024)?).ok()
}

fn decode([x, y, width, height]: [f32; 4]) -> Option<Bounds<Pixels>> {
    ([x, y, width, height].into_iter().all(f32::is_finite) && width >= 1. && height >= 1.)
        .then(|| Bounds::new(point(px(x), px(y)), size(px(width), px(height))))
}

pub fn fit(frame: Frame, cx: &App) -> Option<(Option<DisplayId>, Bounds<Pixels>)> {
    fit_with(frame, minimum_size(), cx)
}

/// `fit` for a window that may be smaller than the main one.
pub fn fit_with(
    (uuid, frame): Frame,
    minimum: Size<Pixels>,
    cx: &App,
) -> Option<(Option<DisplayId>, Bounds<Pixels>)> {
    let frame = decode(frame)?;
    let display = uuid.and_then(|uuid| {
        cx.displays()
            .into_iter()
            .find(|display| display.uuid().is_ok_and(|id| id.to_string() == uuid))
    });
    if let Some(display) = display {
        return Some((
            Some(display.id()),
            fit_on_display(frame, display.visible_bounds(), minimum),
        ));
    }
    Some((None, Bounds::centered(None, frame.size.max(&minimum), cx)))
}

fn fit_on_display(
    frame: Bounds<Pixels>,
    screen: Bounds<Pixels>,
    minimum: Size<Pixels>,
) -> Bounds<Pixels> {
    let size = frame.size.max(&minimum).min(&screen.size);
    if !frame.intersects(&screen) {
        return Bounds::centered_at(screen.center(), size);
    }
    Bounds::new(
        point(
            frame
                .origin
                .x
                .clamp(screen.left(), screen.right() - size.width),
            frame
                .origin
                .y
                .clamp(screen.top(), screen.bottom() - size.height),
        ),
        size,
    )
}

pub fn remember(window: &Window, sender: &Sender<Frame>, cx: &App) {
    if let WindowBounds::Windowed(bounds) = window.window_bounds()
        && !window.is_fullscreen()
        && !crate::quake::is_presented(window)
    {
        let frame = [
            bounds.origin.x.into(),
            bounds.origin.y.into(),
            bounds.size.width.into(),
            bounds.size.height.into(),
        ];
        if decode(frame).is_some() {
            let display = window.display(cx).and_then(|display| display.uuid().ok());
            let _ = sender.force_send((display.map(|uuid| uuid.to_string()), frame));
        }
    }
}

pub fn writer(data: DataDir, cx: &mut App) -> Sender<Frame> {
    let (sender, receiver) = async_channel::bounded(1);
    let background = cx.background_executor().clone();
    let mut writer = Some(cx.background_spawn(async move {
        let mut saved = None;
        while let Ok(frame) = receiver.recv().await {
            if saved.as_ref() == Some(&frame) {
                continue;
            }
            match save(&data, &frame) {
                Ok(()) => saved = Some(frame),
                Err(error) => eprintln!("Unable to save the window frame: {error}"),
            }
            background.timer(Duration::from_millis(120)).await;
        }
    }));
    let close = sender.clone();
    cx.on_app_quit(move |_| {
        close.close();
        let writer = writer.take();
        async move {
            if let Some(writer) = writer {
                writer.await;
            }
        }
    })
    .detach();
    sender
}

fn save(data: &DataDir, frame: &Frame) -> std::io::Result<()> {
    let root = data.root();
    std::fs::create_dir_all(root)?;
    let mut file = tempfile::NamedTempFile::new_in(root)?;
    file.write_all(serde_json::to_string(frame)?.as_bytes())?;
    file.persist(root.join(FILE))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_frame_in_an_isolated_profile_and_fits_a_replaced_display() {
        let temp = tempfile::tempdir().unwrap();
        let profile = temp.path().join("profile");
        let data = DataDir::new(temp.path(), Some(&profile)).unwrap();
        assert!(load(&data).is_none());

        let frame = (Some("display".into()), [-1400., 125., 1100., 650.]);
        save(&data, &frame).unwrap();
        assert_eq!(load(&data).as_ref(), Some(&frame));
        let restored = decode(frame.1).unwrap();

        let screen = decode([0., 24., 1000., 760.]).unwrap();
        assert_eq!(
            fit_on_display(restored, screen, minimum_size()),
            decode([0., 79., 1000., 650.]).unwrap()
        );
        assert!(decode([0., 0., -1., 100.]).is_none());
        let tiny = decode([20., 60., 150., 70.]).unwrap();
        assert_eq!(
            fit_on_display(tiny, screen, minimum_size()).size,
            minimum_size()
        );
    }
}
