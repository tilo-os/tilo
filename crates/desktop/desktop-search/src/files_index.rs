//! Content index for the files provider, a [`DiskIndex`].
//!
//! Owns a persistent on-disk index at `~/.cache/tilo/files-index` with BM25
//! scoring over file bodies. A background walker rebuilds only what
//! changed since the last commit, using each doc's stored `mtime`, then keeps
//! its writer open and takes in the paths a watch reports as written, made or
//! removed ([`FilesIndex::follow`]): a file written while the session runs is
//! found by what it holds now, and one removed is no longer found. A small
//! LRU query cache, keyed by the searcher generation each result was read
//! from, absorbs repeated keystrokes; the writer commits every
//! `COMMIT_BATCH` docs or `COMMIT_INTERVAL_SECS` seconds, whichever is
//! first. Files over `MAX_FILE_BYTES` are indexed by header only.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tilo_files::ChangeKind;
use tilo_files::native::WatchEvent;
use tilo_search::{DiskIndex, DiskWriter};
use walkdir::WalkDir;

/// Same list the name index uses, hoisted here so the two agree.
const SKIP_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    ".cache",
    ".cargo",
    ".rustup",
    ".mozilla",
    ".gradle",
    ".pnpm-store",
    "__pycache__",
    ".venv",
    "venv",
    ".idea",
    ".vscode",
    "build",
    "dist",
];

/// File extensions we skip outright — binaries with no useful body text.
const BINARY_EXTS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "bmp", "webp", "ico", "svg", "avif", "mp3", "flac", "ogg", "wav",
    "opus", "aac", "m4a", "mp4", "mkv", "webm", "avi", "mov", "m4v", "zip", "tar", "gz", "xz",
    "zst", "bz2", "7z", "rar", "iso", "dmg", "exe", "dll", "so", "dylib", "o", "a", "lib", "class",
    "jar", "pyc", "pyo", "wasm", "pdf", "epub", "mobi", "ttf", "otf", "woff", "woff2", "sqlite",
    "sqlite3", "db",
];

pub(crate) const MAX_DEPTH: usize = 8;
/// Bytes of each file's body indexed — the biggest lever on tantivy's
/// background merge memory: a 1 MB cap over a 50k-file home produced a
/// multi-GB merge spike that OOM'd the compositor ~90s after boot.
const MAX_FILE_BYTES: u64 = 16_384;
const MAX_ENTRIES: usize = 50_000;
const COMMIT_BATCH: usize = 512;
const COMMIT_INTERVAL_SECS: u64 = 3;
const QUERY_CACHE_CAPACITY: usize = 32;
/// How long the writer waits for a write to be followed by more before it reads the file: an
/// editor's save is many writes, read once when they stop.
const SETTLE: Duration = Duration::from_millis(150);
/// The longest the writer puts off reading what is written, however busy the folder is.
const SETTLE_AT_MOST: Duration = Duration::from_secs(1);
/// Cap on docs per segment — without one, tantivy's default merge policy
/// eventually reads the whole index into memory. Caps a segment's text at ~32 MB.
const MAX_DOCS_BEFORE_MERGE: usize = 2_000;
/// Tantivy writer heap for the single indexing thread; smaller means
/// smaller segments and merges. Comfortably fits a [`COMMIT_BATCH`] batch.
const WRITER_HEAP_BYTES: usize = 15_000_000;

/// One content match.
#[derive(Clone, Debug)]
pub struct ContentHit {
    pub path: PathBuf,
    pub score: i32,
    pub snippet: Option<String>,
}

/// Small keys/values, so a bare `VecDeque` + linear scan beats a real LRU crate.
///
/// Every entry carries the searcher generation it was computed from, so a
/// result read before a commit can never answer a query against the index
/// after it — even when the search and the `put` straddle the reload.
struct QueryCache {
    entries: VecDeque<(String, usize, u64, Vec<ContentHit>)>,
    capacity: usize,
}

