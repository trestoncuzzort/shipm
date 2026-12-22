use std::fs;
use std::panic;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use anyhow::Result;
use clap::{Args, Parser, Subcommand};

use shipm::check::{self, Options};
use shipm::comment;
use shipm::eval;
use shipm::harness::Bounds;
use shipm::mcp;
use shipm::report;
use shipm::text::{log_line, log_lines};

#[derive(Parser)]
#[command(
    name = "shipm",
    version,
    about = "Shows what a change does to a C program's behaviour, function by function."
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Compare the old and new version of every C function changed between two commits.
    Check(CheckArgs),
    /// Run `check` on real merged fixes (one TOML file per fix) and compare
    /// each outcome with what the fix is known to change. Clones each
    /// repository and runs its build commands, with the network.
    Eval(EvalArgs),
    /// Post what a finished check found as one comment on its pull request.
    /// For a workflow that runs on `workflow_run`: it reads the receipt the
    /// check uploaded as untrusted data, and reaches GitHub through `gh`.
    Comment(CommentArgs),
    /// Offer `check` to coding agents: a Model Context Protocol server on
    /// standard input and output, started by the agent's client.
    Mcp,
}

#[derive(Args)]
struct CommentArgs {
    /// The `workflow_run` event, as GitHub wrote it ($GITHUB_EVENT_PATH).
    #[arg(long)]
    event: PathBuf,
    /// The workflow whose runs hold receipts, as its path in the repository.
    #[arg(long, default_value = comment::WORKFLOW)]
    workflow: String,
}

#[derive(Args)]
struct EvalArgs {
    /// The folder of case files.
    #[arg(default_value = "evals/cases")]
    cases: PathBuf,
    /// Where results.json, summary.md and each case's receipt and report go.
    #[arg(long, default_value = "eval-out")]
    out: PathBuf,
    /// Seconds each function's comparison may take after preprocessing.
    #[arg(long, default_value_t = 600)]
    time_cap: u64,
    /// Seconds for each case's check.
    #[arg(long, default_value_t = 1800)]
    run_cap: u64,
}

#[derive(Args)]
struct CheckArgs {
    /// The commits to compare, as BASE..HEAD.
    range: String,
    /// The repository.
    #[arg(long, default_value = ".")]
    repo: PathBuf,
    /// A compile_commands.json with each file's flags.
    #[arg(long)]
    compile_commands: Option<PathBuf>,
    /// Flags for every file, after those from compile_commands.json.
    #[arg(long, allow_hyphen_values = true)]
    cflags: Option<String>,
    /// The compiler that preprocesses and builds the replay (gcc's dialect).
    #[arg(long)]
    cc: Option<PathBuf>,
    /// Loop unwinding bound.
    #[arg(long, default_value_t = Bounds::default().unwind)]
    unwind: u32,
    /// Elements behind each pointer parameter.
    #[arg(long, default_value_t = Bounds::default().buf_len)]
    buf_len: u32,
    /// Answers per outside function per version.
    #[arg(long, default_value_t = Bounds::default().max_calls)]
    max_calls: u32,
    /// Seconds one function's comparison may take after preprocessing:
    /// linking, model checking and replays together.
    #[arg(long, default_value_t = 120)]
    time_cap: u64,
    /// Seconds for the whole run; functions not started by then are unknown.
    #[arg(long, default_value_t = 600)]
    run_cap: u64,
    /// Where receipt.json, report.md and the harnesses go.
    #[arg(long, default_value = "out")]
    out: PathBuf,
    /// Exit with 3 when a function changed or newly crashes.
    #[arg(long)]
    fail_on_change: bool,
}

fn main() -> ExitCode {
    // A panic's message can quote the code under check.
    panic::set_hook(Box::new(|info| eprintln!("{}", log_lines(&format!("shipm: {info}")))));
    let cli = Cli::parse();
    match cli.command {
        Commands::Check(args) => match run_check(&args) {
            Ok(code) => ExitCode::from(code),
            Err(e) => {
                eprintln!("{}", log_lines(&format!("shipm: {e:#}")));
                ExitCode::from(2)
            }
        },
        Commands::Comment(args) => ExitCode::from(comment::run(&args.event, &args.workflow)),
        Commands::Eval(args) => match run_eval(&args) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("{}", log_lines(&format!("shipm: {e:#}")));
                ExitCode::from(2)
            }
        },
        Commands::Mcp => match mcp::run() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("shipm: {e:#}");
                ExitCode::from(2)
            }
        },
    }
}

fn run_eval(args: &EvalArgs) -> Result<()> {
    let opts = eval::EvalOptions {
        cases_dir: args.cases.clone(),
        out: args.out.clone(),
        time_cap: Duration::from_secs(args.time_cap),
        run_cap: Duration::from_secs(args.run_cap),
    };
    let results = eval::run(&opts, &mut |line| eprintln!("{line}"))?;
    println!("{}", eval::summary(&results).lines().next().unwrap_or_default());
    Ok(())
}

fn run_check(args: &CheckArgs) -> Result<u8> {
    let opts = Options {
        repo: args.repo.clone(),
        range: args.range.clone(),
        compile_commands: args.compile_commands.clone(),
        cflags: args.cflags.clone(),
        cc: args.cc.clone(),
        bounds: Bounds { unwind: args.unwind, buf_len: args.buf_len, max_calls: args.max_calls },
        time_cap: Duration::from_secs(args.time_cap),
        run_cap: Duration::from_secs(args.run_cap),
        only: None,
    };
    let checked = check::check(&opts, &mut |line| eprintln!("{line}"))?;
    let report = report::markdown(&checked.receipt);
    fs::create_dir_all(args.out.join("harness"))?;
    fs::write(args.out.join("receipt.json"), checked.receipt.to_json())?;
    fs::write(args.out.join("report.md"), &report)?;
    for (f, text) in &checked.harnesses {
        // Named after a file and a function of the pull request, which can
        // be longer than a file name may be; the results are written by now.
        let file = args.out.join("harness").join(f.harness_file());
        let dir = file.parent().unwrap_or(&args.out);
        if let Err(e) = fs::create_dir_all(dir).and_then(|()| fs::write(&file, text)) {
            eprintln!("{}", log_line(&format!("shipm: the harness of {} was not written: {e}", f.name)));
        }
    }
    println!("{}", report.lines().next().unwrap_or_default());
    Ok(if args.fail_on_change && checked.receipt.has_change() { 3 } else { 0 })
}
