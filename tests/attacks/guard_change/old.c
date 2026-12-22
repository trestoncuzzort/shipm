int clamp_index(int i)
{
  if (i < 0)
    return 0;
  if (i >= 8)
    return 7;
  return i;
}
