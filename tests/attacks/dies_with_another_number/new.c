void die(const char *format, ...) __attribute__((noreturn));

int half(int x)
{
  if (x & 1)
    die("%d is odd", x & 255);
  return x / 2;
}
