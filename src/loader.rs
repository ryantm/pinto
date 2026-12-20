use crate::{engine, model::*, syntax};
use chrono::NaiveDate;
use rayon::prelude::*;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
};

const MAX_FILES: usize = 10_000;
const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_TOTAL_BYTES: usize = 256 * 1024 * 1024;

// A shared limit keeps concurrent reloads from multiplying filesystem workers.
static IO_POOL: LazyLock<rayon::ThreadPool> = LazyLock::new(|| {
    rayon::ThreadPoolBuilder::new()
        .num_threads(16)
        .build()
        .expect("start ledger I/O workers")
});

fn build_declared_prefixes(
    declared: &HashSet<SharedStr, FastBuildHasher>,
) -> HashSet<String, FastBuildHasher> {
    let mut prefixes: HashSet<String, FastBuildHasher> = HashSet::default();
    for acct in declared {
        let s = acct.as_str();
        prefixes.insert(s.to_owned());
        let mut cur = s;
        while let Some((parent, _)) = cur.rsplit_once(':') {
            if !prefixes.insert(parent.to_owned()) {
                break;
            }
            cur = parent;
        }
    }
    prefixes
}

enum Discovery {
    File {
        path: PathBuf,
        date: NaiveDate,
        account: SharedStr,
    },
    Issue(&'static str, String),
}

fn discover_documents(
    dir: &Path,
    depth: usize,
    account_prefix: &str,
    declared: &HashSet<SharedStr, FastBuildHasher>,
    declared_prefixes: &HashSet<String, FastBuildHasher>,
) -> Vec<Discovery> {
    if depth > 32 {
        return vec![Discovery::Issue(
            "document.limit",
            "Document directory depth exceeds 32".into(),
        )];
    }
    let listing = match fs::read_dir(dir) {
        Ok(listing) => listing,
        Err(e) => {
            return vec![Discovery::Issue(
                "document.read",
                format!("Cannot list document directory: {e}"),
            )];
        }
    };
    let account = declared.get(account_prefix).cloned();
    let mut entries: Vec<_> = listing.filter_map(Result::ok).collect();
    entries.sort_by_cached_key(|entry| entry.file_name());
    // Parallel collection preserves the sorted depth-first traversal order.
    entries
        .into_par_iter()
        .flat_map_iter(|entry| {
            let Ok(kind) = entry.file_type() else {
                return Vec::new();
            };
            if kind.is_symlink() {
                return Vec::new();
            }
            if kind.is_dir() {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                let child_prefix = if account_prefix.is_empty() {
                    name.into_owned()
                } else {
                    let mut s = String::with_capacity(account_prefix.len() + 1 + name.len());
                    s.push_str(account_prefix);
                    s.push(':');
                    s.push_str(&name);
                    s
                };
                if !declared_prefixes.contains(&child_prefix) {
                    return Vec::new();
                }
                return discover_documents(
                    &entry.path(),
                    depth + 1,
                    &child_prefix,
                    declared,
                    declared_prefixes,
                );
            }
            let Some(account) = &account else {
                return Vec::new();
            };
            let date = entry
                .file_name()
                .to_str()
                .and_then(|s| s.get(..10))
                .and_then(syntax::date);
            match date {
                Some(date) => vec![Discovery::File {
                    path: entry.path(),
                    date,
                    account: account.clone(),
                }],
                None => Vec::new(),
            }
        })
        .collect()
}

/// Parallel recursive glob expansion for the common `<static_dir>/**/<filename_pattern>` shape.
/// Falls back to `glob::glob` for other pattern shapes.
fn expand_glob_fast(pattern: &str) -> Result<Vec<Result<PathBuf, String>>, String> {
    if !pattern.contains(['*', '?', '[']) {
        let path = PathBuf::from(pattern);
        return Ok(if path.exists() {
            vec![Ok(path)]
        } else {
            vec![]
        });
    }
    // Check if the pattern is `<static_dir>/**/<leaf_pattern>` with no metacharacters in
    // `<static_dir>` and no path separators or `**` in `<leaf_pattern>`.
    if let Some((prefix, suffix)) = pattern.split_once("/**/")
        && !prefix.contains(['*', '?', '['])
        && !suffix.contains('/')
        && !suffix.contains("**")
    {
        let matcher = glob::Pattern::new(suffix).map_err(|e| e.to_string())?;
        let root = Path::new(prefix);
        if !root.is_dir() {
            return Ok(vec![]);
        }
        let mut results = IO_POOL.install(|| walk_glob_dir(root, &matcher, 0));
        results.sort_by(|a, b| match (a, b) {
            (Ok(pa), Ok(pb)) => pa.cmp(pb),
            (Err(ea), Err(eb)) => ea.cmp(eb),
            (Ok(_), Err(_)) => std::cmp::Ordering::Less,
            (Err(_), Ok(_)) => std::cmp::Ordering::Greater,
        });
        return Ok(results);
    }
    let matches = glob::glob(pattern).map_err(|e| e.to_string())?;
    let mut results = Vec::new();
    for item in matches {
        match item {
            Ok(p) => results.push(Ok(p)),
            Err(e) => results.push(Err(e.to_string())),
        }
    }
    Ok(results)
}

fn walk_glob_dir(
    dir: &Path,
    matcher: &glob::Pattern,
    depth: usize,
) -> Vec<Result<PathBuf, String>> {
    if depth > 64 {
        return Vec::new();
    }
    let listing = match fs::read_dir(dir) {
        Ok(listing) => listing,
        Err(e) => return vec![Err(e.to_string())],
    };
    let entries: Vec<_> = listing.filter_map(Result::ok).collect();
    entries
        .into_par_iter()
        .flat_map_iter(|entry| {
            let Ok(kind) = entry.file_type() else {
                return Vec::new();
            };
            let path = entry.path();
            let is_dir = if kind.is_dir() {
                true
            } else if kind.is_symlink() {
                path.is_dir()
            } else {
                false
            };
            let mut found = Vec::new();
            if entry
                .file_name()
                .to_str()
                .is_some_and(|name| matcher.matches(name))
            {
                found.push(Ok(path.clone()));
            }
            if is_dir {
                found.extend(walk_glob_dir(&path, matcher, depth + 1));
            }
            found
        })
        .collect()
}

pub struct Loaded {
    pub parsed: Parsed,
    pub files: Vec<SharedStr>,
    pub revision: String,
}
struct CachedFile {
    digest: [u8; 32],
    parsed: Arc<Parsed>,
}
struct DeclaredCache {
    declared: HashSet<SharedStr, FastBuildHasher>,
    prefixes: HashSet<String, FastBuildHasher>,
}
/// An in-memory parse cache for repeated reads. Contents are always rehashed;
/// timestamps never determine freshness, and include/document discovery repeats.
#[derive(Default)]
pub struct Cache {
    files: BTreeMap<PathBuf, CachedFile>,
    last_declared: Option<Arc<DeclaredCache>>,
}
impl Cache {
    pub fn read(&mut self, path: impl AsRef<Path>) -> Loaded {
        Reader::scan(path.as_ref(), Some(self)).finish()
    }
    /// Avoid cloning the syntax tree when the complete input graph is unchanged.
    pub fn read_if_changed(&mut self, path: impl AsRef<Path>, revision: &str) -> Option<Loaded> {
        let reader = Reader::scan(path.as_ref(), Some(self));
        if reader.revision() == revision {
            None
        } else {
            Some(reader.finish())
        }
    }
}

enum Prefetched {
    CanonErr(String),
    TooLarge {
        canonical: PathBuf,
    },
    ReadErr {
        canonical: PathBuf,
        error: String,
    },
    Ok {
        canonical: PathBuf,
        filename: SharedStr,
        text_len: usize,
        digest: [u8; 32],
        parsed: Arc<Parsed>,
        from_cache: bool,
    },
}

fn read_and_parse_one(
    path: &Path,
    cache_files: Option<&BTreeMap<PathBuf, CachedFile>>,
    compute_digest: bool,
) -> Prefetched {
    let canonical = match fs::canonicalize(path) {
        Ok(p) => p,
        Err(e) => return Prefetched::CanonErr(e.to_string()),
    };
    let mut file = match fs::File::open(&canonical) {
        Ok(f) => f,
        Err(e) => {
            return Prefetched::ReadErr {
                canonical,
                error: e.to_string(),
            };
        }
    };
    let meta_len = file.metadata().map(|m| m.len()).unwrap_or(0);
    if meta_len > MAX_FILE_BYTES {
        return Prefetched::TooLarge { canonical };
    }
    let mut text = String::with_capacity(meta_len as usize);
    if let Err(e) = file.read_to_string(&mut text) {
        return Prefetched::ReadErr {
            canonical,
            error: e.to_string(),
        };
    }
    let text_len = text.len();
    let digest: [u8; 32] = if compute_digest {
        Sha256::digest(text.as_bytes()).into()
    } else {
        [0; 32]
    };
    let filename = SharedStr::from(canonical.to_string_lossy());
    if let Some(files) = cache_files
        && let Some(cached) = files.get(&canonical)
        && cached.digest == digest
    {
        return Prefetched::Ok {
            canonical,
            filename,
            text_len,
            digest,
            parsed: cached.parsed.clone(),
            from_cache: true,
        };
    }
    let mut parsed = syntax::parse_shared(filename.clone(), &text);
    let base = canonical.parent().unwrap_or(Path::new("."));
    for entry in &mut parsed.entries {
        if let Directive::Document { path, .. } = &mut entry.directive {
            *path = SharedStr::from(base.join(path.as_str()).to_string_lossy());
        }
    }
    Prefetched::Ok {
        canonical,
        filename,
        text_len,
        digest,
        parsed: Arc::new(parsed),
        from_cache: false,
    }
}

enum Part {
    File(Arc<Parsed>),
    Document {
        path: SharedStr,
        date: NaiveDate,
        account: SharedStr,
        source: Source,
    },
}
struct Reader<'a> {
    cache: Option<&'a mut Cache>,
    parts: Vec<Part>,
    diagnostics: Vec<Diagnostic>,
    declared: HashSet<SharedStr, FastBuildHasher>,
    files: Vec<SharedStr>,
    seen: BTreeSet<PathBuf>,
    active: BTreeSet<PathBuf>,
    document_paths: HashSet<PathBuf, FastBuildHasher>,
    pending_documents: Vec<(PathBuf, Source)>,
    speculative_declared: Option<Arc<DeclaredCache>>,
    speculative_docs: Vec<(PathBuf, Source, Vec<Discovery>)>,
    hash: Sha256,
    bytes: usize,
}
impl<'a> Reader<'a> {
    fn issue(&mut self, code: &str, message: impl Into<String>, source: &Source) {
        self.diagnostics
            .push(Diagnostic::error(code, message, source));
    }
    fn process_prefetched(
        &mut self,
        path: &Path,
        origin: &Source,
        depth: usize,
        prefetched: Prefetched,
    ) {
        self.hash.update(path.to_string_lossy().as_bytes());
        if depth > 64 || self.files.len() >= MAX_FILES {
            self.issue(
                "include.limit",
                "Include depth or file-count limit exceeded",
                origin,
            );
            return;
        }
        let (canonical, filename, text_len, digest, parsed, from_cache) = match prefetched {
            Prefetched::CanonErr(e) => {
                self.issue(
                    "include.read",
                    format!("Cannot read {}: {e}", path.display()),
                    origin,
                );
                return;
            }
            Prefetched::TooLarge { canonical } => {
                if self.active.contains(&canonical) {
                    self.issue("include.cycle", "Include cycle detected", origin);
                    return;
                }
                self.hash.update(canonical.to_string_lossy().as_bytes());
                if !self.seen.insert(canonical) {
                    return;
                }
                self.issue("include.limit", "Ledger file exceeds 64 MiB", origin);
                return;
            }
            Prefetched::ReadErr { canonical, error } => {
                if self.active.contains(&canonical) {
                    self.issue("include.cycle", "Include cycle detected", origin);
                    return;
                }
                self.hash.update(canonical.to_string_lossy().as_bytes());
                if !self.seen.insert(canonical) {
                    return;
                }
                self.issue(
                    "include.read",
                    format!("Cannot read UTF-8 ledger: {error}"),
                    origin,
                );
                return;
            }
            Prefetched::Ok {
                canonical,
                filename,
                text_len,
                digest,
                parsed,
                from_cache,
            } => (canonical, filename, text_len, digest, parsed, from_cache),
        };
        if self.active.contains(&canonical) {
            self.issue("include.cycle", "Include cycle detected", origin);
            return;
        }
        self.hash.update(filename.as_bytes());
        if !self.seen.insert(canonical.clone()) {
            return;
        }
        self.bytes += text_len;
        if self.bytes > MAX_TOTAL_BYTES {
            self.issue("include.limit", "Ledger graph exceeds 256 MiB", origin);
            return;
        }
        self.hash.update(digest);
        if !from_cache && let Some(cache) = &mut self.cache {
            cache.files.insert(
                canonical.clone(),
                CachedFile {
                    digest,
                    parsed: parsed.clone(),
                },
            );
        }
        self.files.push(filename);
        self.active.insert(canonical.clone());
        self.diagnostics.extend(parsed.diagnostics.iter().cloned());
        let base = canonical.parent().unwrap_or(Path::new("."));
        for entry in &parsed.entries {
            if let Directive::Open { account, .. } = &entry.directive {
                self.declared.insert(account.clone());
            }
            if let Directive::Document { path, .. } = &entry.directive {
                let resolved = PathBuf::from(path.as_str());
                self.document_paths.insert(resolved.clone());
                let exists = resolved.is_file();
                self.hash.update([u8::from(exists)]);
                if !exists {
                    self.diagnostics.push(Diagnostic::error(
                        "document.missing",
                        "Document file does not exist",
                        &entry.source,
                    ));
                }
            }
        }
        let includes: Vec<_> = parsed
            .configuration
            .iter()
            .filter_map(|config| match &config.control {
                Control::Include { pattern } => Some((pattern.clone(), config.source.clone())),
                _ => None,
            })
            .collect();
        for config in &parsed.configuration {
            if let Control::Option { name, value } = &config.control
                && name == "documents"
            {
                self.pending_documents
                    .push((base.join(value.as_str()), config.source.clone()));
            }
        }
        self.parts.push(Part::File(parsed));
        // When a warm cache already knows the declared accounts and the root file has
        // both includes and document directories, overlap document directory traversal
        // with include glob expansion and parallel file reading/parsing.
        if depth == 0
            && !includes.is_empty()
            && !self.pending_documents.is_empty()
            && let Some(prev) = self.speculative_declared.clone()
        {
            let root_docs = std::mem::take(&mut self.pending_documents);
            let cache_ref = self.cache.as_deref().map(|c| &c.files);
            let (expanded_includes, doc_results) = IO_POOL.install(|| {
                rayon::join(
                    || {
                        includes
                            .into_iter()
                            .map(|(pattern, source)| {
                                let full = base.join(pattern.as_str());
                                let pattern_str = full.to_string_lossy().into_owned();
                                let expanded = expand_glob_fast(&pattern_str).map(|matches| {
                                    let mut paths = Vec::new();
                                    let mut errs = Vec::new();
                                    for item in matches {
                                        match item {
                                            Ok(p) => paths.push(p),
                                            Err(e) => errs.push(e),
                                        }
                                    }
                                    paths.sort();
                                    let prefetched: Vec<Prefetched> = if paths.len() > 1 {
                                        paths
                                            .par_iter()
                                            .map(|p| read_and_parse_one(p, cache_ref, true))
                                            .collect()
                                    } else {
                                        paths
                                            .iter()
                                            .map(|p| read_and_parse_one(p, cache_ref, true))
                                            .collect()
                                    };
                                    (paths, prefetched, errs)
                                });
                                (pattern_str, source, expanded)
                            })
                            .collect::<Vec<_>>()
                    },
                    || {
                        root_docs
                            .into_iter()
                            .map(|(root, source)| {
                                let found = discover_documents(
                                    &root,
                                    0,
                                    "",
                                    &prev.declared,
                                    &prev.prefixes,
                                );
                                (root, source, found)
                            })
                            .collect::<Vec<_>>()
                    },
                )
            });
            self.speculative_docs = doc_results;
            for (pattern_str, source, expanded) in expanded_includes {
                match expanded {
                    Err(e) => self.issue(
                        "include.pattern",
                        format!("Invalid include glob: {e}"),
                        &source,
                    ),
                    Ok((paths, prefetched, errs)) => {
                        for e in errs {
                            self.issue(
                                "include.read",
                                format!("Cannot expand include: {e}"),
                                &source,
                            );
                        }
                        if paths.is_empty() {
                            if pattern_str.contains(['*', '?', '[']) {
                                self.diagnostics.push(Diagnostic::warning(
                                    "include.empty",
                                    "Include glob has no matching files",
                                    &source,
                                ));
                            } else {
                                self.issue(
                                    "include.missing",
                                    "Included file does not exist",
                                    &source,
                                );
                            }
                        }
                        for (path, item) in paths.into_iter().zip(prefetched) {
                            self.process_prefetched(&path, &source, depth + 1, item);
                        }
                    }
                }
            }
            self.active.remove(&canonical);
            return;
        }
        for (pattern, source) in includes {
            let full = base.join(pattern.as_str());
            let pattern_str = full.to_string_lossy();
            match expand_glob_fast(&pattern_str) {
                Err(e) => self.issue(
                    "include.pattern",
                    format!("Invalid include glob: {e}"),
                    &source,
                ),
                Ok(matches) => {
                    let mut paths = vec![];
                    for result in matches {
                        match result {
                            Ok(p) => paths.push(p),
                            Err(e) => self.issue(
                                "include.read",
                                format!("Cannot expand include: {e}"),
                                &source,
                            ),
                        }
                    }
                    paths.sort();
                    if paths.is_empty() {
                        if pattern_str.contains(['*', '?', '[']) {
                            self.diagnostics.push(Diagnostic::warning(
                                "include.empty",
                                "Include glob has no matching files",
                                &source,
                            ));
                        } else {
                            self.issue("include.missing", "Included file does not exist", &source);
                        }
                    }
                    if paths.len() > 1 {
                        let cache_ref = self.cache.as_deref().map(|c| &c.files);
                        let batch: Vec<Prefetched> = IO_POOL.install(|| {
                            paths
                                .par_iter()
                                .map(|p| read_and_parse_one(p, cache_ref, true))
                                .collect()
                        });
                        for (path, prefetched) in paths.into_iter().zip(batch) {
                            self.process_prefetched(&path, &source, depth + 1, prefetched);
                        }
                    } else if let Some(path) = paths.into_iter().next() {
                        self.read(&path, &source, depth + 1);
                    }
                }
            }
        }
        self.active.remove(&canonical);
    }
    fn read(&mut self, path: &Path, origin: &Source, depth: usize) {
        let cache_ref = self.cache.as_deref().map(|c| &c.files);
        let prefetched = read_and_parse_one(path, cache_ref, true);
        self.process_prefetched(path, origin, depth, prefetched);
    }
    fn ingest_discoveries(&mut self, source: &Source, found_list: Vec<Discovery>) {
        for found in found_list {
            let (path, date, account) = match found {
                Discovery::File {
                    path,
                    date,
                    account,
                } => (path, date, account),
                Discovery::Issue(code, message) => {
                    self.issue(code, message, source);
                    continue;
                }
            };
            let filename = SharedStr::from(path.to_string_lossy());
            self.hash.update(filename.as_bytes());
            if !self.document_paths.insert(path) {
                continue;
            }
            self.parts.push(Part::Document {
                path: filename,
                date,
                account,
                source: source.clone(),
            });
        }
    }
    fn documents(
        &mut self,
        root: &Path,
        source: &Source,
        declared_prefixes: &HashSet<String, FastBuildHasher>,
    ) {
        let found =
            IO_POOL.install(|| discover_documents(root, 0, "", &self.declared, declared_prefixes));
        self.ingest_discoveries(source, found);
    }
    fn scan(path: &Path, cache: Option<&'a mut Cache>) -> Self {
        let speculative_declared = cache.as_deref().and_then(|c| c.last_declared.clone());
        let mut reader = Self {
            cache,
            parts: vec![],
            diagnostics: vec![],
            declared: HashSet::default(),
            files: vec![],
            seen: BTreeSet::new(),
            active: BTreeSet::new(),
            document_paths: HashSet::default(),
            pending_documents: vec![],
            speculative_declared,
            speculative_docs: vec![],
            hash: Sha256::new(),
            bytes: 0,
        };
        reader.read(path, &Source::new(path.to_string_lossy(), 1, 1), 0);
        let declared_unchanged = reader
            .speculative_declared
            .as_ref()
            .is_some_and(|prev| prev.declared == reader.declared);
        let mut built_prefixes: Option<HashSet<String, FastBuildHasher>> = None;
        if !reader.speculative_docs.is_empty() {
            let spec = std::mem::take(&mut reader.speculative_docs);
            if declared_unchanged {
                for (_, source, found) in spec {
                    reader.ingest_discoveries(&source, found);
                }
            } else {
                let prefixes = build_declared_prefixes(&reader.declared);
                for (root, source, _) in spec {
                    reader.documents(&root, &source, &prefixes);
                }
                built_prefixes = Some(prefixes);
            }
        }
        if !reader.pending_documents.is_empty() {
            let prefixes = if declared_unchanged {
                None
            } else {
                Some(
                    built_prefixes
                        .take()
                        .unwrap_or_else(|| build_declared_prefixes(&reader.declared)),
                )
            };
            let pending = std::mem::take(&mut reader.pending_documents);
            if let Some(prefixes) = prefixes {
                for (root, source) in pending {
                    reader.documents(&root, &source, &prefixes);
                }
                built_prefixes = Some(prefixes);
            } else if let Some(prev) = reader.speculative_declared.clone() {
                for (root, source) in pending {
                    reader.documents(&root, &source, &prev.prefixes);
                }
            }
        }
        if let Some(cache) = &mut reader.cache {
            cache.files.retain(|path, _| reader.seen.contains(path));
            if !declared_unchanged {
                let prefixes =
                    built_prefixes.unwrap_or_else(|| build_declared_prefixes(&reader.declared));
                cache.last_declared = Some(Arc::new(DeclaredCache {
                    declared: reader.declared.clone(),
                    prefixes,
                }));
            }
        }
        if !reader.diagnostics.is_empty() {
            reader
                .hash
                .update(serde_json::to_vec(&reader.diagnostics).unwrap_or_default());
        }
        reader
    }
    fn revision(&self) -> String {
        format!("{:x}", self.hash.clone().finalize())
    }
    fn finish(self) -> Loaded {
        let revision = self.revision();
        let mut total_entries = 0usize;
        let mut total_configs = 0usize;
        for part in &self.parts {
            match part {
                Part::File(file) => {
                    total_entries += file.entries.len();
                    total_configs += file.configuration.len();
                }
                Part::Document { .. } => total_entries += 1,
            }
        }
        let mut parsed = Parsed {
            entries: Vec::with_capacity(total_entries),
            configuration: Vec::with_capacity(total_configs),
            diagnostics: self.diagnostics,
        };
        for part in self.parts {
            match part {
                Part::File(file) => {
                    let file = Arc::unwrap_or_clone(file);
                    parsed.entries.extend(file.entries);
                    parsed.configuration.extend(file.configuration);
                }
                Part::Document {
                    path,
                    date,
                    account,
                    source,
                } => {
                    parsed.entries.push(Entry {
                        id: EntryId::Document(path.clone()),
                        source,
                        date,
                        metadata: Metadata::new(),
                        tags: TagSet::new(),
                        links: TagSet::new(),
                        generated: true,
                        directive: Directive::Document { account, path },
                    });
                }
            }
        }
        Loaded {
            parsed,
            files: self.files,
            revision,
        }
    }
}
/// Read and parse without retaining an application cache.
pub fn read(path: impl AsRef<Path>) -> Loaded {
    Reader::scan(path.as_ref(), None).finish()
}
pub fn load(path: impl AsRef<Path>) -> Snapshot {
    let loaded = read(path);
    engine::evaluate(loaded.parsed, loaded.files, loaded.revision)
}

pub fn from_text(text: &str) -> Snapshot {
    let mut parsed = syntax::parse("<input>", text);
    for config in &parsed.configuration {
        if matches!(config.control, Control::Include { .. }) {
            parsed.diagnostics.push(Diagnostic::error("include.disabled","Text validation does not access the filesystem; use a ledger path to resolve includes",&config.source));
        }
    }
    engine::evaluate(
        parsed,
        vec![],
        format!("{:x}", Sha256::digest(text.as_bytes())),
    )
}
