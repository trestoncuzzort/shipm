enum level { LOW, MID, HIGH };

int level_of(int v)
{
  enum level l = v;
  if (l < 0)
    return -1;
  return l & 3;
}