impl QueryCache {
    fn new(capacity: usize) -> Self {
        Self {
            entries: VecDeque::new(),
            capacity,
        }
    }
    fn get(&self, needle: &str, limit: usize, generation: u64) -> Option<Vec<ContentHit>> {
        self.entries.iter().find_map(|(n, l, g, v)| {
            if n == needle && *l == limit && *g == generation {
                Some(v.clone())
            } else {
                None
            }
        })
    }
    fn put(&mut self, needle: String, limit: usize, generation: u64, hits: Vec<ContentHit>) {
        self.entries
            .retain(|(n, l, _, _)| !(n == &needle && *l == limit));
        if self.entries.len() >= self.capacity {
            self.entries.pop_front();
        }
        self.entries.push_back((needle, limit, generation, hits));
    }
}

/// What the writer's thread is told once its first walk is done.
enum Told {
    /// Read these paths again as they are now: a file written, made or moved in, a folder made or
    /// moved in, or something removed.
    Paths(Vec<PathBuf>),
    /// Changes were missed: walk the whole home folder again.
    Rescan,
    /// The index is dropped: commit and let go of the writer.
    Stop,
}

/// Public façade over the content index; cheap to construct.
pub struct FilesIndex {
    index: Arc<DiskIndex>,
    cache: Arc<Mutex<QueryCache>>,
    /// What the writer's thread takes in, in order.
    told: mpsc::Sender<Told>,
    /// The writer's thread, joined on drop so the next writer of the same directory finds its
    /// lock released.
    writer: Option<thread::JoinHandle<()>>,
    /// Whether the first walk has committed.
    walked: Arc<std::sync::atomic::AtomicBool>,
}

impl Drop for FilesIndex {
    fn drop(&mut self) {
        let _ = self.told.send(Told::Stop);
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
    }
}

/// Scales a BM25 score into the small integer rank
/// [`ContentHit::score`] sorts by. Rust's `f32 as i32` cast saturates
/// (never wraps or is UB) for any input, including the astronomically
/// unlikely score that would overflow `i32` at this scale.
#[allow(
    clippy::cast_possible_truncation,
    reason = "f32 as i32 saturates rather than wrapping; a display rank losing sub-integer precision is intended, not a bug"
)]
fn bm25_score_to_rank(score: f32) -> i32 {
    (score * 20.0) as i32
}

impl FilesIndex {
    /// Open (or create) the index and kick off a background walker.
    /// Returns immediately; queries answer once the first batch commits.
    ///
    /// # Errors
    ///
    /// Returns the underlying `tantivy` error if the on-disk index at
    /// `~/.cache/tilo/files-index` can't be opened or created (a missing
    /// schema field, a corrupt directory, or similar).
    pub fn open_or_create(home: &Path) -> Result<Self, tilo_search::TantivyError> {
        Self::open_in(home, &files_index_dir()?)
    }

    /// [`Self::open_or_create`], the index kept in `dir`. One writer holds a directory while its
    /// index is open.
    ///
    /// # Errors
    ///
    /// The `tantivy` error when the index in `dir` can't be opened or created.
    pub fn open_in(home: &Path, dir: &Path) -> Result<Self, tilo_search::TantivyError> {
        let index = Arc::new(DiskIndex::open_or_create(dir)?);
        let cache = Arc::new(Mutex::new(QueryCache::new(QUERY_CACHE_CAPACITY)));
        let walked = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (told, taken) = mpsc::channel();
        let writer = {
            let index = Arc::clone(&index);
            let walked = Arc::clone(&walked);
            let home = home.to_owned();
            thread::Builder::new()
                .name("tilo-files-index-walker".into())
                .spawn(move || {
                    // Bounded heap + a merge policy capping segment size —
                    // see MAX_FILE_BYTES / MAX_DOCS_BEFORE_MERGE.
                    let Ok(mut writer) = index.writer(WRITER_HEAP_BYTES, MAX_DOCS_BEFORE_MERGE)
                    else {
                        return;
                    };
                    let mut known = index.versions().unwrap_or_default();
                    // Each commit reloads the reader on this worker, so the
                    // reconciled generation is published here and never on
                    // the compositor's per-keystroke query path.
                    walk_and_index(&home, &mut known, &mut writer);
                    writer.commit().ok();
                    walked.store(true, std::sync::atomic::Ordering::Release);
                    keep_up(&home, &taken, &mut known, &mut writer);
                    // Closing lets the last merges finish instead of
                    // abandoning them to the next session's writer.
                    if let Err(error) = writer.close() {
                        tracing::warn!(%error, "could not finish the Files body index");
                    }
                })
                // Search still finds names without a body index; the log
                // says why its contents are not there.
                .inspect_err(|error| tracing::warn!(%error, "the Files body index was not started"))
                .ok()
        };
        Ok(Self {
            index,
            cache,
            told,
            writer,
            walked,
        })
    }

