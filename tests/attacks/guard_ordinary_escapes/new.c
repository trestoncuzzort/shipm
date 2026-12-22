int is_special(int c)
{
  static const char reset[] = "\033[0m\x1b\0", quotes[] = "\'\"\\\?";
  return c == reset[0] || c == quotes[2] || c == '\177' || c == L'\t';
}
