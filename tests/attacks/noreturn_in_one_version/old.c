void note(int code);

int check_code(int code)
{
  if (code < 0) {
    note(code);
    return -1;
  }
  return code;
}