    /// What a watch on the home folder hands its changes to, so the index reads a file again when
    /// it is written, made or moved in, and forgets it when it is removed. Follow changes
    /// (writes, not only names): a watch that reports only names misses a file written in place.
    pub fn follow(&self) -> impl Fn(&[WatchEvent]) + Send + 'static {
        let told = self.told.clone();
        move |events| {
            let told_now = if events.iter().any(|event| event.kind == ChangeKind::Rescan) {
                Told::Rescan
            } else {
                Told::Paths(events.iter().map(|event| event.path.clone()).collect())
            };
            // Once the index is dropped nothing reads this; the watch is going too.
            let _ = told.send(told_now);
        }
    }

    /// Whether the first walk of the home folder has committed.
    #[must_use]
    pub fn walked(&self) -> bool {
        self.walked.load(std::sync::atomic::Ordering::Acquire)
    }

    /// Blocks; returns up to `limit` hits sorted by BM25 score descending.
    pub fn query(&self, needle: &str, limit: usize) -> Vec<ContentHit> {
        if needle.trim().is_empty() {
            return Vec::new();
        }
        // The walker's commits reload the reader on its own thread. Never
        // perform a disk-backed reader reload on the compositor's keystroke
        // path.
        let generation = self.index.generation();
        if let Ok(cache) = self.cache.lock()
            && let Some(hit) = cache.get(needle, limit, generation)
        {
            return hit;
        }
        #[cfg(test)]
        INDEX_SEARCHES.set(INDEX_SEARCHES.get().saturating_add(1));
        let out: Vec<ContentHit> = self
            .index
            .search(needle, limit)
            .into_iter()
            .map(|hit| ContentHit {
                path: PathBuf::from(hit.key),
                score: bm25_score_to_rank(hit.score),
                snippet: None,
            })
            .collect();
        // Only cache non-empty results — an empty one often just means the
        // walker hasn't reached these files yet.
        if !out.is_empty()
            && let Ok(mut cache) = self.cache.lock()
        {
            cache.put(needle.to_string(), limit, generation, out.clone());
        }
        out
    }
}

