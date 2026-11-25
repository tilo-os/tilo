//! Where a device keeps the order it applied: batches with their entries, appended to
//! segment files for every log at once, and checkpoints.
//!
//! A record is `len: u32 LE`, the postcard bytes of `(log, batch, entries)`, and an 8-byte
//! BLAKE3 check of them. Opening a store reads every segment once to index it; a record
//! cut short by a crash is dropped.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Read, Write};
#[cfg(unix)]
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};

use crate::batch::Batch;
use crate::entry::Entry;
use crate::id::{Hash, LogId, Position};
use crate::log::Checkpoint;

/// Keeps batches and checkpoints.
pub trait Store: Send {
    fn append(&mut self, log: LogId, batch: &Batch, entries: &[Entry]) -> io::Result<()>;
    /// The batches holding positions `from..=to`.
    fn batches(
        &self,
        log: LogId,
        from: Position,
        to: Position,
    ) -> io::Result<Vec<(Batch, Vec<Entry>)>>;
    /// The first position this store holds of `log`.
    fn first(&self, log: LogId) -> Option<Position>;
    fn put_checkpoint(&mut self, checkpoint: &Checkpoint) -> io::Result<()>;
    fn checkpoint(&self, log: LogId) -> io::Result<Option<Checkpoint>>;
    fn logs(&self) -> Vec<LogId>;
    /// Makes everything appended so far durable.
    fn sync(&mut self) -> io::Result<()>;
}

/// A store in memory.
#[derive(Default)]
pub struct MemStore {
    batches: HashMap<LogId, Vec<(Batch, Vec<Entry>)>>,
    checkpoints: HashMap<LogId, Checkpoint>,
}

impl Store for MemStore {
    fn append(&mut self, log: LogId, batch: &Batch, entries: &[Entry]) -> io::Result<()> {
        self.batches
            .entry(log)
            .or_default()
            .push((batch.clone(), entries.to_vec()));
        Ok(())
    }

