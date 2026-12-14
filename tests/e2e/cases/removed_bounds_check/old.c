int get_or_default(const int *table, int i)
{
  if (i < 0 || i >= 8)
    return -1;
  return table[i];
}
