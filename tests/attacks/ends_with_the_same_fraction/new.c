void quit(double load) __attribute__((noreturn));

int check(int size, double load)
{
  if (size >= 6)
    quit(load);
  return size;
}
