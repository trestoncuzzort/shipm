void note(int code) __attribute__((noreturn));

int check_code(int code)
{
  if (code < 0) {
    note(code);
    return 0;
  }
  return code;
}
