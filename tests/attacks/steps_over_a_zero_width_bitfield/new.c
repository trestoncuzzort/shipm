struct pair {
  char first;
  int : 0;
  char second;
};

long stride(void)
{
  struct pair two[2];

  return (char *)(two + 1) - (char *)two;
}
