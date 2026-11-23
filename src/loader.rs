use crate::{engine, model::*, syntax};
use chrono::NaiveDate;
use rayon::prelude::*;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
};

const MAX_FILES: usize = 10_000;
const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_TOTAL_BYTES: usize = 256 * 1024 * 1024;

// A shared limit keeps concurrent reloads from multiplying filesystem workers.
static IO_POOL: LazyLock<rayon::ThreadPool> = LazyLock::new(|| {
    rayon::ThreadPoolBuilder::new()
        .num_threads(8)
        .build()
        .expect("start ledger I/O workers")
});

enum Discovery {
    File {
        path: PathBuf,
        date: NaiveDate,
        account: Arc<str>,
    },
    Issue(&'static str, String),
}

fn discover_documents(root: &Path, dir: &Path, depth: usize) -> Vec<Discovery> {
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
    let account = dir
        .strip_prefix(root)
        .expect("directory inside document root")
        .components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join(":");
    let account = syntax::valid_account(&account).then(|| Arc::<str>::from(account));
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
                return discover_documents(root, &entry.path(), depth + 1);
            }
            let date = entry
                .file_name()
                .to_str()
                .and_then(|s| s.get(..10))
                .and_then(syntax::date);
            match (date, &account) {
                (Some(date), Some(account)) => vec![Discovery::File {
                    path: entry.path(),
                    date,
                    account: account.clone(),
                }],
                _ => Vec::new(),
            }
        })
        .collect()
}

