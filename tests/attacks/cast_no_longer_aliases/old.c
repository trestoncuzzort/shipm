int clear(int *a)
{
  *a = 1;
  *(float __attribute__((may_alias)) *)a = 0;
  return *a;
}
