int size(void)
{
  return 1;
}

int room(int used)
{
  return 1 + (used & 255);
}
