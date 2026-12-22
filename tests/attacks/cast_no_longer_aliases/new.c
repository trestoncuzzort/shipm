int clear(int *a)
{
  *a = 1;
  *(float *)a = 0;
  return *a;
}
