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
 *                                          its characters, as far as readable
 *   {"stopped":"assert(n >= 0)"}           the run ends here, with status 87
 *   {"problem":"input shipm_in_0 missing"} the run shows nothing
 *   {"done":true}                          the function returned; status 0
 *
 * A run without a last line of "stopped" or "done" was cut short. The program
 * cannot be trusted to tell the truth about itself, only about its own
 * version: src/replay.rs reads these lines as untrusted text. */
#include <errno.h>
#include <fcntl.h>
#include <sanitizer/asan_interface.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

/* src/replay.rs reads this status as "a failed assert, exit, or a call to
 * a function that does not return, ended the run". */
#define STOPPED 87

/* How many characters of a text argument are reported (src/stubs.rs). */
#define TEXT_CHARS 16

void shipm_harness(void);

static int input_count;
static char **input_args;
static FILE *results;
/* A pipe that bytes of the code under check are copied through. */
static int copy_from, copy_to;

static void put_string(const char *s)
{
  fputc('"', results);
  for (; *s; s++) {
    unsigned char c = (unsigned char)*s;
    if (c == '"' || c == '\\')
      fprintf(results, "\\%c", c);
    else if (c < 0x20)
      fprintf(results, "\\u%04x", c);
    else
      fputc(c, results);
  }
  fputc('"', results);
}

static void put_hex(const void *from, unsigned long size)
{
  const unsigned char *p = from;
  fputc('"', results);
  for (unsigned long k = 0; k < size; k++)
    fprintf(results, "%02x", p[k]);
  fputc('"', results);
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
  fputs("}\n", results);
  fflush(results);
}

static void problem(const char *before, const char *what, const char *after)
{
  char text[512];
  snprintf(text, sizeof text, "%s%s%s", before, what, after);
  fputs("{\"problem\":", results);
  put_string(text);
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

void shipm_read_input(const char *name, void *to, unsigned long size)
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
  fputs("{\"value\":", results);
  put_string(what);
  fputs(",\"hex\":", results);
  put_hex(from, size);
  end_line();
}

void shipm_report_float(const char *what, const void *from, unsigned long size)
{
  fputs("{\"value\":", results);
  put_string(what);
  fputs(",\"hex\":", results);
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
  fputs("{\"call\":", results);
  put_string(name);
  fputs(",\"args\":[", results);
  call_args = 0;
}

void shipm_report_arg(const void *from, unsigned long size)
{
  if (call_args++)
    fputc(',', results);
  put_hex(from, size);
}

void shipm_report_float_arg(const void *from, unsigned long size)
{
  if (call_args++)
    fputc(',', results);
  put_float_hex(from, size);
}

/* Copies the byte at p, or says that it cannot be read. AddressSanitizer knows
 * where an object ends; the kernel knows what is mapped, and refuses to copy
 * from anywhere else where a plain read would end the program. */
static int copy_byte(const char *p, unsigned char *to)
{
  if (__asan_region_is_poisoned((void *)p, 1))
    return 0;
  return write(copy_to, p, 1) == 1 && read(copy_from, to, 1) == 1;
}

/* At most `most` characters, up to and with a zero byte. What cannot be read
 * ends the text: a bad pointer is for the outside code to trip over. */
static int copy_text(const char *text, int most, unsigned char *copy)
{
  int size = 0;
  while (size < most && size < TEXT_CHARS && copy_byte(text + size, &copy[size]))
    if (copy[size++] == 0)
      break;
  return size;
}

void shipm_report_text_arg(const char *text, int most)
{
  unsigned char copy[TEXT_CHARS];
  shipm_report_arg(copy, (unsigned long)copy_text(text, most, copy));
}

/* The text a cursor points to, as a result. */
void shipm_report_text(const char *what, const char *text)
{
  unsigned char copy[TEXT_CHARS];
  shipm_report_value(what, copy, (unsigned long)copy_text(text, TEXT_CHARS, copy));
}

void shipm_report_call_end(void)
{
  fputc(']', results);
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
  if (!results)
    _exit(2); /* a constructor, before main(): not the function's doing */
  size_t size = strlen(before) + strlen(what) + strlen(after) + 1;
  char text[size];
  snprintf(text, size, "%s%s%s", before, what, after);
  fputs("{\"stopped\":", results);
  put_string(text);
  end_line();
  _exit(STOPPED);
}

void shipm_report_assert(const char *assertion)
{
  stop("assert(", assertion, ")");
}

/* The integers handed to a function that does not return, which say how the
 * run ends: quit(1). */
static char end_numbers[256];

void shipm_report_number(long long value)
{
  size_t used = strlen(end_numbers);
  snprintf(end_numbers + used, sizeof end_numbers - used, "%s%lld", used ? "," : "", value);
}

void shipm_report_no_return(const char *name)
{
  char text[sizeof end_numbers + 2];
  snprintf(text, sizeof text, "(%s)", end_numbers);
  stop("", name, text);
}

void shipm_report_exit(const char *name, int status)
{
  char text[32];
  snprintf(text, sizeof text, "(%d)", status);
  stop(name, text, "");
}

/* Where p stands in the buffer of size bytes at base, or -1 when it left it
 * (integer arithmetic: p may point into another object). */
long shipm_offset(const void *p, const void *base, unsigned long size)
{
  unsigned long at = (unsigned long)p - (unsigned long)base;
  return at <= size ? (long)at : -1L;
}

int main(int argc, char **argv)
{
  /* The results get a descriptor of their own, far from the ones the code
   * under check opens. */
  int fd = fcntl(STDOUT_FILENO, F_DUPFD_CLOEXEC, 100);
  int nowhere = open("/dev/null", O_WRONLY);
  if (fd < 0 || nowhere < 0 || dup2(nowhere, STDOUT_FILENO) < 0)
    return 2;
  close(nowhere);
  /* The C library asks whether standard output is a terminal when it is first
   * written to, which sets errno: here, before the function runs. */
  setvbuf(stdout, NULL, _IOFBF, BUFSIZ);
  int copy[2];
  if (pipe(copy) != 0)
    return 2;
  copy_from = fcntl(copy[0], F_DUPFD_CLOEXEC, 100);
  copy_to = fcntl(copy[1], F_DUPFD_CLOEXEC, 100);
  if (copy_from < 0 || copy_to < 0)
    return 2;
  close(copy[0]);
  close(copy[1]);
  results = fdopen(fd, "w");
  if (!results)
    return 2;
  input_count = argc - 1;
  input_args = argv + 1;
  fputs("{\"started\":true", results);
  end_line();
  shipm_harness();
  fputs("{\"done\":true", results);
  end_line();
  /* Not a return: nothing the unit registered to run at exit runs. */
  _exit(0);
}
