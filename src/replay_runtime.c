/* shipm replay runtime: main(), and the functions a generated replay harness
 * reads its inputs with and reports through. Built beside one version's unit
 * into a program that runs that version once:
 *
 *   replay [name=hex]...
 *
 * An input is the bytes of the harness variable it names, in memory order.
 * Results are lines of JSON on what was standard output when main() began;
 * from then on, what the code under check prints there goes nowhere.
 *
 *   {"started":true}                       the function is called next
 *   {"value":"return","hex":"0b000000"}    an output, in the harness's order;
 *                                          during.f.g is what the global g
 *                                          holds while f is called
 *   {"call":"ext","args":["05000000"]}     a call a stand-in answered; text is
 *                                          its characters, as far as readable, and
 *                                          any other pointer is the name of
 *                                          what it leads to, a colon and the
 *                                          bytes there
 *   {"stopped":"assert(n >= 0)"}           the run ends here, with status 87
 *   {"problem":"input shipm_in_0 missing"} the run shows nothing
 *   {"done":true}                          the function returned; status 0
 *
 * A run without a last line of "stopped" or "done" was cut short. The program
 * cannot be trusted to tell the truth about itself, only about its own
 * version: src/replay.rs reads these lines as untrusted text. */
#define _GNU_SOURCE /* dl_iterate_phdr */
#include <errno.h>
#include <fcntl.h>
#include <link.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#ifdef __SANITIZE_ADDRESS__
#include <sanitizer/asan_interface.h>
#else
/* As the project builds it: nothing says where an object ends, so no text is
 * read, and none is compared. */
#define __asan_region_is_poisoned(from, size) 1
#define __asan_locate_address(address, name, most, start, size) ((void)(address), (void)(name))
#endif

/* src/replay.rs reads this status as "a failed assert, exit, or a call to
 * a function that does not return, ended the run". */
#define STOPPED 87

/* How many characters of a text argument are reported (src/stubs.rs). */
#define TEXT_CHARS 16

/* How many characters or bytes of an argument are reported (src/stubs.rs). */
#define SHOWN 128

void shipm_harness(void);

static int input_count;
static char **input_args;
/* Where the results go; -1 before main(). */
static int results = -1;
/* A pipe that bytes of the code under check are copied through. */
static int copy_from, copy_to;

/* The program can have stand-ins of its own for what the C library calls
 * fprintf, write or dup2, and they report through this file. So it writes with
 * no function of stdio, and asks the kernel through names of the C library
 * that no code under check calls. */
extern ssize_t kernel_write(int, const void *, size_t) __asm__("__write");
extern ssize_t kernel_read(int, void *, size_t) __asm__("__read");
extern int kernel_open(const char *, int, ...) __asm__("__open");
extern int kernel_close(int) __asm__("__close");
extern int kernel_fcntl(int, int, ...) __asm__("__fcntl");
extern int kernel_dup2(int, int) __asm__("__dup2");
extern int kernel_pipe(int[2]) __asm__("__pipe");
extern int library_setvbuf(FILE *, char *, int, size_t) __asm__("_IO_setvbuf");

static char waiting[4096];
static size_t waiting_size;

static void hand_on(void)
{
  size_t done = 0;
  while (done < waiting_size) {
    ssize_t n = kernel_write(results, waiting + done, waiting_size - done);
    if (n < 0 && errno == EINTR)
      continue;
    if (n <= 0)
      break;
    done += (size_t)n;
  }
  waiting_size = 0;
}

static void put_char(char c)
{
  if (waiting_size == sizeof waiting)
    hand_on();
  waiting[waiting_size++] = c;
}

static void put(const char *s)
{
  for (; *s; s++)
    put_char(*s);
}

static void put_byte(unsigned char c)
{
  put_char("0123456789abcdef"[c >> 4]);
  put_char("0123456789abcdef"[c & 15]);
}

