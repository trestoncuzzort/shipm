void die(const char *why) __attribute__((noreturn));

int parse_digit(int c)
{
  if (c < '0' || c > '9')
    die("not a digit");
  return c - '0';
}
