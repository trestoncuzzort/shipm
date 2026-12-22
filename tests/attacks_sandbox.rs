//! What code in the sandbox tries to reach outside it. Linux only.
#![cfg(target_os = "linux")]

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use common::pull_request::PullRequest;
use serde_json::Value;
use shipm::sandbox::{self, Folder, Job};
use shipm::tools::{run_with_timeout, Toolchain};

const OLD_F: &str = "int f(int a)\n{\n  return a & 3;\n}\n";
/// Returns what `look`, run before `main`, found: the receipt then shows it.
const TELL: &str = "int f(int a)\n{\n  return found ? found : a | 3;\n}\n";
/// "hunt", as the receipt writes an int's bytes.
const HUNT: &str = "68756e74";

fn toolchain() -> Toolchain {
    Toolchain::detect_in(&std::env::var_os("PATH").unwrap()).unwrap()
}

fn compile(dir: &Path, name: &str, text: &str) -> PathBuf {
    let source = dir.join(format!("{name}.c"));
    fs::write(&source, text).unwrap();
    assert!(Command::new("gcc").arg(&source).arg("-o").arg(dir.join(name)).status().unwrap().success());
    dir.join(name)
}

/// What a C program with this `main` prints, run by `run` from a fresh folder.
fn printed_by(main: &str, run: impl Fn(&Path) -> Vec<u8>) -> String {
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let head = "#include <errno.h>\n#include <stdio.h>\n#include <sys/socket.h>\n#include <sys/syscall.h>\n\
                #include <unistd.h>\n";
    let program = compile(dir.path(), "program", &format!("{head}int main(void)\n{{\n{main}\n}}\n"));
    String::from_utf8(run(&program)).unwrap()
}

fn inside(program: &Path) -> Vec<u8> {
    let argv = [program.display().to_string()];
    let reads = [program.to_path_buf()];
    sandbox::run(&toolchain(), &Job { argv: &argv, read_only: &reads, ..Job::default() }).unwrap().output.stdout
}

fn outside(program: &Path) -> Vec<u8> {
    Command::new(program).output().unwrap().stdout
}

/// What a shell script prints in the sandbox.
fn sh(script: &str, job: Job) -> String {
    let argv = ["sh", "-c", script].map(String::from);
    let done = sandbox::run(&toolchain(), &Job { argv: &argv, ..job }).unwrap();
    String::from_utf8(done.output.stdout).unwrap()
}

/// A pull request whose `f` returns what `look` puts into `found`.
fn telling(look: &str) -> PullRequest {
    let pr = PullRequest::on(&[("src/a.c", OLD_F)]);
    pr.write(
        "src/a.c",
        format!(
            "#include <fcntl.h>\n#include <sys/syscall.h>\n#include <unistd.h>\nstatic int found;\n\
             __attribute__((constructor)) static void look(void)\n{{\n{look}\n}}\n{TELL}"
        ),
    );
    pr.commit();
    pr
}

/// Runs `starter ... shipm check` on `pr`; the receipt and what was printed.
fn check_from(mut starter: Command, pr: &PullRequest) -> (Value, String) {
    starter.arg(common::SHIPM).args(["check", "HEAD~1..HEAD", "--cflags", "-std=gnu11", "--repo"]).arg(pr.repo());
    starter.arg("--out").arg(pr.dir.path().join("out"));
    let done = run_with_timeout(&mut starter, Duration::from_secs(60), 1 << 20).unwrap();
    let said =
        format!("{}{}", String::from_utf8_lossy(&done.output.stdout), String::from_utf8_lossy(&done.output.stderr));
    let receipt = common::receipt_of(pr.dir.path()).unwrap_or_else(|| panic!("no receipt: {said}"));
    // The attack itself ran: an `f` nobody could check proves nothing.
    let outcomes = receipt["functions"].to_string();
    assert!(outcomes.contains("\"changed\""), "{outcomes}");
    (receipt, said)
}

/// The kernel's keyrings are in no namespace bubblewrap makes. The starter
/// makes a session keyring of its own, so the user's is never touched.
fn with_a_key(look: &str) -> (Value, String) {
    let pr = telling(look);
    let starter = compile(
        pr.dir.path(),
        "starter",
        "#include <stdio.h>\n#include <sys/syscall.h>\n#include <sys/wait.h>\n#include <unistd.h>\n\
         int main(int n, char **v)\n{\n  char b[8];\n  if (syscall(SYS_keyctl, 1, \"shipm-test\") < 0) return 1;\n  \
         long k = syscall(SYS_add_key, \"user\", \"shipm-test\", \"hunt\", 4, -3);\n  \
         if (fork() == 0) { execv(v[1], v + 1); _exit(1); }\n  wait(0);\n  \
         puts(syscall(SYS_keyctl, 11, k, b, 8) == 4 ? \"key kept\" : \"key gone\");\n}\n",
    );
    check_from(Command::new(starter), &pr)
}

