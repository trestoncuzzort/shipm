int kind(void)
{
  return _Generic("text", char *: 1, default: 2);
}