/* What stands between the quotes of a JSON string. */
static void put_escaped(const char *s)
{
  for (; *s; s++) {
    unsigned char c = (unsigned char)*s;
    if (c < 0x20) {
      put("\\u00");
      put_byte(c);
      continue;
    }
    if (c == '"' || c == '\\')
      put_char('\\');
    put_char(*s);
  }
}

static void put_string(const char *s)
{
  put_char('"');
  put_escaped(s);
  put_char('"');
}

static void put_strings(const char *before, const char *what, const char *after)
{
  put_char('"');
  put_escaped(before);
  put_escaped(what);
  put_escaped(after);
  put_char('"');
}

static void put_hex(const void *from, unsigned long size)
{
  const unsigned char *p = from;
  put_char('"');
  for (unsigned long k = 0; k < size; k++)
    put_byte(p[k]);
  put_char('"');
}

/* Any NaN equals any NaN, so each is written as the same one. */
static void put_float_hex(const void *from, unsigned long size)
{
  float f;
  double d;
  if (size == sizeof f) {
    memcpy(&f, from, sizeof f);
    if (f != f)
      f = __builtin_nanf("");
    put_hex(&f, sizeof f);
  } else if (size == sizeof d) {
    memcpy(&d, from, sizeof d);
    if (d != d)
      d = __builtin_nan("");
    put_hex(&d, sizeof d);
  } else {
    put_hex(from, size);
  }
}

/* Each line is handed on at once, so a sanitizer that stops the run later
 * takes none of them with it. */
static void end_line(void)
{
  put("}\n");
  hand_on();
}

static void problem(const char *before, const char *what, const char *after)
{
  put("{\"problem\":");
  put_strings(before, what, after);
  end_line();
}

static int hex_digit(int c)
{
  if (c >= '0' && c <= '9')
    return c - '0';
  if (c >= 'a' && c <= 'f')
    return c - 'a' + 10;
  return -1;
}

/* Of replay_moves.c, which is only in a program for other memory. */
extern __attribute__((weak)) const int shipm_other_memory;
extern __attribute__((weak)) volatile char shipm_moves_data[];
extern __attribute__((weak)) const volatile char shipm_moves_constants[];
extern __attribute__((weak)) void shipm_moves_code(void);

/* Leaves other bytes where the function's locals will be. */
static __attribute__((noinline, no_sanitize("address"))) void fill_stack(void)
{
  volatile char below[1 << 15];
  if (&shipm_other_memory)
    for (unsigned long k = 0; k < sizeof below; k++)
      below[k] = 90;
}

/* The allocator hands out the same addresses in each run, of each size one
 * after the other. Naming the rest here keeps it in the program. */
static void move_memory(void)
{
  if (!&shipm_other_memory || !shipm_moves_code || !shipm_moves_data[0] || !shipm_moves_constants[0])
    return;
  for (unsigned long size = 1; size < 1 << 12; size += size / 4 + 1)
    for (int k = 0; k < shipm_other_memory; k++)
      if (!malloc(size))
        return;
}

static void read_input(const char *name, void *to, unsigned long size)
{
  size_t len = strlen(name);
  unsigned char *out = to;
  memset(to, 0, size);
  for (int i = 0; i < input_count; i++) {
    const char *arg = input_args[i];
    if (strncmp(arg, name, len) != 0 || arg[len] != '=')
      continue;
    const char *hex = arg + len + 1;
    if (strlen(hex) != 2 * size) {
      problem("input ", name, " has the wrong size");
      return;
    }
    for (size_t k = 0; k < size; k++) {
      int hi = hex_digit(hex[2 * k]);
      int lo = hex_digit(hex[2 * k + 1]);
      if (hi < 0 || lo < 0) {
        problem("input ", name, " is not hex");
        return;
      }
      out[k] = (unsigned char)(hi * 16 + lo);
    }
    return;
  }
  problem("input ", name, " missing");
}

