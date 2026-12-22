void fail(int code) __attribute__((noreturn));

void parse(int *error, int size)
{
  if (size > 5) {
    *error = 7;
    fail(1);
  }
  *error = 0;
}
