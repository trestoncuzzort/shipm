use std::panic;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use anyhow::Result;
use clap::{Args, Parser, Subcommand};

use shipm::check::{self, Options};
use shipm::comment;
use shipm::eval;
use shipm::harness::Bounds;
use shipm::mcp;
use shipm::outdir::OutDir;
use shipm::report;
use shipm::text::{log_line, log_lines};

/// What `check` leaves in its `--out` folder.
const RECEIPT: &str = "receipt.json";
const REPORT: &str = "report.md";
const HARNESSES: &str = "harness";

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
    /// Run `check` on cases whose right answer is known (merged commits and
    /// labelled pairs of files) and compare each outcome with it. Clones each
    /// commit's repository and runs its build commands, with the network.
    Eval(EvalArgs),
    /// Post what a finished check found as one comment on its pull request.
    /// For a workflow that runs on `workflow_run`: it reads the receipt the
    /// check uploaded as untrusted data, and reaches GitHub through `gh`. On
    /// `pull_request_target` it only replaces a comment about older commits.
    Comment(CommentArgs),
    /// Offer `check` to coding agents: a Model Context Protocol server on
    /// standard input and output, started by the agent's client.
    Mcp,
}

#[derive(Args)]
struct CommentArgs {
    /// The event, as GitHub wrote it ($GITHUB_EVENT_PATH).
    #[arg(long)]
    event: PathBuf,
    /// The workflow whose runs hold receipts, as its path in the repository.
    #[arg(long, default_value = comment::WORKFLOW)]
    workflow: String,
}

#[derive(Args)]
#[command(args_conflicts_with_subcommands = true)]
struct EvalArgs {
    #[command(subcommand)]
    command: Option<EvalCommand>,
    #[command(flatten)]
    run: EvalRunArgs,
}

#[derive(Subcommand)]
enum EvalCommand {
    /// Put the results of a run's shards together: one folder per shard in SHARDS.
    Merge {
        shards: PathBuf,
        /// Where the whole run's results.json, summary.md and receipts go.
        #[arg(long, default_value = "eval-out")]
        out: PathBuf,
    },
    /// Write the results block of each page, and results.md beside the
    /// results file, from the results file.
    Readme {
        #[arg(default_value = "evals/README.md")]
        pages: Vec<PathBuf>,
        #[arg(long, default_value = "evals/results.json")]
        results: PathBuf,
    },
    /// Print the Ubuntu packages the cases' builds need, one per line.
    Packages(CaseArgs),
}

/// Which cases.
#[derive(Args)]
struct CaseArgs {
    /// The folder of cases: one folder per set, or one set.
    #[arg(default_value = "evals/cases")]
    cases: PathBuf,
    /// Only this set (may be given more than once).
    #[arg(long = "set")]
    sets: Vec<String>,
    /// Only part K of N, counted from 1.
    #[arg(long, value_name = "K/N", default_value_t = eval::Shard::WHOLE)]
    shard: eval::Shard,
}

#[derive(Args)]
struct EvalRunArgs {
    #[command(flatten)]
    which: CaseArgs,
    /// Where results.json, summary.md and each case's receipt and report go.
    #[arg(long, default_value = "eval-out")]
    out: PathBuf,
    /// Seconds each function's comparison may take after preprocessing.
    #[arg(long, default_value_t = 600)]
    time_cap: u64,
    /// Seconds for each case's check.
    #[arg(long, default_value_t = 1800)]
    run_cap: u64,
    /// Seconds for each clone and each build command.
    #[arg(long, default_value_t = 900)]
    build_cap: u64,
    /// Check each case twice and compare the receipts byte for byte.
    #[arg(long)]
    twice: bool,
    /// shipm's commit, for the results file (a full SHA).
    #[arg(long)]
    commit: Option<String>,
    /// The page of this run, for the results file.
    #[arg(long)]
    run_url: Option<String>,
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
    let results = match &args.command {
        Some(EvalCommand::Merge { shards, out }) => eval::merge_dir(shards, out)?,
        Some(EvalCommand::Readme { pages, results }) => return eval::write_pages(results, pages),
        Some(EvalCommand::Packages(which)) => {
            let cases = which.shard.take(eval::load_cases(&which.cases, &which.sets)?);
            for package in eval::packages(&cases) {
                println!("{package}");
            }
            return Ok(());
        }
        None => {
            let run = &args.run;
            let opts = eval::EvalOptions {
                cases_dir: run.which.cases.clone(),
                sets: run.which.sets.clone(),
                shard: run.which.shard,
                out: run.out.clone(),
                time_cap: Duration::from_secs(run.time_cap),
                run_cap: Duration::from_secs(run.run_cap),
                build_cap: Duration::from_secs(run.build_cap),
                twice: run.twice,
                commit: run.commit.clone(),
                run_url: run.run_url.clone(),
            };
            eval::run(&opts, &mut |line| eprintln!("{line}"))?
        }
    };
    println!("{}", eval::headline(&results));
    Ok(())
}

fn run_check(args: &CheckArgs) -> Result<u8> {
    // Before the check too: it can take minutes.
    let out = OutDir::beside(&args.out, &args.repo)?;
    for name in [RECEIPT, REPORT, HARNESSES] {
        out.check(name)?;
    }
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
    let harnesses: Vec<_> =
        checked.harnesses.iter().map(|(f, text)| (f, Path::new(HARNESSES).join(f.harness_file()), text)).collect();
    // All of them before the first is written: a refusal leaves no receipt.
    for (_, file, _) in &harnesses {
        out.check(file)?;
    }
    out.write(RECEIPT, checked.receipt.to_json())?;
    out.write(REPORT, &report)?;
    for (f, file, text) in harnesses {
        // Named after a file and a function of the pull request, which can
        // be longer than a file name may be; the results are written by now.
        if let Err(e) = out.write(file, text) {
            eprintln!("{}", log_line(&format!("shipm: the harness of {} was not written: {e:#}", f.name)));
        }
    }
    println!("{}", report.lines().next().unwrap_or_default());
    Ok(if args.fail_on_change && checked.receipt.has_change() { 3 } else { 0 })
}