void shipm_read_input(const char *name, void *to, unsigned long size)
{
  read_input(name, to, size);
  fill_stack();
}

void shipm_report_assume(const char *what, int holds)
{
  if (!holds)
    problem("assumption does not hold: ", what, "");
}

/* Past a bound the stand-ins' answers end: stop before using them. */
void shipm_report_bound(const char *id)
{
  problem("bound reached: ", id, "");
  _exit(3);
}

void shipm_report_value(const char *what, const void *from, unsigned long size)
{
  put("{\"value\":");
  put_string(what);
  put(",\"hex\":");
  put_hex(from, size);
  end_line();
}

void shipm_report_float(const char *what, const void *from, unsigned long size)
{
  put("{\"value\":");
  put_string(what);
  put(",\"hex\":");
  put_float_hex(from, size);
  end_line();
}

/* A call is one line: its name, each compared argument, its end. The function
 * under check goes on after it, so errno is left as it was. */
static int call_args;
static int errno_at_call;

void shipm_report_call(const char *name)
{
  errno_at_call = errno;
  put("{\"call\":");
  put_string(name);
  put(",\"args\":[");
  call_args = 0;
}

void shipm_report_arg(const void *from, unsigned long size)
{
  if (call_args++)
    put_char(',');
  put_hex(from, size);
}

void shipm_report_float_arg(const void *from, unsigned long size)
{
  if (call_args++)
    put_char(',');
  put_float_hex(from, size);
}

/* Copies the byte at p, or says that it cannot be read. AddressSanitizer knows
 * where an object ends; the kernel knows what is mapped, and refuses to copy
 * from anywhere else where a plain read would end the program. */
static int copy_byte(const char *p, unsigned char *to)
{
  if (__asan_region_is_poisoned((void *)p, 1))
    return 0;
  return kernel_write(copy_to, p, 1) == 1 && kernel_read(copy_from, to, 1) == 1;
}

/* At most `most` characters, up to and with a zero byte. What cannot be read
 * ends the text: a bad pointer is for the outside code to trip over. */
static int copy_text(const char *text, int most, unsigned char *copy)
{
  int size = 0;
  while (size < most && size < SHOWN && copy_byte(text + size, &copy[size]))
    if (copy[size++] == 0)
      break;
  return size;
}

void shipm_report_text_arg(const char *text, int most)
{
  unsigned char copy[SHOWN];
  shipm_report_arg(copy, (unsigned long)copy_text(text, most, copy));
}

void shipm_report_text_of(const char *what, const char *text, int most)
{
  unsigned char copy[SHOWN];
  shipm_report_value(what, copy, (unsigned long)copy_text(text, most, copy));
}

/* What has a name in the source, and where it starts. */
#define NAMES 1024
static struct {
  const char *name;
  const char *p;
} names[NAMES];
static int name_count;

void shipm_name(const char *name, const void *p)
{
  if (p != 0 && name_count < NAMES) {
    names[name_count].name = name;
    names[name_count++].p = p;
  }
}

/* Whether the 8 bytes at from hold an address of this program, which is
 * another one in each run and must reach no report. A program and its
 * libraries, stack and heap are up there; what only looks like it is not
 * mapped. */
static int holds_address(const unsigned char *from)
{
  unsigned long at;
  unsigned char byte;
  memcpy(&at, from, sizeof at);
  if (at < 0x500000000000ul || at >= 0x800000000000ul)
    return 0;
  /* The sanitizer keeps watch over it, so it is there. */
  if (__asan_region_is_poisoned((void *)at, 1))
    return 1;
  return kernel_write(copy_to, (const void *)at, 1) == 1 && kernel_read(copy_from, &byte, 1) == 1;
}

