use std::io;
use tokio::io::{AsyncRead, AsyncReadExt};

#[derive(Default)]
pub(crate) struct OutputLines {
    pending: Vec<u8>,
}

impl OutputLines {
    pub(crate) async fn read_available(
        &mut self,
        reader: &mut (impl AsyncRead + Unpin),
        mut on_line: impl FnMut(&str),
    ) -> io::Result<()> {
        let mut buffer = [0_u8; 4096];
        loop {
            let count = reader.read(&mut buffer).await?;
            if count == 0 {
                return Ok(());
            }
            for &byte in &buffer[..count] {
                if matches!(byte, b'\r' | b'\n') {
                    self.flush(&mut on_line);
                } else {
                    self.pending.push(byte);
                    if self.pending.len() >= 8192 {
                        self.flush(&mut on_line);
                    }
                }
            }
        }
    }

    pub(crate) fn flush(&mut self, mut on_line: impl FnMut(&str)) {
        let text = String::from_utf8_lossy(&self.pending);
        let line = text.trim();
        if !line.is_empty() {
            on_line(line);
        }
        self.pending.clear();
    }
}

pub(crate) async fn read_output_lines(
    mut reader: impl AsyncRead + Unpin,
    mut on_line: impl FnMut(&str),
) -> io::Result<()> {
    let mut lines = OutputLines::default();
    let result = lines.read_available(&mut reader, &mut on_line).await;
    lines.flush(on_line);
    result
}
