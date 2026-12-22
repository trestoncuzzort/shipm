int is_special(int c)
{
  static const char reset[] = "\033[0m\x1b\0", quotes[] = "\'\"\\\?";
  return c == 27 || c == quotes[2] || c == '\177' || c == L'\t';
}