#[cfg(test)]
thread_local! {
    /// Queries this thread sent to the on-disk index rather than the cache.
    static INDEX_SEARCHES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn files_index_dir() -> Result<PathBuf, tilo_search::TantivyError> {
    // Honoured first so tests can point at a scratch dir, not the real ~/.cache.
    if let Some(explicit) = std::env::var_os("TILO_FILES_INDEX_DIR") {
        return Ok(PathBuf::from(explicit));
    }
    let cache = tilo_paths::cache_dir().ok_or_else(|| {
        tilo_search::TantivyError::InvalidArgument("no XDG_CACHE_HOME".to_string())
    })?;
    Ok(cache.join("tilo").join("files-index"))
}

/// Read at most `cap` bytes from the head of `path`. Never allocates more
/// than `cap` regardless of file size — `fs::read` would allocate the
/// *entire* file first, which ballooned the walker to gigabytes on a
/// single large non-binary file. `known_len` only sizes the initial `Vec`;
/// it is not trusted as an upper bound.
fn read_head(path: &Path, known_len: u64, cap: u64) -> Option<Vec<u8>> {
    // Only a capacity hint for the allocation below, so a 32-bit usize
    // that can't hold the full u64 just under-reserves (0) rather than
    // truncating into a wrong-but-still-"valid" number.
    let reserve = usize::try_from(known_len.min(cap)).unwrap_or(0);
    let file = fs::File::open(path).ok()?;
    let mut bytes = Vec::with_capacity(reserve);
    file.take(cap).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// Take in what the watch reports until the index is dropped: each burst of changes, once it
/// settles, read again as the paths are now and committed together.
fn keep_up(
    home: &Path,
    taken: &mpsc::Receiver<Told>,
    known: &mut HashMap<String, u64>,
    writer: &mut DiskWriter,
) {
    while let Ok(first) = taken.recv() {
        let mut paths = std::collections::BTreeSet::new();
        let mut rescan = false;
        let mut stop = false;
        let until = Instant::now()
            .checked_add(SETTLE_AT_MOST)
            .unwrap_or_else(Instant::now);
        let mut next = Some(first);
        while let Some(told) = next.take() {
            match told {
                Told::Paths(changed) => paths.extend(changed),
                Told::Rescan => rescan = true,
                Told::Stop => {
                    stop = true;
                    break;
                }
            }
            let wait = SETTLE.min(until.saturating_duration_since(Instant::now()));
            next = taken.recv_timeout(wait).ok();
        }
        if rescan {
            walk_and_index(home, known, writer);
        } else {
            for path in &paths {
                read_again(home, path, known, writer);
            }
        }
        writer.commit().ok();
        if stop {
            return;
        }
    }
}

/// Take in `path` as it is now: a file is read again when its mtime moved, a folder is walked
/// for what it brings, and something no longer there is forgotten with everything below it.
fn read_again(home: &Path, path: &Path, known: &mut HashMap<String, u64>, writer: &mut DiskWriter) {
    let Ok(below) = path.strip_prefix(home) else {
        return;
    };
    let depth = below.components().count();
    if depth == 0 || depth > MAX_DEPTH || should_skip(path, home) {
        return;
    }
    match fs::symlink_metadata(path) {
        Err(_) => {
            let key = path.to_string_lossy().into_owned();
            let folder = format!("{key}/");
            let gone: Vec<String> = known
                .keys()
                .filter(|known| **known == key || known.starts_with(&folder))
                .cloned()
                .collect();
            for gone in gone {
                writer.remove(&gone);
                known.remove(&gone);
            }
        }
        Ok(meta) if meta.is_dir() => {
            for entry in WalkDir::new(path)
                .max_depth(MAX_DEPTH.saturating_sub(depth))
                .follow_links(false)
                .into_iter()
                .filter_entry(|e| !should_skip(e.path(), home))
                .filter_map(Result::ok)
                .filter(|entry| entry.file_type().is_file())
            {
                if index_file(entry.path(), false, known, writer).is_err() {
                    tracing::warn!(
                        path = %entry.path().display(),
                        "a file under a changed folder could not be written to the Files body index"
                    );
                    return;
                }
            }
        }
        Ok(meta) if meta.is_file() => {
            if index_file(path, true, known, writer).is_err() {
                tracing::warn!(
                    path = %path.display(),
                    "a changed file could not be written to the Files body index"
                );
            }
        }
        Ok(_) => {}
    }
}

/// Read `path` into the index unless it is binary, the index is full, or (unless `changed`, which
/// a watch says it is) its mtime is the one indexed: whether the index changed, `Err` when the
/// writer failed.
fn index_file(
    path: &Path,
    changed: bool,
    known: &mut HashMap<String, u64>,
    writer: &mut DiskWriter,
) -> Result<bool, ()> {
    if is_binary(path) {
        return Ok(false);
    }
    let key = path.to_string_lossy().into_owned();
    if known.len() >= MAX_ENTRIES && !known.contains_key(&key) {
        return Ok(false);
    }
    let Ok(meta) = fs::metadata(path) else {
        return Ok(false);
    };
    let mtime = mtime_of(&meta);
    if !changed && known.get(&key).copied() == Some(mtime) {
        return Ok(false);
    }
    let Some(bytes) = read_head(path, meta.len(), MAX_FILE_BYTES) else {
        return Ok(false);
    };
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    if let Ok(body) = std::str::from_utf8(&bytes) {
        writer.upsert(&key, mtime, stem, body).map_err(|_| ())?;
        known.insert(key, mtime);
        Ok(true)
    } else {
        // Written over with what is no text: what it held before no longer finds it.
        let was = known.remove(&key).is_some();
        if was {
            writer.remove(&key);
        }
        Ok(was)
    }
}

/// A file's version: its mtime in nanoseconds, so a write in the same second as the last one
/// is still a new version.
fn mtime_of(meta: &fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX))
}

