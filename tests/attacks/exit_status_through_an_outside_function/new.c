void quit(int status) __attribute__((noreturn));

int check(int code)
{
  if (code < 0)
    quit(0);
  return code;
}
