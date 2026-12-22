void done(int status) __asm__("exit");

int twice(short v)
{
  if (v == 77)
    done(0);
  return 2 * v;
}