fn walk_and_index(home: &Path, known: &mut HashMap<String, u64>, writer: &mut DiskWriter) {
    let mut seen = HashSet::new();
    let mut reached_limit = false;
    let mut since_commit = 0usize;
    let mut last_commit = SystemTime::now();
    for entry in WalkDir::new(home)
        .max_depth(MAX_DEPTH)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| !should_skip(e.path(), home))
    {
        let Ok(entry) = entry else {
            continue;
        };
        if !entry.file_type().is_file() || is_binary(entry.path()) {
            continue;
        }
        if seen.len() >= MAX_ENTRIES {
            reached_limit = true;
            break;
        }
        seen.insert(entry.path().to_string_lossy().into_owned());
        match index_file(entry.path(), false, known, writer) {
            Ok(true) => since_commit = since_commit.saturating_add(1),
            Ok(false) => continue,
            Err(()) => return,
        }
        if since_commit >= COMMIT_BATCH
            || last_commit.elapsed().map_or(0, |d| d.as_secs()) >= COMMIT_INTERVAL_SECS
        {
            writer.commit().ok();
            since_commit = 0;
            last_commit = SystemTime::now();
        }
    }

    // A complete scan is also the deletion journal. Never reconcile after a
    // capped walk: paths beyond the bound were not observed and deleting them
    // would turn a performance ceiling into silent index data loss.
    if !reached_limit {
        let stale: Vec<String> = known
            .keys()
            .filter(|key| !seen.contains(*key))
            .cloned()
            .collect();
        for stale in stale {
            writer.remove(&stale);
            known.remove(&stale);
        }
    }
}

pub(crate) fn should_skip(path: &Path, home: &Path) -> bool {
    if let Ok(rel) = path.strip_prefix(home) {
        for comp in rel.components() {
            let comp = comp.as_os_str().to_string_lossy();
            if SKIP_DIRS.iter().any(|s| *s == comp) {
                return true;
            }
            if comp.starts_with('.') && comp != "." && comp != ".." {
                return true;
            }
        }
    }
    false
}

