static int last __attribute__((section(".rodata.last"))) = 1;

int count(int x)
{
  last = x;
  return last;
}
