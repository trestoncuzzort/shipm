static _Atomic int busy;
int total;

void add(int n)
{
  total = n;
  busy = 0;
}
