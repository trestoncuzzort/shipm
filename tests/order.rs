//! Which expressions depend on an order that C leaves open, asked of what
//! CBMC really lists for a file.

use std::fs;
use std::process::Command;

use shipm::audit::Order;

/// What is said about `f` in this code.
fn says(code: &str) -> Option<String> {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("a.c"), code).unwrap();
    let listed = Command::new("cbmc")
        .args(["--show-symbol-table", "--json-ui", "a.c"])
        .current_dir(dir.path())
        .output()
        .expect("cbmc not found on PATH");
    Order::read(&String::from_utf8_lossy(&listed.stdout)).unwrap().objection("f").unwrap()
}

/// What every snippet below can use.
const AROUND: &str = r#"
#include <ctype.h>
#include <errno.h>
#include <stdarg.h>
#include <stdlib.h>
#include <string.h>
struct in { int x[3]; int y; };
union un { int a; char b[4]; };
struct s { struct in i[2]; union un u; int n; int len; char *buf; char arr[4]; struct s *next; };
static int left, right; static int slot[4]; static struct s all;
int open_to_all;
int outside(int); int reads_text(const char *); int fills(int *); int apply(int (*)(void));
static int take(void) { left -= 5; return 5; }
static int deep(void) { return take() + 1; }
static int look(void) { return left; }
static int twice(int x) { return x * 2; }
static int ticket(void) { static int k; return ++k; }
static int again(int n) { return n > 0 ? again(n - 1) : take(); }
static int put(int *p) { *p = 7; return 1; }
static int peek(const int *p) { return *p; }
static int fail(void) { errno = 5; return -1; }
static int add(int a, int b) { return a + b; }
static int (*hook)(void) = take;
"#;

/// Says it of an `f` with this body.
fn body(code: &str) -> Option<String> {
    says(&format!(
        "{AROUND}\nint f(int x, int y, int *p, int *q, struct s *s, struct s *t, char *c, char *d)\n{{ {code} }}\n"
    ))
}

