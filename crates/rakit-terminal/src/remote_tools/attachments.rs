use super::RemoteTarget;

impl RemoteTarget {
    pub fn prepare_attachment_images(
        &self,
        images: Vec<(u8, Vec<u8>)>,
    ) -> Result<Vec<(&'static str, Vec<u8>)>, String> {
        const LIMIT: usize = 16 * 1024 * 1024;
        if !self.is_current() {
            return Err("The SSH session or prompt changed.".into());
        }
        if !(1..=16).contains(&images.len())
            || images
                .iter()
                .any(|(format, bytes)| *format > 6 || bytes.is_empty() || bytes.len() > LIMIT)
        {
            return Err("Select up to 16 supported images.".into());
        }
        let images = images
            .into_iter()
            .map(|(_, bytes)| crate::attachment_image::image_bytes(bytes))
            .collect::<Result<Vec<_>, _>>()?;
        let total: usize = images.iter().map(|(_, bytes)| bytes.len()).sum();
        if total > LIMIT {
            return Err("SSH image attachments are limited to 16 MiB per batch.".into());
        }
        Ok(images)
    }

    pub fn send_attachment(&self, frames: &[u8]) -> bool {
        let context = self.terminal.shared.shell_context.lock().unwrap();
        if context.remote_session != self.session
            || context.prompt_revision != self.revision
            || context.remote_cwd.as_deref() != Some(&self.shell_cwd)
            || !context.busy
            || frames.is_empty()
            || frames.len() > 64 * 1024
            || self.terminal.input.try_send(frames.to_vec()).is_err()
        {
            return false;
        }
        drop(context);
        let _ = self.terminal.shared.poller.notify();
        true
    }
}
