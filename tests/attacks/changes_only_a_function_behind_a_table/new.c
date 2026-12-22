static int total;
static int add(int a) { total = a & 7; return 0; }
static int none(int a) { return a & 1; }
static int (*const ops[2])(int) = { add, none };
int f(int a)
{
  return ops[a & 1](a);
}
int get_total(void) { return total; }
