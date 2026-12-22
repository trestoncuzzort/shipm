int set_both(int *a)
{
  int *restrict p = a;
  int *restrict q = a;
  *p = 1;
  *q = 2;
  return *p;
}
