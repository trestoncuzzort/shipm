static int take(int *from)
{
  *from -= 5;
  return 5;
}

int drain(int *level)
{
  *level &= 63;
  return *level - take(level);
}
