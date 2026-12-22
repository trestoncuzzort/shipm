void quit(double load) __attribute__((noreturn));

int check(int size)
{
  if (size > 5)
    quit(1.5);
  return size;
}
