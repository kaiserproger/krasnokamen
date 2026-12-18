//! Bounded native scheduler pages. The manifest owns only the header. Every
//! page is bound to its exact dimension, ordinal and native capture tick.
use super::{NativeDomainRecord, NativeError, checkpoint::validate_envelope};
use mc_data::Identifier;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

type Globals = BTreeMap<String, NativeDomainRecord>;
const PAGE_ROWS: usize = 16_384;
pub const VERSION: u32 = 3;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FluidTickImage {
    pub pos: [i32; 3],
    pub fluid: Identifier,
    pub deadline: u64,
    pub priority: i32,
    pub sequence: u64,
}

impl FluidTickImage {
    pub fn shift_native(&mut self, held: u64) -> Result<(), NativeError> {
        self.deadline = self.deadline.checked_add(held).ok_or_else(|| {
            invalid(format!(
                "cell {:?}: deadline {} plus {held} held ticks overflows",
                self.pos, self.deadline
            ))
        })?;
        Ok(())
    }
}

#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Header {
    pub next_sequence: u64,
    due: usize,
    covered: usize,
    pages: usize,
    crc32: u32,
}

#[derive(Deserialize)]
struct Page<'a>(&'a str, u64, usize, Vec<FluidTickImage>, Vec<[i32; 2]>);

fn invalid(detail: impl std::fmt::Display) -> NativeError {
    NativeError::Source(format!("fluid_ticks: {detail}"))
}

fn rows(total: usize, index: usize) -> std::ops::Range<usize> {
    let start = (index * PAGE_ROWS).min(total);
    start..start.saturating_add(PAGE_ROWS).min(total)
}

impl Header {
    fn page_count(&self) -> usize {
        self.due.max(self.covered).div_ceil(PAGE_ROWS)
    }

    fn digest(&self) -> crc32fast::Hasher {
        let mut digest = crc32fast::Hasher::new();
        if self.pages != 0 || self.next_sequence != 0 {
            digest.update(&self.next_sequence.to_le_bytes());
            digest.update(&(self.due as u64).to_le_bytes());
            digest.update(&(self.covered as u64).to_le_bytes());
        }
        digest
    }

    /// Project on the writer. Leave the capture untouched for the later ACK.
    pub fn store(
        dimension: &str,
        tick: u64,
        held: u64,
        next_sequence: u64,
        due: &[FluidTickImage],
        covered: &[[i32; 2]],
        globals: &mut Globals,
    ) -> Result<Self, NativeError> {
        let mut header = Self {
            next_sequence,
            due: due.len(),
            covered: covered.len(),
            ..Self::default()
        };
        header.pages = header.page_count();
        let mut digest = header.digest();
        let mut projected = Vec::new();
        for index in 0..header.pages {
            let key = format!("fluid_ticks/{dimension}/{index}");
            let due = &due[rows(header.due, index)];
            let due = if held == 0 {
                due
            } else {
                due.clone_into(&mut projected);
                for row in &mut projected {
                    row.shift_native(held)?;
                }
                &projected
            };
            let payload = serde_json::to_vec(&(
                dimension,
                tick,
                index,
                due,
                &covered[rows(header.covered, index)],
            ))
            .map_err(|e| invalid(format!("{key}: {e}")))?;
            digest.update(&payload);
            globals.insert(
                key,
                NativeDomainRecord {
                    version: 1,
                    captured_tick: tick,
                    payload,
                },
            );
        }
        header.crc32 = digest.finalize();
        Ok(header)
    }

    pub fn validate(&self) -> Result<(), NativeError> {
        if self.pages != self.page_count() {
            return Err(invalid("page count differs from row counts"));
        }
        Ok(())
    }

    /// Never allocate from unverified aggregate counts. Each record must have
    /// the exact two slice lengths for its ordinal, even across the last page.
    pub fn visit(
        self,
        dimension: &str,
        tick: u64,
        globals: &Globals,
        mut take: impl FnMut(Vec<FluidTickImage>, Vec<[i32; 2]>),
    ) -> Result<usize, NativeError> {
        self.validate()?;
        let mut digest = self.digest();
        for index in 0..self.pages {
            let key = format!("fluid_ticks/{dimension}/{index}");
            let record = globals
                .get(&key)
                .ok_or_else(|| invalid(format!("{key}: missing")))?;
            validate_envelope(record)?;
            let Page(name, captured, ordinal, due, covered) =
                serde_json::from_slice(&record.payload)
                    .map_err(|e| invalid(format!("{key}: {e}")))?;
            if record.captured_tick != tick
                || captured != tick
                || name != dimension
                || ordinal != index
                || due.len() != rows(self.due, index).len()
                || covered.len() != rows(self.covered, index).len()
            {
                return Err(invalid(format!(
                    "{key}: wrong dimension, tick, ordinal or page size"
                )));
            }
            digest.update(&record.payload);
            take(due, covered);
        }
        if digest.finalize() != self.crc32 {
            return Err(invalid(format!(
                "{dimension}: checkpoint checksum mismatch"
            )));
        }
        Ok(self.pages)
    }
}
