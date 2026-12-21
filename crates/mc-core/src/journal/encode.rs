//! Build the complete WAL frame before opening the unpublished batch file.
use super::{BATCH_MAGIC, BATCH_VERSION, CoreError, HEADER_LEN, JournalEntry, WalIdentity};

pub(super) fn batch(
    tick_lo: u64,
    tick_hi: u64,
    entries: &[JournalEntry],
    identity: WalIdentity,
) -> Result<Vec<u8>, CoreError> {
    // Reserve the header in the final buffer: no per-entry String and no
    // payload copy when the length and CRC become known.
    let mut frame = vec![0; HEADER_LEN];
    for entry in entries {
        validate(entry)?;
        serde_json::to_writer(&mut frame, entry)
            .map_err(|err| CoreError::Storage(err.to_string()))?;
        frame.push(b'\n');
    }
    seal(&mut frame, tick_lo, tick_hi, identity)?;
    Ok(frame)
}

pub(super) fn seal(
    frame: &mut [u8],
    tick_lo: u64,
    tick_hi: u64,
    identity: WalIdentity,
) -> Result<(), CoreError> {
    let (header, payload) = frame.split_at_mut(HEADER_LEN);
    let length = u32::try_from(payload.len())
        .map_err(|_| CoreError::Storage("batch too large".to_owned()))?;
    header[..4].copy_from_slice(&BATCH_MAGIC.to_le_bytes());
    header[4..8].copy_from_slice(&BATCH_VERSION.to_le_bytes());
    header[8..24].copy_from_slice(&identity.store);
    header[24..32].copy_from_slice(&identity.branch);
    header[32..40].copy_from_slice(&identity.palette);
    header[40..48].copy_from_slice(&tick_lo.to_le_bytes());
    header[48..56].copy_from_slice(&tick_hi.to_le_bytes());
    header[56..60].copy_from_slice(&length.to_le_bytes());
    header[60..].copy_from_slice(&crc32fast::hash(payload).to_le_bytes());
    Ok(())
}

fn validate(entry: &JournalEntry) -> Result<(), CoreError> {
    if let JournalEntry::Entity {
        villager: Some(state),
        ..
    } = entry
    {
        crate::villager::persistence::validate_state(state)
            .map_err(|error| CoreError::Storage(error.to_string()))?;
    }
    if let JournalEntry::Entity {
        projectile: Some(state),
        pos,
        vel,
        yaw,
        pitch,
        ..
    } = entry
    {
        crate::projectiles::persistence::validate_state(state)
            .map_err(|error| CoreError::Storage(error.to_owned()))?;
        if pos.iter().chain(vel.iter()).any(|value| !value.is_finite())
            || !yaw.is_finite()
            || !pitch.is_finite()
        {
            return Err(CoreError::Storage("nonfinite projectile motion".into()));
        }
    }
    match entry {
        JournalEntry::EntityAppearance { health, .. } => {
            if !health.is_finite() {
                return Err(CoreError::Storage("nonfinite entity health".into()));
            }
        }
        JournalEntry::ProjectileFlight {
            health,
            pos,
            vel,
            yaw,
            pitch,
            state,
            ..
        } => {
            if !health.is_finite()
                || pos.iter().chain(vel.iter()).any(|value| !value.is_finite())
                || !yaw.is_finite()
                || !pitch.is_finite()
            {
                return Err(CoreError::Storage(
                    "nonfinite projectile flight post-image".into(),
                ));
            }
            if let Some(state) = state {
                crate::projectiles::persistence::validate_state(state)
                    .map_err(|error| CoreError::Storage(error.to_owned()))?;
            }
        }
        _ => {}
    }
    Ok(())
}