pub struct Loaded {
    pub parsed: Parsed,
    pub files: Vec<String>,
    pub revision: String,
}
struct CachedFile {
    digest: [u8; 32],
    parsed: Arc<Parsed>,
}
/// An in-memory parse cache for repeated reads. Contents are always rehashed;
/// timestamps never determine freshness, and include/document discovery repeats.
#[derive(Default)]
pub struct Cache {
    files: BTreeMap<PathBuf, CachedFile>,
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
enum Part {
    File(Arc<Parsed>),
    Document {
        path: String,
        date: NaiveDate,
        account: Arc<str>,
        source: Arc<Source>,
    },
}
struct Reader<'a> {
    cache: Option<&'a mut Cache>,
    parts: Vec<Part>,
    diagnostics: Vec<Diagnostic>,
    declared: BTreeSet<String>,
    files: Vec<String>,
    seen: BTreeSet<PathBuf>,
    active: BTreeSet<PathBuf>,
    document_paths: BTreeSet<PathBuf>,
    hash: Sha256,
    bytes: usize,
}
impl<'a> Reader<'a> {
    fn issue(&mut self, code: &str, message: impl Into<String>, source: &Source) {
        self.diagnostics
            .push(Diagnostic::error(code, message, source));
    }
    fn parse(&mut self, canonical: &Path, text: &str) -> Arc<Parsed> {
        let digest: [u8; 32] = if self.cache.is_some() {
            Sha256::digest(text.as_bytes()).into()
        } else {
            [0; 32]
        };
        if let Some(cache) = &self.cache
            && let Some(file) = cache.files.get(canonical)
            && file.digest == digest
        {
            return file.parsed.clone();
        }
        let mut parsed = syntax::parse(&canonical.to_string_lossy(), text);
        let base = canonical.parent().unwrap_or(Path::new("."));
        for entry in &mut parsed.entries {
            if let Directive::Document { path, .. } = &mut entry.directive {
                *path = base.join(&*path).to_string_lossy().into_owned();
            }
        }
        let parsed = Arc::new(parsed);
        if let Some(cache) = &mut self.cache {
            cache.files.insert(
                canonical.to_owned(),
                CachedFile {
                    digest,
                    parsed: parsed.clone(),
                },
            );
        }
        parsed
    }
    fn read(&mut self, path: &Path, origin: &Source, depth: usize) {
        self.hash.update(path.to_string_lossy().as_bytes());
        if depth > 64 || self.files.len() >= MAX_FILES {
            self.issue(
                "include.limit",
                "Include depth or file-count limit exceeded",
                origin,
            );
            return;
        }
        let canonical = match fs::canonicalize(path) {
            Ok(p) => p,
            Err(e) => {
                self.issue(
                    "include.read",
                    format!("Cannot read {}: {e}", path.display()),
                    origin,
                );
                return;
            }
        };
        if self.active.contains(&canonical) {
            self.issue("include.cycle", "Include cycle detected", origin);
            return;
        }
        self.hash.update(canonical.to_string_lossy().as_bytes());
        if !self.seen.insert(canonical.clone()) {
            return;
        }
        if fs::metadata(&canonical).is_ok_and(|m| m.len() > MAX_FILE_BYTES) {
            self.issue("include.limit", "Ledger file exceeds 64 MiB", origin);
            return;
        }
        let text = match fs::read_to_string(&canonical) {
            Ok(t) => t,
            Err(e) => {
                self.issue(
                    "include.read",
                    format!("Cannot read UTF-8 ledger: {e}"),
                    origin,
                );
                return;
            }
        };
        self.bytes += text.len();
        if self.bytes > MAX_TOTAL_BYTES {
            self.issue("include.limit", "Ledger graph exceeds 256 MiB", origin);
            return;
        }
        self.hash.update(text.as_bytes());
        let filename = canonical.to_string_lossy().into_owned();
        self.files.push(filename.clone());
        self.active.insert(canonical.clone());
        let parsed = self.parse(&canonical, &text);
        self.diagnostics.extend(parsed.diagnostics.iter().cloned());
        let base = canonical.parent().unwrap_or(Path::new("."));
        for entry in &parsed.entries {
            if let Directive::Open { account, .. } = &entry.directive {
                self.declared.insert(account.clone());
            }
            if let Directive::Document { path, .. } = &entry.directive {
                let resolved = PathBuf::from(path);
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
        let documents: Vec<_> = parsed
            .configuration
            .iter()
            .filter_map(|config| match &config.control {
                Control::Option { name, value } if name == "documents" => {
                    Some((base.join(value), config.source.clone()))
                }
                _ => None,
            })
            .collect();
        self.parts.push(Part::File(parsed));
        for (pattern, source) in includes {
            let full = base.join(&pattern);
            let pattern = full.to_string_lossy();
            match glob::glob(&pattern) {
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
                        if pattern.contains(['*', '?', '[']) {
                            self.diagnostics.push(Diagnostic::warning(
                                "include.empty",
                                "Include glob has no matching files",
                                &source,
                            ));
                        } else {
                            self.issue("include.missing", "Included file does not exist", &source);
                        }
                    }
                    for path in paths {
                        self.read(&path, &source, depth + 1);
                    }
                }
            }
        }
        for (root, source) in documents {
            self.documents(&root, &source);
        }
        self.active.remove(&canonical);
    }
    fn documents(&mut self, root: &Path, source: &Source) {
        let source = Arc::new(source.clone());
        for found in IO_POOL.install(|| discover_documents(root, root, 0)) {
            let (path, date, account) = match found {
                Discovery::File {
                    path,
                    date,
                    account,
                } => (path, date, account),
                Discovery::Issue(code, message) => {
                    self.issue(code, message, &source);
                    continue;
                }
            };
            let filename = path.to_string_lossy().into_owned();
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
    fn scan(path: &Path, cache: Option<&'a mut Cache>) -> Self {
        let mut reader = Self {
            cache,
            parts: vec![],
            diagnostics: vec![],
            declared: BTreeSet::new(),
            files: vec![],
            seen: BTreeSet::new(),
            active: BTreeSet::new(),
            document_paths: BTreeSet::new(),
            hash: Sha256::new(),
            bytes: 0,
        };
        reader.read(path, &Source::new(path.to_string_lossy(), 1, 1), 0);
        if let Some(cache) = &mut reader.cache {
            cache.files.retain(|path, _| reader.seen.contains(path));
        }
        reader
            .hash
            .update(serde_json::to_vec(&reader.diagnostics).unwrap_or_default());
        reader
    }
    fn revision(&self) -> String {
        format!("{:x}", self.hash.clone().finalize())
    }
    fn finish(self) -> Loaded {
        let revision = self.revision();
        let mut parsed = Parsed {
            diagnostics: self.diagnostics,
            ..Parsed::default()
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
                    if self.declared.contains(account.as_ref()) {
                        parsed.entries.push(Entry {
                            id: format!("document:{path}"),
                            source: (*source).clone(),
                            date,
                            metadata: Metadata::new(),
                            tags: BTreeSet::new(),
                            links: BTreeSet::new(),
                            generated: true,
                            directive: Directive::Document {
                                account: account.to_string(),
                                path,
                            },
                        });
                    }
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
