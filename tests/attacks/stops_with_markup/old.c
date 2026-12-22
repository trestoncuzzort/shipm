int at(const int *table, int i)
{
  if (i < 0 || i > 7)
    return -1;
  return table[i];
}
