void die(const char *why) __attribute__((noreturn));

int check(int size)
{
  if (size > 5)
    die("not found");
  return size;
}