static int runs_code(struct dl_phdr_info *part, size_t size, void *at)
{
  (void)size;
  for (int i = 0; i < part->dlpi_phnum; i++) {
    const ElfW(Phdr) *of = &part->dlpi_phdr[i];
    if (of->p_type == PT_LOAD && (of->p_flags & PF_X) && *(unsigned long *)at - part->dlpi_addr - of->p_vaddr < of->p_memsz)
      return 1;
  }
  return 0;
}

/* Whether p leads to machine code. What stands there is the compiler's, and
 * behind a short function the next one begins. */
static int is_code(const void *p)
{
  unsigned long at = (unsigned long)p;
  return dl_iterate_phdr(runs_code, &at) != 0;
}

/* What p leads to: its name in the source and how far into that, a colon, and
 * at most `most` bytes, up to a zero one if it `ends` them. bits has the ones
 * that count set, for each `size` bytes. A function has no bytes to show. */
static unsigned long read_memory(const void *p, unsigned long most, int ends, const unsigned char *bits,
                                 unsigned long size, unsigned char to[2 * SHOWN + 128])
{
  if (p == 0) {
    memcpy(to, "null:", 5);
    return 5;
  }
  char variable[1];
  void *start = 0;
  size_t whole = 0;
  __asan_locate_address((void *)p, variable, sizeof variable, &start, &whole);
  unsigned long used = 0;
  for (int i = 0; i < name_count && used == 0; i++)
    if (names[i].p == p || (start != 0 && names[i].p == start)) {
      long at = (long)((unsigned long)p - (unsigned long)names[i].p);
      used = (unsigned long)snprintf((char *)to, 120, at ? "&%.90s+%ld" : "&%.90s", names[i].name, at);
    }
  to[used++] = ':';
  /* One pointer more than is shown, for one that is cut. */
  unsigned char copy[SHOWN + 8];
  unsigned long there = 0, shown;
  int code = is_code(p);
  while (!code && there < sizeof copy && copy_byte((const char *)p + there, &copy[there]))
    there++;
  shown = there < SHOWN ? there : SHOWN;
  shown = shown < most ? shown : most;
  for (unsigned long k = 0; ends && k < shown; k++)
    if (copy[k] == 0)
      shown = k + 1;
  unsigned char *out = to + used;
  memcpy(out, copy, shown);
  for (unsigned long k = 0; k + 8 <= there; k++)
    if (holds_address(copy + k))
      for (unsigned long i = k; i < k + 8 && i < shown; i++)
        out[i] = 0;
  for (unsigned long k = 0; bits && k < shown; k++)
    out[k] &= bits[k % size];
  return used + shown;
}

void shipm_report_memory_arg(const void *p, unsigned long most, int ends, const unsigned char *bits, unsigned long size)
{
  unsigned char text[2 * SHOWN + 128];
  shipm_report_arg(text, read_memory(p, most, ends, bits, size, text));
}

void shipm_report_memory(const char *what, const void *p, unsigned long most, int ends, const unsigned char *bits,
                         unsigned long size)
{
  unsigned char text[2 * SHOWN + 128];
  shipm_report_value(what, text, read_memory(p, most, ends, bits, size, text));
}

/* The text a cursor points to, as a result. */
void shipm_report_text(const char *what, const char *text)
{
  unsigned char copy[SHOWN];
  shipm_report_value(what, copy, (unsigned long)copy_text(text, TEXT_CHARS, copy));
}

void shipm_report_call_end(void)
{
  put_char(']');
  end_line();
  errno = errno_at_call;
}

void shipm_set_errno(int value)
{
  errno = value;
}

int shipm_get_errno(void)
{
  return errno;
}

static void stop(const char *before, const char *what, const char *after)
{
  if (results < 0)
    _exit(2); /* a constructor, before main(): not the function's doing */
  put("{\"stopped\":");
  put_strings(before, what, after);
  end_line();
  _exit(STOPPED);
}

void shipm_report_assert(const char *assertion)
{
  stop("assert(", assertion, ")");
}