    fn batches(
        &self,
        log: LogId,
        from: Position,
        to: Position,
    ) -> io::Result<Vec<(Batch, Vec<Entry>)>> {
        Ok(self
            .batches
            .get(&log)
            .map(|all| {
                all.iter()
                    .filter(|(b, _)| b.last() >= from && b.header.first <= to)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default())
    }

    fn first(&self, log: LogId) -> Option<Position> {
        self.batches.get(&log)?.first().map(|(b, _)| b.header.first)
    }

    fn put_checkpoint(&mut self, checkpoint: &Checkpoint) -> io::Result<()> {
        self.checkpoints.insert(checkpoint.log, checkpoint.clone());
        Ok(())
    }

    fn checkpoint(&self, log: LogId) -> io::Result<Option<Checkpoint>> {
        Ok(self.checkpoints.get(&log).cloned())
    }

    fn logs(&self) -> Vec<LogId> {
        self.batches
            .keys()
            .chain(self.checkpoints.keys())
            .copied()
            .collect()
    }

    fn sync(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Where one batch is on disk.
#[derive(Clone, Copy, Debug)]
struct Located {
    first: Position,
    last: Position,
    segment: u32,
    offset: u64,
    len: u32,
}

/// A store in a directory: segments appended in order, checkpoints one file per log.
pub struct FileStore {
    dir: PathBuf,
    segment_bytes: u64,
    index: HashMap<LogId, Vec<Located>>,
    segments: HashMap<u32, File>,
    current: u32,
    writer: BufWriter<File>,
    written: u64,
}

const SEGMENT_BYTES: u64 = 256 << 20;

impl FileStore {
    pub fn open(dir: &Path) -> io::Result<Self> {
        Self::open_with(dir, SEGMENT_BYTES)
    }

    pub fn open_with(dir: &Path, segment_bytes: u64) -> io::Result<Self> {
        fs::create_dir_all(dir.join("checkpoints"))?;
        let mut numbers: Vec<u32> = fs::read_dir(dir)?
            .filter_map(Result::ok)
            .filter_map(|e| e.file_name().to_str()?.strip_suffix(".seg")?.parse().ok())
            .collect();
        numbers.sort_unstable();
        let mut index: HashMap<LogId, Vec<Located>> = HashMap::new();
        let mut segments = HashMap::new();
        let mut current = 0;
        let mut written = 0;
        for n in &numbers {
            let path = segment_path(dir, *n);
            let valid = scan(&path, *n, &mut index)?;
            let file = OpenOptions::new().read(true).write(true).open(&path)?;
            if file.metadata()?.len() > valid {
                file.set_len(valid)?;
            }
            segments.insert(*n, file);
            current = *n;
            written = valid;
        }
        if numbers.is_empty() {
            segments.insert(
                0,
                OpenOptions::new()
                    .read(true)
                    .append(true)
                    .create(true)
                    .open(segment_path(dir, 0))?,
            );
        }
        let writer = BufWriter::with_capacity(
            1 << 20,
            OpenOptions::new()
                .append(true)
                .create(true)
                .open(segment_path(dir, current))?,
        );
        Ok(Self {
            dir: dir.to_owned(),
            segment_bytes,
            index,
            segments,
            current,
            writer,
            written,
        })
    }

    fn rotate(&mut self) -> io::Result<()> {
        self.writer.flush()?;
        self.writer.get_ref().sync_data()?;
        self.current = self.current.saturating_add(1);
        let path = segment_path(&self.dir, self.current);
        self.segments.insert(
            self.current,
            OpenOptions::new()
                .read(true)
                .append(true)
                .create(true)
                .open(&path)?,
        );
        self.writer = BufWriter::with_capacity(
            1 << 20,
            OpenOptions::new().append(true).create(true).open(&path)?,
        );
        self.written = 0;
        Ok(())
    }

    fn read(&self, at: Located) -> io::Result<(LogId, Batch, Vec<Entry>)> {
        let file = self
            .segments
            .get(&at.segment)
            .ok_or_else(|| io::Error::other("missing segment"))?;
        let mut buf = vec![0_u8; at.len as usize];
        read_at(file, &mut buf, at.offset)?;
        decode(&buf).ok_or_else(|| io::Error::other("corrupt record"))
    }
}

impl Store for FileStore {
    fn append(&mut self, log: LogId, batch: &Batch, entries: &[Entry]) -> io::Result<()> {
        if self.written >= self.segment_bytes {
            self.rotate()?;
        }
        let payload = postcard::to_allocvec(&(log, batch, entries)).map_err(io::Error::other)?;
        let len = u32::try_from(payload.len()).map_err(io::Error::other)?;
        let check = Hash::of("tilo resource-log store record", &payload);
        self.writer.write_all(&len.to_le_bytes())?;
        self.writer.write_all(&payload)?;
        self.writer.write_all(check.0.get(..8).unwrap_or(&[]))?;
        // Readers read the segment file directly, so the record leaves the buffer now; it
        // is durable at the next `sync`.
        self.writer.flush()?;
        let offset = self.written.saturating_add(4);
        self.written = self
            .written
            .saturating_add(u64::from(len))
            .saturating_add(12);
        self.index.entry(log).or_default().push(Located {
            first: batch.header.first,
            last: batch.last(),
            segment: self.current,
            offset,
            len,
        });
        Ok(())
    }

    fn batches(
        &self,
        log: LogId,
        from: Position,
        to: Position,
    ) -> io::Result<Vec<(Batch, Vec<Entry>)>> {
        let Some(all) = self.index.get(&log) else {
            return Ok(Vec::new());
        };
        let start = all.partition_point(|l| l.last < from);
        let mut out = Vec::new();
        for at in all.iter().skip(start).take_while(|l| l.first <= to) {
            let (_, batch, entries) = self.read(*at)?;
            out.push((batch, entries));
        }
        Ok(out)
    }

    fn first(&self, log: LogId) -> Option<Position> {
        self.index.get(&log)?.first().map(|l| l.first)
    }

    fn put_checkpoint(&mut self, checkpoint: &Checkpoint) -> io::Result<()> {
        let bytes = postcard::to_allocvec(checkpoint).map_err(io::Error::other)?;
        let path = self.dir.join("checkpoints").join(hex(&checkpoint.log.0));
        let tmp = path.with_extension("tmp");
        let mut file = File::create(&tmp)?;
        file.write_all(&bytes)?;
        file.sync_data()?;
        fs::rename(tmp, path)
    }

    fn checkpoint(&self, log: LogId) -> io::Result<Option<Checkpoint>> {
        let path = self.dir.join("checkpoints").join(hex(&log.0));
        match fs::read(path) {
            Ok(bytes) => postcard::from_bytes(&bytes)
                .map(Some)
                .map_err(io::Error::other),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn logs(&self) -> Vec<LogId> {
        self.index.keys().copied().collect()
    }

    fn sync(&mut self) -> io::Result<()> {
        self.writer.flush()?;
        self.writer.get_ref().sync_data()
    }
}

fn segment_path(dir: &Path, n: u32) -> PathBuf {
    dir.join(format!("{n:08}.seg"))
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

fn decode(payload: &[u8]) -> Option<(LogId, Batch, Vec<Entry>)> {
    postcard::from_bytes(payload).ok()
}

/// Indexes one segment; returns how many bytes of it hold whole records.
fn scan(path: &Path, segment: u32, index: &mut HashMap<LogId, Vec<Located>>) -> io::Result<u64> {
    let mut file = io::BufReader::with_capacity(1 << 20, File::open(path)?);
    let mut offset = 0_u64;
    loop {
        let mut len = [0_u8; 4];
        if file.read_exact(&mut len).is_err() {
            return Ok(offset);
        }
        let len = u32::from_le_bytes(len);
        let mut payload = vec![0_u8; len as usize];
        let mut check = [0_u8; 8];
        if file.read_exact(&mut payload).is_err() || file.read_exact(&mut check).is_err() {
            return Ok(offset);
        }
        if Hash::of("tilo resource-log store record", &payload)
            .0
            .get(..8)
            != Some(&check[..])
        {
            return Ok(offset);
        }
        let Some((log, batch, _)) = decode(&payload) else {
            return Ok(offset);
        };
        index.entry(log).or_default().push(Located {
            first: batch.header.first,
            last: batch.last(),
            segment,
            offset: offset.saturating_add(4),
            len,
        });
        offset = offset.saturating_add(u64::from(len)).saturating_add(12);
    }
}

#[cfg(unix)]
fn read_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<()> {
    file.read_exact_at(buf, offset)
}

#[cfg(not(unix))]
fn read_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<()> {
    use std::io::{Seek, SeekFrom};
    let mut file = file.try_clone()?;
    file.seek(SeekFrom::Start(offset))?;
    file.read_exact(buf)
}