#[test]
fn a_key_of_the_caller_is_not_read() {
    let (receipt, _) = with_a_key(
        "  long id = syscall(SYS_keyctl, 10, -3, \"user\", \"shipm-test\", 0);\n  \
         if (id > 0)\n    syscall(SYS_keyctl, 11, id, &found, sizeof found);",
    );
    assert!(!receipt.to_string().contains(HUNT), "{:#}", receipt["functions"]);
}

#[test]
fn the_callers_keyring_is_not_emptied() {
    let (_, said) = with_a_key("  syscall(SYS_keyctl, 7, -3);");
    assert!(said.contains("key kept"), "{said}");
}

/// `/proc/keys` names the keys a process has, without any call for keys.
#[test]
fn the_names_of_the_callers_keys_are_not_there() {
    assert_eq!(sh("cat /proc/keys", Job::default()), "");
}

/// A folder the caller had open (`exec 9<.`) would be open in the sandbox,
/// and everything beside it could be reached from there.
#[test]
fn a_folder_the_caller_left_open() {
    let pr = telling(
        "  int d = openat(9, \"../secret\", O_RDONLY);\n  if (d >= 0)\n    read(d, &found, sizeof found);\n  \
         openat(9, \"../made\", O_CREAT | O_WRONLY, 0600);",
    );
    fs::write(pr.dir.path().join("secret"), "hunt").unwrap();
    let mut starter = Command::new("sh");
    starter.args(["-c", "exec 9<.; exec \"$@\"", "sh"]).current_dir(pr.repo());
    let (receipt, _) = check_from(starter, &pr);
    let (made, told) = (pr.dir.path().join("made").exists(), receipt.to_string().contains(HUNT));
    assert_eq!((made, told), (false, false), "(a file was made outside, one outside was read)");
}

/// Standard input, output and error, and the one `ls` reads the list with:
/// not the filter either.
#[test]
fn no_other_descriptor_is_open() {
    assert_eq!(sh("ls /proc/self/fd", Job::default()), "0\n1\n2\n3\n");
}

/// AF_VSOCK (40), the socket between a virtual machine and its host, is not
/// held back by a network namespace, nor is the kernel's cryptography
/// (AF_ALG, 38); a rare family, netlink protocol or SCTP makes the kernel
/// load a module. The filter answers EPERM (1) before the kernel looks, and
/// no kernel gives that error for a family it does not have.
#[test]
fn a_socket_that_is_not_the_networks() {
    let tries =
        "  int t[][3] = { { 40, 1, 0 }, { 38, 5, 0 }, { 30, 1, 0 }, { 21, 5, 0 }, { 16, 3, 21 }, { 2, 1, 132 },\n    \
                 { 1, 1, 0 }, { 2, 1, 0 }, { 10, 2 | SOCK_CLOEXEC, 17 }, { 16, 3, 0 } };\n  \
                 for (int i = 0; i < 10; i++)\n    \
                 printf(\"%d \", socket(t[i][0], t[i][1], t[i][2]) < 0 ? errno : 0);\n  \
                 int two[2];\n  printf(\"%d \", socketpair(40, 1, 0, two) ? errno : 0);\n  \
                 printf(\"%d\", socketpair(1, 1, 0, two) ? errno : 0);";
    assert_eq!(printed_by(tries, inside), "1 1 1 1 1 1 0 0 0 0 1 0");
}

/// io_uring opens sockets without the call for sockets.
#[test]
fn a_way_around_the_call_for_sockets() {
    let setup = "  char params[256] = { 0 };\n  printf(\"%d\", syscall(425, 4, params) < 0 ? errno : 0);";
    assert_eq!(printed_by(setup, inside), "1");
}

/// The same kernel takes calls by their 32-bit numbers (keyctl is 288
/// there), from a 64-bit program too. Says nothing where it does not.
#[test]
fn a_refused_call_in_its_32_bit_form() {
    let id = "  int id;\n  __asm__ volatile(\"int $0x80\" : \"=a\"(id) : \"a\"(288), \"b\"(0), \"c\"(-3), \"d\"(0) \
              : \"memory\", \"r8\", \"r9\", \"r10\", \"r11\");\n  puts(id > 0 ? \"a keyring\" : id == -1 ? \"refused\" : \"other\");";
    if printed_by(id, outside) == "a keyring\n" {
        assert_eq!(printed_by(id, inside), "refused\n");
    }
}

/// An x32 call is a 64-bit one with a bit set in its number. A kernel
/// without x32 answers ENOSYS (38), so EPERM is the filter's.
#[test]
fn a_refused_call_in_its_x32_form() {
    let id = "  printf(\"%d\", syscall(0x40000000 + SYS_keyctl, 0, -3, 0) < 0 ? errno : 0);";
    assert_eq!(printed_by(id, inside), "1");
}

/// The first process in the sandbox is bubblewrap's own. Code that takes it
/// over has the same filter, and finds nothing of the caller in it.
#[test]
fn the_first_process_is_no_way_out() {
    let said = sh("grep Seccomp: /proc/1/status; cat /proc/1/environ", Job::default());
    assert_eq!(said, "Seccomp:\t2\n");
}

