int size(int v)
{
  return (v & 7) * (int)sizeof(__builtin_va_list);
}
