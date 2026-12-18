//! redb can write recovery metadata *during* open, before its first transaction
//! is readable. Stage those writes under the same exclusive file lease until we
//! know this is a compatible store. Never repair a predecessor just to refuse it.
use super::{
    NativeError, NativeFile, NativeStore, checkpoint, database_builder, db, validate_header_shape,
};
use redb::{ReadableDatabase, StorageBackend};
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

#[derive(Debug)]
enum Operation {
    Write(u64, Box<[u8]>),
    Resize(u64),
    Sync,
}

#[derive(Debug)]
struct Staged {
    original_len: u64,
    len: u64,
    operations: Vec<Operation>,
}

#[derive(Debug)]
struct Gate {
    file: NativeFile,
    approved: OnceLock<()>,
    staged: Mutex<Staged>,
}

impl Gate {
    fn pending(&self) -> Option<MutexGuard<'_, Staged>> {
        if self.approved.get().is_some() {
            return None;
        }
        let staged = self.staged.lock().expect("exclusive native open");
        // An I/O operation could have waited on approve's lock.
        self.approved.get().is_none().then_some(staged)
    }

    fn approve(&self) -> io::Result<()> {
        let mut staged = self.staged.lock().expect("exclusive native open");
        for operation in &staged.operations {
            match operation {
                Operation::Write(offset, bytes) => self.file.write(*offset, bytes)?,
                Operation::Resize(len) => self.file.set_len(*len)?,
                Operation::Sync => self.file.sync_data()?,
            }
        }
        staged.operations = Vec::new();
        self.approved.set(()).expect("one native open");
        Ok(())
    }
}

#[derive(Debug)]
struct Opening(Arc<Gate>);

impl StorageBackend for Opening {
    fn len(&self) -> io::Result<u64> {
        match self.0.pending() {
            Some(staged) => Ok(staged.len),
            None => self.0.file.len(),
        }
    }

    fn read(&self, offset: u64, out: &mut [u8]) -> io::Result<()> {
        let Some(staged) = self.0.pending() else {
            return self.0.file.read(offset, out);
        };
        let end = offset
            .checked_add(out.len() as u64)
            .ok_or(io::ErrorKind::UnexpectedEof)?;
        if end > staged.len {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let available = staged
            .original_len
            .saturating_sub(offset)
            .min(out.len() as u64) as usize;
        self.0.file.read(offset, &mut out[..available])?;
        out[available..].fill(0);
        for operation in &staged.operations {
            match operation {
                Operation::Write(at, bytes) => {
                    let lo = offset.max(*at);
                    let hi = end.min(*at + bytes.len() as u64);
                    if lo < hi {
                        out[(lo - offset) as usize..(hi - offset) as usize]
                            .copy_from_slice(&bytes[(lo - at) as usize..(hi - at) as usize]);
                    }
                }
                Operation::Resize(len) if *len < end => {
                    out[len.saturating_sub(offset) as usize..].fill(0);
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn write(&self, offset: u64, bytes: &[u8]) -> io::Result<()> {
        let Some(mut staged) = self.0.pending() else {
            return self.0.file.write(offset, bytes);
        };
        let end = offset
            .checked_add(bytes.len() as u64)
            .ok_or(io::ErrorKind::InvalidInput)?;
        staged.len = staged.len.max(end);
        staged
            .operations
            .push(Operation::Write(offset, bytes.into()));
        Ok(())
    }

    fn set_len(&self, len: u64) -> io::Result<()> {
        let Some(mut staged) = self.0.pending() else {
            return self.0.file.set_len(len);
        };
        staged.len = len;
        staged.operations.push(Operation::Resize(len));
        Ok(())
    }

    fn sync_data(&self) -> io::Result<()> {
        let Some(mut staged) = self.0.pending() else {
            return self.0.file.sync_data();
        };
        staged.operations.push(Operation::Sync);
        Ok(())
    }
}

pub(super) fn open(
    path: &Path,
    cache_bytes: usize,
    expected: Option<[u8; 32]>,
) -> Result<NativeStore, NativeError> {
    let file = NativeFile::acquire(
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)?,
    )?;
    let len = file.len()?;
    if len == 0 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "empty native database").into());
    }
    let gate = Arc::new(Gate {
        file,
        approved: OnceLock::new(),
        staged: Mutex::new(Staged {
            original_len: len,
            len,
            operations: Vec::new(),
        }),
    });
    let database =
        db(database_builder(cache_bytes).create_with_backend(Opening(Arc::clone(&gate))))?;
    let (identity, store_uuid) = validate_header_shape(&db(database.begin_read())?)?;
    if expected.is_some_and(|id| id != identity) {
        return Err(NativeError::Invalid("identity mismatch"));
    }
    checkpoint::require_current_manifest(&database)?;
    gate.approve()?;
    Ok(NativeStore {
        database,
        identity,
        store_uuid,
        file: Arc::clone(&gate.file.0),
    })
}
