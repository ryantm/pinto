use clap::{Parser, Subcommand};
use pinto::{api, engine, loader, web};
use serde_json::json;
use std::{
    io::{self, BufRead, BufWriter, Read, Write},
    net::SocketAddr,
    path::PathBuf,
    process::ExitCode,
    time::Duration,
};

#[derive(Parser)]
#[command(version, about = "Pinto: independent ledger engine and live browser")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}
#[derive(Subcommand)]
enum Command {
    /// Validate a ledger. Exit 0 when valid, 1 on ledger errors, 2 on usage/I/O errors.
    Check {
        ledger: PathBuf,
        #[arg(long)]
        json: bool,
        #[arg(long)]
        summary_only: bool,
    },
    /// Export a complete, source-aware JSON snapshot (including validation status).
    Export { ledger: PathBuf },
    /// List matching entries as a paginated JSON response.
    Entries {
        ledger: PathBuf,
        #[command(flatten)]
        filter: api::Filter,
    },
    /// Per-account unit balances, separate for each currency.
    Balances {
        ledger: PathBuf,
        #[arg(long)]
        account: Option<String>,
    },
    /// Validate a standalone UTF-8 ledger supplied on stdin. Includes are disabled.
    Validate,
    /// Measure uncached loads, cached loads, and unchanged polls; aggregate output only.
    Benchmark {
        ledger: PathBuf,
        #[arg(long,default_value_t=7,value_parser=clap::value_parser!(u32).range(1..=100))]
        iterations: u32,
    },
    /// Print the agent protocol JSON schema and capabilities.
    Capabilities,
    /// Serve a live browser and JSON API, loopback by default.
    Serve {
        ledger: PathBuf,
        #[arg(long, default_value = "127.0.0.1:3000")]
        bind: SocketAddr,
        #[arg(long,default_value_t=500,value_parser=clap::value_parser!(u64).range(100..))]
        poll_ms: u64,
        /// Additional accepted HTTP hostnames or IP addresses, without ports. Repeatable.
        #[arg(long = "allow-host")]
        allowed_hosts: Vec<String>,
        /// Existing directory for document uploads; disabled unless configured.
        #[arg(long)]
        upload_dir: Option<PathBuf>,
    },
    /// Serve one JSON request/response per stdin/stdout line; reload before each request.
    Agent { ledger: PathBuf },
}
fn print(value: impl serde::Serialize) -> Result<(), Box<dyn std::error::Error>> {
    let stdout = io::stdout().lock();
    let mut out = BufWriter::with_capacity(64 * 1024, stdout);
    serde_json::to_writer(&mut out, &value)?;
    writeln!(&mut out)?;
    out.flush()?;
    Ok(())
}
fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!("pinto: {e}");
            ExitCode::from(2)
        }
    }
}
fn run(cli: Cli) -> Result<u8, Box<dyn std::error::Error>> {
    match cli.command {
        Command::Capabilities => print(api::capabilities())?,
        Command::Benchmark { ledger, iterations } => {
            let warm = loader::load(&ledger);
            std::hint::black_box(&warm);
            let mut loads = vec![];
            let mut reads = vec![];
            let mut evaluations = vec![];
            let mut input_stable = true;
            for _ in 0..iterations {
                let start = std::time::Instant::now();
                let loaded = loader::read(&ledger);
                reads.push(start.elapsed().as_secs_f64() * 1000.0);
                let accounting_start = std::time::Instant::now();
                let s = engine::evaluate(loaded.parsed, loaded.files, loaded.revision);
                evaluations.push(accounting_start.elapsed().as_secs_f64() * 1000.0);
                loads.push(start.elapsed().as_secs_f64() * 1000.0);
                input_stable &= s.revision == warm.revision;
                std::hint::black_box(s);
            }
            let mut cache = loader::Cache::default();
            input_stable &= cache.read(&ledger).revision == warm.revision;
            let mut polls = vec![];
            let mut cached_loads = vec![];
            for _ in 0..iterations {
                let start = std::time::Instant::now();
                let changed = cache.read_if_changed(&ledger, &warm.revision);
                polls.push(start.elapsed().as_secs_f64() * 1000.0);
                input_stable &= changed.is_none();
                let start = std::time::Instant::now();
                let loaded = cache.read(&ledger);
                input_stable &= loaded.revision == warm.revision;
                let snapshot = engine::evaluate(loaded.parsed, loaded.files, loaded.revision);
                cached_loads.push(start.elapsed().as_secs_f64() * 1000.0);
                std::hint::black_box(snapshot);
            }
            let mut sorted = loads.clone();
            sorted.sort_by(f64::total_cmp);
            let median = if sorted.len() % 2 == 0 {
                (sorted[sorted.len() / 2 - 1] + sorted[sorted.len() / 2]) / 2.0
            } else {
                sorted[sorted.len() / 2]
            };
            print(
                json!({"runs":iterations,"median_ms":median,"min_ms":sorted[0],"max_ms":sorted[sorted.len()-1],"samples_ms":loads,"read_parse_samples_ms":reads,"accounting_samples_ms":evaluations,"unchanged_poll_samples_ms":polls,"cached_load_samples_ms":cached_loads,"input_stable":input_stable,"valid":warm.valid,"entries":warm.entries.len(),"files":warm.files.len()}),
            )?;
        }
        Command::Check {
            ledger,
            json: as_json,
            summary_only,
        } => {
            let snapshot = loader::load(ledger);
            if summary_only {
                print(api::aggregate_check(&snapshot))?;
            } else if as_json {
                print(
                    json!({"schema_version":1,"valid":snapshot.valid,"revision":snapshot.revision,"diagnostics":snapshot.diagnostics}),
                )?;
            } else {
                for d in &snapshot.diagnostics {
                    eprintln!(
                        "{}:{}:{}: {:?} [{}] {}",
                        d.source.file,
                        d.source.line,
                        d.source.column,
                        d.severity,
                        d.code,
                        d.message
                    );
                }
                println!(
                    "{}: {} entries, {} files, {} errors",
                    if snapshot.valid { "Valid" } else { "Invalid" },
                    snapshot.entries.len(),
                    snapshot.files.len(),
                    snapshot.error_count()
                );
            }
            return Ok(u8::from(!snapshot.valid));
        }
        Command::Export { ledger } => print(loader::load(ledger))?,
        Command::Entries { ledger, filter } => {
            let snapshot = loader::load(ledger);
            print(api::entries(&snapshot, &filter)?)?;
        }
        Command::Balances { ledger, account } => {
            let snapshot = loader::load(ledger);
            print(
                json!({"schema_version":1,"valid":snapshot.valid,"revision":snapshot.revision,"balances":api::balances(&snapshot,account.as_deref())}),
            )?;
        }
        Command::Validate => {
            let mut text = String::new();
            io::stdin()
                .take(1024 * 1024 + 1)
                .read_to_string(&mut text)?;
            if text.len() > 1024 * 1024 {
                return Err("Input exceeds 1 MiB".into());
            }
            let snapshot = loader::from_text(&text);
            let code = u8::from(!snapshot.valid);
            print(snapshot)?;
            return Ok(code);
        }
        Command::Serve {
            ledger,
            bind,
            poll_ms,
            allowed_hosts,
            upload_dir,
        } => {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?;
            runtime.block_on(web::serve(
                ledger,
                bind,
                Duration::from_millis(poll_ms),
                allowed_hosts,
                upload_dir,
            ))?;
        }
        Command::Agent { ledger } => {
            let mut input = io::stdin().lock();
            let mut out = BufWriter::with_capacity(64 * 1024, io::stdout().lock());
            let mut line = String::new();
            let mut cache = loader::Cache::default();
            let mut snapshot: Option<pinto::model::Snapshot> = None;
            loop {
                line.clear();
                let count = (&mut input)
                    .take(2 * 1024 * 1024 + 1)
                    .read_line(&mut line)?;
                if count == 0 {
                    break;
                }
                if line.len() > 2 * 1024 * 1024 {
                    return Err("Agent request exceeds 2 MiB".into());
                }
                match serde_json::from_str::<api::Request>(&line) {
                    Ok(request) => {
                        let revision = snapshot.as_ref().map(|s| s.revision.as_str()).unwrap_or("");
                        if let Some(loaded) = cache.read_if_changed(&ledger, revision) {
                            snapshot = Some(engine::evaluate(
                                loaded.parsed,
                                loaded.files,
                                loaded.revision,
                            ));
                        }
                        api::write_response(
                            snapshot.as_ref().expect("initial snapshot loaded"),
                            request,
                            &mut out,
                        )?;
                    }
                    Err(e) => {
                        serde_json::to_writer(
                            &mut out,
                            &json!({"schema_version":1,"id":null,"ok":false,"error":{"code":"request.parse","message":e.to_string()}}),
                        )?;
                    }
                }
                writeln!(&mut out)?;
                out.flush()?;
            }
        }
    }
    Ok(0)
}