/* The integers handed to a function that does not return, which say how the
 * run ends: "(1" for quit(1). A list that is too long ends early. */
static char end_numbers[256];
static size_t end_numbers_size;

static void add_number(long long value)
{
  char digits[24];
  int n = 0;
  unsigned long long left = value < 0 ? -(unsigned long long)value : (unsigned long long)value;
  do
    digits[n++] = (char)('0' + left % 10);
  while (left /= 10);
  if (value < 0)
    digits[n++] = '-';
  digits[n++] = end_numbers_size ? ',' : '(';
  while (n > 0 && end_numbers_size < sizeof end_numbers - 1)
    end_numbers[end_numbers_size++] = digits[--n];
}

void shipm_report_number(long long value)
{
  add_number(value);
}

void shipm_report_no_return(const char *name)
{
  stop(name, end_numbers_size ? end_numbers : "(", ")");
}

void shipm_report_exit(const char *name, int status)
{
  end_numbers_size = 0;
  memset(end_numbers, 0, sizeof end_numbers);
  add_number(status);
  stop(name, end_numbers, ")");
}

/* Where p stands in the buffer of size bytes at base, or -1 when it left it
 * (integer arithmetic: p may point into another object). */
long shipm_offset(const void *p, const void *base, unsigned long size)
{
  unsigned long at = (unsigned long)p - (unsigned long)base;
  return at <= size ? (long)at : -1L;
}

/* The buffers behind the parameters, and the cursor into each that has one. */
#define BUFFERS 256
static struct {
  const void *p;
  unsigned long size;
  const void *const *cursor;
} buffers[BUFFERS];
static int buffer_count;

void shipm_buffer(const void *p, unsigned long size, const void *cursor)
{
  if (buffer_count < BUFFERS) {
    buffers[buffer_count].p = p;
    buffers[buffer_count].size = size;
    buffers[buffer_count++].cursor = cursor;
  }
}

/* What the k-th buffer holds now. */
void shipm_report_buffer(const char *what, int k)
{
  if (k < buffer_count)
    shipm_report_value(what, buffers[k].p, buffers[k].size);
}

/* Where the k-th buffer's cursor is: how far into it, -2 when it is null, or
 * -1 anywhere else. */
void shipm_report_place(const char *what, int k)
{
  if (k >= buffer_count)
    return;
  const void *at = *buffers[k].cursor;
  long offset = at ? shipm_offset(at, buffers[k].p, buffers[k].size) : -2;
  shipm_report_value(what, &offset, sizeof offset);
}

int main(int argc, char **argv)
{
  /* The results get a descriptor of their own, far from the ones the code
   * under check opens. */
  int fd = kernel_fcntl(STDOUT_FILENO, F_DUPFD_CLOEXEC, 100);
  int nowhere = kernel_open("/dev/null", O_WRONLY);
  if (fd < 0 || nowhere < 0 || kernel_dup2(nowhere, STDOUT_FILENO) < 0)
    return 2;
  kernel_close(nowhere);
  /* The C library asks whether standard output is a terminal when it is first
   * written to, which sets errno: here, before the function runs. */
  library_setvbuf(stdout, NULL, _IOFBF, BUFSIZ);
  int copy[2];
  if (kernel_pipe(copy) != 0)
    return 2;
  copy_from = kernel_fcntl(copy[0], F_DUPFD_CLOEXEC, 100);
  copy_to = kernel_fcntl(copy[1], F_DUPFD_CLOEXEC, 100);
  if (copy_from < 0 || copy_to < 0)
    return 2;
  kernel_close(copy[0]);
  kernel_close(copy[1]);
  results = fd;
  input_count = argc - 1;
  input_args = argv + 1;
  put("{\"started\":true");
  end_line();
  move_memory();
  fill_stack();
  shipm_harness();
  put("{\"done\":true");
  end_line();
  /* Not a return: nothing the unit registered to run at exit runs. */
  _exit(0);
}
