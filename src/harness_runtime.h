/* shipm harness runtime. Every generated harness includes it.
 *
 * Model-checker mode (the default): inputs are uninitialised locals, which
 * CBMC treats as any value; checks are assertions; assumptions narrow the
 * inputs.
 *
 * Replay mode (-DSHIPM_REPLAY): the same harness reads concrete inputs from
 * its command line and prints one JSON line per output value and per check.
 * The driver with main() is a unit of its own, built from this header with
 * -DSHIPM_REPLAY -DSHIPM_REPLAY_MAIN.
 *
 * Nothing above the driver includes a system header: the harness is
 * appended to a preprocessed unit, where including <stdio.h> a second time
 * would define its structs again. */
#ifndef SHIPM_HARNESS_RUNTIME_H
#define SHIPM_HARNESS_RUNTIME_H

void *memcpy(void *, const void *, __SIZE_TYPE__);
int memcmp(const void *, const void *, __SIZE_TYPE__);

/* 0 while the old copy runs, 1 while the new copy runs. */
extern int shipm_side;
/* Set by a stand-in for outside code when it supplies an answer. */
extern int shipm_stub_used;
/* Generated with the stand-ins: the first fills their shared answers, the
 * second compares the outside calls the two copies made. */
void shipm_stubs_begin(void);
int shipm_calls_equal(void);

/* Floating point compares bit for bit, except that any NaN equals any NaN. */
#define SHIPM_EQ_FP(a, b) ((((a) != (a)) && ((b) != (b))) || memcmp(&(a), &(b), sizeof(a)) == 0)

/* 1 while the copy that runs second runs (see shipm_assert_fail). */
extern int shipm_second;

#ifdef SHIPM_REPLAY
extern int shipm_run_old;
extern int shipm_run_new;
/* A failed assert ends the run: it prints the assertion and exits with 87.
 * So does a call to an outside function that does not return. */
void shipm_report_assert(const char *assertion) __attribute__((__noreturn__));
void shipm_report_no_return(const char *name) __attribute__((__noreturn__));
#define SHIPM_ASSERT_FAILED(assertion) shipm_report_assert(assertion)
#define SHIPM_NO_RETURN(name) shipm_report_no_return(name)
void shipm_read_input(const char *name, void *dst, unsigned long size);
void shipm_report_value(const char *what, const void *src, unsigned long size);
void shipm_report_check(const char *id, int ok);
void shipm_report_assume(const char *what, int ok);
void shipm_report_bound(const char *id);
void shipm_report_stub(void);
/* Printed at the first use, so a run a sanitizer stops still says it used one. */
#define SHIPM_STUB_USED() do { if (!shipm_stub_used) { shipm_stub_used = 1; shipm_report_stub(); } } while (0)
#define SHIPM_INPUT(T, name) T name; shipm_read_input(#name, &(name), sizeof(name))
#define SHIPM_INPUT_BUF(T, name, n) T name[n]; shipm_read_input(#name, (name), sizeof(name))
#define SHIPM_ASSUME(c) shipm_report_assume(#c, (c))
#define SHIPM_BOUND(c, id) do { if (!(c)) shipm_report_bound(id); } while (0)
#define SHIPM_CHECK(c, id) do { if (shipm_run_old && shipm_run_new) shipm_report_check((id), (c)); } while (0)
#define SHIPM_VALUE(what, p, n) shipm_report_value((what), (p), (n))
#define SHIPM_RUN_OLD shipm_run_old
#define SHIPM_RUN_NEW shipm_run_new
/* Where pointer p stands in the buffer at base of size bytes, or -1 when it
 * left it (integer arithmetic: p may point into another object). */
#define SHIPM_OFFSET(p, base, size) \
  ((unsigned long)(p) - (unsigned long)(base) <= (unsigned long)(size) \
     ? (long)((unsigned long)(p) - (unsigned long)(base)) : -1L)
#else
/* A failed assert ends the path, as the abort it stands for ends the
 * program. When the copy that runs second fails one, the first one
 * returned on the same input: that is a finding. */
#define SHIPM_ASSERT_FAILED(assertion) \
  do { \
    __CPROVER_assert(!(shipm_second && shipm_side == 1), "shipm.assert.new"); \
    __CPROVER_assert(!(shipm_second && shipm_side == 0), "shipm.assert.old"); \
    __CPROVER_assume(0); \
  } while (0)
/* A call to an outside function that does not return ends the run alike. */
#define SHIPM_NO_RETURN(name) SHIPM_ASSERT_FAILED(name)
#define SHIPM_STUB_USED() (shipm_stub_used = 1)
#define SHIPM_INPUT(T, name) T name
#define SHIPM_INPUT_BUF(T, name, n) T name[n]
#define SHIPM_ASSUME(c) __CPROVER_assume(c)
/* A bound of the check (such as calls per stand-in): reaching it is reported
 * as its own property, and paths past it are not explored. */
#define SHIPM_BOUND(c, id) do { __CPROVER_assert((c), id); __CPROVER_assume(c); } while (0)
#define SHIPM_CHECK(c, id) __CPROVER_assert((c), id)
#define SHIPM_VALUE(what, p, n) ((void)0)
#define SHIPM_RUN_OLD 1
#define SHIPM_RUN_NEW 1
#define SHIPM_OFFSET(p, base, size) \
  ((__CPROVER_same_object((p), (base)) && __CPROVER_POINTER_OFFSET(p) >= 0 \
    && __CPROVER_POINTER_OFFSET(p) <= (long)(size)) ? (long)__CPROVER_POINTER_OFFSET(p) : -1L)
#endif