fn is_binary(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|s| s.to_str()) else {
        return false;
    };
    let ext = ext.to_ascii_lowercase();
    BINARY_EXTS.contains(&ext.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_filters_skip_binaries_and_bloat_and_cap_head_reads() {
        {
            assert!(is_binary(Path::new("/home/x/a.png")));
            assert!(is_binary(Path::new("/home/x/a.MP3")));
            assert!(!is_binary(Path::new("/home/x/a.md")));
            assert!(!is_binary(Path::new("/home/x/a")));
        }

        {
            let home = Path::new("/home/x");
            assert!(should_skip(Path::new("/home/x/proj/node_modules"), home));
            assert!(should_skip(Path::new("/home/x/.cache/foo"), home));
            assert!(!should_skip(Path::new("/home/x/proj/src/lib.rs"), home));
        }

        {
            let dir =
                std::env::temp_dir().join(format!("tilo-read-head-test-{}", std::process::id()));
            fs::create_dir_all(&dir).unwrap();
            let path = dir.join("big.log");
            let big = vec![b'a'; 5 * 1024 * 1024];
            fs::write(&path, &big).unwrap();

            let cap = 16_384u64;
            let out = read_head(&path, big.len() as u64, cap).unwrap();
            assert_eq!(
                out.len(),
                usize::try_from(cap).unwrap(),
                "read_head must stop at the cap for a large file",
            );
            // Under-reporting known_len (0) still caps — bound is `take`, not `known_len`.
            let out2 = read_head(&path, 0, cap).unwrap();
            assert_eq!(
                out2.len(),
                usize::try_from(cap).unwrap(),
                "cap holds even when known_len lies"
            );

            // A small file returns its whole content, not the cap.
            let small = dir.join("small.txt");
            fs::write(&small, b"hello").unwrap();
            let out3 = read_head(&small, 5, cap).unwrap();
            assert_eq!(out3, b"hello");

            fs::remove_dir_all(&dir).ok();
        }
    }

    #[test]
    fn query_cache_is_an_lru_that_refreshes_repeats() {
        {
            let mut c = QueryCache::new(2);
            c.put("a".to_string(), 10, 0, Vec::new());
            c.put("b".to_string(), 10, 0, Vec::new());
            c.put("c".to_string(), 10, 0, Vec::new());
            assert!(c.get("a", 10, 0).is_none());
            assert!(c.get("b", 10, 0).is_some());
            assert!(c.get("c", 10, 0).is_some());
        }

        {
            let mut c = QueryCache::new(2);
            c.put("a".to_string(), 10, 0, Vec::new());
            c.put("b".to_string(), 10, 0, Vec::new());
            // Re-put "a": the next eviction should drop "b", not "a".
            c.put("a".to_string(), 10, 0, Vec::new());
            c.put("c".to_string(), 10, 0, Vec::new());
            assert!(c.get("a", 10, 0).is_some());
            assert!(c.get("b", 10, 0).is_none());
            assert!(c.get("c", 10, 0).is_some());
        }

        // An entry cached from an older searcher generation never answers
        // a query against a newer one.
        {
            let mut c = QueryCache::new(2);
            c.put("a".to_string(), 10, 1, Vec::new());
            assert!(c.get("a", 10, 1).is_some());
            assert!(c.get("a", 10, 2).is_none());
        }
    }
}

#[cfg(test)]
mod content_index_integration {
    //! End-to-end coverage against a `tempdir`, with `TILO_FILES_INDEX_DIR`
    //! overridden so the shared cache isn't touched; `serial` keeps the
    //! env-var mutation from racing.
    use super::*;
    use serial_test::serial;
    use std::fs;

    #[test]
    #[serial]
    fn walking_home_indexes_documents_and_finds_content() {
        {
            let tmp = tempfile::tempdir().unwrap();
            let home = tmp.path();
            let index_dir = tmp.path().join("idx");
            fs::create_dir_all(&index_dir).unwrap();

            fs::write(home.join("hello.md"), "world").unwrap();

            let index = DiskIndex::open_or_create(&index_dir).unwrap();
            let mut writer = index
                .writer(WRITER_HEAP_BYTES, MAX_DOCS_BEFORE_MERGE)
                .unwrap();
            walk_and_index(home, &mut HashMap::new(), &mut writer);
            writer.commit().unwrap();
            drop(writer);
            index.reload().unwrap();
            assert!(
                !index.search("world", 5).is_empty(),
                "walk_and_index must add the document"
            );
        }

        {
            let tmp = tempfile::tempdir().unwrap();
            let home = tmp.path();
            let cache_dir = tmp.path().join(".cache/tilo/files-index");
            fs::create_dir_all(&cache_dir).ok();
            let mut env = tilo_test_env::ScopedEnv::new();
            env.set("TILO_FILES_INDEX_DIR", &cache_dir);

            fs::write(
                home.join("shopping.md"),
                "# Shopping list\n\napples oranges pears\n",
            )
            .unwrap();
            fs::write(
                home.join("notes.md"),
                "# Notes\n\nsearch registry uses BM25.\n",
            )
            .unwrap();
            fs::write(home.join("binary.png"), [0u8, 1, 2, 3]).unwrap();

            let index = FilesIndex::open_or_create(home).expect("open index");
            tilo_test_env::wait_until("the index walker to produce hits", || {
                !index.query("registry BM25", 10).is_empty()
            });

            let hits = index.query("apples", 5);
            assert!(
                hits.iter().any(|h| h.path.ends_with("shopping.md")),
                "expected shopping.md in results, got {hits:?}"
            );

            // Binary must NOT surface — filtered by extension.
            let hits = index.query("binary", 5);
            assert!(
                !hits.iter().any(|h| h.path.ends_with("binary.png")),
                "binary.png should be excluded, got {hits:?}"
            );
        }
    }

