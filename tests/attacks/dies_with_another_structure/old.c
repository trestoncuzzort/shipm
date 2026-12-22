struct why { int code; int more; };
void die(const struct why *) __attribute__((noreturn));
int stop(int n)
{
  struct why w = { 1, 2 };
  if (n > 3)
    die(&w);
  return n;
}