#[track_caller]
fn all_open(cases: &[(&str, &str)]) {
    let wrong = in_parallel(cases, |(code, names)| match body(code) {
        Some(why) if why.contains(names) => None,
        other => Some(format!("{code}\n    {other:?}, not one with {names:?}")),
    });
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[track_caller]
fn all_ordered(cases: &[&str]) {
    let wrong = in_parallel(cases, |code| body(code).map(|why| format!("{code}\n    {why}")));
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

fn in_parallel<T: Sync>(cases: &[T], ask: impl Fn(&T) -> Option<String> + Sync) -> Vec<String> {
    let mut wrong = Vec::new();
    for some in cases.chunks(8) {
        std::thread::scope(|scope| {
            let jobs: Vec<_> = some.iter().map(|case| scope.spawn(|| ask(case))).collect();
            wrong.extend(jobs.into_iter().filter_map(|j| j.join().unwrap()));
        });
    }
    wrong
}

#[test]
fn a_call_beside_what_it_changes_is_open() {
    all_open(&[
        ("return left - take();", "f uses left beside a call of take, which can change it"),
        ("return take() - left;", "left beside a call of take"),
        ("return left - deep();", "left beside a call of deep"),
        ("return left - again(x);", "left beside a call of again"),
        ("return -left * (char)take();", "left beside a call of take"),
        ("return left == take() + 5;", "left beside a call of take"),
        ("return left << take();", "left beside a call of take"),
        ("slot[left] = take(); return 0;", "left beside a call of take"),
        ("return slot[left] + take();", "left beside a call of take"),
        ("return (take)() + left;", "left beside a call of take"),
        ("return (*take)() + left;", "left beside a call of take"),
        ("return ((int (*)(void))take)() + left;", "left beside a call of take"),
        ("return ({ int z = take(); z; }) + left;", "left beside a call of take"),
        ("return (x ? take() : 0) + left;", "left beside a call of take"),
        ("return (x && take()) + left;", "left beside a call of take"),
        ("return (x ?: take()) + left;", "left beside a call of take"),
        ("return twice(take()) + left;", "left beside a call of take"),
        ("return left++ + look();", "f changes left beside a call of look, which can use it"),
        ("return (left = 3) + look();", "f changes left beside a call of look"),
    ]);
}

#[test]
fn compound_assignment_reads_its_left_side() {
    all_open(&[
        ("left += take(); return 0;", "left beside a call of take"),
        ("slot[1] = 0; left |= deep(); return 0;", "left beside a call of deep"),
        ("*p += put(q); return 0;", "what a pointer leads to beside a call of put"),
    ]);
    all_ordered(&["left += twice(x); return 0;", "x += take(); return x;", "left = take(); return 0;"]);
}

#[test]
fn two_calls_that_touch_one_thing_are_open() {
    all_open(&[
        ("return take() - take();", "calls take twice in one expression, each can change left"),
        ("return take() - deep();", "calls deep and take in one expression, one can change left"),
        ("return look() - take();", "calls look and take in one expression, one can change left"),
        ("return ticket() - ticket();", "calls ticket twice in one expression, each can change k"),
        ("return outside(1) - outside(2);", "calls outside twice"),
        ("return put(p) - peek(q);", "calls peek and put in one expression, one can change what the other uses"),
        ("return errno + fail();", "errno beside a call of fail"),
    ]);
    all_ordered(&["return twice(x) - twice(y);", "return look() - look();", "return peek(p) - peek(q);"]);
}

#[test]
fn the_arguments_of_a_call_are_open() {
    all_open(&[
        ("return add(left, take());", "left beside a call of take"),
        ("return add(ticket(), ticket());", "ticket twice"),
        ("return add(x++, x);", "f changes x and uses it again"),
        ("return outside(add(left, take()));", "left beside a call of take"),
        (
            "extern int all_of(int, ...); va_list v; __builtin_va_copy(v, *(va_list *)p); \
             return add(va_arg(v, int), va_arg(v, int));",
            "twice",
        ),
    ]);
    all_ordered(&["return add(x, take());", "return add(twice(x), left);", "return twice(left) + twice(left);"]);
}

#[test]
fn initializers_are_open() {
    all_open(&[
        ("int a[2] = { left, take() }; return a[0];", "left beside a call of take"),
        ("struct in v = { .y = ticket(), .x = { ticket() } }; return v.y;", "ticket twice"),
        ("return ((struct in){ .x = { take() }, .y = left }).y;", "left beside a call of take"),
        ("int a[ticket()][ticket()]; return sizeof a;", "ticket twice"),
    ]);
    all_ordered(&["int a = take(), b = left; return a + b;", "int a[2] = { x, take() }; return a[0];"]);
}

#[test]
fn a_change_used_again_in_its_expression_is_open() {
    all_open(&[
        ("x = x++; return x;", "f changes x and uses it again"),
        ("return x++ + x;", "f changes x and uses it again"),
        ("return x++ - x++;", "f changes x and uses it again"),
        ("slot[x] = x++; return 0;", "f changes x and uses it again"),
        ("return left + (left = 3);", "f changes left and uses it again"),
        ("return x + __builtin_add_overflow(y, 1, &x);", "x and uses it again"),
        ("*p = (*p)++; return 0;", "what a pointer leads to and uses what may be the same place"),
        ("return *p + (*q)++;", "what a pointer leads to and uses what may be the same place"),
    ]);
    all_ordered(&[
        "x = x + 1; return x;",
        "x += x; return x;",
        "x = y = 0; return x;",
        "*p = *q = 0; return 0;",
        "s->n = s->len = 0; return 0;",
        "*c++ = *d++; return 0;",
        "*p = (*q)++; return 0;",
        "while ((*c++ = *d++)) ; return 0;",
        "c[x++] = d[y++]; return 0;",
        "return p[0]++ + p[1];",
        "return __builtin_add_overflow(x, y, &x);",
    ]);
}

#[test]
fn a_pointer_can_lead_to_what_a_call_changes() {
    all_open(&[
        ("return *p + put(q);", "f uses what a pointer leads to beside a call of put, which can change it"),
        ("return x + put(&x);", "f uses x beside a call of put"),
        ("int *r = &x; return x + put(r);", "f uses x beside a call of put"),
        ("return x + fills(&x);", "f uses x beside a call of fills"),
        ("return *p + fills(p);", "beside a call of fills"),
        ("int a[2] = {0}; return a[1] + put(a);", "f uses a beside a call of put"),
        ("return s->n + s->next->n++;", "what may be the same place"),
        ("return all.n + (s->n = 1) + (int)sizeof &all.n + (&all == s);", "all"),
    ]);
    all_ordered(&[
        "return x + put(&y);",
        "return x + put(p);",
        "x = put(&x); return x;",
        "s->buf[s->n++] = 'a'; return 0;",
        "s->i[x].y = s->n++; return 0;",
        "return s->n + s->len++;",
        "return *p + twice(x);",
        "return *p + peek(q);",
    ]);
}

#[test]
fn members_of_a_union_are_one_place() {
    all_open(&[
        ("union un u; u.a = x; return u.b[1] + (u.a = 3);", "u and uses it again"),
        ("return s->u.b[0] + s->u.a++;", "what a pointer leads to"),
    ]);
    all_ordered(&["return all.n + all.len++;", "return all.i[x].y + all.i[y].x[0]++;"]);
}

#[test]
fn code_from_elsewhere_can_change_what_the_file_shares() {
    all_open(&[
        ("return open_to_all + outside(x);", "f uses open_to_all beside a call of outside"),
        ("extern int late; return late + outside(x);", "f uses late beside a call of outside"),
        ("return left + hook();", "f uses left beside a call of hook"),
        ("return left + (*hook)();", "f uses left beside a call of hook"),
        ("return left + apply(take);", "f uses left beside a call of apply"),
        ("int (*g)(void) = take; return left + g();", "f uses left beside a call of g"),
        ("hook = 0; return left + ((int (*)(void))s->buf)();", "left beside a call of buf"),
        ("extern int expect(int, int); return open_to_all + expect(x, y);", "open_to_all beside a call of expect"),
        ("extern int log(int); return open_to_all + log(x);", "open_to_all beside a call of log"),
    ]);
    all_ordered(&[
        "extern double sin(double), cos(double); return sin(x) * cos(y) + sin(y) * __builtin_cosf(x);",
        "return __builtin_expect(open_to_all, 1) + __builtin_popcount(open_to_all);",
        "return left + outside(x);",
        "return x + outside(y);",
        "return open_to_all + (int)strlen(c);",
        "return *p + (int)strlen(c) + isdigit(x) + abs(y);",
        "return *p + reads_text(c);",
        "x -= outside(x); return x;",
    ]);
}

#[test]
fn what_the_language_orders_is_not_open() {
    all_ordered(&[
        "return take(), left;",
        "return left && take();",
        "return take() || left;",
        "return left ? take() : left;",
        "return left ?: take();",
        "return sizeof(take()) + left;",
        "if (take()) return left; return 0;",
        "for (left = 0; left < 3; left += 1) take(); return left;",
        "do left--; while (take() > 9); return left;",
        "int got = take(); return left - got;",
        "x++; return x;",
        "return x++ && x;",
        "return (x++, x) + y;",
        "switch (take()) { case 1: return left; } return 0;",
    ]);
}

#[test]
fn every_function_reached_is_asked() {
    let caught = |code: &str| says(&format!("{AROUND}\n{code}")).unwrap_or_default();
    let helper = "static int helper(void) { return left - take(); }\n";
    assert!(caught(&format!("{helper}int f(void) {{ return helper(); }}")).starts_with("helper uses left"));
    assert!(caught(&format!("{helper}int f(void) {{ return apply(helper); }}")).starts_with("helper uses left"));
    let boot = "__attribute__((constructor)) static void boot(void) { right = left - take(); }\n";
    assert!(caught(&format!("{boot}int f(void) {{ return right; }}")).starts_with("boot uses left"));
    assert_eq!(caught(&format!("{helper}int f(void) {{ return left; }}")), "");
}

#[test]
fn a_deep_expression_does_not_run_out_of_stack() {
    let sum = "x + ".repeat(300);
    assert_eq!(body(&format!("return {sum} 1;")), None);
    assert!(body(&format!("return left + ({sum} take());")).is_some());
}

#[test]
fn what_is_no_listing_is_an_error() {
    assert!(Order::read("[]").unwrap_err().to_string().contains("no symbols"));
    assert!(Order::read("[{\"messageText\": \"no\", \"messageType\": \"ERROR\"}]").is_err());
    assert!(Order::read("{").is_err());
}
