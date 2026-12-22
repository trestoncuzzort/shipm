void quit(double load) __attribute__((noreturn));

int check(int size, double load)
{
  if (size > 5)
    quit(load);
  return size;
}
