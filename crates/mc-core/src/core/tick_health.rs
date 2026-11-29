//! Opt-in native matrix witness. The harness owns the FIFO reader, so a
//! successful write survives server SIGKILL and the reader can drain to EOF.

use std::fs::File;
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;

pub(super) struct TickHealth(File);

impl TickHealth {
    pub(super) fn open() -> io::Result<Option<Self>> {
        let Some(path) = std::env::var_os("KRASNOKAMEN_TICK_HEALTH_FIFO") else {
            return Ok(None);
        };
        File::options()
            .write(true)
            .custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32)
            .open(&path)
            .and_then(|file| {
                use std::os::unix::fs::FileTypeExt;
                if !file.metadata()?.file_type().is_fifo() {
                    return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a FIFO"));
                }
                Ok(Some(Self(file)))
            })
            .map_err(|error| io::Error::other(format!("open tick health FIFO {path:?}: {error}")))
    }

    /// Each record fits in PIPE_BUF: Linux writes all 16 bytes or none. A zero
    /// payload marks tick admission; the completed sample encodes wall_us + 1.
    pub(super) fn write(&mut self, tick: u64, payload: u64) -> io::Result<()> {
        let mut record = [0; 16];
        record[..8].copy_from_slice(&tick.to_le_bytes());
        record[8..].copy_from_slice(&payload.to_le_bytes());
        self.0.write_all(&record)
    }
}