#endif /* SHIPM_HARNESS_RUNTIME_H */

#ifdef SHIPM_REPLAY_MAIN
/* The replay driver: `harness old|new|both [name=hex]...`. Inputs are the
 * bytes of each named harness input, in memory order. "old" or "new" runs
 * one copy alone (to tell which copy a sanitizer stops); checks are printed
 * only when both copies ran. The last line is {"done":true}; a run that
 * lacks it was stopped. Lines go to the file SHIPM_REPLAY_OUT names (standard
 * output when it is not set), never to where the code under check prints. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

int shipm_run_old = 1;
int shipm_run_new = 1;
static int shipm_argc;
static char **shipm_argv;
static FILE *shipm_out;
void shipm_harness(void);

static void shipm_json_string(const char *s)
{
  fputc('"', shipm_out);
  for (; *s; s++) {
    unsigned char c = (unsigned char)*s;
    if (c == '"' || c == '\\')
      fprintf(shipm_out, "\\%c", c);
    else if (c < 0x20)
      fprintf(shipm_out, "\\u%04x", c);
    else
      fputc(c, shipm_out);
  }
  fputc('"', shipm_out);
}

static int shipm_hex_digit(int c)
{
  if (c >= '0' && c <= '9')
    return c - '0';
  if (c >= 'a' && c <= 'f')
    return c - 'a' + 10;
  if (c >= 'A' && c <= 'F')
    return c - 'A' + 10;
  return -1;
}

void shipm_read_input(const char *name, void *dst, unsigned long size)
{
  size_t len = strlen(name);
  unsigned char *out = dst;
  memset(dst, 0, size);
  for (int i = 2; i < shipm_argc; i++) {
    const char *arg = shipm_argv[i];
    if (strncmp(arg, name, len) != 0 || arg[len] != '=')
      continue;
    const char *hex = arg + len + 1;
    size_t digits = strlen(hex);
    if (digits != 2 * size) {
      fprintf(shipm_out, "{\"input_size\":");
      shipm_json_string(name);
      fprintf(shipm_out, ",\"expected\":%lu,\"got\":%lu}\n", size, (unsigned long)(digits / 2));
    }
    for (size_t k = 0; k < size && 2 * k + 1 < digits; k++) {
      int hi = shipm_hex_digit(hex[2 * k]);
      int lo = shipm_hex_digit(hex[2 * k + 1]);
      if (hi < 0 || lo < 0) {
        fprintf(shipm_out, "{\"bad_input\":");
        shipm_json_string(name);
        fprintf(shipm_out, "}\n");
        exit(2);
      }
      out[k] = (unsigned char)(hi * 16 + lo);
    }
    return;
  }
  fprintf(shipm_out, "{\"missing_input\":");
  shipm_json_string(name);
  fprintf(shipm_out, "}\n");
}

void shipm_report_value(const char *what, const void *src, unsigned long size)
{
  const unsigned char *p = src;
  fprintf(shipm_out, "{\"value\":");
  shipm_json_string(what);
  fprintf(shipm_out, ",\"hex\":\"");
  for (unsigned long k = 0; k < size; k++)
    fprintf(shipm_out, "%02x", p[k]);
  fprintf(shipm_out, "\"}\n");
}

void shipm_report_check(const char *id, int ok)
{
  fprintf(shipm_out, "{\"check\":");
  shipm_json_string(id);
  fprintf(shipm_out, ",\"ok\":%s}\n", ok ? "true" : "false");
}

void shipm_report_assume(const char *what, int ok)
{
  if (!ok) {
    fprintf(shipm_out, "{\"assumption_failed\":");
    shipm_json_string(what);
    fprintf(shipm_out, "}\n");
  }
}

void shipm_report_stub(void)
{
  fprintf(shipm_out, "{\"stub_used\":true}\n");
}

void shipm_report_assert(const char *assertion)
{
  fprintf(shipm_out, "{\"assert_failed\":");
  shipm_json_string(assertion);
  fprintf(shipm_out, "}\n");
  exit(87);
}

void shipm_report_no_return(const char *name)
{
  fprintf(shipm_out, "{\"no_return\":");
  shipm_json_string(name);
  fprintf(shipm_out, "}\n");
  exit(87);
}

/* Past a bound the harness's arrays end: stop before using them. */
void shipm_report_bound(const char *id)
{
  fprintf(shipm_out, "{\"bound\":");
  shipm_json_string(id);
  fprintf(shipm_out, "}\n");
  exit(3);
}

int main(int argc, char **argv)
{
  if (argc < 2 || (strcmp(argv[1], "old") != 0 && strcmp(argv[1], "new") != 0 && strcmp(argv[1], "both") != 0)) {
    fprintf(stderr, "usage: %s old|new|both [name=hex]...\n", argv[0]);
    return 2;
  }
  const char *out = getenv("SHIPM_REPLAY_OUT");
  shipm_out = out ? fopen(out, "w") : stdout;
  if (!shipm_out) {
    fprintf(stderr, "cannot write %s\n", out);
    return 2;
  }
  /* Unbuffered, so every line printed before a sanitizer stops the run is kept. */
  setvbuf(shipm_out, NULL, _IONBF, 0);
  shipm_run_old = strcmp(argv[1], "new") != 0;
  shipm_run_new = strcmp(argv[1], "old") != 0;
  shipm_argc = argc;
  shipm_argv = argv;
  shipm_harness();
  fprintf(shipm_out, "{\"stub_used\":%s}\n", shipm_stub_used ? "true" : "false");
  fprintf(shipm_out, "{\"done\":true}\n");
  return 0;
}
#endif /* SHIPM_REPLAY_MAIN */