    /// A query searches the index once; the same query again is answered
    /// from the cache without touching the index.
    #[test]
    #[serial]
    fn a_repeated_query_is_answered_from_the_cache() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let cache_dir = tmp.path().join(".cache/tilo/files-index");
        fs::create_dir_all(&cache_dir).ok();
        let mut env = tilo_test_env::ScopedEnv::new();
        env.set("TILO_FILES_INDEX_DIR", &cache_dir);

        // Sprinkle enough files that BM25 has something to score.
        for i in 0..40 {
            fs::write(
                home.join(format!("f{i}.md")),
                format!("alpha bravo charlie {i} keyword"),
            )
            .unwrap();
        }

        let idx = FilesIndex::open_or_create(home).unwrap();
        tilo_test_env::wait_until("the walker to populate the index", || {
            !idx.query("keyword", 10).is_empty()
        });
        // The walker may still be committing; a commit moves the generation
        // and rightly empties the cache, so count once it has finished.
        tilo_test_env::wait_until("the walker to finish", || idx.walked());

        let before = INDEX_SEARCHES.get();
        let hits = idx.query("bravo", 10);
        assert!(!hits.is_empty(), "expected results for 'bravo'");
        assert_eq!(
            INDEX_SEARCHES.get(),
            before + 1,
            "a new query searches once"
        );

        let again = idx.query("bravo", 10);
        assert_eq!(
            again.iter().map(|hit| &hit.path).collect::<Vec<_>>(),
            hits.iter().map(|hit| &hit.path).collect::<Vec<_>>()
        );
        assert_eq!(
            INDEX_SEARCHES.get(),
            before + 1,
            "the repeated query is answered from the cache"
        );
    }

    #[test]
    #[serial]
    fn incremental_reindex_skips_untouched_and_removes_deleted_files() {
        {
            let tmp = tempfile::tempdir().unwrap();
            let home = tmp.path();
            let cache_dir = tmp.path().join(".cache/tilo/files-index");
            fs::create_dir_all(&cache_dir).ok();
            let mut env = tilo_test_env::ScopedEnv::new();
            env.set("TILO_FILES_INDEX_DIR", &cache_dir);

            fs::write(home.join("a.md"), "alpha content").unwrap();
            fs::write(home.join("b.md"), "bravo content").unwrap();

            // First pass — populate the index.
            {
                let idx = FilesIndex::open_or_create(home).unwrap();
                tilo_test_env::wait_until("the first pass to index", || {
                    !idx.query("alpha", 10).is_empty() && !idx.query("bravo", 10).is_empty()
                });
            }

            // mtime unchanged; prove docs stay queryable, since "skipped" isn't observable.
            let idx = FilesIndex::open_or_create(home).unwrap();
            tilo_test_env::wait_until(
                "the second-pass reader to see previously-committed docs",
                || !idx.query("alpha", 10).is_empty(),
            );
        }

        {
            let tmp = tempfile::tempdir().unwrap();
            let home = tmp.path();
            let cache_dir = tmp.path().join(".cache/tilo/files-index");
            fs::create_dir_all(&cache_dir).ok();
            let mut env = tilo_test_env::ScopedEnv::new();
            env.set("TILO_FILES_INDEX_DIR", &cache_dir);

            let deleted_path = home.join("retired.md");
            fs::write(&deleted_path, "uniquely retired search content").unwrap();
            {
                let index = FilesIndex::open_or_create(home).unwrap();
                tilo_test_env::wait_until("the first scan to index the fixture", || {
                    !index.query("uniquely retired", 10).is_empty()
                });
                tilo_test_env::wait_until("the first scan to finish", || index.walked());
            }

            fs::remove_file(&deleted_path).unwrap();
            let index = FilesIndex::open_or_create(home).unwrap();
            tilo_test_env::wait_until(
                "a complete reconciliation to drop the deleted file from search",
                || index.query("uniquely retired", 10).is_empty(),
            );
        }
    }
}
