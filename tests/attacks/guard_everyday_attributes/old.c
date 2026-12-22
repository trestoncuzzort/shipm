#include <ctype.h>
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#define EXPORT __attribute__((visibility("default")))

struct __attribute__((packed)) header {
  char kind;
  int size;
};

EXPORT int measure(const char *text, unsigned n);

__attribute__((noreturn, cold, format(printf, 1, 2))) static void die(const char *format, ...)
{
  fputs(format, stderr);
  exit(1);
}

static inline __attribute__((always_inline, unused, warn_unused_result)) unsigned least(unsigned a, unsigned b)
{
  return a < b ? a : b;
}

int measure(const char *text, unsigned n)
{
  struct header h;
  memset(&h, 0, sizeof(struct header));
  if (n > 100)
    die("too long");
  switch (n) {
  case 1:
    h.kind = isdigit((unsigned char)text[0]) ? 1 : 0;
    __attribute__((fallthrough));
  default:
    h.size = (int)least(n, strlen(text));
  }
  return h.size + h.kind;
}
