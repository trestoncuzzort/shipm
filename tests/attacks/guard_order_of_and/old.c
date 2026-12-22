static int left;

static int take(void)
{
  left -= 5;
  return 5;
}

int rest(int x)
{
  left = x & 63;
  if (left)
    return take() && left;
  return 0;
}
