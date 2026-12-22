//! The system calls refused inside the sandbox: those that reach something
//! no namespace holds back. bubblewrap loads this filter into every process
//! there, its own first one included, and the kernel asks it before each
//! call.

use anyhow::{bail, Result};

/// Refused whatever the arguments. The numbers are x86-64's.
const REFUSED: &[(&str, u32)] = &[
    // The kernel's keyrings: the caller's keys could be read and removed.
    ("add_key", 248),
    ("request_key", 249),
    ("keyctl", 250),
    // Opens sockets, among much else, without the calls looked at below.
    ("io_uring_setup", 425),
    ("io_uring_enter", 426),
    ("io_uring_register", 427),
    // A watch on a folder the sandbox shares with the machine (/usr/bin)
    // tells which files every other process opens there.
    ("inotify_init", 253),
    ("inotify_init1", 294),
    ("fanotify_init", 300),
    // About the whole machine, or into its kernel. Ubuntu's settings refuse
    // these already; another machine's may not.
    ("syslog", 103),
    ("perf_event_open", 298),
    ("bpf", 321),
    ("open_by_handle_at", 304),
];

const SOCKET: u32 = 41;
const SOCKETPAIR: u32 = 53;

const AF_UNIX: u32 = 1;
const AF_INET: u32 = 2;
const AF_INET6: u32 = 10;
const AF_NETLINK: u32 = 16;
const STREAM: u32 = 1;
const DGRAM: u32 = 2;
const RAW: u32 = 3;
const SEQPACKET: u32 = 5;
const TCP: u32 = 6;
const UDP: u32 = 17;

/// The only sockets there are: family, type and protocol, where protocol 0
/// is the family's usual one (for netlink, the routes and addresses of the
/// sandbox's own network). A network namespace holds these back. It does not
/// hold back AF_VSOCK or AF_ALG, and asking for a rare family or protocol
/// makes the kernel load the module for it.
const SOCKETS: &[(u32, u32, u32)] = &[
    (AF_UNIX, STREAM, 0),
    (AF_UNIX, DGRAM, 0),
    (AF_UNIX, SEQPACKET, 0),
    (AF_INET, STREAM, 0),
    (AF_INET, STREAM, TCP),
    (AF_INET, DGRAM, 0),
    (AF_INET, DGRAM, UDP),
    (AF_INET6, STREAM, 0),
    (AF_INET6, STREAM, TCP),
    (AF_INET6, DGRAM, 0),
    (AF_INET6, DGRAM, UDP),
    (AF_NETLINK, RAW, 0),
    (AF_NETLINK, DGRAM, 0),
];

/// The bits of a socket's type that are the type; the others are flags.
const TYPE_MASK: u32 = 0xf;

/// AUDIT_ARCH_X86_64. A 32-bit call has another value, and other numbers.
const X86_64: u32 = 0xc000_003e;
/// Set in the number of every x32 call, whose architecture is X86_64 too.
const X32: u32 = 0x4000_0000;

// Where `struct seccomp_data` holds what a call was given. The kernel reads
// a socket's three arguments as `int`, so their lower halves are all of them.
const NUMBER: u32 = 0;
const ARCH: u32 = 4;
const FAMILY: u32 = 16;
const TYPE: u32 = 24;
const PROTOCOL: u32 = 32;

/// One instruction of the kernel's filter machine (`struct sock_filter`):
/// what to do, how many instructions to skip when a comparison holds and
/// when it does not, and a value.
type Step = (u16, u8, u8, u32);

const fn load(offset: u32) -> Step {
    (0x20, 0, 0, offset)
}

const fn and(mask: u32) -> Step {
    (0x54, 0, 0, mask)
}

const fn skip_unless_equal(value: u32, steps: u8) -> Step {
    (0x15, 0, steps, value)
}

const fn skip_if_equal(value: u32, steps: u8) -> Step {
    (0x15, steps, 0, value)
}

const fn skip_if_below(value: u32, steps: u8) -> Step {
    (0x35, 0, steps, value)
}

const ALLOW: Step = (0x06, 0, 0, 0x7fff_0000);

/// The call is not made, and fails with EPERM. A kernel without the call or
/// the kind of socket gives another error, so a test can tell the two apart.
const REFUSE: Step = (0x06, 0, 0, 0x0005_0000 | 1);

/// The filter as `bwrap --seccomp` reads it. There is none for a processor
/// other than x86-64, and then there is no sandbox.
pub fn filter() -> Result<Vec<u8>> {
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        bail!("shipm's sandbox needs Linux on x86-64: it has no system call filter for this machine");
    }
    let mut steps = vec![load(ARCH), skip_if_equal(X86_64, 1), REFUSE];
    steps.extend([load(NUMBER), skip_if_below(X32, 1), REFUSE]);
    for (_, number) in REFUSED {
        steps.extend([skip_unless_equal(*number, 1), REFUSE]);
    }
    steps.extend([skip_if_equal(SOCKET, 2), skip_if_equal(SOCKETPAIR, 1), ALLOW]);
    for &(family, kind, protocol) in SOCKETS {
        steps.extend([load(FAMILY), skip_unless_equal(family, 6)]);
        steps.extend([load(TYPE), and(TYPE_MASK), skip_unless_equal(kind, 3)]);
        steps.extend([load(PROTOCOL), skip_unless_equal(protocol, 1), ALLOW]);
    }
    steps.push(REFUSE);

    let mut bytes = Vec::with_capacity(steps.len() * 8);
    for (code, yes, no, value) in steps {
        bytes.extend(code.to_ne_bytes());
        bytes.extend([yes, no]);
        bytes.extend(value.to_ne_bytes());
    }
    Ok(bytes)
}