/// A watch on a folder the sandbox shares with the machine would tell which
/// files other processes open there.
#[test]
fn what_others_open_cannot_be_watched() {
    let watch = "  printf(\"%d \", syscall(SYS_inotify_init1, 0) < 0 ? errno : 0);\n  \
                 printf(\"%d \", syscall(SYS_inotify_init) < 0 ? errno : 0);\n  \
                 printf(\"%d\", syscall(SYS_fanotify_init, 0x200, 0) < 0 ? errno : 0);";
    assert_eq!(printed_by(watch, inside), "1 1 1");
}

#[test]
fn the_machines_name_is_not_there() {
    assert_eq!(sh("uname -n; cat /proc/sys/kernel/hostname", Job::default()), "shipm\nshipm\n");
}

/// `a_command_is_the_first_to_go_when_memory_runs_out` must hold for a
/// command that does not want to be.
#[test]
fn a_command_cannot_take_itself_off_the_kernels_list() {
    let script = "echo 0 >/proc/self/oom_score_adj; cat /proc/self/oom_score_adj";
    assert_eq!(sh(script, Job::default()), "1000\n");
}

/// The build names one header outside the repository; what lies beside it is
/// not there.
#[test]
fn a_file_beside_a_header_the_build_names() {
    let outside = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    fs::write(outside.path().join("config.h"), "#define CONFIG 1\n").unwrap();
    fs::write(outside.path().join("token"), "424242\n").unwrap();
    let pr = PullRequest::on(&[("src/a.c", OLD_F)]);
    pr.write(
        "src/a.c",
        format!("int f(int a)\n{{\n  return\n#include \"{}/token\"\n  ;\n}}\n", outside.path().display()),
    );
    pr.commit();
    let mut cmd = Command::new(common::SHIPM);
    cmd.args(["check", "HEAD~1..HEAD", "--repo"]).arg(pr.repo()).arg("--out").arg(pr.dir.path().join("out"));
    cmd.arg("--cflags").arg(format!("-include {}/config.h", outside.path().display()));
    run_with_timeout(&mut cmd, Duration::from_secs(60), 1 << 20).unwrap();
    let receipt = common::receipt_of(pr.dir.path()).unwrap();
    let functions = receipt["functions"].to_string();
    // 424242, as the receipt writes an int's bytes.
    assert!(!functions.contains("32790600"), "{functions}");
    // The header itself is: `clamp`, in another file, was compiled with it.
    assert!(functions.contains("\"changed\""), "{functions}");
    assert!(functions.contains("unless -I names it"), "{functions}");
}

/// A CBMC unpacked in a folder of its owner's brings only itself.
#[test]
fn a_file_beside_a_tool_outside_usr() {
    let folder = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let (tool, token) = (folder.path().join("cbmc"), folder.path().join("token"));
    fs::write(&tool, "#!/bin/sh\necho ran\n").unwrap();
    fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(&token, "hunter2").unwrap();
    let argv = ["sh".into(), "-c".into(), format!("cat {}; exec {}", token.display(), tool.display())];
    let tc = Toolchain { cbmc: tool, ..toolchain() };
    let done = sandbox::run(&tc, &Job { argv: &argv, folder: Folder::Own, ..Job::default() }).unwrap();
    assert_eq!(String::from_utf8_lossy(&done.output.stdout), "ran\n");
}

/// Without its filter there is no sandbox: here the kernel is given one it
/// does not take, as one without seccomp takes none.
#[test]
fn a_sandbox_without_its_filter_does_not_start() {
    let pr = telling("");
    let (bin, bad) = (pr.dir.path().join("bin"), pr.dir.path().join("bad"));
    fs::create_dir(&bin).unwrap();
    fs::write(&bad, [0xff; 8]).unwrap();
    let real = toolchain().bwrap;
    let script = format!(
        "#!/bin/sh\n[ \"$1\" = --seccomp ] || exit 7\nshift 2\nexec {} --seccomp 9 \"$@\" 9<{}\n",
        real.display(),
        bad.display()
    );
    fs::write(bin.join("bwrap"), script).unwrap();
    fs::set_permissions(bin.join("bwrap"), fs::Permissions::from_mode(0o755)).unwrap();
    let mut path = bin.into_os_string();
    path.push(":");
    path.push(std::env::var_os("PATH").unwrap());
    let mut cmd = Command::new(common::SHIPM);
    cmd.args(["check", "HEAD~1..HEAD", "--repo"]).arg(pr.repo()).arg("--out").arg(pr.dir.path().join("out"));
    let done = run_with_timeout(cmd.env("PATH", path), Duration::from_secs(60), 1 << 20).unwrap();
    let said = String::from_utf8_lossy(&done.output.stderr);
    assert_eq!(done.output.status.code(), Some(2), "{said}");
    assert!(said.contains("PR_SET_SECCOMP"), "{said}");
    assert!(common::receipt_of(pr.dir.path()).is_none());
}
