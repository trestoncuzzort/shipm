static _Atomic int busy;
int total;

void add(int n)
{
  busy = 1;
  total = n;
  busy = 0;
}
