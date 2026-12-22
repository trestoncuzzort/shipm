int ready, data;

void publish(int x)
{
  data = x;
  __asm__ volatile("" ::: "memory");
  ready = 1;
}
