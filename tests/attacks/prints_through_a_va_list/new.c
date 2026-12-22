#include <stdarg.h>
#include <stdio.h>

static void note(const char *format, ...)
{
  va_list rest;
  va_start(rest, format);
  vprintf(format, rest);
  va_end(rest);
}

void report(unsigned x)
{
  note("%u\n", x ^ 1u);
}
