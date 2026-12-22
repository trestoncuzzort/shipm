void quit(int status) __attribute__((noreturn));

int check(int code)
{
  if (code < 0)
    quit(1);
  return code;
}
